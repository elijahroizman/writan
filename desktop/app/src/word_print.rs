// Printing. GPUI has no print dialog, so the open file goes to the system's
// PDF viewer, which prints it, with every page drawn as Export PDF draws it.
use crate::{Context, File, Host, Window, Workspace};
use anyhow::Result;
use std::path::{Path, PathBuf};
use std::time::Duration;

const PREFIX: &str = "writan-print-";
/// A viewer may still have an older copy open, so each print gets its own file
/// and copies older than this are removed.
const KEEP: Duration = Duration::from_secs(3600);

fn sweep(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    for e in entries.flatten() {
        let old = e
            .metadata()
            .and_then(|m| m.modified())
            .ok()
            .and_then(|t| t.elapsed().ok())
            .is_some_and(|age| age > KEEP);
        if old && e.file_name().to_string_lossy().starts_with(PREFIX) {
            let _ = std::fs::remove_file(e.path());
        }
    }
}

/// Writes the PDF to print under `dir`, keeping the document's name.
pub fn print_file(dir: &Path, title: &str, pdf: &[u8]) -> Result<PathBuf> {
    sweep(dir);
    let file = tempfile::Builder::new()
        .prefix(&format!("{PREFIX}{title}-"))
        .suffix(".pdf")
        .tempfile_in(dir)?;
    std::fs::write(file.path(), pdf)?;
    let (_, path) = file.keep()?;
    Ok(path)
}

impl Workspace {
    pub fn print(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get_mut(self.active) else {
            return;
        };
        let title = match &*tab {
            File::Word(t) => t.title(),
            File::Other(_) => std::path::Path::new(&tab.name())
                .file_stem()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
        };
        // A PDF opened with its password prints without asking for it again.
        let pdf = match &*tab {
            File::Other(n) => match &n.model {
                crate::Model::Picture(p) if p.pdf() => Some(p.print_bytes()),
                _ => None,
            },
            File::Word(_) => None,
        };
        let result = pdf
            .unwrap_or_else(|| tab.export_pdf(&mut Host(w.text_system().clone())))
            .and_then(|pdf| print_file(&std::env::temp_dir(), &title, &pdf));
        match result {
            Ok(path) => cx.open_with_system(&path),
            Err(e) => self.status = format!("Couldn't print: {e}"),
        }
        cx.notify()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn each_print_gets_its_own_file_and_old_ones_go() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let stale = dir.path().join(format!("{PREFIX}old.pdf"));
        std::fs::write(&stale, b"old")?;
        let past = std::time::SystemTime::now() - KEEP - Duration::from_secs(5);
        std::fs::File::options()
            .write(true)
            .open(&stale)?
            .set_modified(past)?;
        let mut t = crate::document::Tab::blank();
        t.doc.insert_text("Print me");
        let pdf = t.pdf(&mut office_engine::measure::FixedMeasurer::default())?;
        let a = print_file(dir.path(), "Report", &pdf)?;
        let b = print_file(dir.path(), "Report", &pdf)?;
        assert_ne!(a, b);
        assert!(std::fs::read(&a)?.starts_with(b"%PDF"));
        assert!(!stale.exists());
        assert!(a.file_name().unwrap().to_string_lossy().contains("Report"));
        Ok(())
    }
}
