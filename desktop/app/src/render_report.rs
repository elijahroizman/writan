//! Consented rendering reports, as main's RenderReportDialog.tsx and lib/renderReport.ts. Unlike
//! usage data, a report carries the document itself, so nothing goes from a menu click: the
//! dialog prepares a local preview, shows exactly what would go, and only its Send button
//! uploads it (`desktop/services/src/render_report.rs`).
//!
//! The picture is the document as Writan draws it where the person is (the page, slide or
//! sheet in front), drawn from its PDF export, with no one else's carets or names.
use super::*;
use gpui_component::input::{Textarea, TextareaState};
use serde_json::json;
use std::io::Write as _;
use std::sync::Arc;

/// A Cloudflare Worker stops a larger request comfortably before R2 or memory is the limit.
const MAX_FILE: usize = 35 * 1024 * 1024;
const REPORT_URL: &str = "https://writan-report.floral-bird-5f7a.workers.dev";
/// Days the report service keeps the document and screenshot.
const RETENTION_DAYS: u32 = 30;

pub struct Prepared {
    file_name: String,
    extension: String,
    kind: &'static str,
    bytes: Vec<u8>,
    png: Vec<u8>,
    image: Arc<Image>,
    width: u32,
    height: u32,
}

pub enum Phase {
    Ready(Box<Prepared>),
    Sending(Box<Prepared>),
    Sent,
    Error(String, Option<Box<Prepared>>),
}

pub struct ReportDialog {
    pub phase: Phase,
    note: Entity<TextareaState>,
    focus: FocusHandle,
}

fn platform() -> &'static str {
    if cfg!(target_os = "macos") {
        "macos"
    } else if cfg!(windows) {
        "windows"
    } else if cfg!(target_os = "linux") {
        "linux"
    } else {
        "other"
    }
}

fn language() -> String {
    std::env::var("LANG")
        .ok()
        .and_then(|l| l.split(['.', '@']).next().map(|l| l.replace('_', "-")))
        .filter(|l| !l.is_empty() && l != "C" && l != "POSIX")
        .unwrap_or_else(|| "other".into())
}

/// main's formatVersionSize.
fn size_text(bytes: usize) -> String {
    let kb = bytes as f64 / 1024.;
    if kb < 1024. {
        format!("{} KB", kb.ceil().max(1.))
    } else {
        format!("{:.1} MB", kb / 1024.)
    }
}

/// Packs the document, the picture and what they are into one zip, stored, not compressed.
fn zip_of(p: &Prepared, note: &str) -> anyhow::Result<Vec<u8>> {
    let metadata = json!({
        "schema": 1,
        "purpose": "rendering-report",
        "fileName": p.file_name,
        "kind": p.kind,
        "appVersion": env!("CARGO_PKG_VERSION"),
        "platform": platform(),
        "language": language(),
        "documentBytes": p.bytes.len(),
        "note": note,
        "screenshot": { "file": "screenshot.png", "width": p.width, "height": p.height, "bytes": p.png.len() },
    });
    let mut out = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let stored =
        zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Stored);
    out.start_file("report.json", stored)?;
    out.write_all(serde_json::to_string_pretty(&metadata)?.as_bytes())?;
    out.start_file(format!("document.{}", p.extension), stored)?;
    out.write_all(&p.bytes)?;
    out.start_file("screenshot.png", stored)?;
    out.write_all(&p.png)?;
    Ok(out.finish()?.into_inner())
}

impl Workspace {
    /// Opens the dialog for the tab in front: reads the document and draws its picture, locally.
    pub fn open_render_report(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if self.active >= self.tabs.len() {
            return;
        }
        let phase = match self.prepare_report(w, cx) {
            Ok(p) => Phase::Ready(Box::new(p)),
            Err(e) => Phase::Error(e.to_string(), None),
        };
        let note = cx.new(|cx| {
            TextareaState::new(w, cx)
                .auto_grow(3, 6)
                .placeholder("Example: the table columns overlap on page 2")
        });
        let focus = cx.focus_handle();
        note.focus_handle(cx).focus(w, cx);
        self.panels.report = Some(ReportDialog { phase, note, focus });
        cx.notify()
    }

    fn prepare_report(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<Prepared> {
        let tab = &mut self.tabs[self.active];
        let name = tab.name().to_owned();
        let bytes = tab.bytes(cx)?;
        anyhow::ensure!(!bytes.is_empty(), "There is no document to report yet.");
        anyhow::ensure!(
            bytes.len() <= MAX_FILE,
            "Files over {} MB can’t be sent with a rendering report yet.",
            MAX_FILE / 1024 / 1024
        );
        let extension = file::extension(&name);
        let extension = if !extension.is_empty()
            && extension.len() <= 12
            && extension.bytes().all(|b| b.is_ascii_alphanumeric())
        {
            extension
        } else {
            "bin".into()
        };
        let file_name = tab
            .path()
            .and_then(|p| p.file_name())
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| name.clone());
        // The page, slide or sheet the person is on.
        let page = match &*tab {
            File::Word(t) => t.page,
            File::Other(n) => match &n.model {
                Model::Slides(v) => {
                    let active = v.selection().active;
                    (0..active).filter(|i| !v.slides()[*i].hidden).count()
                }
                Model::Sheet(s) => s
                    .view
                    .sheets()
                    .iter()
                    .take(s.view.selection().sheet)
                    .filter(|x| !x.hidden)
                    .count(),
                Model::Picture(p) => p.page,
                _ => 0,
            },
        };
        let mut host = Host(w.text_system().clone());
        let source = matches!(&*tab, File::Other(n) if matches!(n.model, Model::Source { .. }));
        let pdf = if source {
            crate::pdf::source_pdf(&name, &bytes, &mut host)?
        } else {
            tab.export_pdf(&mut host)?
        };
        let pdf = hayro::hayro_syntax::Pdf::new(pdf)
            .map_err(|_| anyhow::anyhow!("This document can’t be pictured here."))?;
        let page = page.min(pdf.pages().len().saturating_sub(1));
        let pixmap = crate::picture::pixmap(&pdf, page, 1600.)?;
        let (width, height) = (pixmap.width() as u32, pixmap.height() as u32);
        let png = pixmap.into_png().map_err(|e| anyhow::anyhow!("{e:?}"))?;
        let kind = crate::analytics::kind(&name);
        Ok(Prepared {
            image: Arc::new(Image::from_bytes(ImageFormat::Png, png.clone())),
            file_name,
            extension,
            kind,
            bytes,
            png,
            width,
            height,
        })
    }

    fn send_report(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.panels.report.as_mut() else {
            return;
        };
        let note: String = d.note.read(cx).value().trim().chars().take(1000).collect();
        let prepared = match std::mem::replace(&mut d.phase, Phase::Sent) {
            Phase::Ready(p) | Phase::Error(_, Some(p)) => p,
            other => {
                d.phase = other;
                return;
            }
        };
        let zip = match zip_of(&prepared, &note) {
            Ok(z) => z,
            Err(e) => {
                d.phase = Phase::Error(e.to_string(), Some(prepared));
                return cx.notify();
            }
        };
        d.phase = Phase::Sending(prepared);
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let url = format!("{REPORT_URL}/reports");
            let result = writan_services::remote::client::run(async move {
                writan_services::render_report::render_report_send(&url, zip).await
            })
            .await;
            let _ = this.update(cx, |app, cx| {
                let Some(d) = app.panels.report.as_mut() else {
                    return;
                };
                let phase = std::mem::replace(&mut d.phase, Phase::Sent);
                d.phase = match (result, phase) {
                    (Ok(_), _) => Phase::Sent,
                    (Err(e), Phase::Sending(p)) => Phase::Error(e, Some(p)),
                    (Err(e), _) => Phase::Error(e, None),
                };
                cx.notify()
            });
        })
        .detach();
    }

    fn close_report(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if matches!(
            self.panels.report.as_ref().map(|d| &d.phase),
            Some(Phase::Sending(_))
        ) {
            return;
        }
        self.panels.report = None;
        self.focus_editor(w, cx);
        cx.notify()
    }

    /// The dialog over the window, while it's open.
    pub fn report_layer(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let d = self.panels.report.as_ref()?;
        let muted = tc().fg_muted;
        let p = match &d.phase {
            Phase::Ready(p) | Phase::Sending(p) | Phase::Error(_, Some(p)) => Some(p),
            _ => None,
        };
        let sending = matches!(d.phase, Phase::Sending(_));
        let mut body = div()
            .flex()
            .flex_col()
            .gap(px(12.))
            .w(px(560.))
            .max_h(px(720.))
            .p(px(18.))
            .rounded(px(12.))
            .bg(tc().raised)
            .shadow_lg()
            .occlude()
            .id("render-report")
            .role(Role::Dialog).aria_label("This document looks wrong")
            .overflow_y_scroll()
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(
                div()
                    .flex()
                    .gap(px(10.))
                    .child(crate::icons::icon("TriangleAlert").size(px(20.)))
                    .child(
                        div()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child("This document looks wrong"))
                            .child(div().text_size(px(12.)).text_color(muted).child("Send Writan’s developer a copy so the rendering bug can be reproduced.")),
                    ),
            );
        if let Some(p) = p {
            let item = |text: String| div().flex().gap(px(6.)).child("•").child(text);
            body = body
                .child(div().h(px(240.)).flex().justify_center().rounded(px(8.)).bg(tc().panel).p(px(8.)).child(img(p.image.clone()).h_full().object_fit(ObjectFit::Contain)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .text_size(px(13.))
                        .child(div().font_weight(FontWeight::MEDIUM).child("Exactly what will be sent"))
                        .child(item(format!("The document file {} ({})", p.file_name, size_text(p.bytes.len()))))
                        .child(item(format!("This picture of the document as Writan draws it ({} × {})", p.width, p.height)))
                        .child(item("Writan’s version, document type, file size, system type and language".into()))
                        .child(item("Your note below".into()))
                        .child(div().mt(px(4.)).text_size(px(12.)).text_color(muted).child(format!(
                            "The report goes privately to Writan’s developer and isn’t published. The document and picture are deleted after {RETENTION_DAYS} days. No folder path or collaborator name is included. This is separate from anonymous usage data, which never includes documents, and nothing has been sent yet."
                        ))),
                )
                .child(div().flex().flex_col().gap(px(4.)).child(div().text_size(px(12.)).text_color(muted).child("What looks wrong? (optional)")).child(Textarea::new(&d.note)));
        }
        match &d.phase {
            Phase::Sent => {
                body = body.child(div().flex().flex_col().gap(px(4.)).child(div().font_weight(FontWeight::MEDIUM).child("Report sent")).child(div().text_color(muted).child(format!(
                    "Thank you. It went privately to Writan’s developer, and the document and picture are deleted after {RETENTION_DAYS} days."
                ))))
            }
            Phase::Error(e, _) => body = body.child(div().text_size(px(12.)).text_color(tc().danger).child(e.clone())),
            Phase::Sending(_) => body = body.child(div().text_size(px(12.)).text_color(muted).child("Sending report…")),
            Phase::Ready(_) => {}
        }
        let button = |id: &'static str, label: &'static str, primary: bool, on: bool| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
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
                .when(!on, |d| d.opacity(0.5))
                .when(on, |d| d.cursor_pointer())
                .child(label)
        };
        let actions = match &d.phase {
            Phase::Sent => div().flex().justify_end().child(
                button("report-done", "Done", true, true)
                    .on_click(cx.listener(|a, _, w, cx| a.close_report(w, cx))),
            ),
            phase => {
                let retry = matches!(phase, Phase::Error(_, None));
                div()
                    .flex()
                    .justify_end()
                    .gap(px(8.))
                    .child(
                        button("report-cancel", "Cancel", false, !sending).when(!sending, |d| {
                            d.on_click(cx.listener(|a, _, w, cx| a.close_report(w, cx)))
                        }),
                    )
                    .child(
                        button(
                            "report-send",
                            if matches!(phase, Phase::Error(..)) {
                                "Try again"
                            } else {
                                "Send report"
                            },
                            true,
                            !sending,
                        )
                        .when(!sending, |d| {
                            d.on_click(cx.listener(move |a, _, w, cx| {
                                if retry {
                                    a.open_render_report(w, cx)
                                } else {
                                    a.send_report(w, cx)
                                }
                            }))
                        }),
                    )
            }
        };
        body = body.child(actions);
        Some(
            div()
                .absolute()
                .inset_0()
                .flex()
                .justify_center()
                .items_center()
                .bg(tc().scrim)
                .occlude()
                .track_focus(&d.focus)
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|a, _, w, cx| a.close_report(w, cx)),
                )
                .on_key_down(cx.listener(|a, e: &KeyDownEvent, w, cx| {
                    if e.keystroke.key == "escape" {
                        cx.stop_propagation();
                        a.close_report(w, cx)
                    }
                }))
                .child(body)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::{Prepared, size_text, zip_of};
    use gpui::{Image, ImageFormat};
    use serde_json::Value;
    use std::sync::Arc;

    #[test]
    fn a_report_holds_the_document_the_picture_and_what_they_are() {
        let p = Prepared {
            file_name: "Plan.docx".into(),
            extension: "docx".into(),
            kind: "docx",
            bytes: b"PK document".to_vec(),
            png: vec![0x89, b'P', b'N', b'G'],
            image: Arc::new(Image::from_bytes(ImageFormat::Png, vec![])),
            width: 10,
            height: 20,
        };
        let zip = zip_of(&p, "columns overlap").unwrap();
        assert!(zip.starts_with(b"PK\x03\x04"));
        let mut archive = zip::ZipArchive::new(std::io::Cursor::new(zip)).unwrap();
        let names: Vec<String> = archive.file_names().map(str::to_owned).collect();
        assert_eq!(names, ["report.json", "document.docx", "screenshot.png"]);
        let mut text = String::new();
        std::io::Read::read_to_string(&mut archive.by_name("report.json").unwrap(), &mut text)
            .unwrap();
        let meta: Value = serde_json::from_str(&text).unwrap();
        assert_eq!(
            (meta["note"].as_str(), meta["documentBytes"].as_u64()),
            (Some("columns overlap"), Some(11))
        );
        assert_eq!(meta["screenshot"]["height"], 20);
        assert_eq!(size_text(1536), "2 KB");
    }
}
