// One entry per open file. Keep all live model state with the tab so closing
// it drops its engine, selections, rendered pictures and input subscriptions.
use super::*;
use crate::{
    picture::{Picture, Surface},
    source::SourceFormat,
};
#[derive(Clone)]
pub enum PictureImage {
    Encoded(Arc<Image>),
    Page(Arc<RenderImage>),
}

impl Surface for PictureImage {
    fn png(bytes: Vec<u8>) -> Self {
        Self::Encoded(Arc::new(Image::from_bytes(ImageFormat::Png, bytes)))
    }
    fn svg(bytes: Vec<u8>) -> Self {
        Self::Encoded(Arc::new(Image::from_bytes(ImageFormat::Svg, bytes)))
    }
    fn encoded(ext: &str, data: &[u8]) -> Option<Self> {
        let format = match ext {
            "png" => ImageFormat::Png,
            "jpg" | "jpeg" => ImageFormat::Jpeg,
            "gif" => ImageFormat::Gif,
            "webp" => ImageFormat::Webp,
            "bmp" => ImageFormat::Bmp,
            _ => return None,
        };
        Some(Self::Encoded(Arc::new(Image::from_bytes(
            format,
            data.to_vec(),
        ))))
    }
    fn rgba(mut image: image::RgbaImage) -> Result<Self> {
        // GPUI takes BGRA.
        for pixel in image.pixels_mut() {
            pixel.0.swap(0, 2)
        }
        Ok(Self::Page(Arc::new(RenderImage::new([image::Frame::new(
            image,
        )]))))
    }
    fn page(pixmap: hayro::vello_cpu::Pixmap) -> Result<Self> {
        let (width, height) = (pixmap.width() as u32, pixmap.height() as u32);
        // PDF pages are composited onto opaque white, so premultiplied is
        // straight alpha. The buffer moves out without a copy. GPUI takes BGRA.
        let mut bytes =
            pixmap.take_rgba8(hayro::vello_cpu::peniko::ImageAlphaType::AlphaPremultiplied);
        for pixel in bytes.as_chunks_mut::<4>().0 {
            pixel.swap(0, 2)
        }
        let image = image::RgbaImage::from_raw(width, height, bytes)
            .ok_or_else(|| anyhow::anyhow!("Invalid PDF image dimensions"))?;
        Ok(Self::Page(Arc::new(RenderImage::new([image::Frame::new(
            image,
        )]))))
    }
}
impl PictureImage {
    pub fn for_display(&self, w: &mut Window, cx: &mut App) -> ImageSource {
        match self {
            Self::Encoded(data) => data.clone().into(),
            Self::Page(page) => {
                // Release the GPU tile when this page leaves the visible view.
                w.use_keyed_state(("pdf-atlas", page.id.0), cx, |_, state| {
                    state
                        .on_release(|image: &mut Arc<RenderImage>, cx| {
                            cx.drop_image(image.clone(), None);
                        })
                        .detach();
                    page.clone()
                });
                page.clone().into()
            }
        }
    }
    pub fn recognize(&self) -> Result<String> {
        match self {
            Self::Encoded(image) => crate::tools::recognize_text(&image.bytes),
            Self::Page(image) => {
                use image::ImageEncoder;
                let size = image.size(0);
                let mut data = image
                    .as_bytes(0)
                    .ok_or_else(|| anyhow::anyhow!("Missing page"))?
                    .to_vec();
                for pixel in data.as_chunks_mut::<4>().0 {
                    pixel.swap(0, 2)
                }
                let mut png = Vec::new();
                image::codecs::png::PngEncoder::new(&mut png).write_image(
                    &data,
                    size.width.0 as u32,
                    size.height.0 as u32,
                    image::ExtendedColorType::Rgba8,
                )?;
                crate::tools::recognize_text(&png)
            }
        }
    }
}
use anyhow::{Result, bail, ensure};
use gpui_component::input::{EditorState, InputEvent};
use office_slides::view::SlidesView;
use std::{path::Path, sync::Arc};

pub enum File {
    Word(Box<Tab>),
    Other(Box<Native>),
}

/// A tab's identity for as long as it is open. Code that waits (a dialog, a
/// spell check, an agent) keeps this, not an index, and looks the tab up
/// again afterwards: tabs move and close in the meantime.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct TabId(u64);
impl TabId {
    pub fn next() -> Self {
        static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(1);
        Self(NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed))
    }
    /// The id as a number, never reused while the app runs.
    pub fn number(self) -> usize {
        self.0 as usize
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum SourceMode {
    Edit,
    Split,
    Read,
}
pub enum Model {
    Sheet(Box<crate::sheet::Sheet>),
    Slides(Box<SlidesView>),
    Source {
        state: Entity<EditorState>,
        _changes: Subscription,
        preview: Option<Box<crate::markdown::Preview>>,
        typeset: Option<Box<crate::typeset::Typeset>>,
        /// The saved text's hash and length.
        saved: (blake3::Hash, usize),
        /// Whether the text differs from `saved`, until the next change.
        /// Hashing a long file on every frame would slow typing in it.
        known: std::rc::Rc<std::cell::Cell<Option<bool>>>,
        /// Counts changes to the text: recovery and autosave tell edits apart by it.
        edits: std::rc::Rc<std::cell::Cell<u64>>,
        format: SourceFormat,
        mode: SourceMode,
    },
    Picture(Box<Picture<PictureImage>>),
}

pub struct NotesEditor {
    pub slide: usize,
    pub state: Entity<gpui_component::input::TextareaState>,
    pub _changes: Subscription,
}
#[derive(Default)]
pub struct NotesPane {
    pub hidden: bool,
    pub show_short: bool,
    pub editor: Option<Box<NotesEditor>>,
}
impl NotesPane {
    pub fn open(&self, w: &Window) -> bool {
        !self.hidden && (w.viewport_size().height >= px(720.) || self.show_short)
    }
    pub fn toggle(&mut self, w: &Window) {
        if w.viewport_size().height < px(720.) {
            self.show_short = !self.open(w);
            self.hidden = false;
        } else {
            self.hidden = !self.hidden
        }
        if !self.open(w) {
            self.editor = None
        }
    }
}
pub struct Native {
    pub id: TabId,
    pub notes: NotesPane,
    pub links: crate::links::Links,
    pub draft: crate::recovery::Draft,
    pub sharing: Option<crate::sharing::Live>,
    pub remote: Option<crate::computers::Origin>,
    pub model: Model,
    pub name: String,
    pub path: Option<PathBuf>,
    /// What is on disk at `path`, as this tab last read or wrote it.
    pub disk: storage::Disk,
    pub zoom: f64,
    pub fit: bool,
    pub pages: Option<Box<crate::pages::Pages>>,
    pub styles: Vec<office_engine::style::PaintStyle>,
    pub origin: Point<Pixels>,
    pub offset: (f64, f64),
    pub slides: crate::slides::SlideUi,
    /// The Word document a picture tab came out of, which saving puts it back into.
    pub owner: Option<Box<crate::word_picture::Owner>>,
}

impl File {
    pub fn id(&self) -> TabId {
        match self {
            Self::Word(t) => t.id,
            Self::Other(n) => n.id,
        }
    }
    pub fn disk(&self) -> &storage::Disk {
        match self {
            Self::Word(t) => &t.disk,
            Self::Other(n) => &n.disk,
        }
    }
    pub fn word(&self) -> Option<&Tab> {
        if let Self::Word(t) = self {
            Some(t)
        } else {
            None
        }
    }
    pub fn word_mut(&mut self) -> Option<&mut Tab> {
        if let Self::Word(t) = self {
            Some(t)
        } else {
            None
        }
    }
    pub fn native(&mut self) -> Option<&mut Native> {
        if let Self::Other(n) = self {
            Some(n)
        } else {
            None
        }
    }
    pub fn name(&self) -> &str {
        match self {
            Self::Word(t) => &t.name,
            Self::Other(t) => &t.name,
        }
    }
    pub fn path(&self) -> Option<&PathBuf> {
        match self {
            Self::Word(t) => t.path.as_ref(),
            Self::Other(t) => t.path.as_ref(),
        }
    }
    pub fn title(&self) -> String {
        Path::new(self.name())
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned()
    }
    pub fn icon(&self) -> &'static str {
        match self {
            Self::Word(_) => "FileText",
            // Each kind's own icon, as main's KindIcon.
            Self::Other(n) => match n.model {
                Model::Slides(_) => "Presentation",
                Model::Sheet(_) => "FileSpreadsheet",
                Model::Picture(ref p) if !p.pdf() => "Image",
                _ => crate::ui::settings::kind_of(&n.name)
                    .map_or("FileText", crate::ui::settings::kind_icon),
            },
        }
    }
    pub fn dirty(&self, cx: &App) -> bool {
        if self.recovered() {
            return true;
        }
        match self {
            Self::Word(t) => t.doc.is_dirty(),
            Self::Other(n) => match &n.model {
                Model::Sheet(v) => v.is_dirty() || v.draft_dirty(cx),
                Model::Slides(v) => v.is_dirty(),
                Model::Source {
                    state,
                    saved,
                    known,
                    ..
                } => known.get().unwrap_or_else(|| {
                    let dirty = state.read(cx).text().len() != saved.1
                        || blake3::hash(state.read(cx).value().as_bytes()) != saved.0;
                    known.set(Some(dirty));
                    dirty
                }),
                Model::Picture(p) => p.dirty(),
            },
        }
    }
    pub fn source(&self) -> Option<&Entity<EditorState>> {
        if let File::Other(n) = self
            && let Model::Source { state, mode, .. } = &n.model
            && *mode != SourceMode::Read
        {
            Some(state)
        } else {
            None
        }
    }
    pub fn open(
        path: Option<&Path>,
        name: &str,
        w: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Result<Self> {
        let ext = extension(name);
        if ext == "docx" {
            return Ok(Self::Word(Box::new(match path {
                Some(p) => Tab::open(p)?,
                None => Tab::blank(),
            })));
        }
        // The size and time first: a change after them shows at the next save.
        let stamp = path.and_then(storage::stamp);
        let data = path.map(std::fs::read).transpose()?.map(Arc::<[u8]>::from);
        let file = Self::from_bytes(path, name, data, w, cx)?;
        file.disk().set_stamp(stamp);
        Ok(file)
    }
    pub fn from_bytes(
        path: Option<&Path>,
        name: &str,
        data: Option<Arc<[u8]>>,
        w: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Result<Self> {
        Self::from_bytes_with(path, name, data, None, w, cx)
    }
    /// Opens a locked PDF with its password (pdf_password.rs).
    pub fn unlock(
        path: Option<&Path>,
        name: &str,
        data: Arc<[u8]>,
        password: &str,
        w: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Result<Self> {
        Self::from_bytes_with(path, name, Some(data), Some(password), w, cx)
    }
    fn from_bytes_with(
        path: Option<&Path>,
        name: &str,
        data: Option<Arc<[u8]>>,
        password: Option<&str>,
        w: &mut Window,
        cx: &mut Context<Workspace>,
    ) -> Result<Self> {
        let mut ext = extension(name);
        // With LaTeX off, a .tex file is plain text.
        if ext == "tex" && !crate::ui::settings_latex::latex_enabled() {
            ext = "txt".into();
        }
        if ext == "docx" {
            let mut t = Tab::from_bytes(
                Path::new(name),
                data.ok_or_else(|| anyhow::anyhow!("Missing Word data"))?,
            )?;
            t.path = path.map(Path::to_owned);
            return Ok(Self::Word(Box::new(t)));
        }
        let disk = storage::Disk::new(data.as_ref().map(|b| blake3::hash(b)));
        let mut links = crate::links::Links::default();
        let model = match ext.as_str() {
            "xlsx" | "xlsm" | "csv" | "tsv" => Model::Sheet(Box::new(crate::sheet::Sheet::new(
                crate::sheet::open(data, name)?,
            ))),
            "pptx" => Model::Slides(Box::new(match data {
                Some(b) => {
                    let v = SlidesView::open_arc(b.clone())?;
                    if !v.linked_tags().is_empty() {
                        links = crate::links::Links::read(b)?
                    }
                    v
                }
                None => SlidesView::blank(),
            })),
            "md" | "markdown" | "txt" | "tex" => {
                let md = matches!(ext.as_str(), "md" | "markdown");
                let (format, mut value) = SourceFormat::read(data.as_deref().unwrap_or_default())?;
                // A new note starts with a title, as main's does, and a new LaTeX
                // document from main's template.
                if data.is_none() {
                    if md {
                        value = "# Untitled\n\n".into();
                    } else if ext == "tex" {
                        value = crate::typeset::BLANK.into();
                    }
                }
                let saved = (blake3::hash(value.as_bytes()), value.len());
                let preview = md.then(|| Box::new(crate::markdown::Preview::new(&value, cx)));
                let stale = preview.as_ref().map(|p| p.stale());
                let end = value.len();
                let spelling = (ext != "tex").then(|| crate::markdown::Spelling::new(md));
                let checker = spelling.clone();
                let state = cx.new(|cx| {
                    let state = EditorState::new(w, cx)
                        .searchable(true)
                        .line_number(ext == "tex")
                        // gpui-component wraps every line before the first
                        // frame, about 3.5 s per MB on a 2017 i5, where main's
                        // CodeMirror wraps only what shows. A larger file opens
                        // unwrapped in under a second.
                        .soft_wrap(value.len() <= 256 << 10);
                    let state = match ext.as_str() {
                        "tex" => state,
                        // Prose: no paired brackets, as main's CodeMirror has none.
                        "txt" => state
                            .language("text")
                            .placeholder("Start typing…")
                            .spell_checker(checker.expect("text spelling")),
                        _ => {
                            crate::source_highlight::markdown_language(cx);
                            let mut state = state
                                .language("markdown")
                                .placeholder("Start writing…")
                                .spell_checker(checker.expect("Markdown spelling"));
                            state.set_highlighter_factory(crate::source_highlight::factory(), cx);
                            state
                        }
                    };
                    state.default_value(value)
                });
                if md && data.is_none() {
                    state.update(cx, |s, cx| s.set_selected_range(end..end, cx));
                }
                if let Some(spelling) = &spelling {
                    spelling.schedule(&state, std::time::Duration::from_millis(500), cx);
                }
                let known = std::rc::Rc::new(std::cell::Cell::new(Some(false)));
                let edited = known.clone();
                let edits = std::rc::Rc::new(std::cell::Cell::new(0));
                let counted = edits.clone();
                let changes = cx.subscribe(&state, move |_, editor, event: &InputEvent, cx| {
                    if matches!(event, InputEvent::Change) {
                        edited.set(None);
                        counted.set(counted.get() + 1);
                        if let Some(stale) = &stale {
                            stale.mark();
                        }
                        if let Some(spelling) = &spelling {
                            spelling.schedule(&editor, std::time::Duration::from_millis(300), cx);
                        }
                        cx.notify()
                    }
                });
                let typeset =
                    (ext == "tex").then(|| Box::new(crate::typeset::Typeset::new(&state, w, cx)));
                Model::Source {
                    typeset,
                    state,
                    _changes: changes,
                    preview,
                    saved,
                    known,
                    edits,
                    format,
                    // A document opens to read (a LaTeX file on its PDF); a new one
                    // with its source showing.
                    mode: match (md || ext == "tex", data.is_some()) {
                        (true, true) => SourceMode::Read,
                        (true, false) => SourceMode::Split,
                        _ => SourceMode::Edit,
                    },
                }
            }
            "heic" | "heif" | "avif" | "pdf" | "png" | "jpg" | "jpeg" | "gif" | "webp" | "bmp"
            | "tif" | "tiff" | "ico" | "svg" | "emf" | "wmf" => {
                let data = data.ok_or_else(|| anyhow::anyhow!("Select a picture or PDF"))?;
                let opened = match password {
                    Some(password) => Picture::unlock(&ext, data.clone(), password),
                    None => Picture::tab(&ext, data.clone()),
                };
                // A locked PDF asks for its password, then opens.
                if password.is_none()
                    && let Err(e) = &opened
                    && e.downcast_ref::<crate::picture::OpenError>()
                        == Some(&crate::picture::OpenError::Password)
                {
                    crate::pdf_password::ask(path, name, data, w, cx);
                }
                Model::Picture(Box::new(opened?))
            }
            _ => bail!("Unsupported file type: {ext}"),
        };
        let pages = match &model {
            Model::Picture(p) if p.pdf() => Some(Box::new(crate::pages::Pages::new(p.count))),
            _ => None,
        };
        Ok(Self::Other(Box::new(Native {
            id: TabId::next(),
            notes: Default::default(),
            model,
            name: name.into(),
            path: path.map(Path::to_owned),
            disk,
            zoom: 1.,
            fit: true,
            pages,
            styles: vec![],
            origin: Default::default(),
            offset: (0., 0.),
            slides: Default::default(),
            draft: Default::default(),
            sharing: None,
            remote: None,
            links,
            owner: None,
        })))
    }
    /// The file's bytes, with any text box, form field or drawing being
    /// typed finished first, as Save and Export want.
    pub fn bytes(&mut self, cx: &App) -> Result<Vec<u8>> {
        match self {
            Self::Word(t) => t.bytes(),
            Self::Other(n) => n.bytes(true, cx),
        }
    }
    /// The file's bytes as committed, leaving what is being typed alone.
    /// Recovery copies take these: finishing a form field would close it
    /// under the user's keys.
    pub fn committed_bytes(&mut self, cx: &App) -> Result<Vec<u8>> {
        match self {
            Self::Word(t) => t.bytes(),
            Self::Other(n) => n.bytes(false, cx),
        }
    }
    pub fn save(
        &mut self,
        destination: Option<&Path>,
        versions: Option<&Path>,
        cx: &App,
    ) -> Result<Option<String>> {
        let Some(path) = destination else {
            let write = self.prepare_save(true, versions, cx)?;
            let (revision, warning) = write.run();
            return Ok(self.finish_save(&revision, warning?, cx));
        };
        // Save As writes a picture out of a document to a file of its own,
        // apart from the tab, which still goes back into the document.
        if let Self::Other(n) = &*self
            && let Some(saved) = n.save_picture_copy(path, versions)
        {
            return saved;
        }
        let warning = self.write_copy(path, versions, cx)?;
        *self.remote_mut() = None;
        Ok(match self.clear_snapshot() {
            Ok(()) => warning,
            Err(e) => Some(format!("Saved, but couldn’t remove recovery copy · {e}")),
        })
    }
    /// Saving in place, on the UI thread: the file's bytes and where they go.
    /// `storage::PendingSave::run` writes them, on any thread, and `finish_save`
    /// marks the tab saved. `flush` finishes what is being typed first;
    /// autosave leaves it, so a form field stays open under the user's keys.
    pub fn prepare_save(
        &mut self,
        flush: bool,
        versions: Option<&Path>,
        cx: &App,
    ) -> Result<storage::PendingSave> {
        let path = self
            .path()
            .cloned()
            .ok_or_else(|| anyhow::anyhow!("Choose a file first"))?;
        let bytes = match self {
            Self::Word(t) => t.bytes()?,
            Self::Other(n) => n.bytes(flush, cx)?,
        };
        Ok(storage::PendingSave {
            id: self.id(),
            path,
            disk: self.disk().clone(),
            bytes,
            versions: versions.map(Path::to_owned),
            revision: self.revision(cx),
        })
    }
    /// After a save's write succeeded: the tab is saved, unless it changed
    /// while the write ran. Answers the warning to show, if any.
    pub fn finish_save(
        &mut self,
        revision: &crate::recovery::Revision,
        warning: Option<String>,
        cx: &App,
    ) -> Option<String> {
        if self.revision(cx) != *revision {
            return warning;
        }
        match self {
            Self::Word(t) => t.doc.mark_saved(),
            Self::Other(n) => n.mark_saved(cx),
        }
        match self.clear_snapshot() {
            Ok(()) => warning,
            Err(e) => Some(format!("Saved, but couldn’t remove recovery copy · {e}")),
        }
    }
    /// Save As: the tab's file is `path` from now on.
    fn write_copy(
        &mut self,
        path: &Path,
        versions: Option<&Path>,
        cx: &App,
    ) -> Result<Option<String>> {
        match self {
            Self::Word(t) => t.save_copy(path, versions),
            Self::Other(n) => {
                ensure!(
                    extension(&n.name) == extension(&path.to_string_lossy()),
                    "Keep the original extension"
                );
                let bytes = n.bytes(true, cx)?;
                let warning =
                    storage::save(path, &n.disk, &bytes, versions, storage::Target::Chosen)?;
                n.name = path
                    .file_name()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                n.path = Some(path.into());
                n.mark_saved(cx);
                Ok(warning)
            }
        }
    }
    pub fn export(&self, path: &Path, cx: &App) -> Result<()> {
        let data = match self {
            Self::Word(t) => return t.export(path),
            Self::Other(n) => match &n.model {
                Model::Sheet(s) => s.export_text()?,
                Model::Slides(v) => office_core::convert::plain_text(&v.doc)?.into_bytes(),
                Model::Source { state, .. } => state.read(cx).value().as_bytes().to_vec(),
                Model::Picture(p) => p.text()?.into_bytes(),
            },
        };
        document::write_chosen(path, &data)
    }
}
pub fn extension(name: &str) -> String {
    Path::new(name)
        .extension()
        .unwrap_or_default()
        .to_string_lossy()
        .to_ascii_lowercase()
}

impl Native {
    fn bytes(&mut self, flush: bool, cx: &App) -> Result<Vec<u8>> {
        Ok(match &mut self.model {
            Model::Sheet(s) => s.save()?,
            Model::Slides(v) => self.links.write(v.save()?, || {
                v.linked_tags().into_iter().map(|(_, _, s)| s).collect()
            })?,
            Model::Source { state, format, .. } => format.encode(&state.read(cx).value())?,
            Model::Picture(p) => {
                // A drawing, text box or field being typed is part of a save.
                if flush {
                    p.flush(cx)?;
                }
                p.bytes(&extension(&self.name))?
            }
        })
    }
}

impl Native {
    /// Save As for a picture out of a Word document: a copy in a file of its
    /// own. `None` for any other tab.
    pub fn save_picture_copy(
        &self,
        path: &Path,
        versions: Option<&Path>,
    ) -> Option<Result<Option<String>>> {
        let Model::Picture(p) = &self.model else {
            return None;
        };
        self.owner.as_ref()?;
        Some(p.bytes(&extension(&self.name)).and_then(|bytes| {
            // Not the tab's file: the tab still goes back into its document.
            let disk = storage::Disk::default();
            storage::save(path, &disk, &bytes, versions, storage::Target::Chosen)
        }))
    }
    pub fn mark_saved(&mut self, cx: &App) {
        match &mut self.model {
            Model::Sheet(s) => s.mark_saved(),
            Model::Slides(v) => v.mark_saved(),
            Model::Source {
                saved,
                state,
                known,
                ..
            } => {
                let text = state.read(cx).value();
                *saved = (blake3::hash(text.as_bytes()), text.len());
                known.set(Some(false));
            }
            Model::Picture(p) => p.mark_saved(),
        }
    }
}
