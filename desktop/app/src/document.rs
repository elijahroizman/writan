use anyhow::{Result, ensure};
use office_core::model::blocks_text;
use office_engine::style::PaintStyle;
use office_word::view::WordView;
use std::{
    io::Write,
    path::{Path, PathBuf},
};

pub struct Tab {
    pub links: crate::links::Links,
    pub draft: crate::recovery::Draft,
    pub sharing: Option<crate::sharing::Live>,
    pub remote: Option<crate::computers::Origin>,
    pub name: String,
    pub path: Option<PathBuf>,
    original: Option<blake3::Hash>,
    pub doc: WordView,
    pub check: Option<(u64, Vec<crate::check::Problem>)>,
    pub styles: Vec<PaintStyle>,
    pub scroll: f64,
    pub left: f64,
    pub zoom: f64,
    pub fit: bool,
    pub page: usize,
    pub marked: Option<std::ops::Range<usize>>,
    pub caret_rect: Option<gpui::Bounds<gpui::Pixels>>,
    pub gesture: Option<crate::word_pointer::Gesture>,
    summary: std::cell::RefCell<Summary>,
    pub spelling: crate::word_spelling::Spelling,
    pub menu: Option<crate::word_spelling::WordMenu>,
    /// The inspector's highlight colors are showing.
    pub highlight_open: bool,
    /// The table size grid, with the size under the pointer.
    pub table_picker: Option<(u32, u32)>,
    /// How many tracked changes the inspector lists.
    pub revisions_shown: usize,
    /// The comment thread shown as active.
    pub active_comment: Option<String>,
    /// What the comment highlights were drawn from.
    pub comment_marks: Option<crate::word_comments::MarksKey>,
    pub blink: crate::word_caret::Blink,
    pub hover: Option<crate::word_hover::Hover>,
    pub hover_generation: u64,
    pub link_boxes: Option<crate::word_hover::LinkBoxes>,
}

/// Whole-document reads the footer and inspector show on every frame. On the
/// 300-page fixture the word count takes about 1 ms and the tracked change
/// list 0.2 ms, so scrolling reuses them until the document changes.
#[derive(Default)]
pub struct Summary {
    revision: Option<u64>,
    pub words: usize,
    pub revisions: Vec<office_word::Revision>,
}

impl Tab {
    pub fn blank() -> Self {
        Self {
            draft: Default::default(),
            sharing: None,
            remote: None,
            links: Default::default(),
            name: "Untitled.docx".into(),
            path: None,
            original: None,
            doc: WordView::blank(),
            check: None,
            styles: vec![],
            scroll: 0.,
            left: 0.,
            zoom: 1.,
            fit: true,
            page: 0,
            marked: None,
            caret_rect: None,
            gesture: None,
            summary: Default::default(),
            spelling: Default::default(),
            menu: None,
            highlight_open: false,
            table_picker: None,
            revisions_shown: 50,
            active_comment: None,
            comment_marks: None,
            blink: Default::default(),
            hover: None,
            hover_generation: 0,
            link_boxes: None,
        }
    }
    pub fn open(path: &Path) -> Result<Self> {
        ensure!(
            path.extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("docx")),
            "This Word build opens .docx files"
        );
        let bytes: std::sync::Arc<[u8]> = std::fs::read(path)?.into();
        Self::from_bytes(path, bytes)
    }
    pub fn from_bytes(path: &Path, bytes: std::sync::Arc<[u8]>) -> Result<Self> {
        let doc = WordView::open_arc(bytes.clone())?;
        let links = if doc.linked_tags().is_empty() {
            Default::default()
        } else {
            crate::links::Links::read(bytes.clone())?
        };
        Ok(Self {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            path: Some(path.to_owned()),
            original: Some(blake3::hash(&bytes)),
            doc,
            links,
            ..Self::blank()
        })
    }
    /// The word count and tracked changes, read again only after an edit.
    pub fn summary(&self) -> std::cell::Ref<'_, Summary> {
        let revision = self.doc.revision();
        if self.summary.borrow().revision != Some(revision) {
            *self.summary.borrow_mut() = Summary {
                revision: Some(revision),
                words: self.doc.word_count(),
                revisions: self.doc.revisions(),
            };
        }
        self.summary.borrow()
    }
    pub fn title(&self) -> String {
        Path::new(&self.name)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
    pub fn bytes(&mut self) -> Result<Vec<u8>> {
        self.links
            .write(self.doc.save()?, || self.doc.linked_tags())
    }
    pub fn save_copy(&mut self, path: &Path, versions: Option<&Path>) -> Result<Option<String>> {
        let bytes = self.bytes()?;
        ensure!(
            crate::file::extension(&path.to_string_lossy()) == "docx",
            "Keep the .docx extension"
        );
        let warning = crate::storage::save(path, None, &bytes, versions)?;
        self.original = Some(blake3::hash(&bytes));
        self.path = Some(path.to_owned());
        self.name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.doc.mark_saved();
        Ok(warning)
    }
    pub fn save(&mut self, versions: Option<&Path>) -> Result<Option<String>> {
        let bytes = self.bytes()?;
        let path = self
            .path
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Choose a file first"))?;
        let warning = crate::storage::save(path, self.original, &bytes, versions)?;
        self.original = Some(blake3::hash(&bytes));
        self.doc.mark_saved();
        Ok(warning)
    }
    pub fn export(&self, path: &Path) -> Result<()> {
        write_new(path, blocks_text(self.doc.body()).as_bytes())
    }
    pub fn goto(&mut self, host: &mut crate::Host) {
        self.doc.layout(host);
        if let Some((page, _, y, _)) = self.doc.overlay(host).caret {
            self.scroll = (self
                .doc
                .page_sizes()
                .iter()
                .take(page)
                .map(|(_, h)| h + 16. / self.zoom)
                .sum::<f64>()
                + y
                - 100.)
                .max(0.);
        }
    }
    pub fn page_x(&self, width: f64, page: f64) -> f64 {
        ((width - page) / 2.).max(24. / self.zoom) - self.left
    }
}
pub fn replace(path: &Path, original: Option<blake3::Hash>, bytes: &[u8]) -> Result<()> {
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_file() && !meta.permissions().readonly(),
        "Use Save As for this file"
    );

    let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    temp.write_all(bytes)?;
    temp.as_file().set_permissions(meta.permissions())?;
    temp.as_file().sync_all()?;
    ensure!(
        Some(blake3::hash(&std::fs::read(path)?)) == original,
        "File changed on disk. Use Save As to keep both versions."
    );
    temp.persist(path)?;
    Ok(())
}
// A copy or export must never overwrite an existing file.
pub fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    // A new file gets the mode other apps give one (0666 less the umask), not a temp file's 0600.
    #[cfg(unix)]
    let builder = {
        let mut b = tempfile::Builder::new();
        b.permissions(std::os::unix::fs::PermissionsExt::from_mode(0o666));
        b
    };
    #[cfg(not(unix))]
    let builder = tempfile::Builder::new();
    let mut file = builder.tempfile_in(path.parent().unwrap_or(Path::new(".")))?;
    file.write_all(bytes)?;
    file.persist_noclobber(path)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn a_new_file_gets_the_usual_mode() -> Result<()> {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir()?;
        write_new(&dir.path().join("a.csv"), b"1")?;
        std::fs::write(dir.path().join("b.csv"), b"1")?;
        let mode = |n: &str| -> Result<u32> {
            Ok(std::fs::metadata(dir.path().join(n))?.permissions().mode() & 0o777)
        };
        assert_eq!(mode("a.csv")?, mode("b.csv")?);
        Ok(())
    }

    #[test]
    fn word_undo_and_export_live_edit() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut word = WordView::blank();
        word.insert_text("Résumé 世界");
        assert!(word.undo());
        assert!(word.redo());
        let saved = word.save()?;
        let reopened = WordView::open(&saved)?;
        let path = dir.path().join("draft.txt");
        Tab {
            doc: word,
            ..Tab::blank()
        }
        .export(&path)?;
        assert_eq!(std::fs::read_to_string(path)?, blocks_text(reopened.body()));
        assert!(blocks_text(reopened.body()).contains("Résumé 世界"));
        Ok(())
    }
    #[test]
    fn never_replace_an_original() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let file = dir.path().join("original.docx");
        write_new(&file, b"original")?;
        assert!(write_new(&file, b"replacement").is_err());
        assert_eq!(std::fs::read(file)?, b"original");
        Ok(())
    }
}

#[test]
fn save_reopen_and_external_change() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("copy.docx");
    let mut tab = Tab::blank();
    tab.doc.insert_text("A");
    tab.save_copy(&path, None)?;
    tab.doc.insert_text("Ω");
    tab.save(None)?;
    assert!(!tab.doc.is_dirty());
    assert_eq!(blocks_text(Tab::open(&path)?.doc.body()), "AΩ");
    tab.doc.insert_text("!");
    std::fs::write(&path, b"newer")?;
    assert!(tab.save(None).is_err());
    assert!(tab.doc.is_dirty());
    assert_eq!(std::fs::read(path)?, b"newer");
    Ok(())
}

#[test]
fn summary_follows_edits_undo_and_review() {
    let mut tab = Tab::blank();
    tab.doc.insert_text("one two");
    assert_eq!(tab.summary().words, 2);
    tab.doc.insert_text(" three");
    assert_eq!(tab.summary().words, 3);
    assert!(tab.doc.undo());
    assert_eq!(tab.summary().words, 2);
    tab.doc.set_tracking(true);
    tab.doc.insert_text(" four");
    assert_eq!(tab.summary().revisions.len(), 1);
    tab.doc.resolve_revisions(true);
    assert!(tab.summary().revisions.is_empty());
    assert_eq!(tab.summary().words, 3);
}
