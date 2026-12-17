use crate::annotation::{Ink, Mark, Placement, Tool};
use anyhow::{Result, bail, ensure};

use hayro::hayro_syntax::Pdf;
use std::{io::Cursor, sync::Arc};

pub trait Surface: Sized {
    fn page(pixmap: hayro::vello_cpu::Pixmap) -> Result<Self> {
        Ok(Self::png(pixmap.into_png()?))
    }
    fn png(data: Vec<u8>) -> Self;
    fn svg(data: Vec<u8>) -> Self;
}
pub struct Picture<S> {
    data: Arc<[u8]>,
    pub image: S,
    pub page: usize,
    pub count: usize,
    pub dimensions: (u32, u32),
    document: Option<Pdf>,
    changes: Vec<Change>,
    undone: Vec<Change>,
    saved: Vec<Change>,
    kind: String,
    pub revision: u64,
    pub generation: u64,
    pub outline: Option<Vec<crate::outline::Bookmark>>,
    pub tool: Tool,
    pub pending: Option<Mark>,
    pub selection: Option<crate::pdf_selection::Selection>,
    pub fields: Vec<crate::forms::Field>,
    pub stroke: Vec<[f32; 2]>,
}
#[derive(Clone, PartialEq)]
enum Change {
    Rotate(usize, i64),
    Duplicate(usize),
    Insert(usize, Arc<[u8]>),
    Move(usize, usize),
    Remove(usize),
    Flip(bool),
    Ink(usize, Arc<Ink>),
    Place(usize, Arc<Placement>),
    Fill(usize, Arc<crate::forms::Edit>),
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
            Self::Duplicate(i) | Self::Insert(i, _) => i + usize::from(forward),
            Self::Place(i, _)
            | Self::Fill(i, _)
            | Self::Ink(i, _)
            | Self::Rotate(i, _)
            | Self::Remove(i) => i,
            Self::Flip(_) => 0,
        }
    }
}

// Inherited values depend on the page tree. Materialize them on the leaves
// before rearranging pages, retaining page IDs for links and bookmarks.
fn edit_pages(pdf: &mut lopdf::Document, changes: &[Change]) -> Result<()> {
    use lopdf::Object;
    crate::forms::check_editable(pdf)?;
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
            Change::Place(_, ref mark) => mark.attach(pdf, id)?,
            Change::Ink(_, ref ink) => ink.attach(pdf, id)?,
            Change::Insert(_, ref data) => {
                let mut other = lopdf::Document::load_mem(data)?;
                ensure!(
                    !other.catalog()?.has(b"AcroForm"),
                    "Save a flattened copy before inserting a form"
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
                        // Never duplicate a form field or attach replies and
                        // popups to a different page's annotation chain.
                        ensure!(
                            annotation.get(b"Subtype")?.as_name()? != b"Widget"
                                && ![b"Popup".as_slice(), b"IRT", b"Parent", b"StructParent"]
                                    .iter()
                                    .any(|key| annotation.has(key)),
                            "This page contains form fields or connected annotations"
                        );
                        annotation.remove(b"NM");
                        annotation.set("P", copy);
                        copies.push(Object::Reference(pdf.add_object(annotation)));
                    }
                    page.set("Annots", Object::Array(copies));
                }
                pdf.objects.insert(copy, Object::Dictionary(page));
                ids.insert(i + 1, copy);
            }
            Change::Move(_, j) => {
                ensure!(j < ids.len(), "Missing destination");
                ids.swap(i, j)
            }
            Change::Flip(_) => bail!("Flip is only available for pictures"),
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
impl<S: Surface> Picture<S> {
    pub fn open(ext: &str, data: Arc<[u8]>) -> Result<Self> {
        let document = if ext == "pdf" {
            Some(Pdf::new(data.to_vec()).map_err(|e| anyhow::anyhow!("PDF: {e:?}"))?)
        } else {
            None
        };
        let count = document.as_ref().map_or(1, |p| p.pages().len());
        ensure!(count > 0, "Empty PDF");
        let (image, dimensions) = if let Some(pdf) = &document {
            render(pdf, 0)?
        } else {
            match ext {
                "heic" | "heif" => {
                    let photo = writan_services::remote::client::block(
                        writan_services::heic::decode_heic(data.to_vec()),
                    )
                    .map_err(anyhow::Error::msg)?;
                    let rgba = image::RgbaImage::from_raw(photo.width, photo.height, photo.rgba)
                        .ok_or_else(|| anyhow::anyhow!("Invalid HEIC dimensions"))?;
                    bitmap(&rgba.into())?
                }
                "svg" => (S::svg(data.to_vec()), (800, 600)),
                "emf" | "wmf" => {
                    let art = office_images_wasm::convert_metafile_bytes(&data)
                        .map_err(|_| anyhow::anyhow!("Invalid metafile"))?;
                    (S::svg(art.svg), (800, 600))
                }
                _ => bitmap(&decode(&data)?)?,
            }
        };
        Ok(Self {
            data,
            image,
            dimensions,
            page: 0,
            fields: document
                .as_ref()
                .map(|pdf| crate::forms::visible(pdf, 0))
                .unwrap_or_default(),
            count,
            document,
            changes: vec![],
            undone: vec![],
            saved: vec![],
            kind: ext.into(),
            revision: 0,
            generation: next_generation(),
            outline: None,
            tool: Tool::Select,
            pending: None,
            selection: None,
            stroke: vec![],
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
    pub fn pdf(&self) -> bool {
        self.document.is_some()
    }
    pub fn dirty(&self) -> bool {
        self.changes != self.saved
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
    fn raster(&self) -> Result<image::DynamicImage> {
        ensure!(
            matches!(
                self.kind.as_str(),
                "jpg" | "jpeg" | "png" | "bmp" | "webp" | "tiff" | "tif" | "ico"
            ),
            "This image format is read-only"
        );
        let mut im = decode(&self.data)?;
        for change in &self.changes {
            im = match change {
                Change::Rotate(_, 90) => im.rotate90(),
                Change::Rotate(_, _) => im.rotate270(),
                Change::Flip(true) => im.fliph(),
                Change::Flip(false) => im.flipv(),
                _ => unreachable!(),
            };
        }
        Ok(im)
    }
    pub fn bytes(&self, ext: &str) -> Result<Vec<u8>> {
        if self.changes.is_empty() {
            return Ok(self.data.to_vec());
        }
        let mut out = Cursor::new(Vec::new());
        if self.pdf() {
            let mut pdf = lopdf::Document::load_mem(&self.data)?;
            ensure!(!pdf.is_encrypted(), "Encrypted PDF");
            edit_pages(&mut pdf, &self.changes)?;
            pdf.save_to(&mut out)?;
        } else {
            let format = image::ImageFormat::from_extension(ext)
                .ok_or_else(|| anyhow::anyhow!("Unknown image format"))?;
            let mut im = self.raster()?;
            if format == image::ImageFormat::Jpeg {
                im = image::DynamicImage::ImageRgb8(im.to_rgb8())
            }
            im.write_to(&mut out, format)?;
        }
        Ok(out.into_inner())
    }
    // Replay edits from the original bytes, even across save. This preserves
    // undo and avoids encoding an already re-encoded JPEG a second time.
    pub fn mark_saved(&mut self) {
        self.saved.clone_from(&self.changes)
    }
    pub fn display_page(&self, i: usize) -> Result<Bitmap<S>>
    where
        S: Clone,
    {
        if i == self.page {
            return Ok((self.image.clone(), self.dimensions));
        }
        ensure!(i < self.count, "Invalid PDF page");
        render(
            self.document
                .as_ref()
                .ok_or_else(|| anyhow::anyhow!("Expected a PDF"))?,
            i,
        )
    }
    pub fn thumbnail(&self, i: usize) -> Option<S> {
        let pdf = self.document.as_ref()?;
        if i >= self.count {
            return None;
        }
        scaled(pdf, i, 320.).ok().map(|(image, _)| image)
    }
    pub fn text_layer(&mut self) -> Option<&mut crate::pdf_selection::Selection> {
        let pdf = self.document.as_ref()?;
        Some(
            self.selection
                .get_or_insert_with(|| crate::convert::selection(pdf, self.page)),
        )
    }
    pub fn go(&mut self, i: usize) -> Result<()> {
        if let Some(pdf) = &self.document {
            let page = i.min(self.count - 1);
            (self.image, self.dimensions) = render(pdf, page)?;
            self.selection = None;
            self.fields = crate::forms::visible(pdf, page);
            self.page = page;
        }
        Ok(())
    }
    pub fn extract(&self) -> Result<Vec<u8>> {
        ensure!(self.pdf(), "Select a PDF");
        let mut pdf = lopdf::Document::load_mem(&self.bytes("pdf")?)?;
        let others = (1..=self.count as u32)
            .filter(|p| *p != self.page as u32 + 1)
            .collect::<Vec<_>>();
        pdf.delete_pages(&others);
        pdf.prune_objects();
        let mut out = vec![];
        pdf.save_to(&mut out)?;
        Ok(out)
    }
    pub fn finish_stroke(&mut self) -> Result<()> {
        let points = std::mem::take(&mut self.stroke);
        if points.is_empty() {
            return Ok(());
        }
        let doc = self
            .document
            .as_ref()
            .ok_or_else(|| anyhow::anyhow!("Not a PDF"))?;
        let matrix = doc.pages()[self.page].initial_transform(true).as_coeffs();
        if let Some(mark) = self.pending.take() {
            let at = points[0];
            let width = (points.last().unwrap()[0] - at[0]).max(0.);
            self.tool = Tool::Select;
            return self.commit(Change::Place(
                self.page,
                Arc::new(Placement {
                    mark,
                    at,
                    matrix,
                    width,
                }),
            ));
        }
        let ink = Ink::new(self.tool, points, matrix)?;
        self.commit(Change::Ink(self.page, Arc::new(ink)))
    }
    pub fn fill_field(&mut self, index: usize, text: &str) -> Result<()> {
        let field = self
            .fields
            .get(index)
            .ok_or_else(|| anyhow::anyhow!("This field is unavailable"))?;
        if !field.button && field.value == text {
            return Ok(());
        }
        let edit = field.edit(text);
        self.commit(Change::Fill(self.page, Arc::new(edit)))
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
    fn commit(&mut self, change: Change) -> Result<()> {
        self.changes.push(change);
        if let Err(e) = self.refresh() {
            self.changes.pop();
            return Err(e);
        }
        self.undone.clear();
        Ok(())
    }
    pub fn command(&mut self, cmd: &str) -> Result<()> {
        if let Some(doc) = &self.document {
            match cmd {
                "PDF outlines" => {
                    self.outline = Some(crate::outline::read(doc));
                    return Ok(());
                }
                "PDF thumbnails" => {
                    self.outline = None;
                    return Ok(());
                }
                _ => {}
            }
        }
        self.stroke.clear();
        if self.pdf()
            && let Some(tool) = Tool::from_name(cmd)
        {
            self.selection = None;
            self.pending = None;
            self.tool = tool;
            return Ok(());
        }
        let old = (self.changes.clone(), self.undone.clone(), self.page);
        match cmd {
            "Previous" => return self.go(self.page.saturating_sub(1)),
            "Next" => return self.go(self.page + 1),
            "Undo" => {
                if let Some(a) = self.changes.pop() {
                    self.page = a.page(false);
                    self.undone.push(a)
                } else {
                    return Ok(());
                }
            }
            "Redo" => {
                if let Some(a) = self.undone.pop() {
                    self.page = a.page(true);
                    self.changes.push(a)
                } else {
                    return Ok(());
                }
            }
            _ => {
                let change = match cmd {
                    "Rotate right" => Change::Rotate(self.page, 90),
                    "Rotate left" => Change::Rotate(self.page, -90),
                    "Duplicate" if self.pdf() => Change::Duplicate(self.page),
                    "Move up" if self.pdf() && self.page > 0 => {
                        Change::Move(self.page, self.page - 1)
                    }
                    "Move down" if self.pdf() && self.page + 1 < self.count => {
                        Change::Move(self.page, self.page + 1)
                    }
                    "Flip vertical" if !self.pdf() => Change::Flip(false),
                    "Flip horizontal" if !self.pdf() => Change::Flip(true),
                    "Delete page" if self.pdf() && self.count > 1 => Change::Remove(self.page),
                    _ => bail!("Action unavailable for this file"),
                };
                self.page = change.page(true);
                self.changes.push(change);
                self.undone.clear()
            }
        }
        if let Err(e) = self.refresh() {
            (self.changes, self.undone, self.page) = old;
            return Err(e);
        }
        Ok(())
    }
    fn refresh(&mut self) -> Result<()> {
        if self.pdf() {
            let doc = Pdf::new(self.bytes("pdf")?).map_err(|e| anyhow::anyhow!("{e:?}"))?;
            let count = doc.pages().len();
            ensure!(count > 0, "No pages left");
            let page = self.page.min(count - 1);
            (self.image, self.dimensions) = render(&doc, page)?;
            self.selection = None;
            self.fields = crate::forms::visible(&doc, page);
            if self.outline.is_some() {
                self.outline = Some(crate::outline::read(&doc));
            }
            self.count = count;
            self.page = page;
            self.document = Some(doc);
        } else {
            (self.image, self.dimensions) = bitmap(&self.raster()?)?;
        }
        self.revision = self.revision.wrapping_add(1);
        self.generation = next_generation();
        Ok(())
    }
}
pub fn decode(bytes: &[u8]) -> Result<image::DynamicImage> {
    let mut reader = image::ImageReader::new(Cursor::new(bytes)).with_guessed_format()?;
    let mut limits = image::Limits::default();
    limits.max_alloc = Some(256 * 1024 * 1024);
    reader.limits(limits);
    Ok(reader.decode()?)
}
type Bitmap<S> = (S, (u32, u32));
fn bitmap<S: Surface>(im: &image::DynamicImage) -> Result<Bitmap<S>> {
    let mut out = Cursor::new(Vec::new());
    im.write_to(&mut out, image::ImageFormat::Png)?;
    Ok((S::png(out.into_inner()), (im.width(), im.height())))
}
fn render<S: Surface>(pdf: &Pdf, i: usize) -> Result<Bitmap<S>> {
    scaled(pdf, i, 3072.)
}
fn scaled<S: Surface>(pdf: &Pdf, i: usize, max: f32) -> Result<Bitmap<S>> {
    let p = &pdf.pages()[i];
    let (w, h) = p.render_dimensions();
    ensure!(
        w.is_finite() && h.is_finite() && w > 0. && h > 0.,
        "Invalid PDF page"
    );
    let scale = (max / w.max(h)).min(1.75);
    let settings = hayro::PixmapSettings {
        x_scale: scale,
        y_scale: scale,
        bg_color: hayro::vello_cpu::color::palette::css::WHITE,
    };
    let pixmap = hayro::render(
        p,
        &hayro::RenderCache::new(),
        &Default::default(),
        &Default::default(),
        &settings,
    );
    Ok((S::page(pixmap)?, (w as u32, h as u32)))
}

#[cfg(test)]
mod tests {
    use super::*;
    impl Surface for Vec<u8> {
        fn png(data: Vec<u8>) -> Self {
            data
        }
        fn svg(data: Vec<u8>) -> Self {
            data
        }
    }
    #[test]
    fn image_history_across_save() -> Result<()> {
        let mut im = image::RgbImage::new(3, 2);
        im.put_pixel(0, 0, image::Rgb([255, 0, 0]));
        let (bytes, _) = bitmap::<Vec<u8>>(&im.into())?;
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
        Ok(())
    }

    #[test]
    fn marks_survive_rotation_and_flattening() -> Result<()> {
        let mut tab = crate::Tab::blank();
        tab.doc.insert_text("Underneath");
        let bytes = tab.pdf(&mut office_engine::measure::FixedMeasurer::default())?;
        let mut p = Picture::<Vec<u8>>::open("pdf", bytes.into())?;
        p.command("Rotate right")?;
        p.pending = Some(Mark::Text("Café".into()));
        p.tool = Tool::Text;
        p.stroke = vec![[100., 100.]];
        p.finish_stroke()?;
        let text_only = p.image.clone();
        let mut logo = image::RgbaImage::new(40, 20);
        for (x, _, pixel) in logo.enumerate_pixels_mut() {
            if x < 20 {
                *pixel = image::Rgba([255, 0, 0, 255])
            }
        }
        let mut encoded = Cursor::new(vec![]);
        logo.write_to(&mut encoded, image::ImageFormat::Png)?;
        p.pending = Some(Mark::Image(encoded.into_inner()));
        p.tool = Tool::Image;
        p.stroke = vec![[100., 200.], [180., 240.]];
        p.finish_stroke()?;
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
        let make = |a: &str, b: &str| -> Result<Arc<[u8]>> {
            let mut word = crate::Tab::blank();
            word.doc.insert_text(a);
            word.doc.page_break();
            word.doc.insert_text(b);
            Ok(word
                .pdf(&mut office_engine::measure::FixedMeasurer::default())?
                .into())
        };
        let mut p = Picture::<Vec<u8>>::open("pdf", make("One", "Four")?)?;
        assert!(p.insert_pdf(b"invalid".as_slice().into()).is_err());
        assert!(!p.dirty());
        assert_eq!(p.page, 0);
        p.insert_pdf(make("Two", "Three")?)?;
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
        Ok(())
    }

    #[test]
    fn pdf_page_edits_round_trip() -> Result<()> {
        let mut word = crate::Tab::blank();
        word.doc.insert_text("First");
        word.doc.page_break();
        word.doc.insert_text("Second");
        let bytes = word.pdf(&mut office_engine::measure::FixedMeasurer::default())?;
        let mut p = Picture::<Vec<u8>>::open("pdf", bytes.into())?;
        assert_eq!(p.count, 2);
        assert_eq!(p.text()?.trim(), "First\n\nSecond");
        let (w, h) = p.dimensions;
        p.command("Rotate right")?;
        assert_eq!(p.dimensions, (h, w));
        let before = p.image.clone();
        p.command("Pen")?;
        p.stroke = vec![[40., 56.], [180., 123.]];
        p.finish_stroke()?;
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
        let extracted = lopdf::Document::load_mem(&p.extract()?)?;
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
}
