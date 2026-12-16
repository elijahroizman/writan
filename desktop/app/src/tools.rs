use super::*;
use anyhow::{Result, ensure};
use writan_services::{Services, remote::client, tex};

impl Workspace {
    pub fn compile_tex(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return;
        };
        let Model::Source { state, .. } = &n.model else {
            return;
        };
        if file::extension(&n.name) != "tex" {
            return;
        }
        let source = state.read(cx).value().to_string();
        let dir = n
            .path
            .as_ref()
            .and_then(|p| p.parent())
            .map(|p| p.to_string_lossy().into_owned());
        let key = format!("{}-{}", std::process::id(), state.entity_id().as_u64());
        let title = self.tabs[self.active].title();
        self.busy = true;
        self.status = "Compiling…".into();
        cx.notify();
        cx.spawn_in(w, async move |this, cx| {
            let services = Services::new(|_, _| {});
            let build = tex::tex_compile(
                services.clone(),
                key.clone(),
                source,
                dir,
                "pdflatex".into(),
                title.clone(),
                None,
            );
            let result = client::run(build).await.and_then(|(pdf, _, log)| {
                pdf.ok_or_else(|| {
                    log.lines()
                        .find(|l| l.starts_with('!'))
                        .unwrap_or("TeX produced no PDF")
                        .to_string()
                })
            });
            let _ = client::run(async move {
                tex::tex_forget(services, key).await;
                Ok(())
            })
            .await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.busy = false;
                this.status.clear();
                match result.map_err(anyhow::Error::msg).and_then(|data| {
                    File::from_bytes(None, &format!("{title}.pdf"), Some(data.into()), w, cx)
                }) {
                    Ok(tab) => this.show(tab, w, cx),
                    Err(e) => this.status = e.to_string(),
                }
                cx.notify()
            });
        })
        .detach();
    }

    pub fn recognize(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return;
        };
        let Model::Picture(p) = &n.model else { return };
        let image = p.image.clone();
        let work = cx
            .background_executor()
            .spawn(async move { recognize_text(&image.bytes) });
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

fn recognize_text(bytes: &[u8]) -> Result<String> {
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
