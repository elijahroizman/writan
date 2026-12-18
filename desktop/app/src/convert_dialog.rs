//! The Convert dialog and the Bundle PDF dialog, as main's ConvertDialog.tsx: the formats a file
//! converts to with one key each, opened in a tab or saved to disk, Copy as clean Markdown, and
//! the open files merged into one PDF in an order the person picks. The converting is
//! `convert.rs`'s and `pdf.rs`'s.
use super::*;
use gpui_component::input::InputEvent;
use std::collections::HashSet;

/// A format a file converts to: its extension, label and hint, as main's TARGET_INFO.
#[derive(Clone, Copy)]
pub struct Target {
    pub format: &'static str,
    pub label: &'static str,
    pub hint: &'static str,
}

fn info(format: &'static str) -> Target {
    let (label, hint) = match format {
        "md" => (
            "Markdown (LLM-ready)",
            "Clean headings, lists, tables and formatting",
        ),
        "pdf" => ("PDF", "Rendered pages as a PDF document"),
        "docx" => ("Word (.docx)", "Editable Word document"),
        "pptx" => ("PowerPoint (.pptx)", "Slides deck"),
        "xlsx" => ("Excel (.xlsx)", "Spreadsheet workbook"),
        "csv" => ("CSV (.csv)", "Comma-separated values"),
        _ => ("Plain text (.txt)", "Unformatted text"),
    };
    Target {
        format,
        label,
        hint,
    }
}

/// main's kinds, from a file's name.
fn kind_of(name: &str) -> &'static str {
    match file::extension(name).as_str() {
        "docx" => "docx",
        "pptx" | "ppt" => "pptx",
        "xlsx" | "xlsm" => "xlsx",
        "csv" | "tsv" => "csv",
        "md" | "markdown" => "md",
        "txt" => "txt",
        "pdf" => "pdf",
        "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp" | "tif" | "tiff" | "ico" | "heic"
        | "heif" | "avif" | "svg" => "image",
        _ => "",
    }
}

/// Whether converting a `kind` file to `format` recognizes its text.
fn uses_ocr(kind: &str, format: &str) -> bool {
    (kind == "image" && format != "pdf") || (kind == "pdf" && format == "docx")
}

/// The formats a file of `kind` converts to in one click, as main's targetsForKind.
pub fn targets(kind: &str) -> Vec<Target> {
    let list: &[&'static str] = match kind {
        "docx" => &["md", "pdf", "pptx", "xlsx", "txt"],
        "pptx" => &["pdf", "md", "docx", "txt"],
        "xlsx" => &["pdf", "md", "csv", "docx", "pptx"],
        "csv" => &["xlsx", "md", "pdf", "docx"],
        "md" => &["pdf", "docx", "pptx", "txt"],
        "txt" => &["pdf", "docx", "md"],
        "pdf" => &["md", "txt", "docx"],
        "image" => &["pdf", "txt", "md", "docx"],
        _ => &[],
    };
    list.iter()
        .map(|f| {
            let mut t = info(f);
            if kind == "pdf" && *f == "docx" {
                t.hint =
                    "Editable text, pictures and tables; scanned pages are read with offline OCR";
            } else if uses_ocr(kind, f) {
                t.hint = "Recognize text with offline OCR";
            }
            t
        })
        .collect()
}

fn can_markdown(kind: &str) -> bool {
    matches!(
        kind,
        "docx" | "pptx" | "xlsx" | "csv" | "pdf" | "md" | "txt"
    )
}

pub enum ConvertDialog {
    Convert {
        index: usize,
        save: bool,
        busy: Option<String>,
        error: Option<String>,
        copied: bool,
    },
    Bundle {
        /// The open files that can go in, by the address of their model, in order.
        order: Vec<usize>,
        chosen: HashSet<usize>,
        name: Entity<InputState>,
        busy: Option<String>,
        error: Option<String>,
    },
}

fn key_of(f: &File) -> usize {
    match f {
        File::Word(t) => &**t as *const Tab as usize,
        File::Other(n) => &**n as *const crate::file::Native as usize,
    }
}

impl Workspace {
    pub fn open_convert(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.menu.clear();
        self.collab
            .convert_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone()
            .focus(w, cx);
        self.collab.convert = Some(ConvertDialog::Convert {
            index: 0,
            save: false,
            busy: None,
            error: None,
            copied: false,
        });
        cx.notify()
    }
    pub fn open_bundle(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.menu.clear();
        let order: Vec<usize> = self
            .tabs
            .iter()
            .filter(|t| !kind_of(t.name()).is_empty())
            .map(key_of)
            .collect();
        let first = self
            .tabs
            .iter()
            .find(|t| !kind_of(t.name()).is_empty())
            .map(|t| format!("{} bundle", t.title()))
            .unwrap_or_else(|| "Bundle".into());
        let name = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Bundle")
                .default_value(first)
        });
        cx.subscribe_in(&name, w, |app, _, e: &InputEvent, w, cx| {
            if let InputEvent::PressEnter { .. } = e {
                app.run_bundle(false, w, cx)
            }
        })
        .detach();
        self.collab
            .convert_focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone()
            .focus(w, cx);
        self.collab.convert = Some(ConvertDialog::Bundle {
            chosen: order.iter().copied().collect(),
            order,
            name,
            busy: None,
            error: None,
        });
        cx.notify()
    }
    fn close_convert(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.collab.convert = None;
        self.focus_editor(w, cx);
        cx.notify()
    }

    /// Converts the tab in front to `format`, then opens it in a tab or saves it.
    fn run_convert(&mut self, format: &'static str, w: &mut Window, cx: &mut Context<Self>) {
        let Some(ConvertDialog::Convert {
            save, busy, error, ..
        }) = self.collab.convert.as_mut()
        else {
            return;
        };
        if busy.is_some() {
            return;
        }
        let save = *save;
        *error = None;
        *busy = Some(format!("Converting to {}…", format.to_uppercase()));
        cx.notify();
        let result = self.converted(format, w, cx);
        let name = self
            .tabs
            .get(self.active)
            .map(|t| format!("{}.{format}", t.title()))
            .unwrap_or_default();
        match result {
            Err(e) => {
                if let Some(ConvertDialog::Convert { busy, error, .. }) =
                    self.collab.convert.as_mut()
                {
                    *busy = None;
                    *error = Some(e.to_string());
                }
            }
            Ok(bytes) if save => {
                let prompt =
                    cx.prompt_for_new_path(&std::env::home_dir().unwrap_or_default(), Some(&name));
                cx.spawn_in(w, async move |this, cx| {
                    let answer = prompt.await;
                    let _ = this.update_in(cx, |app, w, cx| {
                        match answer {
                            Ok(Ok(Some(path))) => match document::write_chosen(&path, &bytes) {
                                Ok(()) => return app.close_convert(w, cx),
                                Err(e) => {
                                    if let Some(ConvertDialog::Convert { error, .. }) =
                                        app.collab.convert.as_mut()
                                    {
                                        *error = Some(e.to_string())
                                    }
                                }
                            },
                            Ok(Err(e)) => app.status = e.to_string(),
                            _ => {}
                        }
                        if let Some(ConvertDialog::Convert { busy, .. }) =
                            app.collab.convert.as_mut()
                        {
                            *busy = None;
                        }
                        cx.notify()
                    });
                })
                .detach();
            }
            Ok(bytes) => match File::from_bytes(None, &name, Some(bytes.into()), w, cx) {
                Ok(mut f) => {
                    f.require_save_as();
                    self.collab.convert = None;
                    self.show(f, w, cx);
                }
                Err(e) => {
                    if let Some(ConvertDialog::Convert { busy, error, .. }) =
                        self.collab.convert.as_mut()
                    {
                        *busy = None;
                        *error = Some(e.to_string());
                    }
                }
            },
        }
        cx.notify()
    }

    /// The tab in front as `format`.
    fn converted(
        &mut self,
        format: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<Vec<u8>> {
        let tab = self
            .tabs
            .get_mut(self.active)
            .ok_or_else(|| anyhow::anyhow!("Open a document first to convert it."))?;
        let name = tab.name().to_owned();
        let kind = kind_of(&name);
        let mut host = Host(w.text_system().clone());
        Ok(match (kind, format) {
            ("md" | "txt", "pdf") => {
                let bytes = tab.bytes(cx)?;
                crate::pdf::source_pdf(&name, &bytes, &mut host)?
            }
            (_, "pdf") => tab.export_pdf(&mut host)?,
            (_, "md") => tab.markdown(cx)?.into_bytes(),
            ("pdf" | "image", "txt") => tab.markdown(cx)?.into_bytes(),
            ("image", target) => {
                // The words the picture shows, as a document of that kind.
                let text = tab.markdown(cx)?;
                office_convert_wasm::convert_inner(text.as_bytes(), "Recognized.md", target)?
            }
            ("pdf", "docx") => crate::convert::word_from_pdf(tab.bytes(cx)?, &name)?.0,
            (_, target) => {
                let bytes = tab.bytes(cx)?;
                office_convert_wasm::convert_inner(&bytes, &name, target)?
            }
        })
    }

    fn copy_markdown(&mut self, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let result = tab.markdown(cx);
        let Some(ConvertDialog::Convert { copied, error, .. }) = self.collab.convert.as_mut()
        else {
            return;
        };
        match result {
            Ok(text) => {
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                *copied = true;
                cx.spawn(async move |this, cx| {
                    cx.background_executor()
                        .timer(std::time::Duration::from_millis(450))
                        .await;
                    let _ = this.update(cx, |app, cx| {
                        app.collab.convert = None;
                        cx.notify()
                    });
                })
                .detach();
            }
            Err(e) => *error = Some(e.to_string()),
        }
        cx.notify()
    }

    fn run_bundle(&mut self, save: bool, w: &mut Window, cx: &mut Context<Self>) {
        let Some(ConvertDialog::Bundle {
            order,
            chosen,
            name,
            busy,
            ..
        }) = self.collab.convert.as_ref()
        else {
            return;
        };
        if busy.is_some() {
            return;
        }
        let picked: Vec<usize> = order
            .iter()
            .copied()
            .filter(|k| chosen.contains(k))
            .collect();
        if picked.is_empty() {
            return;
        }
        let file_name = format!(
            "{}.pdf",
            name.read(cx)
                .value()
                .trim()
                .trim_end_matches(".pdf")
                .trim()
                .to_owned()
        )
        .replace("/.pdf", "Bundle.pdf");
        let file_name = if file_name == ".pdf" {
            "Bundle.pdf".to_owned()
        } else {
            file_name
        };
        let mut host = Host(w.text_system().clone());
        let indexes: Vec<usize> = picked
            .iter()
            .filter_map(|k| self.tabs.iter().position(|t| key_of(t) == *k))
            .collect();
        let tabs = &mut self.tabs;
        let result = crate::pdf::combine_pdfs(indexes.into_iter().map(|i| {
            let tab = &mut tabs[i];
            if let File::Other(n) = tab
                && matches!(n.model, Model::Source { .. })
            {
                let name = n.name.clone();
                let data = tab.bytes(cx)?;
                return crate::pdf::source_pdf(&name, &data, &mut host);
            }
            let name = tab.name().to_owned();
            tab.export_pdf(&mut host)
                .map_err(|e| anyhow::anyhow!("Cannot bundle {name} · {e}"))
        }));
        let bytes = match result {
            Ok(b) => b,
            Err(e) => {
                if let Some(ConvertDialog::Bundle { error, .. }) = self.collab.convert.as_mut() {
                    *error = Some(e.to_string());
                }
                return cx.notify();
            }
        };
        if save {
            let prompt =
                cx.prompt_for_new_path(&std::env::home_dir().unwrap_or_default(), Some(&file_name));
            cx.spawn_in(w, async move |this, cx| {
                let answer = prompt.await;
                let _ = this.update_in(cx, |app, w, cx| {
                    let Ok(Ok(Some(path))) = answer else { return };
                    match document::write_chosen(&path, &bytes) {
                        Ok(()) => app.close_convert(w, cx),
                        Err(e) => {
                            if let Some(ConvertDialog::Bundle { error, .. }) =
                                app.collab.convert.as_mut()
                            {
                                *error = Some(e.to_string());
                            }
                            cx.notify()
                        }
                    }
                });
            })
            .detach();
            return;
        }
        match File::from_bytes(None, &file_name, Some(bytes.into()), w, cx) {
            Ok(mut f) => {
                f.require_save_as();
                self.collab.convert = None;
                self.show(f, w, cx);
            }
            Err(e) => self.status = e.to_string(),
        }
        cx.notify()
    }

    fn convert_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let key = e.keystroke.key.as_str();
        if key == "escape" {
            cx.stop_propagation();
            return self.close_convert(w, cx);
        }
        let Some(ConvertDialog::Convert { index, busy, .. }) = self.collab.convert.as_mut() else {
            return;
        };
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let list = targets(kind_of(tab.name()));
        if list.is_empty() || busy.is_some() {
            return;
        }
        match key {
            "down" => *index = (*index + 1) % list.len(),
            "up" => *index = (*index + list.len() - 1) % list.len(),
            "enter" => {
                let f = list[(*index).min(list.len() - 1)].format;
                self.run_convert(f, w, cx)
            }
            k if !e.keystroke.modifiers.modified() && k.len() == 1 => match k.parse::<usize>() {
                Ok(n) if (1..=list.len().min(9)).contains(&n) => {
                    self.run_convert(list[n - 1].format, w, cx)
                }
                _ => return,
            },
            _ => return,
        }
        cx.stop_propagation();
        cx.notify()
    }

    /// The dialog over the window, while it's open.
    pub fn convert_layer(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let dialog = self.collab.convert.as_ref()?;
        let muted = tc().fg_muted;
        let tag = |text: String| {
            div()
                .min_w(px(40.))
                .justify_center()
                .px(px(5.))
                .h(px(18.))
                .flex()
                .items_center()
                .rounded(px(4.))
                .bg(tc().field)
                .text_size(px(11.))
                .text_color(muted)
                .child(text)
        };
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(10.))
            .w(px(460.))
            .p(px(14.))
            .rounded(px(12.))
            .bg(tc().raised)
            .shadow_lg()
            .occlude()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation());
        let switch = |id: &'static str, icon: &'static str, label: &'static str| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .flex()
                .items_center()
                .gap(px(6.))
                .h(px(26.))
                .px(px(8.))
                .rounded(px(6.))
                .text_size(px(12.))
                .text_color(muted)
                .cursor_pointer()
                .hover(|s| s.bg(tc().hover))
                .child(crate::icons::icon(icon).size(px(13.)))
                .child(label)
        };
        match dialog {
            ConvertDialog::Convert {
                index,
                save,
                busy,
                error,
                copied,
            } => {
                let Some(tab) = self.tabs.get(self.active) else {
                    body = body
                        .child(
                            div()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Convert file"),
                        )
                        .child(
                            div()
                                .text_color(muted)
                                .child("Open a document first to convert it."),
                        );
                    return Some(self.convert_shell(body, cx));
                };
                let kind = kind_of(tab.name());
                let list = targets(kind);
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(crate::icons::icon(tab.icon()).size(px(18.)))
                        .child(
                            div()
                                .flex_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .truncate()
                                .child(format!("Convert “{}”", tab.title())),
                        )
                        .child(
                            switch("bundle-switch", "FileText", "Bundle PDF…")
                                .on_click(cx.listener(|a, _, w, cx| a.open_bundle(w, cx))),
                        ),
                );
                if can_markdown(kind) {
                    body = body.child(
                        div()
                            .id("copy-md")
                            .role(Role::Button)
                            .aria_label("Copy as Markdown")
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .h(px(32.))
                            .px(px(10.))
                            .rounded(px(8.))
                            .bg(tc().field)
                            .cursor_pointer()
                            .hover(|s| s.bg(tc().field_hover))
                            .child(
                                crate::icons::icon(if *copied { "Check" } else { "Copy" })
                                    .size(px(14.)),
                            )
                            .child(if *copied {
                                "Copied clean Markdown to clipboard"
                            } else {
                                "Copy as clean Markdown (for LLMs)"
                            })
                            .on_click(cx.listener(|a, _, _, cx| a.copy_markdown(cx))),
                    );
                }
                if list.is_empty() {
                    body = body.child(
                        div()
                            .text_color(muted)
                            .child("No conversion targets are available for this file type."),
                    );
                } else {
                    let mut rows = div().flex().flex_col().gap(px(2.));
                    for (i, t) in list.iter().enumerate() {
                        let on = i == *index;
                        let format = t.format;
                        rows = rows.child(
                            div()
                                .id(("convert-target", i))
                                .role(Role::Button)
                                .aria_label(t.label)
                                .flex()
                                .items_center()
                                .gap(px(10.))
                                .px(px(10.))
                                .py(px(7.))
                                .rounded(px(8.))
                                .cursor_pointer()
                                .when(on, |d| d.bg(tc().selected))
                                .when(busy.is_some(), |d| d.opacity(0.5))
                                .on_mouse_move(cx.listener(move |a, _, _, cx| {
                                    if let Some(ConvertDialog::Convert { index, .. }) =
                                        a.collab.convert.as_mut()
                                        && *index != i
                                    {
                                        *index = i;
                                        cx.notify()
                                    }
                                }))
                                .child(tag(format.to_uppercase()))
                                .child(
                                    div()
                                        .flex()
                                        .flex_col()
                                        .flex_1()
                                        .child(div().font_weight(FontWeight::MEDIUM).child(t.label))
                                        .child(
                                            div()
                                                .text_size(px(12.))
                                                .text_color(muted)
                                                .child(t.hint),
                                        ),
                                )
                                .when(i < 9, |d| d.child(tag((i + 1).to_string())))
                                .on_click(
                                    cx.listener(move |a, _, w, cx| a.run_convert(format, w, cx)),
                                ),
                        );
                    }
                    body = body.child(rows);
                }
                let mode = |id: &'static str,
                            icon: &'static str,
                            label: &'static str,
                            on: bool,
                            to: bool| {
                    div()
                        .id(id)
                        .role(Role::Button)
                        .aria_label(label)
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .h(px(26.))
                        .px(px(9.))
                        .rounded(px(6.))
                        .cursor_pointer()
                        .text_size(px(12.))
                        .when(on, |d| d.bg(tc().raised).shadow_sm())
                        .when(!on, |d| d.text_color(muted))
                        .child(crate::icons::icon(icon).size(px(13.)))
                        .child(label)
                        .on_click(cx.listener(move |a, _, _, cx| {
                            if let Some(ConvertDialog::Convert { save, .. }) =
                                a.collab.convert.as_mut()
                            {
                                *save = to;
                            }
                            cx.notify()
                        }))
                };
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(
                            div()
                                .flex()
                                .p(px(2.))
                                .gap(px(2.))
                                .rounded(px(8.))
                                .bg(tc().field)
                                .child(mode("open-tab", "FolderOpen", "Open in tab", !*save, false))
                                .child(mode("save-disk", "Download", "Save to disk", *save, true)),
                        )
                        .children(
                            busy.clone()
                                .map(|b| div().text_size(px(12.)).text_color(muted).child(b)),
                        ),
                );
                if let Some(e) = error {
                    body = body.child(
                        div()
                            .text_size(px(12.))
                            .text_color(tc().danger)
                            .child(e.clone()),
                    );
                }
            }
            ConvertDialog::Bundle {
                order,
                chosen,
                name,
                busy,
                error,
            } => {
                body = body.child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(crate::icons::icon("FileText").size(px(18.)))
                        .child(
                            div()
                                .flex_1()
                                .font_weight(FontWeight::SEMIBOLD)
                                .child("Bundle open files into one PDF"),
                        )
                        .when(!self.tabs.is_empty(), |d| {
                            d.child(
                                switch("convert-switch", "FileText", "Convert…")
                                    .on_click(cx.listener(|a, _, w, cx| a.open_convert(w, cx))),
                            )
                        }),
                );
                let open: Vec<(usize, &File)> = order
                    .iter()
                    .filter_map(|k| self.tabs.iter().find(|t| key_of(t) == *k).map(|t| (*k, t)))
                    .collect();
                if open.is_empty() {
                    body = body.child(div().text_color(muted).child("Open one or more Word, PowerPoint, Excel, Markdown, image, or PDF files to bundle them."));
                } else {
                    let mut rows = div().flex().flex_col().gap(px(2.));
                    let n = open.len();
                    for (i, (k, t)) in open.iter().enumerate() {
                        let (k, on) = (*k, chosen.contains(k));
                        let arrow = |id: (&'static str, usize),
                                     name: &'static str,
                                     to: isize,
                                     enabled: bool| {
                            div()
                                .id(id)
                                .role(Role::Button)
                                .aria_label(name)
                                .size(px(24.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.))
                                .when(!enabled, |d| d.opacity(0.3))
                                .when(enabled, |d| d.cursor_pointer().hover(|s| s.bg(tc().hover)))
                                .child(crate::icons::icon(name).size(px(13.)))
                                .when(enabled, |d| {
                                    d.on_click(cx.listener(move |a, _, _, cx| {
                                        if let Some(ConvertDialog::Bundle { order, .. }) =
                                            a.collab.convert.as_mut()
                                            && let Some(at) = order.iter().position(|x| *x == k)
                                        {
                                            let to = (at as isize + to)
                                                .clamp(0, order.len() as isize - 1)
                                                as usize;
                                            let item = order.remove(at);
                                            order.insert(to, item);
                                        }
                                        cx.notify()
                                    }))
                                })
                        };
                        rows = rows.child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .px(px(8.))
                                .py(px(5.))
                                .rounded(px(8.))
                                .when(on, |d| d.bg(tc().field))
                                .child(
                                    div()
                                        .id(("bundle-check", i))
                                        .role(Role::CheckBox)
                                        .aria_label(SharedString::from(t.title()))
                                        .aria_toggled(if on {
                                            Toggled::True
                                        } else {
                                            Toggled::False
                                        })
                                        .flex()
                                        .flex_1()
                                        .items_center()
                                        .gap(px(8.))
                                        .cursor_pointer()
                                        .child(
                                            div()
                                                .size(px(14.))
                                                .rounded(px(4.))
                                                .border_1()
                                                .border_color(if on {
                                                    tc().accent
                                                } else {
                                                    tc().fg_faint
                                                })
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .when(on, |d| {
                                                    d.bg(tc().accent).child(
                                                        crate::icons::icon("Check")
                                                            .size(px(11.))
                                                            .text_color(tc().accent_fg),
                                                    )
                                                }),
                                        )
                                        .child(crate::icons::icon(t.icon()).size(px(15.)))
                                        .child(div().truncate().child(t.title()))
                                        .child(
                                            div()
                                                .text_color(muted)
                                                .child(format!(".{}", file::extension(t.name()))),
                                        )
                                        .on_click(cx.listener(move |a, _, _, cx| {
                                            if let Some(ConvertDialog::Bundle { chosen, .. }) =
                                                a.collab.convert.as_mut()
                                                && !chosen.remove(&k)
                                            {
                                                chosen.insert(k);
                                            }
                                            cx.notify()
                                        })),
                                )
                                .child(arrow(
                                    ("bundle-up", i),
                                    "ArrowUp",
                                    -1,
                                    i > 0 && busy.is_none(),
                                ))
                                .child(arrow(
                                    ("bundle-down", i),
                                    "ArrowDown",
                                    1,
                                    i + 1 < n && busy.is_none(),
                                )),
                        );
                    }
                    let count = open.iter().filter(|(k, _)| chosen.contains(k)).count();
                    let button = |id: &'static str, label: String, primary: bool, enabled: bool| {
                        div()
                            .id(id)
                            .role(Role::Button)
                            .aria_label(label.clone())
                            .h(px(30.))
                            .px(px(12.))
                            .flex()
                            .items_center()
                            .rounded(px(7.))
                            .map(|d| {
                                if primary {
                                    d.bg(tc().accent).text_color(tc().accent_fg)
                                } else {
                                    d.bg(tc().field)
                                }
                            })
                            .when(!enabled, |d| d.opacity(0.5))
                            .when(enabled, |d| d.cursor_pointer())
                            .child(label)
                    };
                    let can = count > 0 && busy.is_none();
                    body = body
                        .child(rows)
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .gap(px(4.))
                                .child(
                                    div()
                                        .text_size(px(12.))
                                        .text_color(muted)
                                        .child("Output filename"),
                                )
                                .child(
                                    div()
                                        .flex()
                                        .items_center()
                                        .gap(px(6.))
                                        .child(div().flex_1().child(Input::new(name)))
                                        .child(div().text_color(muted).child(".pdf")),
                                ),
                        )
                        .children(
                            busy.clone()
                                .map(|b| div().text_size(px(12.)).text_color(muted).child(b)),
                        )
                        .children(
                            error
                                .clone()
                                .map(|e| div().text_size(px(12.)).text_color(tc().danger).child(e)),
                        )
                        .child(
                            div()
                                .flex()
                                .justify_end()
                                .gap(px(8.))
                                .child(button("bundle-save", "Save PDF…".into(), false, can).when(
                                    can,
                                    |d| {
                                        d.on_click(
                                            cx.listener(|a, _, w, cx| a.run_bundle(true, w, cx)),
                                        )
                                    },
                                ))
                                .child(
                                    button(
                                        "bundle-open",
                                        format!("Merge {count} into PDF"),
                                        true,
                                        can,
                                    )
                                    .when(can, |d| {
                                        d.on_click(
                                            cx.listener(|a, _, w, cx| a.run_bundle(false, w, cx)),
                                        )
                                    }),
                                ),
                        );
                }
            }
        }
        Some(self.convert_shell(body, cx))
    }

    fn convert_shell(&self, body: Div, cx: &Context<Self>) -> AnyElement {
        div()
            .absolute()
            .inset_0()
            .flex()
            .justify_center()
            .items_start()
            .pt(px(80.))
            .bg(tc().scrim)
            .occlude()
            .when_some(self.collab.convert_focus.as_ref(), |d, f| d.track_focus(f))
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|a, _, w, cx| a.close_convert(w, cx)),
            )
            .on_key_down(cx.listener(|a, e: &KeyDownEvent, w, cx| a.convert_key(e, w, cx)))
            .child(body)
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::{targets, uses_ocr};

    #[test]
    fn targets_follow_main() {
        let f = |k| targets(k).iter().map(|t| t.format).collect::<Vec<_>>();
        assert_eq!(f("docx"), ["md", "pdf", "pptx", "xlsx", "txt"]);
        assert_eq!(f("image"), ["pdf", "txt", "md", "docx"]);
        assert!(uses_ocr("pdf", "docx") && !uses_ocr("pdf", "md"));
        assert_eq!(
            targets("pdf")[2].hint,
            "Editable text, pictures and tables; scanned pages are read with offline OCR"
        );
    }
}
