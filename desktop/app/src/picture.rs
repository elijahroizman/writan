// A picture or PDF in a tab. Edits are a list replayed over the original
// bytes, so undo is exact, the original is never written over, and an
// unedited file saves back byte for byte. A PDF replays its edits with lopdf
// and shows the result with hayro. A picture replays its edits over the
// decoded pixels (image_edit.rs).
use crate::annotation::{self, AnnotRef, Existing, Kind, New};
use crate::forms::{Edit, Field};
use crate::image_edit::ImageEdit;
use crate::pdf_selection::{PageText, Selection};
use anyhow::{Result, bail, ensure};
use hayro::hayro_syntax::Pdf;
use std::collections::HashMap;
use std::{io::Cursor, ops::Range, sync::Arc};

pub trait Surface: Sized {
    fn page(pixmap: hayro::vello_cpu::Pixmap) -> Result<Self> {
        Ok(Self::png(pixmap.into_png()?))
    }
    /// Decoded pixels, shown without encoding them again.
    fn rgba(image: image::RgbaImage) -> Result<Self> {
        let mut out = Cursor::new(Vec::new());
        image.write_to(&mut out, image::ImageFormat::Png)?;
        Ok(Self::png(out.into_inner()))
    }
    /// The file as it is, when the view can decode it itself.
    fn encoded(ext: &str, data: &[u8]) -> Option<Self> {
        (ext == "png").then(|| Self::png(data.to_vec()))
    }
    /// The pixels shown, when this surface keeps them decoded, so the next
    /// edit to a picture starts from them instead of decoding the file.
    fn pixels(&self) -> Option<image::RgbaImage> {
        None
    }
    fn png(data: Vec<u8>) -> Self;
    fn svg(data: Vec<u8>) -> Self;
}

/// Pages whose text, annotations and fields stay read at once. Each costs a
/// pass over the page's content, so a long document keeps only the latest.
const PAGE_CACHE: usize = 48;

/// A small cache of per-page values with a fixed number of entries, dropped
/// whenever the document changes.
pub struct PageCache<T> {
    entries: HashMap<usize, (u64, T)>,
    clock: u64,
}
impl<T> Default for PageCache<T> {
    fn default() -> Self {
        Self {
            entries: HashMap::new(),
            clock: 0,
        }
    }
}
impl<T> PageCache<T> {
    pub fn get_or(&mut self, page: usize, make: impl FnOnce() -> T) -> &mut T {
        self.clock += 1;
        let clock = self.clock;
        if !self.entries.contains_key(&page) && self.entries.len() >= PAGE_CACHE {
            let oldest = self
                .entries
                .iter()
                .min_by_key(|(_, (t, _))| *t)
                .map(|(k, _)| *k);
            if let Some(k) = oldest {
                self.entries.remove(&k);
            }
        }
        let entry = self.entries.entry(page).or_insert_with(|| (clock, make()));
        entry.0 = clock;
        &mut entry.1
    }
    pub fn peek(&self, page: usize) -> Option<&T> {
        self.entries.get(&page).map(|e| &e.1)
    }
    pub fn clear(&mut self) {
        self.entries.clear()
    }
}

/// The opened file's bytes, shared with hayro so an unedited PDF is held once.
struct Shared(Arc<[u8]>);
impl AsRef<[u8]> for Shared {
    fn as_ref(&self) -> &[u8] {
        &self.0
    }
}

pub struct Picture<S> {
    data: Arc<[u8]>,
    password: String,
    pub image: S,
    pub page: usize,
    pub count: usize,
    pub dimensions: (u32, u32),
    pub(crate) document: Option<Arc<Pdf>>,
    // A PDF tab draws its pages in pages.rs. Skip drawing the current page here.
    lazy: bool,
    // The only page the last edit changed, when no page moved.
    pub touched: Option<usize>,
    changes: Vec<Change>,
    undone: Vec<Change>,
    saved: Vec<Change>,
    // How many of `changes` the picture shown has, so one more edit is drawn
    // over it instead of over the file decoded again.
    shown: usize,
    kind: String,
    pub revision: u64,
    pub generation: u64,
    pub outline: Option<Vec<crate::outline::Bookmark>>,
    /// Text selection, possibly across pages.
    pub selection: Option<Selection>,
    pub(crate) texts: PageCache<PageText>,
    annots: PageCache<Arc<[Existing]>>,
    forms: PageCache<Arc<[Field]>>,
    // Each page's text for Find, until the next edit.
    pub(crate) search: Option<Vec<String>>,
    /// Find matches: a page and a byte range in its text.
    pub hits: Arc<[(usize, Range<usize>)]>,
    pub hit: Option<usize>,
    has_form: bool,
    warning: Option<&'static str>,
    /// A photo the system decoded (HEIC, AVIF) keeps its pixels, since its
    /// file is slow to decode again.
    source: Option<Arc<image::RgbaImage>>,
    /// Editor state that belongs with this tab: tools, gestures, drafts.
    pub view: crate::pdf_view::View,
    /// Find and text recognition (pdf_find.rs, pdf_ocr.rs).
    pub(crate) extra: crate::pdf_find::Extra,
}

#[derive(Clone, PartialEq)]
enum Change {
    Rotate(usize, i64),
    Duplicate(usize),
    Blank(usize),
    Insert(usize, Arc<[u8]>),
    // A page taken out and put back in at another place.
    Move(usize, usize),
    Remove(usize),
    Annotate(usize, Arc<New>),
    Transform(usize, Arc<annotation::Transform>),
    Unannotate(usize, AnnotRef),
    Fill(usize, Arc<Edit>),
    Picture(Arc<ImageEdit>),
}
impl Change {
    fn page(&self, forward: bool) -> usize {
        match *self {
            Self::Move(i, j) => {
                if forward {
                    j
                } else {
                    i
                }
            }
            Self::Duplicate(i) | Self::Blank(i) | Self::Insert(i, _) => i + usize::from(forward),
            Self::Annotate(i, _)
            | Self::Transform(i, _)
            | Self::Unannotate(i, _)
            | Self::Fill(i, _)
            | Self::Rotate(i, _)
            | Self::Remove(i) => i,
            Self::Picture(_) => 0,
        }
    }
    // The only page this change draws differently, when no page moves. A form
    // field can have widgets on several pages.
    fn touches(&self) -> Option<usize> {
        match *self {
            Self::Annotate(i, _)
            | Self::Transform(i, _)
            | Self::Unannotate(i, _)
            | Self::Rotate(i, _) => Some(i),
            _ => None,
        }
    }
}

/// What a button, menu or shortcut asks a picture or PDF to do.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Action {
    Outline(bool),
    Previous,
    Next,
    Undo,
    Redo,
    Rotate(i64),
    Duplicate,
    InsertBlank,
    MoveUp,
    MoveDown,
    Flip(bool),
    DeletePage,
}
impl Action {
    pub fn parse(name: &str) -> Option<Self> {
        Some(match name {
            "PDF outlines" => Self::Outline(true),
            "PDF thumbnails" => Self::Outline(false),
            "Previous" => Self::Previous,
            "Next" => Self::Next,
            "Undo" => Self::Undo,
            "Redo" => Self::Redo,
            "Rotate right" => Self::Rotate(90),
            "Rotate left" => Self::Rotate(-90),
            "Duplicate" => Self::Duplicate,
            "Insert blank page" => Self::InsertBlank,
            "Move up" => Self::MoveUp,
            "Move down" => Self::MoveDown,
            "Flip horizontal" => Self::Flip(true),
            "Flip vertical" => Self::Flip(false),
            "Delete page" => Self::DeletePage,
            _ => return None,
        })
    }
}

// lopdf decrypts an encrypted file as it loads. Remember how, so a save
// encrypts the result the same way.
fn load(data: &[u8], password: &str) -> Result<(lopdf::Document, Option<lopdf::EncryptionState>)> {
    let options = || lopdf::LoadOptions::with_password(password);
    let mut pdf = match lopdf::Document::load_mem_with_options(data, options()) {
        Ok(pdf) => pdf,
        // hayro shows files whose cross-reference table is broken. Edit them
        // through a rebuilt table, as other readers repair them.
        Err(first) => {
            let fixed = repair(data).ok_or(first)?;
            lopdf::Document::load_mem_with_options(&fixed, options())?
        }
    };
    let state = pdf.encryption_state.take();
    if state.is_some() {
        if let Ok(id) = pdf
            .trailer
            .get(b"Encrypt")
            .and_then(lopdf::Object::as_reference)
        {
            pdf.objects.remove(&id);
        }
        pdf.trailer.remove(b"Encrypt");
    } else {
        ensure!(!pdf.is_encrypted(), "Couldn't decrypt this PDF");
    }
    Ok((pdf, state))
}
/// The file with a new cross-reference table, found by scanning for its
/// objects, and a trailer that points at its catalog.
fn repair(data: &[u8]) -> Option<Vec<u8>> {
    let mut objects: std::collections::BTreeMap<u32, (u16, usize)> = Default::default();
    let digits = |at: usize| data[at..].iter().take_while(|b| b.is_ascii_digit()).count();
    let mut i = 0;
    while i < data.len() {
        let line_start = i == 0 || matches!(data[i - 1], b'\n' | b'\r');
        let n = if line_start { digits(i) } else { 0 };
        if n > 0 && n < 10 {
            let mut at = i + n;
            let spaces = |at: usize| data[at..].iter().take_while(|b| **b == b' ').count();
            let s1 = spaces(at);
            at += s1;
            let g = digits(at);
            if s1 > 0 && g > 0 && g < 6 {
                let gen_at = at;
                at += g;
                let s2 = spaces(at);
                at += s2;
                if s2 > 0 && data[at..].starts_with(b"obj") {
                    let num = std::str::from_utf8(&data[i..i + n]).ok()?.parse().ok()?;
                    let generation = std::str::from_utf8(&data[gen_at..gen_at + g])
                        .ok()?
                        .parse()
                        .ok()?;
                    objects.insert(num, (generation, i));
                    i = at + 3;
                    continue;
                }
            }
        }
        i += 1;
    }
    let find = |hay: &[u8], needle: &[u8]| hay.windows(needle.len()).position(|w| w == needle);
    let reference = |key: &[u8], from: &[u8]| -> Option<String> {
        let at = find(from, key)? + key.len();
        let rest = String::from_utf8_lossy(&from[at..(at + 40).min(from.len())]).into_owned();
        let words = rest.split_whitespace().take(3).collect::<Vec<_>>();
        (words.len() == 3 && words[2].starts_with('R'))
            .then(|| format!("{} {} R", words[0], words[1]))
    };
    let trailer = data
        .windows(7)
        .rposition(|w| w == b"trailer")
        .map(|at| &data[at..]);
    let root = trailer.and_then(|t| reference(b"/Root", t)).or_else(|| {
        // Otherwise the object that says it is the catalog.
        objects.iter().rev().find_map(|(num, (generation, at))| {
            let body = &data[*at..(*at + 4096).min(data.len())];
            let body = &body[..find(body, b"endobj").unwrap_or(body.len())];
            let compact = body
                .iter()
                .copied()
                .filter(|b| !b.is_ascii_whitespace())
                .collect::<Vec<_>>();
            find(&compact, b"/Type/Catalog").map(|_| format!("{num} {generation} R"))
        })
    })?;
    let size = objects.keys().next_back().copied()? + 1;
    let mut out = data.to_vec();
    out.extend_from_slice(b"\n");
    let start = out.len();
    let mut xref = format!("xref\n0 {size}\n0000000000 65535 f\r\n");
    for num in 1..size {
        match objects.get(&num) {
            Some((generation, at)) => xref.push_str(&format!("{at:010} {generation:05} n\r\n")),
            None => xref.push_str("0000000000 65535 f\r\n"),
        }
    }
    let mut extra = String::new();
    if let Some(t) = trailer {
        for key in [b"/Info".as_slice(), b"/Encrypt"] {
            if let Some(r) = reference(key, t) {
                extra.push_str(&format!(" {} {r}", String::from_utf8_lossy(key)));
            }
        }
        if let Some(at) = find(t, b"/ID")
            && let Some(end) = find(&t[at..], b"]")
        {
            extra.push(' ');
            extra.push_str(&String::from_utf8_lossy(&t[at..=at + end]));
        }
    }
    xref.push_str(&format!(
        "trailer\n<< /Size {size} /Root {root}{extra} >>\nstartxref\n{start}\n%%EOF\n"
    ));
    out.extend_from_slice(xref.as_bytes());
    Some(out)
}

// `size` is about how long the result will be. Writing into a buffer of that
// size keeps a large file from being copied each time a growing buffer doubles.
fn save(
    mut pdf: lopdf::Document,
    state: Option<lopdf::EncryptionState>,
    size: usize,
) -> Result<Vec<u8>> {
    if let Some(state) = state {
        pdf.encrypt(&state)?;
    }
    let mut out = Vec::with_capacity(size + size / 16 + (64 << 10));
    pdf.save_to(&mut out)?;
    if out.capacity() - out.len() > 1 << 20 {
        out.shrink_to_fit();
    }
    Ok(out)
}

// Inherited values depend on the page tree. Materialize them on the leaves
// before rearranging pages, retaining page IDs for links and bookmarks.
fn edit_pages(pdf: &mut lopdf::Document, changes: &[Change]) -> Result<()> {
    use lopdf::Object;
    let root = pdf.catalog()?.get(b"Pages")?.as_reference()?;
    let mut ids = pdf.get_pages().into_values().collect::<Vec<_>>();
    for &id in &ids {
        let mut page = pdf.get_object(id)?.as_dict()?.clone();
        let mut parent = page.get(b"Parent")?.as_reference()?;
        for depth in 0..128 {
            let ancestor = pdf.get_object(parent)?.as_dict()?;
            for key in ["MediaBox", "CropBox", "Resources", "Rotate"] {
                if !page.has(key.as_bytes())
                    && let Ok(value) = ancestor.get(key.as_bytes())
                {
                    page.set(key, value.clone());
                }
            }
            if parent == root {
                break;
            }
            ensure!(depth < 127, "PDF page tree is too deep");
            parent = ancestor.get(b"Parent")?.as_reference()?;
        }
        page.set("Parent", root);
        *pdf.get_object_mut(id)? = Object::Dictionary(page);
    }
    for change in changes {
        let i = change.page(false);
        let id = *ids
            .get(i)
            .ok_or_else(|| anyhow::anyhow!("Missing PDF page"))?;
        match *change {
            Change::Fill(_, ref edit) => edit.apply(pdf)?,
            Change::Annotate(_, ref new) => new.attach(pdf, id)?,
            Change::Transform(_, ref t) => t.apply(pdf, id)?,
            Change::Unannotate(_, target) => annotation::remove(pdf, id, target)?,
            Change::Insert(_, ref data) => {
                let (mut other, _) = load(data, "")
                    .map_err(|_| anyhow::anyhow!("That file isn't a PDF Writan can read"))?;
                // A second form's fields would need merging into this one's.
                ensure!(
                    !other.catalog()?.has(b"AcroForm"),
                    "Save a flattened copy of that form before inserting it"
                );
                // Materialize inherited attributes before replacing the source
                // page tree. Keep internal links among all the imported pages.
                edit_pages(&mut other, &[])?;
                other.renumber_objects_with(
                    pdf.max_id
                        .checked_add(1)
                        .ok_or_else(|| anyhow::anyhow!("PDF object limit"))?,
                );
                let pages = other.get_pages().into_values().collect::<Vec<_>>();
                ensure!(!pages.is_empty(), "No pages to insert");
                for &page in &pages {
                    other
                        .get_object_mut(page)?
                        .as_dict_mut()?
                        .set("Parent", root);
                }
                ids.splice(i + 1..i + 1, pages);
                pdf.max_id = other.max_id;
                pdf.objects.append(&mut other.objects);
            }
            Change::Rotate(_, angle) => {
                let page = pdf.get_object(id)?.as_dict()?;
                let old = if page.has(b"Rotate") {
                    page.get_deref(b"Rotate", pdf)?.as_i64()?
                } else {
                    0
                };
                pdf.get_object_mut(id)?
                    .as_dict_mut()?
                    .set("Rotate", (old.rem_euclid(360) + angle).rem_euclid(360));
            }
            Change::Remove(_) => {
                ensure!(ids.len() > 1, "Cannot remove the last page");
                ids.remove(i);
            }
            Change::Duplicate(_) => {
                let mut page = pdf.get_object(id)?.as_dict()?.clone();
                let copy = pdf.new_object_id();
                if page.has(b"Annots") {
                    let entries = page.get_deref(b"Annots", pdf)?.as_array()?.clone();
                    let mut copies = Vec::with_capacity(entries.len());
                    for entry in entries {
                        let mut annotation = pdf.dereference(&entry)?.1.as_dict()?.clone();
                        // A form field's widget belongs to one page, and
                        // replies and pop-ups belong to one annotation, so
                        // the copy leaves them out.
                        if annotation.get(b"Subtype").and_then(Object::as_name).ok()
                            == Some(b"Widget")
                            || [b"Popup".as_slice(), b"IRT", b"Parent"]
                                .iter()
                                .any(|key| annotation.has(key))
                            || annotation.get(b"Subtype").and_then(Object::as_name).ok()
                                == Some(b"Popup")
                        {
                            continue;
                        }
                        annotation.remove(b"NM");
                        annotation.remove(b"StructParent");
                        annotation.set("P", copy);
                        copies.push(Object::Reference(pdf.add_object(annotation)));
                    }
                    page.set("Annots", Object::Array(copies));
                }
                page.remove(b"StructParents");
                pdf.objects.insert(copy, Object::Dictionary(page));
                ids.insert(i + 1, copy);
            }
            Change::Blank(_) => {
                // Same size and turn as the page before it. Inherited values
                // are already on the leaf.
                let page = pdf.get_object(id)?.as_dict()?;
                let mut blank = lopdf::Dictionary::new();
                blank.set("Type", "Page");
                blank.set("Parent", root);
                blank.set("Resources", lopdf::Dictionary::new());
                for key in ["MediaBox", "CropBox", "Rotate", "UserUnit"] {
                    if let Ok(value) = page.get(key.as_bytes()) {
                        blank.set(key, value.clone());
                    }
                }
                let content = pdf.add_object(lopdf::Stream::new(lopdf::Dictionary::new(), vec![]));
                blank.set("Contents", content);
                ids.insert(i + 1, pdf.add_object(blank));
            }
            Change::Move(_, j) => {
                ensure!(j < ids.len(), "Missing destination");
                let page = ids.remove(i);
                ids.insert(j, page);
            }
            Change::Picture(_) => bail!("This edit is only available for pictures"),
        }
    }
    // Reader usage rights sign the file as it was. Any change breaks them,
    // and Adobe Reader then warns that extended features are gone.
    if !changes.is_empty() {
        let catalog = pdf.trailer.get(b"Root")?.as_reference()?;
        let perms = pdf.get_dictionary(catalog)?.get(b"Perms").ok().cloned();
        if let Some(perms) = perms {
            let mut perms = pdf.dereference(&perms)?.1.as_dict()?.clone();
            perms.remove(b"UR3");
            perms.remove(b"UR");
            let dict = pdf.get_object_mut(catalog)?.as_dict_mut()?;
            if perms.is_empty() {
                dict.remove(b"Perms");
            } else {
                dict.set("Perms", perms);
            }
        }
    }
    let pages = pdf.get_object_mut(root)?.as_dict_mut()?;
    pages.set("Count", ids.len() as i64);
    pages.set(
        "Kids",
        Object::Array(ids.into_iter().map(Object::Reference).collect()),
    );
    pdf.prune_objects();
    Ok(())
}
fn next_generation() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static NEXT: AtomicU64 = AtomicU64::new(1);
    NEXT.fetch_add(1, Ordering::Relaxed)
}

/// Why a PDF didn't open.
#[derive(Debug, PartialEq)]
pub enum OpenError {
    /// It needs a password, or the one given was wrong.
    Password,
    Damaged(String),
}
impl std::fmt::Display for OpenError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Password => write!(f, "This PDF is password protected"),
            Self::Damaged(e) => write!(f, "{e}"),
        }
    }
}
impl std::error::Error for OpenError {}

/// Formats the image crate writes, so edits to them can be saved.
pub fn writable(ext: &str) -> bool {
    matches!(
        ext,
        "jpg" | "jpeg" | "png" | "bmp" | "webp" | "tiff" | "tif" | "ico"
    )
}

impl<S: Surface> Picture<S> {
    // Tests open pictures that draw their own current page.
    #[allow(dead_code)]
    pub fn open(ext: &str, data: Arc<[u8]>) -> Result<Self> {
        Self::open_with(ext, data, false, "")
    }
    // A tab shows every page in a scrolling list and draws them itself.
    pub fn tab(ext: &str, data: Arc<[u8]>) -> Result<Self> {
        Self::open_with(ext, data, true, "")
    }
    // The password prompt calls this.
    #[allow(dead_code)]
    pub fn unlock(ext: &str, data: Arc<[u8]>, password: &str) -> Result<Self> {
        Self::open_with(ext, data, true, password)
    }
    fn open_with(ext: &str, data: Arc<[u8]>, lazy: bool, password: &str) -> Result<Self> {
        let document = if ext == "pdf" {
            let shared = Arc::new(Shared(data.clone()));
            let pdf = Pdf::new_with_password(shared, password).map_err(|e| match e {
                hayro::hayro_syntax::LoadPdfError::Decryption(
                    hayro::hayro_syntax::DecryptionError::PasswordProtected,
                ) => anyhow::Error::new(OpenError::Password),
                _ => anyhow::Error::new(OpenError::Damaged(
                    "The file is damaged or isn't a PDF".into(),
                )),
            })?;
            Some(Arc::new(pdf))
        } else {
            None
        };
        let count = document.as_ref().map_or(1, |p| p.pages().len());
        ensure!(count > 0, "This PDF has no pages");
        let mut source = None;
        let (image, dimensions) = if let Some(pdf) = &document {
            if lazy {
                (placeholder()?, size(pdf, 0)?)
            } else {
                render(pdf, 0)?
            }
        } else {
            match ext {
                "heic" | "heif" | "avif" => {
                    let photo = writan_services::remote::client::block(
                        writan_services::heic::decode_heic(data.to_vec()),
                    )
                    .map_err(anyhow::Error::msg)?;
                    let rgba = image::RgbaImage::from_raw(photo.width, photo.height, photo.rgba)
                        .ok_or_else(|| anyhow::anyhow!("Invalid HEIC dimensions"))?;
                    let dims = rgba.dimensions();
                    let rgba = Arc::new(rgba);
                    source = Some(rgba.clone());
                    (S::rgba((*rgba).clone())?, dims)
                }
                "svg" => (S::svg(data.to_vec()), svg_size(&data)),
                "emf" | "wmf" => {
                    let art = office_images_wasm::convert_metafile_bytes(&data)
                        .map_err(|_| anyhow::anyhow!("Invalid metafile"))?;
                    let dims = svg_size(&art.svg);
                    (S::svg(art.svg), dims)
                }
                _ => {
                    let dims = image::ImageReader::new(Cursor::new(&data[..]))
                        .with_guessed_format()?
                        .into_dimensions()
                        .ok();
                    match (S::encoded(ext, &data), dims) {
                        (Some(shown), Some(dims)) => (shown, dims),
                        _ => {
                            let rgba = decode(&data)?.into_rgba8();
                            let dims = rgba.dimensions();
                            (S::rgba(rgba)?, dims)
                        }
                    }
                }
            }
        };
        let warning = match (&document, ext) {
            (Some(pdf), _) if forms_signed(pdf) => {
                Some("Saving changes makes this PDF's digital signature invalid")
            }
            _ => None,
        };
        Ok(Self {
            has_form: document.as_deref().is_some_and(crate::forms::has_form),
            data,
            password: password.into(),
            image,
            dimensions,
            page: 0,
            count,
            document,
            lazy,
            touched: None,
            changes: vec![],
            undone: vec![],
            saved: vec![],
            shown: 0,
            kind: ext.into(),
            revision: 0,
            generation: next_generation(),
            outline: None,
            selection: None,
            texts: PageCache::default(),
            annots: PageCache::default(),
            forms: PageCache::default(),
            search: None,
            hits: Arc::new([]),
            hit: None,
            warning,
            source,
            view: Default::default(),
            extra: Default::default(),
        })
    }
    pub fn info(&self) -> (String, String) {
        let n = self.data.len();
        let size = if n > 1024 * 1024 {
            format!("{:.1} MB", n as f32 / 1048576.)
        } else if n > 1024 {
            format!("{} KB", n.div_ceil(1024))
        } else {
            format!("{n} B")
        };
        let version = self
            .data
            .windows(8)
            .take(1024)
            .find(|h| h.starts_with(b"%PDF-"))
            .and_then(|h| std::str::from_utf8(&h[5..8]).ok())
            .unwrap_or("—");
        (size, version.into())
    }
    /// Title, author and producer from the document information.
    pub fn metadata(&self) -> [Option<String>; 3] {
        let Some(pdf) = &self.document else {
            return [None, None, None];
        };
        let m = pdf.metadata();
        let text = |v: &Option<Box<[u8]>>| {
            v.as_ref()
                .and_then(|b| {
                    lopdf::decode_text_string(&lopdf::Object::string_literal(&b[..])).ok()
                })
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty() && s.len() < 512)
        };
        [text(&m.title), text(&m.author), text(&m.producer)]
    }
    pub fn pdf(&self) -> bool {
        self.document.is_some()
    }
    pub fn format(&self) -> &str {
        &self.kind
    }
    pub fn dirty(&self) -> bool {
        self.changes != self.saved
    }
    pub fn can_undo(&self) -> bool {
        !self.changes.is_empty()
    }
    pub fn can_redo(&self) -> bool {
        !self.undone.is_empty()
    }
    pub fn has_form(&self) -> bool {
        self.has_form
    }
    /// A note for the user about what saving does to this file.
    pub fn warning(&self) -> Option<&'static str> {
        self.warning
    }
    pub fn text(&self) -> Result<String> {
        let pdf = self
            .document
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Text extraction requires a PDF"))?;
        crate::convert::pdf_text(pdf)
    }
    pub fn image_pdf(&self) -> Result<Vec<u8>> {
        let image = self.raster()?;
        let mut png = Cursor::new(Vec::new());
        image.write_to(&mut png, image::ImageFormat::Png)?;
        let page = office_pdf::ImagePdfPageInput {
            media_key: "image".into(),
            mime: "image/png".into(),
            width_pt: f64::from(image.width()) * 0.75,
            height_pt: f64::from(image.height()) * 0.75,
            ocr_layer: None,
        };
        office_pdf::images_to_pdf(
            &[page],
            &[("image".into(), png.into_inner())].into(),
            &Default::default(),
        )
        .map_err(anyhow::Error::msg)
    }
    // The original pixels. Only a photo the system decoded (HEIC, AVIF)
    // keeps them; others decode their file again when undo needs them,
    // which holds one copy of the pixels instead of two.
    fn decoded(&self) -> Result<image::RgbaImage> {
        if let Some(source) = &self.source {
            return Ok((**source).clone());
        }
        match self.kind.as_str() {
            "svg" | "emf" | "wmf" => bail!("This picture is a drawing. Edit a PNG copy."),
            _ if self.pdf() => bail!("Select a picture"),
            _ => Ok(decode(&self.data)?.into_rgba8()),
        }
    }
    /// The picture with every edit made, as pixels: the ones shown, or the
    /// file decoded again with the edits replayed over it.
    pub fn raster(&self) -> Result<image::DynamicImage> {
        if self.shown == self.changes.len()
            && let Some(pixels) = self.image.pixels()
        {
            return Ok(image::DynamicImage::ImageRgba8(pixels));
        }
        self.replayed()
    }
    fn replayed(&self) -> Result<image::DynamicImage> {
        let mut image = self.decoded()?;
        for change in &self.changes {
            if let Change::Picture(e) = change {
                image = e.apply(image)?;
            }
        }
        Ok(image::DynamicImage::ImageRgba8(image))
    }
    /// The file's bytes with every committed edit made. A field or text box
    /// being typed in isn't in them until `flush` commits it (see `typing`).
    pub fn bytes(&self, ext: &str) -> Result<Vec<u8>> {
        // The document shown is the edited file itself, parsed.
        if let Some(pdf) = &self.document {
            return Ok(pdf.data().as_ref().to_vec());
        }
        if self.changes.is_empty() {
            return Ok(self.data.to_vec());
        }
        let format = image::ImageFormat::from_extension(ext)
            .filter(|_| writable(ext))
            .ok_or_else(|| anyhow::anyhow!("Save a PNG or JPEG copy to keep these edits"))?;
        crate::image_edit::encode(&self.raster()?.into_rgba8(), format)
    }
    // Replays every edit over the original file. Each edit is quick to replay;
    // loading and writing the file is what takes the time.
    fn edited(&self) -> Result<Vec<u8>> {
        if self.changes.is_empty() {
            return Ok(self.data.to_vec());
        }
        let (mut pdf, state) = load(&self.data, &self.password)?;
        edit_pages(&mut pdf, &self.changes)?;
        save(pdf, state, self.data.len())
    }
    /// The PDF to print: with every edit, and without the password it was
    /// opened with, so the system viewer prints it without asking again.
    pub fn print_bytes(&self) -> Result<Vec<u8>> {
        // A file lopdf can't read prints as it is, and the viewer asks.
        if self.password.is_empty() {
            return self.bytes("pdf");
        }
        let Ok((mut pdf, _)) = load(&self.data, &self.password) else {
            return self.bytes("pdf");
        };
        edit_pages(&mut pdf, &self.changes)?;
        save(pdf, None, self.data.len())
    }
    // Replay edits from the original bytes, even across save. This preserves
    // undo and avoids encoding an already re-encoded JPEG a second time.
    pub fn mark_saved(&mut self) {
        self.saved.clone_from(&self.changes)
    }
    pub fn document(&self) -> Option<Arc<Pdf>> {
        self.document.clone()
    }
    // The page's size in points as shown, after rotation and cropping.
    pub fn page_size(&self, i: usize) -> Option<(f32, f32)> {
        let (w, h) = self.document.as_ref()?.pages().get(i)?.render_dimensions();
        (w.is_finite() && h.is_finite() && w > 0. && h > 0.).then_some((w, h))
    }
    fn matrix(&self, page: usize) -> Result<[f64; 6]> {
        let pdf = self
            .document
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Not a PDF"))?;
        let p = pdf
            .pages()
            .get(page)
            .ok_or_else(|| anyhow::anyhow!("Missing PDF page"))?;
        Ok(p.initial_transform(true).as_coeffs())
    }
    // The current page as a picture for text recognition. A tab doesn't keep
    // one, so draw it at twice its size in points.
    pub fn page_picture(&self, page: usize) -> Result<S>
    where
        S: Clone,
    {
        match &self.document {
            Some(pdf) => Ok(scaled(pdf, page.min(self.count - 1), 4096.)?.0),
            None => Ok(self.image.clone()),
        }
    }
    /// A page's text and glyph boxes, read once and kept for a while.
    pub fn page_text(&mut self, page: usize) -> Option<&PageText> {
        let pdf = self.document.clone()?;
        if page >= self.count {
            return None;
        }
        let ocr = &self.extra.ocr;
        Some(
            self.texts
                .get_or(page, || crate::pdf_ocr::page_text(&pdf, page, ocr)),
        )
    }
    /// Annotations the pointer tool can pick on a page.
    pub fn annotations(&mut self, page: usize) -> Arc<[Existing]> {
        let Some(pdf) = self.document.clone() else {
            return Arc::new([]);
        };
        self.annots
            .get_or(page, || annotation::existing(&pdf, page).into())
            .clone()
    }
    /// The fields on a page that can be filled.
    pub fn fields(&mut self, page: usize) -> Arc<[Field]> {
        let Some(pdf) = self.document.clone() else {
            return Arc::new([]);
        };
        if !self.has_form {
            return Arc::new([]);
        }
        self.forms
            .get_or(page, || crate::forms::visible(&pdf, page).into())
            .clone()
    }
    /// Every fillable field, page by page, for counting and Next empty.
    pub fn all_fields(&mut self) -> Vec<(usize, Field)> {
        if !self.has_form {
            return vec![];
        }
        let mut all = vec![];
        for page in 0..self.count {
            all.extend(self.fields(page).iter().cloned().map(|f| (page, f)));
        }
        all
    }
    pub fn go(&mut self, i: usize) -> Result<()> {
        if let Some(pdf) = &self.document {
            let page = i.min(self.count - 1);
            if self.lazy {
                self.dimensions = size(pdf, page)?;
            } else {
                (self.image, self.dimensions) = render(pdf, page)?;
            }
            self.page = page;
        }
        Ok(())
    }
    /// A copy whose annotations and form fields are part of the pages, so
    /// they can't be changed. It keeps the file's encryption.
    pub fn flattened(&self) -> Result<Vec<u8>> {
        ensure!(self.pdf(), "Select a PDF");
        let (mut pdf, state) = load(&self.data, &self.password)?;
        edit_pages(&mut pdf, &self.changes)?;
        crate::flatten::flatten(&mut pdf)?;
        save(pdf, state, self.data.len())
    }
    /// A copy of one page with its annotations and form values.
    pub fn extract(&self, page: usize) -> Result<Vec<u8>> {
        ensure!(self.pdf(), "Select a PDF");
        let (mut pdf, state) = load(&self.data, &self.password)?;
        edit_pages(&mut pdf, &self.changes)?;
        let others = (1..=self.count as u32)
            .filter(|p| *p != page as u32 + 1)
            .collect::<Vec<_>>();
        pdf.delete_pages(&others);
        pdf.prune_objects();
        save(pdf, state, self.data.len())
    }
    pub fn annotate(&mut self, page: usize, kind: Kind) -> Result<()> {
        let new = New {
            kind,
            matrix: self.matrix(page)?,
            name: annotation::unique_name(),
            date: annotation::pdf_date(),
        };
        self.commit(Change::Annotate(page, Arc::new(new)))
    }
    /// Several marks made at once, as a highlight across pages, with one
    /// reload of the document. Each is its own step to undo.
    pub fn annotate_all(&mut self, marks: Vec<(usize, Kind)>) -> Result<()> {
        let mut changes = Vec::with_capacity(marks.len());
        for (page, kind) in marks {
            let new = New {
                kind,
                matrix: self.matrix(page)?,
                name: annotation::unique_name(),
                date: annotation::pdf_date(),
            };
            changes.push(Change::Annotate(page, Arc::new(new)));
        }
        let Some(first) = changes.first() else {
            return Ok(());
        };
        let touched = first.touches();
        let touched = touched.filter(|t| changes.iter().all(|c| c.touches() == Some(*t)));
        let before = self.changes.len();
        self.changes.extend(changes);
        self.touched = touched;
        if let Err(e) = self.refresh() {
            self.changes.truncate(before);
            return Err(e);
        }
        self.undone.clear();
        Ok(())
    }
    pub fn transform(
        &mut self,
        page: usize,
        target: AnnotRef,
        from: annotation::Rect,
        to: annotation::Rect,
    ) -> Result<()> {
        let t = annotation::Transform {
            target,
            from,
            to,
            matrix: self.matrix(page)?,
        };
        self.commit(Change::Transform(page, Arc::new(t)))
    }
    pub fn unannotate(&mut self, page: usize, target: AnnotRef) -> Result<()> {
        self.commit(Change::Unannotate(page, target))
    }
    pub fn fill(&mut self, page: usize, edit: Edit) -> Result<()> {
        self.commit(Change::Fill(page, Arc::new(edit)))
    }
    pub fn edit_picture(&mut self, edit: ImageEdit) -> Result<()> {
        ensure!(!self.pdf(), "Select a picture");
        self.commit(Change::Picture(Arc::new(edit)))
    }
    pub fn insert_pdf(&mut self, data: Arc<[u8]>) -> Result<()> {
        ensure!(self.pdf(), "Open a PDF to insert pages");
        let page = self.page;
        self.page += 1;
        if let Err(error) = self.commit(Change::Insert(page, data)) {
            self.page = page;
            return Err(error);
        }
        Ok(())
    }
    /// Moves a page to another place, as a drag in the page list does.
    pub fn move_page(&mut self, from: usize, to: usize) -> Result<()> {
        ensure!(
            self.pdf() && from < self.count && to < self.count,
            "Missing page"
        );
        if from == to {
            return Ok(());
        }
        let page = self.page;
        self.page = to;
        if let Err(e) = self.commit(Change::Move(from, to)) {
            self.page = page;
            return Err(e);
        }
        Ok(())
    }
    fn commit(&mut self, change: Change) -> Result<()> {
        self.touched = change.touches();
        self.changes.push(change);
        if let Err(e) = self.refresh() {
            self.changes.pop();
            return Err(e);
        }
        self.undone.clear();
        Ok(())
    }
    // Menus and buttons name commands. Unknown names are errors.
    pub fn command(&mut self, cmd: &str) -> Result<()> {
        let action = Action::parse(cmd)
            .ok_or_else(|| anyhow::anyhow!("Action unavailable for this file"))?;
        self.act(action)
    }
    /// Acts on the current page.
    pub fn act(&mut self, action: Action) -> Result<()> {
        self.act_on(self.page, action)
    }
    pub fn act_on(&mut self, page: usize, action: Action) -> Result<()> {
        if let Action::Outline(show) = action {
            if let Some(doc) = &self.document {
                self.outline = show.then(|| crate::outline::read(doc));
            }
            return Ok(());
        }
        let old = (self.changes.clone(), self.undone.clone(), self.page);
        match action {
            Action::Previous => return self.go(self.page.saturating_sub(1)),
            Action::Next => return self.go(self.page + 1),
            Action::Undo => {
                let Some(a) = self.changes.pop() else {
                    return Ok(());
                };
                self.page = a.page(false);
                self.touched = a.touches();
                self.undone.push(a)
            }
            Action::Redo => {
                let Some(a) = self.undone.pop() else {
                    return Ok(());
                };
                self.page = a.page(true);
                self.touched = a.touches();
                self.changes.push(a)
            }
            _ => {
                let pdf = self.pdf();
                let change = match action {
                    Action::Rotate(angle) if pdf => Change::Rotate(page, angle),
                    Action::Rotate(angle) => {
                        Change::Picture(Arc::new(ImageEdit::Rotate(angle > 0)))
                    }
                    Action::Duplicate if pdf => Change::Duplicate(page),
                    Action::InsertBlank if pdf => Change::Blank(page),
                    Action::MoveUp if pdf && page > 0 => Change::Move(page, page - 1),
                    Action::MoveDown if pdf && page + 1 < self.count => {
                        Change::Move(page, page + 1)
                    }
                    Action::Flip(horizontal) if !pdf => {
                        Change::Picture(Arc::new(ImageEdit::Flip(horizontal)))
                    }
                    Action::DeletePage if pdf && self.count > 1 => Change::Remove(page),
                    _ => bail!("Action unavailable for this file"),
                };
                self.page = change.page(true);
                self.touched = change.touches();
                self.changes.push(change);
                self.undone.clear()
            }
        }
        if let Err(e) = self.refresh() {
            (self.changes, self.undone, self.page) = old;
            let _ = self.refresh();
            return Err(e);
        }
        Ok(())
    }
    fn refresh(&mut self) -> Result<()> {
        if self.pdf() {
            let bytes = self.edited()?;
            let doc = Pdf::new_with_password(bytes, &self.password)
                .map_err(|e| anyhow::anyhow!("{e}"))?;
            let count = doc.pages().len();
            ensure!(count > 0, "No pages left");
            let page = self.page.min(count - 1);
            if self.lazy {
                self.dimensions = size(&doc, page)?;
            } else {
                (self.image, self.dimensions) = render(&doc, page)?;
            }
            self.search = None;
            self.texts.clear();
            self.annots.clear();
            self.forms.clear();
            self.clear_hits();
            // Page edits move text, so an old selection would point elsewhere.
            if self.touched.is_none() {
                self.selection = None;
            }
            if self.outline.is_some() {
                self.outline = Some(crate::outline::read(&doc));
            }
            self.count = count;
            self.page = page;
            self.document = Some(Arc::new(doc));
        } else {
            self.rebuild()?;
        }
        self.shown = self.changes.len();
        self.revision = self.revision.wrapping_add(1);
        self.generation = next_generation();
        Ok(())
    }
    // Pictures: replay the edits over the original pixels and show the result.
    fn rebuild(&mut self) -> Result<()> {
        ensure!(
            self.changes.iter().all(|c| matches!(c, Change::Picture(_))),
            "This edit is only available for PDFs"
        );
        if self.changes.is_empty()
            && let Some(shown) = S::encoded(&self.kind, &self.data)
        {
            self.image = shown;
            self.dimensions = self.decoded_size()?;
            return Ok(());
        }
        // One edit more than the picture shown: draw it over those pixels.
        // Decoding a 12-megapixel JPEG takes about 200 ms, a stroke 2 ms.
        let next = match self.changes.last() {
            Some(Change::Picture(e)) if self.shown + 1 == self.changes.len() => self
                .image
                .pixels()
                .map(|shown| e.apply(shown))
                .transpose()?,
            _ => None,
        };
        let image = match next {
            Some(image) => image,
            None => self.replayed()?.into_rgba8(),
        };
        self.dimensions = image.dimensions();
        self.image = S::rgba(image)?;
        Ok(())
    }
    fn decoded_size(&self) -> Result<(u32, u32)> {
        if let Some(source) = &self.source {
            return Ok(source.dimensions());
        }
        Ok(image::ImageReader::new(Cursor::new(&self.data[..]))
            .with_guessed_format()?
            .into_dimensions()?)
    }
    /// The picture with its crops and turns but none of its marks, so a
    /// highlighter over a word doesn't hide it from text recognition.
    pub fn plain_picture(&mut self) -> Result<image::RgbaImage> {
        let mut work = self.decoded()?;
        for change in &self.changes {
            if let Change::Picture(e) = change
                && e.moves()
            {
                work = e.apply(work)?;
            }
        }
        Ok(work)
    }
    /// Changes whenever a crop or turn moves the picture's words.
    pub fn geometry(&self) -> String {
        self.changes
            .iter()
            .filter_map(|c| match c {
                Change::Picture(e) if e.moves() => Some(format!("{e:?}")),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join(";")
    }
}

fn forms_signed(pdf: &Pdf) -> bool {
    use hayro::hayro_syntax::object::{Array, Dict, Object as PdfObject};
    let xref = pdf.xref();
    let Some(catalog) = xref.get::<Dict>(xref.root_id()) else {
        return false;
    };
    // A certification signature. Usage rights (UR3) only unlock Reader
    // features, and saving drops them (see `edit_pages`).
    if catalog
        .get::<Dict>(b"Perms")
        .is_some_and(|p| p.contains_key(b"DocMDP"))
    {
        return true;
    }
    let Some(form) = catalog.get::<Dict>(b"AcroForm") else {
        return false;
    };
    let Some(fields) = form.get::<Array>(b"Fields") else {
        return false;
    };
    // Signature values at the top of the field tree, or one level down.
    let signed = |d: &Dict| {
        d.get::<Dict>(b"V")
            .is_some_and(|v| v.contains_key(b"ByteRange") && v.contains_key(b"Contents"))
    };
    fields.iter::<PdfObject>().take(5000).any(|f| match f {
        PdfObject::Dict(d) => {
            signed(&d)
                || d.get::<Array>(b"Kids").is_some_and(|kids| {
                    kids.iter::<PdfObject>()
                        .take(500)
                        .any(|k| matches!(k, PdfObject::Dict(k) if signed(&k)))
                })
        }
        _ => false,
    })
}

pub fn decode(bytes: &[u8]) -> Result<image::DynamicImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(512 * 1024 * 1024);
    reader.limits(limits);
    Ok(reader.decode()?)
}
// The width and height an SVG asks for, or a 4:3 default.
fn svg_size(data: &[u8]) -> (u32, u32) {
    let head = String::from_utf8_lossy(&data[..data.len().min(4096)]);
    let attr = |name: &str| -> Option<f32> {
        let at = head.find(&format!(" {name}=\""))? + name.len() + 3;
        let rest = &head[at..];
        let value = &rest[..rest.find('"')?];
        value.trim_end_matches("px").parse::<f32>().ok()
    };
    match (attr("width"), attr("height")) {
        (Some(w), Some(h)) if w >= 1. && h >= 1. && w < 20000. && h < 20000. => {
            (w as u32, h as u32)
        }
        _ => (800, 600),
    }
}
type Bitmap<S> = (S, (u32, u32));
fn render<S: Surface>(pdf: &Pdf, i: usize) -> Result<Bitmap<S>> {
    scaled(pdf, i, 3072.)
}
fn placeholder<S: Surface>() -> Result<S> {
    S::page(hayro::vello_cpu::Pixmap::new(1, 1))
}
fn size(pdf: &Pdf, i: usize) -> Result<(u32, u32)> {
    let (w, h) = pdf
        .pages()
        .get(i)
        .ok_or_else(|| anyhow::anyhow!("Invalid PDF page"))?
        .render_dimensions();
    ensure!(
        w.is_finite() && h.is_finite() && w > 0. && h > 0.,
        "Invalid PDF page"
    );
    Ok((w as u32, h as u32))
}
fn scaled<S: Surface>(pdf: &Pdf, i: usize, max: f32) -> Result<Bitmap<S>> {
    let (w, h) = pdf.pages()[i].render_dimensions();
    let pixmap = pixmap(pdf, i, (max / w.max(h)).min(1.75) * w)?;
    Ok((S::page(pixmap)?, size(pdf, i)?))
}
// Draw a page on white at a width in pixels.
pub fn pixmap(pdf: &Pdf, i: usize, width: f32) -> Result<hayro::vello_cpu::Pixmap> {
    let p = pdf
        .pages()
        .get(i)
        .ok_or_else(|| anyhow::anyhow!("Invalid PDF page"))?;
    let (w, h) = p.render_dimensions();
    ensure!(
        w.is_finite() && h.is_finite() && w > 0. && h > 0.,
        "Invalid PDF page"
    );
    let scale = width / w;
    ensure!(
        scale > 0. && w * scale <= 16384. && h * scale <= 16384.,
        "This page is too large to show"
    );
    let settings = hayro::PixmapSettings {
        x_scale: scale,
        y_scale: scale,
        bg_color: hayro::vello_cpu::color::palette::css::WHITE,
    };
    Ok(hayro::render(
        p,
        &hayro::RenderCache::new(),
        &Default::default(),
        &Default::default(),
        &settings,
    ))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::annotation::Kind;
    use crate::pdf_selection::Spot;
    impl Surface for Vec<u8> {
        fn png(data: Vec<u8>) -> Self {
            data
        }
        fn svg(data: Vec<u8>) -> Self {
            data
        }
        fn pixels(&self) -> Option<image::RgbaImage> {
            decode(self).ok().map(|i| i.into_rgba8())
        }
    }
    fn png(im: image::RgbImage) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(im)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }
    pub fn word_pdf(pages: &[&str]) -> Arc<[u8]> {
        let mut word = crate::Tab::blank();
        for (i, text) in pages.iter().enumerate() {
            if i > 0 {
                word.doc.page_break();
            }
            word.doc.insert_text(text);
        }
        word.pdf(&mut office_engine::measure::FixedMeasurer::default())
            .unwrap()
            .into()
    }
    #[test]
    fn image_history_across_save() -> Result<()> {
        let mut im = image::RgbImage::new(3, 2);
        im.put_pixel(0, 0, image::Rgb([255, 0, 0]));
        let bytes = png(im);
        let mut p = Picture::<Vec<u8>>::open("png", bytes.clone().into())?;
        p.command("Rotate right")?;
        assert_eq!(p.dimensions, (2, 3));
        assert_eq!(decode(&p.bytes("png")?)?.to_rgb8().get_pixel(1, 0)[0], 255);
        p.mark_saved();
        assert!(!p.dirty());
        p.command("Undo")?;
        assert!(p.dirty());
        assert_eq!(p.bytes("png")?, bytes);
        p.command("Redo")?;
        assert!(!p.dirty());
        p.command("Flip horizontal")?;
        assert_eq!(decode(&p.bytes("png")?)?.to_rgb8().get_pixel(0, 0)[0], 255);
        // A read-only format keeps its edits only in a copy.
        assert!(p.bytes("gif").is_err());
        Ok(())
    }

    #[test]
    fn marks_survive_rotation_and_flattening() -> Result<()> {
        let mut p = Picture::<Vec<u8>>::open("pdf", word_pdf(&["Underneath"]))?;
        p.command("Rotate right")?;
        p.annotate(
            0,
            Kind::Text {
                text: "Café".into(),
                rect: [100., 100., 160., 118.],
                size: 12.,
                color: 0,
            },
        )?;
        let text_only = p.image.clone();
        let mut logo = image::RgbaImage::new(40, 20);
        for (x, _, pixel) in logo.enumerate_pixels_mut() {
            if x < 20 {
                *pixel = image::Rgba([255, 0, 0, 255])
            }
        }
        let mut encoded = Cursor::new(vec![]);
        logo.write_to(&mut encoded, image::ImageFormat::Png)?;
        let picture = Arc::new(annotation::Picture::decode(&encoded.into_inner())?);
        p.annotate(
            0,
            Kind::Picture {
                rect: [100., 200., 180., 240.],
                picture,
            },
        )?;
        p.command("Undo")?;
        assert_eq!(p.image, text_only);
        p.command("Redo")?;
        let bytes = p.bytes("pdf")?;
        let flat = crate::flatten::copy(&bytes)?;
        for doc in [bytes, flat] {
            let saved = Picture::<Vec<u8>>::open("pdf", doc.into())?;
            let pixels = decode(&saved.image)?.into_rgb8();
            let at = |x: f32, y: f32| pixels.get_pixel((x * 1.75) as u32, (y * 1.75) as u32).0;
            assert_eq!(at(115., 220.), [255, 0, 0]);
            assert_eq!(at(165., 220.), [255, 255, 255]);
            assert!((100..118).any(|y| (100..145).any(|x| at(x as f32, y as f32)[0] < 100)));
        }
        Ok(())
    }

    #[test]
    fn insert_pdf_between_pages_undo_and_reopen() -> Result<()> {
        let mut p = Picture::<Vec<u8>>::open("pdf", word_pdf(&["One", "Four"]))?;
        assert!(p.insert_pdf(b"invalid".as_slice().into()).is_err());
        assert!(!p.dirty());
        assert_eq!(p.page, 0);
        p.insert_pdf(word_pdf(&["Two", "Three"]))?;
        assert_eq!((p.page, p.count), (1, 4));
        p.command("Undo")?;
        assert_eq!((p.page, p.count), (0, 2));
        p.command("Redo")?;
        assert_eq!((p.page, p.count), (1, 4));
        let saved = Picture::<Vec<u8>>::open("pdf", p.bytes("pdf")?.into())?;
        assert_eq!(
            saved.text()?.split_whitespace().collect::<Vec<_>>(),
            ["One", "Two", "Three", "Four"]
        );
        // A drag moves a page past its neighbours, as on main.
        p.move_page(0, 3)?;
        let moved = Picture::<Vec<u8>>::open("pdf", p.bytes("pdf")?.into())?;
        assert_eq!(
            moved.text()?.split_whitespace().collect::<Vec<_>>(),
            ["Two", "Three", "Four", "One"]
        );
        assert_eq!(p.page, 3);
        p.command("Undo")?;
        assert_eq!(p.page, 0);
        Ok(())
    }

    #[test]
    fn pdf_page_edits_round_trip() -> Result<()> {
        let mut p = Picture::<Vec<u8>>::open("pdf", word_pdf(&["First", "Second"]))?;
        assert_eq!(p.count, 2);
        assert_eq!(p.text()?.trim(), "First\n\nSecond");
        let (w, h) = p.dimensions;
        p.command("Rotate right")?;
        assert_eq!(p.dimensions, (h, w));
        let before = p.image.clone();
        p.annotate(
            0,
            Kind::Ink {
                strokes: vec![vec![[40., 56.], [180., 123.]]],
                color: 0xE5484D,
                width: 2.,
            },
        )?;
        assert_ne!(blake3::hash(&before), blake3::hash(&p.image));
        let annotated = p.bytes("pdf")?;
        let flat = crate::flatten::copy(&annotated)?;
        let copy = Picture::<Vec<u8>>::open("pdf", flat.clone().into())?;
        assert_eq!(p.image, copy.image);
        assert_eq!(copy.text()?.trim(), "First\n\nSecond");
        let flat = lopdf::Document::load_mem(&flat)?;
        assert!(flat.get_page_annotations(flat.get_pages()[&1])?.is_empty());
        let reopened = Picture::<Vec<u8>>::open("pdf", annotated.into())?;
        assert_eq!(reopened.image, p.image);
        let extracted = lopdf::Document::load_mem(&p.extract(0)?)?;
        assert_eq!(extracted.get_pages().len(), 1);
        assert_eq!(
            extracted
                .get_page_annotations(extracted.get_pages()[&1])?
                .len(),
            1
        );
        p.command("Duplicate")?;
        assert_eq!(p.image, reopened.image);
        assert_eq!(p.text()?.trim(), "First\n\nFirst\n\nSecond");
        let cloned = lopdf::Document::load_mem(&p.bytes("pdf")?)?;
        let ids = cloned.get_pages();
        for page in [1, 2] {
            let id = ids[&page];
            let annotations = cloned.get_page_annotations(id)?;
            assert_eq!(annotations.len(), 1);
            assert_eq!(annotations[0].get(b"P")?.as_reference()?, id);
        }
        p.command("Undo")?;
        p.command("Undo")?;
        assert_eq!(p.image, before);
        p.command("Redo")?;
        p.command("Undo")?;
        p.command("Duplicate")?;
        assert_eq!((p.count, p.page), (3, 1));
        p.command("Move down")?;
        assert_eq!(p.page, 2);
        p.command("Previous")?;
        assert_eq!(p.dimensions, (w, h));
        p.command("Undo")?;
        p.command("Undo")?;
        assert_eq!(p.count, 2);
        p.command("Next")?;
        p.command("Delete page")?;
        assert_eq!((p.page, p.count), (0, 1));
        assert!(p.command("Delete page").is_err());
        let saved = p.bytes("pdf")?;
        let reopened = Picture::<Vec<u8>>::open("pdf", saved.into())?;
        assert_eq!(reopened.dimensions, (h, w));
        assert_eq!(reopened.count, 1);
        p.command("Undo")?;
        assert_eq!(p.count, 2);
        p.command("Redo")?;
        assert_eq!(p.count, 1);
        Ok(())
    }

    #[test]
    fn annotations_move_resize_and_delete() -> Result<()> {
        let mut p = Picture::<Vec<u8>>::open("pdf", word_pdf(&["Marks"]))?;
        let blank = p.image.clone();
        p.annotate(
            0,
            Kind::Mark {
                rect: [100., 100., 114., 114.],
                check: true,
                color: 0,
            },
        )?;
        let found = p.annotations(0);
        assert_eq!(found.len(), 1);
        let mark = found[0].clone();
        assert!((mark.rect[0] - 100.).abs() < 0.01 && (mark.rect[3] - 114.).abs() < 0.01);
        assert!(mark.hit([105., 105.]) && !mark.hit([50., 50.]));
        p.transform(0, mark.target, mark.rect, [200., 300., 228., 328.])?;
        let moved = p.annotations(0)[0].clone();
        assert!((moved.rect[0] - 200.).abs() < 0.01 && (moved.rect[2] - 228.).abs() < 0.01);
        // The mark draws where it was moved, at its new size.
        let pixels = decode(&p.image)?.into_rgb8();
        let dark = |x0: f32, y0: f32, x1: f32, y1: f32| {
            (y0 as u32..y1 as u32).any(|y| {
                (x0 as u32..x1 as u32).any(|x| {
                    pixels
                        .get_pixel((x as f32 * 1.75) as u32, (y as f32 * 1.75) as u32)
                        .0[0]
                        < 100
                })
            })
        };
        assert!(dark(200., 300., 228., 328.), "new place");
        assert!(!dark(100., 100., 114., 114.), "old place");
        p.unannotate(0, moved.target)?;
        assert!(p.annotations(0).is_empty());
        assert_eq!(p.image, blank);
        p.command("Undo")?;
        assert_eq!(p.annotations(0).len(), 1);
        Ok(())
    }

    #[test]
    fn highlights_cover_selected_text_across_pages() -> Result<()> {
        let mut p = Picture::<Vec<u8>>::open("pdf", word_pdf(&["Alpha beta", "Gamma delta"]))?;
        p.select_at(0, [0., 0.], 1, false);
        let last = p.page_text(1).unwrap().text.len();
        p.selection.as_mut().unwrap().focus = Spot {
            page: 1,
            offset: last,
        };
        assert_eq!(p.copied().as_deref(), Some("Alpha beta\n\nGamma delta"));
        let boxes = p.selected_boxes();
        assert_eq!(boxes.len(), 2);
        for (page, boxes) in boxes {
            p.annotate(
                page,
                Kind::Highlight {
                    boxes,
                    color: annotation::HIGHLIGHT_COLORS[0],
                },
            )?;
        }
        assert_eq!(p.annotations(0)[0].grip, annotation::Grip::Markup);
        assert_eq!(p.annotations(1).len(), 1);
        let saved = lopdf::Document::load_mem(&p.bytes("pdf")?)?;
        let annots = saved.get_page_annotations(saved.get_pages()[&2])?;
        assert_eq!(annots[0].get(b"Subtype")?.as_name()?, b"Highlight");
        assert_eq!(annots[0].get(b"QuadPoints")?.as_array()?.len() % 8, 0);
        Ok(())
    }

    #[test]
    fn find_selects_matches_and_draws_their_boxes() -> Result<()> {
        let mut p = Picture::<Vec<u8>>::tab("pdf", word_pdf(&["needle one", "two needle needle"]))?;
        assert_eq!(p.find("NEEDLE"), 3);
        p.show_hit(1)?;
        assert_eq!(p.page, 1);
        assert_eq!(p.copied().as_deref(), Some("needle"));
        let boxes = p.hit_boxes(1);
        assert_eq!(boxes.len(), 2);
        assert_eq!(boxes.iter().filter(|b| b.1).count(), 1);
        assert_eq!(p.find("absent"), 0);
        Ok(())
    }

    #[test]
    fn broken_cross_reference_tables_are_rebuilt_for_editing() -> Result<()> {
        let good = word_pdf(&["Repaired"]).to_vec();
        // Point startxref past the end, as a truncated download does.
        let at = good.windows(9).rposition(|w| w == b"startxref").unwrap();
        let mut broken = good[..at].to_vec();
        broken.extend_from_slice(b"startxref\n99999999\n%%EOF\n");
        assert!(lopdf::Document::load_mem(&broken).is_err());
        let mut p = Picture::<Vec<u8>>::open("pdf", broken.into())?;
        p.annotate(
            0,
            Kind::Mark {
                rect: [50., 50., 64., 64.],
                check: true,
                color: 0,
            },
        )?;
        let saved = lopdf::Document::load_mem(&p.bytes("pdf")?)?;
        assert_eq!(saved.get_page_annotations(saved.get_pages()[&1])?.len(), 1);
        assert!(saved.extract_text(&[1])?.contains("Repaired"));
        Ok(())
    }

    #[test]
    fn encrypted_pdfs_open_with_their_password_and_stay_encrypted() -> Result<()> {
        let bytes = include_bytes!("../../../tests/stress/corpus/files/irs-fw9-password.pdf");
        let locked = Picture::<Vec<u8>>::tab("pdf", bytes.as_slice().into());
        let error = locked.err().unwrap();
        assert_eq!(
            error.downcast_ref::<OpenError>(),
            Some(&OpenError::Password)
        );
        assert!(Picture::<Vec<u8>>::unlock("pdf", bytes.as_slice().into(), "wrong").is_err());
        let mut p = Picture::<Vec<u8>>::unlock("pdf", bytes.as_slice().into(), "corpus")?;
        assert!(p.count > 0);
        assert!(!p.text()?.trim().is_empty());
        p.annotate(
            0,
            Kind::Mark {
                rect: [50., 50., 64., 64.],
                check: false,
                color: 0,
            },
        )?;
        let saved = p.bytes("pdf")?;
        assert!(Picture::<Vec<u8>>::tab("pdf", saved.clone().into()).is_err());
        let again = Picture::<Vec<u8>>::unlock("pdf", saved.into(), "corpus")?;
        assert_eq!(again.count, p.count);
        // Printing hands the viewer a copy that opens without the password.
        let printed = Picture::<Vec<u8>>::tab("pdf", p.print_bytes()?.into())?;
        assert_eq!(printed.count, p.count);
        Ok(())
    }
}
