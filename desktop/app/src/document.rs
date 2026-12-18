use anyhow::{Result, ensure};
use office_core::model::blocks_text;
use office_engine::style::PaintStyle;
use office_word::view::WordView;
use std::{
    io::Write,
    path::{Path, PathBuf},
};

impl crate::Workspace {
    /// Lays out the rest of a progressively opened document once its first
    /// blocks have had two frames on screen, as main's progressivePainted.
    pub fn complete_soon(
        id: crate::file::TabId,
        w: &mut gpui::Window,
        cx: &mut gpui::Context<Self>,
    ) {
        cx.on_next_frame(w, move |_, w, cx| {
            cx.on_next_frame(w, move |a, _, cx| {
                if let Some(t) = a.tab_mut(id).and_then(crate::File::word_mut)
                    && t.progressive == Progressive::Prefix
                {
                    t.progressive = Progressive::Finish;
                    cx.notify()
                }
            })
        })
    }
}

pub struct Tab {
    pub id: crate::file::TabId,
    pub links: crate::links::Links,
    pub draft: crate::recovery::Draft,
    pub sharing: Option<crate::sharing::Live>,
    pub remote: Option<crate::computers::Origin>,
    pub name: String,
    pub path: Option<PathBuf>,
    /// What is on disk at `path`, as this tab last read or wrote it.
    pub disk: crate::storage::Disk,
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
    /// The selected picture being cropped on the page.
    pub crop: Option<crate::word_crop::Crop>,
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
    /// The link popover's address, and where it sits.
    pub link_preview: Option<String>,
    pub link_anchor: Option<(f64, f64, f64)>,
    /// Focus mode and typewriter scrolling, copied from the workspace.
    pub focus: crate::ui::word_focus::View,
    /// The open equation editor.
    pub equation: Option<crate::ui::equation::Editor>,
    /// The comment and reply boxes in the inspector.
    pub composer: crate::ui::word_composer::Composer,
    /// Version history, a paragraph's history and the last-change tip.
    pub history: crate::ui::word_history::History,
    /// Main's progressive open of a large document.
    pub progressive: Progressive,
}

/// Main's progressive open: a large single-section document lays out its
/// first blocks, paints them, and lays out the rest two frames later, or at
/// once when it is edited first.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Progressive {
    #[default]
    Off,
    /// Opened; the first layout lays out only the first blocks.
    Waiting,
    /// The first blocks are laid out and painted.
    Prefix,
    /// The next layout lays out the whole document.
    Finish,
}

/// Main's thresholds (WordEngine.open): more top-level blocks than this opens progressively,
/// with this many laid out first.
const PROGRESSIVE_ABOVE: usize = 100;
const PROGRESSIVE_FIRST: u32 = 32;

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
            id: crate::file::TabId::next(),
            draft: Default::default(),
            sharing: None,
            remote: None,
            links: Default::default(),
            name: "Untitled.docx".into(),
            path: None,
            disk: Default::default(),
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
            crop: None,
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
            link_preview: None,
            link_anchor: None,
            focus: Default::default(),
            equation: None,
            composer: Default::default(),
            history: Default::default(),
            progressive: Progressive::Off,
        }
    }
    pub fn open(path: &Path) -> Result<Self> {
        ensure!(
            path.extension()
                .is_some_and(|s| s.eq_ignore_ascii_case("docx")),
            "This Word build opens .docx files"
        );
        // The size and time first: a change after them shows at the next save.
        let stamp = crate::storage::stamp(path);
        let bytes: std::sync::Arc<[u8]> = std::fs::read(path)?.into();
        let tab = Self::from_bytes(path, bytes)?;
        tab.disk.set_stamp(stamp);
        Ok(tab)
    }
    pub fn from_bytes(path: &Path, bytes: std::sync::Arc<[u8]>) -> Result<Self> {
        let doc = WordView::open_arc(bytes.clone())?;
        let links = if doc.linked_tags().is_empty() {
            Default::default()
        } else {
            crate::links::Links::read(bytes.clone())?
        };
        let progressive = if doc.section_count() == 1 && doc.body_block_count() > PROGRESSIVE_ABOVE
        {
            Progressive::Waiting
        } else {
            Progressive::Off
        };
        Ok(Self {
            name: path
                .file_name()
                .unwrap_or_default()
                .to_string_lossy()
                .into_owned(),
            path: Some(path.to_owned()),
            disk: crate::storage::Disk::new(Some(blake3::hash(&bytes))),
            doc,
            links,
            progressive,
            ..Self::blank()
        })
    }
    /// Lays the document out for a frame. Answers true when only its first
    /// blocks were laid out, so the caller completes it after they paint.
    pub fn lay_out(&mut self, host: &mut dyn office_engine::measure::Measurer) -> bool {
        match self.progressive {
            Progressive::Waiting => {
                self.doc.layout_prefix(host, PROGRESSIVE_FIRST);
                self.progressive = Progressive::Prefix;
                return true;
            }
            Progressive::Prefix => {}
            Progressive::Finish => self.finish_progressive(host),
            Progressive::Off => self.doc.layout(host),
        }
        false
    }
    /// Lays out the whole of a document that opened progressively.
    pub fn finish_progressive(&mut self, host: &mut dyn office_engine::measure::Measurer) {
        if self.progressive != Progressive::Off {
            self.progressive = Progressive::Off;
            self.doc.layout_full(host);
        }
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
        let warning = crate::storage::save(
            path,
            &self.disk,
            &bytes,
            versions,
            crate::storage::Target::Chosen,
        )?;
        self.path = Some(path.to_owned());
        self.name = path
            .file_name()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        self.doc.mark_saved();
        Ok(warning)
    }
    /// Saves in place at once. The app saves through `File::prepare_save`.
    #[cfg(test)]
    pub fn save(&mut self, versions: Option<&Path>) -> Result<Option<String>> {
        let bytes = self.bytes()?;
        let path = self
            .path
            .as_deref()
            .ok_or_else(|| anyhow::anyhow!("Choose a file first"))?;
        let warning = crate::storage::save(
            path,
            &self.disk,
            &bytes,
            versions,
            crate::storage::Target::Own,
        )?;
        self.doc.mark_saved();
        Ok(warning)
    }
    pub fn export(&self, path: &Path) -> Result<()> {
        write_chosen(path, blocks_text(self.doc.body()).as_bytes())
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
/// Replaces the file at `path`, which must still hold the bytes hashed
/// `original`.
pub fn replace(path: &Path, original: Option<blake3::Hash>, bytes: &[u8]) -> Result<()> {
    replace_known(
        path,
        &crate::storage::Known {
            hash: original,
            stamp: None,
        },
        bytes,
    )
}
/// Replaces the file at `path`, which must still be as `known` describes.
/// When its size and modification time are those `known` recorded, the file
/// is not read again; otherwise its contents must hash the same.
pub fn replace_known(path: &Path, known: &crate::storage::Known, bytes: &[u8]) -> Result<()> {
    let meta = path.symlink_metadata()?;
    ensure!(
        meta.is_file() && !meta.permissions().readonly(),
        "Use Save As for this file"
    );

    let mut temp = tempfile::NamedTempFile::new_in(path.parent().unwrap_or(Path::new(".")))?;
    temp.write_all(bytes)?;
    temp.as_file().set_permissions(meta.permissions())?;
    temp.as_file().sync_all()?;
    let unchanged = known.stamp.is_some() && crate::storage::stamp(path) == known.stamp;
    ensure!(
        unchanged || Some(blake3::hash(&std::fs::read(path)?)) == known.hash,
        "File changed on disk. Use Save As to keep both versions."
    );
    temp.persist(path)?;
    Ok(())
}
// A copy the app names itself must never overwrite an existing file.
pub fn write_new(path: &Path, bytes: &[u8]) -> Result<()> {
    temp_beside(path, bytes)?.persist_noclobber(path)?;
    Ok(())
}
/// Writes a file the user chose in a save dialog, which has already asked
/// whether to replace one that's there. The old file stays whole until the
/// new one is written.
pub fn write_chosen(path: &Path, bytes: &[u8]) -> Result<()> {
    let file = temp_beside(path, bytes)?;
    if let Ok(meta) = path.metadata() {
        ensure!(
            meta.is_file() && !meta.permissions().readonly(),
            "That file can’t be replaced"
        );
        file.as_file().set_permissions(meta.permissions())?;
    }
    file.persist(path)?;
    Ok(())
}
fn temp_beside(path: &Path, bytes: &[u8]) -> Result<tempfile::NamedTempFile> {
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
    Ok(file)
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
        assert_eq!(std::fs::read(&file)?, b"original");
        // A file chosen in a save dialog is replaced, keeping its mode.
        write_chosen(&file, b"chosen")?;
        assert_eq!(std::fs::read(&file)?, b"chosen");
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            std::fs::set_permissions(&file, std::fs::Permissions::from_mode(0o640))?;
            write_chosen(&file, b"again")?;
            assert_eq!(
                std::fs::metadata(&file)?.permissions().mode() & 0o777,
                0o640
            );
        }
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
fn a_long_document_opens_its_first_blocks_then_the_rest() -> Result<()> {
    let mut v = WordView::blank();
    for i in 0..400 {
        if i > 0 {
            v.enter();
        }
        v.insert_text(&format!("Paragraph {i} with a few words to fill the line."));
    }
    let bytes = v.save()?;
    let mut host = office_engine::measure::FixedMeasurer::default();
    let mut full = Tab::from_bytes(Path::new("long.docx"), bytes.clone().into())?;
    full.finish_progressive(&mut host);
    let pages = full.doc.page_count();
    let mut t = Tab::from_bytes(Path::new("long.docx"), bytes.into())?;
    assert_eq!(t.progressive, Progressive::Waiting);
    assert!(t.lay_out(&mut host));
    assert!(t.doc.page_count() < pages);
    // An edit before the rest is laid out lays it out at the next frame.
    t.stamp();
    t.doc.insert_text("x");
    assert!(!t.lay_out(&mut host));
    assert_eq!(t.progressive, Progressive::Off);
    assert_eq!(t.doc.page_count(), pages);
    // A short document lays out at once.
    let mut short = Tab::blank();
    short.doc.insert_text("short");
    assert!(!short.lay_out(&mut host));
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
