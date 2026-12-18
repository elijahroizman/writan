use super::*;
use anyhow::{Result, ensure};
use writan_services::{Services, remote::client};

impl Workspace {
    pub fn recognize(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return;
        };
        let Model::Picture(p) = &n.model else { return };
        let image = match p.page_picture(p.page) {
            Ok(image) => image,
            Err(e) => {
                self.status = e.to_string();
                return cx.notify();
            }
        };
        let work = cx
            .background_executor()
            .spawn(async move { image.recognize() });
        self.busy = true;
        self.status = "Recognizing text…".into();
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.busy = false;
                match result {
                    Ok(text) => {
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                        this.status = "Text copied to clipboard".into();
                    }
                    Err(e) => this.status = e.to_string(),
                }
                this.redraw(w, cx);
            });
        })
        .detach();
    }
}

pub(super) fn recognize_text(bytes: &[u8]) -> Result<String> {
    let pixels = image::load_from_memory(bytes)?.into_luma8();
    #[cfg(any(windows, target_os = "macos"))]
    let text = {
        let page = writan_services::system_ocr::ocr_recognize(
            &pixels,
            pixels.width(),
            pixels.height(),
            1,
            &[],
        )
        .map_err(anyhow::Error::msg)?;
        page.into_text()
    };
    #[cfg(not(any(windows, target_os = "macos")))]
    let text = {
        let input = tempfile::Builder::new().suffix(".png").tempfile()?;
        pixels.save(input.path())?;
        let output = std::process::Command::new("tesseract")
            .arg(input.path())
            .arg("stdout")
            .output()
            .map_err(|e| anyhow::anyhow!("Couldn't start Tesseract: {e}"))?;
        ensure!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        String::from_utf8(output.stdout)?
    };
    ensure!(!text.trim().is_empty(), "No text found");
    Ok(text)
}

impl Workspace {
    pub fn check_updates(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.status = "Checking for updates…".into();
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let answer = client::run(writan_services::update::check_update(None)).await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.status = match answer {
                    Ok(Some(feed)) => {
                        this.menu = "Updates".into();
                        format!(
                            "Writan {} is available",
                            feed["version"].as_str().unwrap_or_default()
                        )
                    }
                    Ok(None) => "Writan is up to date".into(),
                    Err(e) => format!("Could not check for updates · {e}"),
                };
                cx.notify();
            });
        })
        .detach()
    }
    pub fn set_default(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            self.status = "Open the file type you want to associate".into();
            cx.notify();
            return;
        };
        let ext = file::extension(tab.name());
        let mut ask = crate::prompt::Ask::confirm(
            format!("Open .{ext} files with Writan by default?"),
            None,
            "Set default",
            false,
        );
        ask.kind = crate::prompt::Kind::Info;
        let prompt = crate::prompt::ask(ask, w, cx);
        cx.spawn_in(w, async move |this, cx| {
            if prompt.await != 1 {
                return;
            }
            let answer = client::run(writan_services::defaults::set_default_apps(
                Services::new(|_, _| {}),
                vec![ext.clone()],
            ))
            .await;
            let _ = this.update_in(cx, |this, _, cx| {
                this.status = match answer {
                    Ok(result) if result.opened_settings => "Choose Writan in Default Apps".into(),
                    Ok(_) => format!("Writan now opens .{ext} files"),
                    Err(e) => e,
                };
                cx.notify();
            });
        })
        .detach()
    }
}
