//! The explorer owns just the current directory listing. Navigation replaces
//! it in full and closing the folder releases the listing.
use super::*;

pub struct Folder {
    pub path: PathBuf,
    pub entries: Vec<(PathBuf, bool)>,
    pub visible: bool,
}
impl Folder {
    fn read(path: PathBuf) -> std::io::Result<Self> {
        let mut entries = Vec::new();
        if let Some(parent) = path.parent() {
            entries.push((parent.to_owned(), true));
        }
        let start = entries.len();
        for entry in std::fs::read_dir(&path)? {
            let entry = entry?;
            let path = entry.path();
            let dir = path.is_dir();
            if dir
                || path.extension().is_some_and(|ext| {
                    matches!(
                        ext.to_string_lossy().to_ascii_lowercase().as_str(),
                        "docx"
                            | "pptx"
                            | "xlsx"
                            | "xlsm"
                            | "csv"
                            | "tsv"
                            | "md"
                            | "markdown"
                            | "txt"
                            | "tex"
                            | "pdf"
                            | "png"
                            | "jpg"
                            | "jpeg"
                            | "gif"
                            | "webp"
                            | "bmp"
                            | "tif"
                            | "tiff"
                            | "ico"
                            | "svg"
                            | "emf"
                            | "wmf"
                            | "heic"
                            | "heif"
                    )
                })
            {
                entries.push((path, dir));
            }
        }
        entries[start..].sort_by_cached_key(|(p, dir)| {
            (
                !dir,
                p.file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .to_lowercase(),
            )
        });
        Ok(Self {
            path,
            entries,
            visible: true,
        })
    }
}
impl Workspace {
    pub fn folder(&mut self, path: PathBuf) {
        match Folder::read(path) {
            Ok(folder) => self.folder = Some(folder),
            Err(e) => self.status = format!("Couldn't open folder · {e}"),
        }
    }
    pub fn choose_folder(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let prompt = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open folder".into()),
        });
        self.busy = true;
        cx.spawn_in(w, async move |this, cx| {
            let answer = prompt.await;
            let _ = this.update_in(cx, |app, w, cx| {
                app.busy = false;
                match answer {
                    Ok(Ok(Some(paths))) => app.open(paths, w, cx),
                    Ok(Err(e)) => app.status = e.to_string(),
                    _ => {}
                }
                cx.notify()
            });
        })
        .detach()
    }
    pub fn duplicate_tab(&mut self, w: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let Some(file) = self.tabs.get_mut(self.active) else {
            return Ok(());
        };
        let name = format!("Copy of {}", file.name());
        let bytes = file.bytes(cx)?;
        let mut copy = File::from_bytes(None, &name, Some(bytes.into()), w, cx)?;
        copy.require_save_as();
        self.show(copy, w, cx);
        Ok(())
    }
    pub fn reload(&mut self, w: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let Some(file) = self.tabs.get_mut(self.active) else {
            return Ok(());
        };
        let Some(path) = file.path() else {
            anyhow::bail!("Save this document first")
        };
        anyhow::ensure!(!file.dirty(cx), "Save your changes before reloading");
        let reopened = File::open(Some(path), file.name(), w, cx)?;
        file.clear_snapshot()?;
        *file = reopened;
        self.activate(self.active, w, cx);
        Ok(())
    }
}
#[cfg(test)]
mod tests {
    use super::Folder;
    #[test]
    fn folder_order_and_filter() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        std::fs::create_dir(root.join("z")).unwrap();
        for name in ["A.DOCX", "c.md", "b.txt", "ignored.bin"] {
            std::fs::write(root.join(name), []).unwrap();
        }
        let folder = Folder::read(root.to_owned()).unwrap();
        assert_eq!(folder.entries[0].0, root.parent().unwrap());
        assert_eq!(
            folder.entries[1..]
                .iter()
                .map(|(p, _)| p.file_name().unwrap().to_str().unwrap())
                .collect::<Vec<_>>(),
            ["z", "A.DOCX", "b.txt", "c.md"]
        );
    }
}
