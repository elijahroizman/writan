// Pictures going into a Word document, from a file or the clipboard. As on
// main, one far wider than twice the text (a phone photo) is scaled down to
// that: it still shows sharp, and the saved file is a fraction of the size.
//
// A Word or Slides document's picture also opens in the Images editor, as main's
// src/lib/editPicture.ts does. It opens in a tab of its own that has no
// file. Saving that tab (Ctrl+S, or Save when it closes) puts the edited
// picture back into the document as one change, which the document's undo
// takes back whole. The picture is never written anywhere else.
use crate::file::Model;
use crate::{File, Workspace};
use anyhow::{Result, bail};
use gpui::{Context, Window};
use image::{ImageFormat, imageops::FilterType};
use office_slides::view::SlidesView;
use std::io::Cursor;

pub struct Picture {
    pub bytes: Vec<u8>,
    pub mime: &'static str,
    pub width: u32,
    pub height: u32,
}

/// The picture to insert for `bytes`, at most `max_width` pixels across.
/// Word reads PNG, JPEG and GIF. Other formats become PNG.
pub fn prepare(bytes: Vec<u8>, max_width: u32) -> Result<Picture> {
    let format = image::guess_format(&bytes)?;
    let keep = match format {
        ImageFormat::Png => Some("image/png"),
        ImageFormat::Jpeg => Some("image/jpeg"),
        ImageFormat::Gif => Some("image/gif"),
        ImageFormat::WebP | ImageFormat::Bmp | ImageFormat::Tiff | ImageFormat::Ico => None,
        _ => bail!("Choose a PNG, JPEG, GIF, WebP, BMP or TIFF picture"),
    };
    let (width, height) =
        image::ImageReader::with_format(Cursor::new(&bytes[..]), format).into_dimensions()?;
    // Animated GIFs keep every frame.
    if let Some(mime) = keep
        && (width <= max_width || format == ImageFormat::Gif)
    {
        return Ok(Picture {
            bytes,
            mime,
            width,
            height,
        });
    }
    let mut img = image::load_from_memory_with_format(&bytes, format)?;
    if img.width() > max_width {
        let h = (img.height() as f64 * max_width as f64 / img.width() as f64).round() as u32;
        img = img.resize_exact(max_width, h.max(1), FilterType::Triangle);
    }
    let (out_format, mime) = if format == ImageFormat::Jpeg {
        (ImageFormat::Jpeg, "image/jpeg")
    } else {
        (ImageFormat::Png, "image/png")
    };
    let mut out = Vec::new();
    if out_format == ImageFormat::Jpeg {
        img.to_rgb8()
            .write_to(&mut Cursor::new(&mut out), out_format)?;
    } else {
        img.write_to(&mut Cursor::new(&mut out), out_format)?;
    }
    Ok(Picture {
        bytes: out,
        mime,
        width: img.width(),
        height: img.height(),
    })
}

impl crate::document::Tab {
    /// Twice the text width in pixels, the most a picture keeps.
    pub fn picture_limit(&self) -> u32 {
        let s = self.doc.page_setup_state();
        let text = (s.page_width_twips - s.margins_twips.left - s.margins_twips.right) / 15;
        2 * if text > 0 { text as u32 } else { 624 }
    }

    /// The selected picture, unless it's a linked Excel chart, which is drawn
    /// again from its workbook, so editing it would be lost.
    pub fn editable_picture(&self) -> Option<office_word::view::ImageState> {
        let state = self.doc.state();
        state
            .image
            .filter(|_| state.link_tag.is_none() && self.crop.is_none())
    }

    pub fn insert_picture(&mut self, bytes: Vec<u8>) -> Result<()> {
        let p = prepare(bytes, self.picture_limit())?;
        self.doc
            .insert_image(p.bytes, p.mime, p.width.into(), p.height.into());
        Ok(())
    }
}

/// What ties a picture tab to the Word or Slides document it came out of.
pub struct Owner {
    /// The document's tab, by `doc_key`, which stays put while the tab is
    /// open. Picture tabs close before their document does.
    pub doc: usize,
    /// Every media id the picture has had in the document, newest last, with
    /// its height over width and a digest of its bytes there. Undo in the
    /// document can bring back an older one, so saving looks for each in
    /// turn. The digest makes sure it's still the same picture: a document
    /// replaced in its tab (a restored version) leaves this address free for
    /// another one.
    pub versions: Vec<(String, Option<f64>, blake3::Hash)>,
}

/// A picture's bytes in the document, by media id. Pictures read into the
/// model are media; floating ones are drawn straight from their part.
fn media(t: &crate::document::Tab, id: &str) -> Option<std::sync::Arc<[u8]>> {
    let model = &t.doc.doc;
    model
        .media_bytes(id)
        .ok()
        .or_else(|| model.package.as_ref()?.part_arc(id).ok())
}

/// A document whose pictures open in the Images editor.
trait Pictures {
    fn media(&self, id: &str) -> Option<std::sync::Arc<[u8]>>;
    /// Puts `bytes` in place of picture `id`, answering its new id.
    fn replace(
        &mut self,
        id: &str,
        bytes: std::sync::Arc<[u8]>,
        content_type: &str,
        reshape: Option<f64>,
    ) -> Option<String>;
}

impl Pictures for crate::document::Tab {
    fn media(&self, id: &str) -> Option<std::sync::Arc<[u8]>> {
        media(self, id)
    }
    fn replace(
        &mut self,
        id: &str,
        bytes: std::sync::Arc<[u8]>,
        content_type: &str,
        reshape: Option<f64>,
    ) -> Option<String> {
        self.doc.replace_media(id, bytes, content_type, reshape)
    }
}

impl Pictures for SlidesView {
    fn media(&self, id: &str) -> Option<std::sync::Arc<[u8]>> {
        SlidesView::media(self, id)
    }
    /// On every slide that shows it, as one change.
    fn replace(
        &mut self,
        id: &str,
        bytes: std::sync::Arc<[u8]>,
        content_type: &str,
        reshape: Option<f64>,
    ) -> Option<String> {
        self.replace_media(id, bytes, content_type, reshape)
    }
}

impl Owner {
    /// Puts the edited picture `bytes` in place of this picture in document
    /// `t`, as one change. Answers false when `t` no longer has it.
    pub fn put_back(&mut self, t: &mut crate::document::Tab, bytes: std::sync::Arc<[u8]>) -> bool {
        t.stamp();
        self.put_back_in(t, bytes)
    }

    fn put_back_in(&mut self, doc: &mut impl Pictures, bytes: std::sync::Arc<[u8]>) -> bool {
        let content_type = if image::guess_format(&bytes).ok() == Some(ImageFormat::Jpeg) {
            "image/jpeg"
        } else {
            "image/png"
        };
        let shape = aspect(&bytes);
        let now = self.versions.iter().rev().find_map(|(was, old, digest)| {
            if doc.media(was).is_none_or(|b| blake3::hash(&b) != *digest) {
                return None;
            }
            // Cropped or turned: each copy keeps its width and takes the new shape.
            let reshape = shape.zip(*old).filter(|(new, old)| new != old).map(|s| s.0);
            doc.replace(was, bytes.clone(), content_type, reshape)
        });
        let Some(now) = now else { return false };
        self.versions.push((now, shape, blake3::hash(&bytes)));
        true
    }
}

fn key(t: &crate::document::Tab) -> usize {
    std::ptr::from_ref(t) as usize
}

/// A Word or Slides tab's address, which stays put while the tab is open.
fn doc_key(f: &File) -> Option<usize> {
    match f {
        File::Word(t) => Some(key(t)),
        File::Other(n) if matches!(n.model, Model::Slides(_)) => {
            Some(std::ptr::from_ref(&**n) as usize)
        }
        File::Other(_) => None,
    }
}

/// The selected slide picture main opens in the Images editor: its media id,
/// unless it's a link or an equation.
fn slide_picture(
    v: &mut SlidesView,
    host: &mut dyn office_engine::measure::Measurer,
) -> Option<String> {
    let &[id] = v.selection().frames.as_slice() else {
        return None;
    };
    v.elements(host, v.selection().active)
        .into_iter()
        .find(|e| e.id == id.to_string())
        .filter(|e| e.kind == "image" && e.link_tag.is_none() && e.math_tag.is_none())?
        .media
}

/// Whether the one selected object on the slide is a picture that opens in the Images editor.
pub fn slide_picture_editable(
    v: &mut SlidesView,
    host: &mut dyn office_engine::measure::Measurer,
) -> bool {
    slide_picture(v, host).is_some()
}

/// The content type of a picture part, from its name.
fn type_of(name: &str) -> &'static str {
    match crate::file::extension(name).as_str() {
        "emf" => "image/x-emf",
        "wmf" => "image/x-wmf",
        "svg" => "image/svg+xml",
        "heic" => "image/heic",
        "heif" => "image/heif",
        _ => "",
    }
}

/// Height over width, when the bytes say.
fn aspect(bytes: &[u8]) -> Option<f64> {
    let (w, h) = image::ImageReader::new(Cursor::new(bytes))
        .with_guessed_format()
        .ok()?
        .into_dimensions()
        .ok()?;
    (w > 0 && h > 0).then(|| f64::from(h) / f64::from(w))
}

/// Main's photo formats, which open as JPEG when they have no transparency.
const PHOTOS: [ImageFormat; 3] = [ImageFormat::Jpeg, ImageFormat::WebP, ImageFormat::Avif];

fn encode(img: &image::DynamicImage, photo: bool) -> Result<(Vec<u8>, &'static str)> {
    let mut out = Vec::new();
    let opaque = !img.color().has_alpha() || img.to_rgba8().pixels().all(|p| p.0[3] == 255);
    if photo && opaque {
        // Main encodes at 0.92.
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 92)
            .encode_image(&img.to_rgb8())?;
        Ok((out, "jpg"))
    } else {
        img.write_to(&mut Cursor::new(&mut out), ImageFormat::Png)?;
        Ok((out, "png"))
    }
}

/// The picture as the Images editor opens it, with its extension: PNG and
/// JPEG as they are, anything else as PNG, or as JPEG when it's an opaque
/// photo. `drawing` draws an SVG, which a metafile becomes first.
pub fn editable(
    bytes: &[u8],
    content_type: &str,
    drawing: impl FnOnce(&[u8]) -> Result<image::RgbaImage>,
) -> Result<(Vec<u8>, &'static str)> {
    let format = image::guess_format(bytes).ok();
    match format {
        Some(ImageFormat::Png) => return Ok((bytes.to_vec(), "png")),
        Some(ImageFormat::Jpeg) => return Ok((bytes.to_vec(), "jpg")),
        _ => {}
    }
    let svg = match content_type {
        "image/x-emf" | "image/x-wmf" | "image/emf" | "image/wmf" => Some(
            office_images_wasm::convert_metafile_bytes(bytes)
                .map_err(|_| anyhow::anyhow!("Invalid metafile"))?
                .svg,
        ),
        "image/svg+xml" => Some(bytes.to_vec()),
        _ => None,
    };
    if let Some(svg) = svg {
        return encode(&drawing(&svg)?.into(), false);
    }
    if matches!(content_type, "image/heic" | "image/heif") {
        let photo = writan_services::remote::client::block(writan_services::heic::decode_heic(
            bytes.to_vec(),
        ))
        .map_err(anyhow::Error::msg)?;
        let rgba = image::RgbaImage::from_raw(photo.width, photo.height, photo.rgba)
            .ok_or_else(|| anyhow::anyhow!("Invalid HEIC dimensions"))?;
        return encode(&rgba.into(), true);
    }
    let img = crate::picture::decode(bytes)?;
    encode(&img, format.is_some_and(|f| PHOTOS.contains(&f)))
}

/// An SVG drawn at twice its size, as GPUI draws one on screen.
fn draw_svg(svg: &[u8], cx: &gpui::App) -> Result<image::RgbaImage> {
    let image = cx
        .svg_renderer()
        .render_single_frame(svg, 1.)
        .map_err(|e| anyhow::anyhow!("{e}"))?;
    let size = image.size(0);
    let mut data = image
        .as_bytes(0)
        .ok_or_else(|| anyhow::anyhow!("Empty drawing"))?
        .to_vec();
    // GPUI keeps BGRA.
    for pixel in data.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2)
    }
    image::RgbaImage::from_raw(size.width.0 as u32, size.height.0 as u32, data)
        .ok_or_else(|| anyhow::anyhow!("Invalid drawing"))
}

impl Workspace {
    /// The picture tab out of the document `doc` showing its picture `media`.
    fn picture_tab(&self, doc: usize, media: Option<&str>) -> Option<usize> {
        self.tabs.iter().position(|f| {
            matches!(f, File::Other(n) if n.owner.as_ref().is_some_and(|o| o.doc == doc
                && media.is_none_or(|m| o.versions.last().is_some_and(|v| v.0 == m))))
        })
    }

    /// Opens the selected picture in the Images editor, or the tab it is
    /// already open in. A linked Excel chart is drawn again from its
    /// workbook, so it can't be edited.
    pub fn edit_picture(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.dragging = false;
        let Some(t) = self.tabs.get_mut(self.active).and_then(File::word_mut) else {
            return;
        };
        t.gesture = None;
        let Some(image) = t.editable_picture() else {
            return;
        };
        let doc = key(t);
        let bytes = media(t, &image.media);
        let model = &t.doc.doc;
        let package = model.package.as_ref();
        let content_type = model
            .media(&image.media)
            .map(|m| m.content_type.clone())
            .or_else(|| package?.content_type(&image.media).map(str::to_owned))
            .unwrap_or_default();
        let title = std::path::Path::new(&t.name)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        // A second Edit shows the tab it's open in.
        if let Some(i) = self.picture_tab(doc, Some(&image.media)) {
            return self.activate(i, w, cx);
        }
        self.open_picture_tab(doc, image.media, bytes, &content_type, &title, w, cx)
    }

    /// Opens the selected slide picture in the Images editor, or the tab it is already open in.
    pub fn edit_slide_picture(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let mut host = crate::paint::Host(w.text_system().clone());
        let Some(f) = self.tabs.get_mut(self.active) else {
            return;
        };
        let Some(doc) = doc_key(f) else { return };
        let Some(n) = f.native() else { return };
        let title = std::path::Path::new(&n.name)
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .into_owned();
        let Model::Slides(v) = &mut n.model else {
            return;
        };
        let Some(media) = slide_picture(v, &mut host) else {
            return;
        };
        let bytes = v.media(&media);
        let content_type = v
            .media_type(&media)
            .unwrap_or_else(|| type_of(&media).to_owned());
        if let Some(i) = self.picture_tab(doc, Some(&media)) {
            return self.activate(i, w, cx);
        }
        self.open_picture_tab(doc, media, bytes, &content_type, &title, w, cx)
    }

    /// Opens `bytes`, picture `media` of document `doc` titled `title`, in a picture tab of its own.
    #[allow(clippy::too_many_arguments)]
    fn open_picture_tab(
        &mut self,
        doc: usize,
        media: String,
        bytes: Option<std::sync::Arc<[u8]>>,
        content_type: &str,
        title: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some((Ok((edit, ext)), digest)) = bytes.map(|b| {
            (
                editable(&b, content_type, |svg| draw_svg(svg, cx)),
                blake3::hash(&b),
            )
        }) else {
            self.status = "Writan can’t edit this picture.".into();
            return cx.notify();
        };
        let shape = aspect(&edit);
        let name = format!("Picture in {title}.{ext}");
        match File::from_bytes(None, &name, Some(edit.into()), w, cx) {
            Ok(mut file) => {
                if let Some(n) = file.native() {
                    n.owner = Some(Box::new(Owner {
                        doc,
                        versions: vec![(media, shape, digest)],
                    }))
                }
                self.show(file, w, cx)
            }
            Err(e) => {
                self.status = e.to_string();
                cx.notify()
            }
        }
    }

    /// The title of the document the active picture tab came out of, for the autosave chip.
    pub fn picture_owner(&self, index: usize) -> Option<String> {
        let File::Other(n) = self.tabs.get(index)? else {
            return None;
        };
        let doc = n.owner.as_ref()?.doc;
        let owner = self.tabs.iter().find(|f| doc_key(f) == Some(doc))?;
        Some(owner.title().to_string())
    }

    /// Puts tab `index`'s picture back into its document as one change.
    /// `None` when it isn't a picture out of a document.
    pub fn save_picture(&mut self, index: usize, cx: &mut Context<Self>) -> Option<Result<()>> {
        let (doc, dirty) = match self.tabs.get(index)? {
            f @ File::Other(n) => (n.owner.as_ref()?.doc, f.dirty(cx)),
            File::Word(_) => return None,
        };
        // Nothing new: putting the same picture back would only add an undo
        // step to the document.
        if !dirty {
            return Some(Ok(()));
        }
        Some(self.put_back(index, doc, cx))
    }

    fn put_back(&mut self, index: usize, doc: usize, cx: &mut Context<Self>) -> Result<()> {
        let bytes: std::sync::Arc<[u8]> = self.tabs[index].bytes(cx)?.into();
        let Some(owner) = self.tabs.iter().position(|f| doc_key(f) == Some(doc)) else {
            bail!("Its document is closed.")
        };
        let [picture, document] = self
            .tabs
            .get_disjoint_mut([index, owner])
            .map_err(|_| anyhow::anyhow!("Its document is closed."))?;
        let title = document.title().to_string();
        let Some(n) = picture.native() else {
            bail!("Its document is closed.")
        };
        let back = n.owner.as_mut().expect("a picture tab");
        let put = match &mut *document {
            File::Word(t) => back.put_back(t, bytes),
            File::Other(d) => match &mut d.model {
                Model::Slides(v) => back.put_back_in(&mut **v, bytes),
                _ => false,
            },
        };
        if !put {
            bail!("“{title}” no longer has this picture.")
        }
        n.mark_saved(cx);
        let shared = document.flush_share();
        if let Err(e) = shared {
            document.detach_share();
            self.status = format!("Sharing stopped. Local edits kept · {e}");
        }
        let _ = self.tabs[index].clear_snapshot();
        Ok(())
    }

    /// Close, for a picture tab with changes, which asks whether to put them
    /// back, or for a document with picture tabs open, which close first.
    /// Answers whether it took over closing.
    pub fn close_pictures(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let picture = |f: &File| matches!(f, File::Other(n) if n.owner.is_some());
        match self.tabs.get(self.active) {
            Some(f) if picture(f) && f.dirty(cx) => {
                self.ask_picture(None, w, cx);
                true
            }
            Some(f) if doc_key(f).is_some() => {
                let doc = doc_key(f).unwrap_or_default();
                // Pictures without changes close at once.
                while let Some(i) = self.tabs.iter().position(|f| {
                    matches!(f, File::Other(n) if n.owner.as_ref().is_some_and(|o| o.doc == doc))
                        && !f.dirty(cx)
                }) {
                    self.drop_tab(i)
                }
                let Some(i) = self.picture_tab(doc, None) else {
                    return false;
                };
                self.activate(i, w, cx);
                self.ask_picture(Some(doc), w, cx);
                true
            }
            _ => false,
        }
    }

    fn drop_tab(&mut self, i: usize) {
        let _ = self.tabs[i].clear_snapshot();
        self.tabs.remove(i);
        if i < self.active {
            self.active -= 1
        }
    }

    /// Asks whether to put the active picture's changes back, then closes it,
    /// and then `closing`, the document being closed, if any.
    fn ask_picture(&mut self, closing: Option<usize>, w: &mut Window, cx: &mut Context<Self>) {
        let File::Other(n) = &self.tabs[self.active] else {
            return;
        };
        let picture = std::ptr::from_ref(&**n) as usize;
        let prompt = crate::prompt::ask(crate::prompt::Ask::save_changes(&n.name), w, cx);
        self.busy = true;
        cx.spawn_in(w, async move |this, cx| {
            let answer = prompt.await;
            let _ = this.update_in(cx, |this, w, cx| {
                this.busy = false;
                let Some(i) = this.tabs.iter().position(
                    |f| matches!(f, File::Other(n) if std::ptr::from_ref(&**n) as usize == picture),
                ) else {
                    return;
                };
                // Save, Don't Save or Cancel, as main asks before a picture closes.
                match answer {
                    2 => {
                        if let Some(Err(e)) = this.save_picture(i, cx) {
                            this.status = e.to_string();
                            return cx.notify();
                        }
                    }
                    0 => {}
                    _ => {
                        this.quitting = false;
                        return cx.notify();
                    }
                }
                let doc = match &this.tabs[i] {
                    File::Other(n) => n.owner.as_ref().map(|o| o.doc),
                    File::Word(_) => None,
                };
                this.drop_tab(i);
                let owner =
                    doc.and_then(|doc| this.tabs.iter().position(|f| doc_key(f) == Some(doc)));
                this.activate(owner.unwrap_or(this.active.saturating_sub(1)), w, cx);
                if closing.is_some() && closing == doc {
                    this.action("Close", w, cx)
                }
            });
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encode(w: u32, h: u32, format: ImageFormat) -> Vec<u8> {
        let mut out = Vec::new();
        image::DynamicImage::new_rgb8(w, h)
            .write_to(&mut Cursor::new(&mut out), format)
            .unwrap();
        out
    }

    #[test]
    fn wide_pictures_shrink_and_other_formats_become_png() {
        let small = prepare(encode(40, 20, ImageFormat::Png), 100).unwrap();
        assert_eq!(
            (small.mime, small.width, small.height),
            ("image/png", 40, 20)
        );
        let wide = prepare(encode(400, 200, ImageFormat::Jpeg), 100).unwrap();
        assert_eq!(
            (wide.mime, wide.width, wide.height),
            ("image/jpeg", 100, 50)
        );
        assert_eq!(image::guess_format(&wide.bytes).unwrap(), ImageFormat::Jpeg);
        let bmp = prepare(encode(30, 30, ImageFormat::Bmp), 100).unwrap();
        assert_eq!(bmp.mime, "image/png");
        assert!(prepare(b"not a picture".to_vec(), 100).is_err());
    }

    /// A test stand-in for the Images editor's GPUI image.
    #[derive(Clone)]
    struct Shown;
    impl crate::picture::Surface for Shown {
        fn png(_: Vec<u8>) -> Self {
            Shown
        }
        fn svg(_: Vec<u8>) -> Self {
            Shown
        }
    }

    fn with_picture() -> (crate::document::Tab, Owner, Vec<u8>) {
        let mut t = crate::document::Tab::blank();
        t.doc
            .layout(&mut office_engine::measure::FixedMeasurer::default());
        let png = encode(40, 20, ImageFormat::Png);
        t.insert_picture(png.clone()).unwrap();
        t.doc.select_all();
        let media = t.editable_picture().expect("the picture").media;
        let digest = blake3::hash(&super::media(&t, &media).unwrap());
        let owner = Owner {
            doc: key(&t),
            versions: vec![(media, aspect(&png), digest)],
        };
        (t, owner, png)
    }

    fn selected(t: &mut crate::document::Tab) -> office_word::view::ImageState {
        t.doc.select_all();
        t.doc.state().image.expect("the picture")
    }

    #[test]
    fn a_picture_edited_in_its_tab_goes_back_as_one_change() {
        let (mut t, mut owner, png) = with_picture();
        let before = selected(&mut t);
        let (bytes, ext) = editable(&png, "image/png", |_| unreachable!()).unwrap();
        assert_eq!((bytes.as_slice(), ext), (png.as_slice(), "png"));
        // The tab the Images editor shows, turned a quarter.
        let mut picture = crate::picture::Picture::<Shown>::open("png", bytes.into()).unwrap();
        picture.command("Rotate right").unwrap();
        assert!(picture.dirty());
        let edited = picture.bytes("png").unwrap();
        assert!(owner.put_back(&mut t, edited.clone().into()));
        let after = selected(&mut t);
        assert_ne!(after.media, before.media);
        assert_eq!(
            &*t.doc.doc.media_bytes(&after.media).unwrap(),
            edited.as_slice()
        );
        // It keeps its width and takes the turned shape.
        assert_eq!(after.width_emu, before.width_emu);
        assert_eq!(after.height_emu, before.width_emu * 2);
        // Undo in the document takes it back whole.
        assert!(t.doc.undo());
        let undone = selected(&mut t);
        assert_eq!(undone.media, before.media);
        assert_eq!(
            (undone.width_emu, undone.height_emu),
            (before.width_emu, before.height_emu)
        );
        assert!(t.doc.redo());
        assert_eq!(selected(&mut t).media, after.media);
        // After an undo, saving again finds the older picture.
        t.doc.undo();
        picture.command("Flip horizontal").unwrap();
        assert!(owner.put_back(&mut t, picture.bytes("png").unwrap().into()));
        assert_eq!(owner.versions.len(), 3);
        // A document without the picture says so, and so does another
        // document with a picture under the same name.
        let mut other = crate::document::Tab::blank();
        assert!(!owner.put_back(&mut other, png.clone().into()));
        let (mut another, ..) = with_picture();
        let mut stranger = Owner {
            doc: key(&another),
            versions: vec![(selected(&mut another).media, None, blake3::hash(b"other"))],
        };
        assert!(!stranger.put_back(&mut another, png.into()));
    }

    #[test]
    fn a_slide_picture_edited_in_its_tab_goes_back_on_the_slide_as_one_change() {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut v = SlidesView::blank();
        let png = encode(40, 20, ImageFormat::Png);
        let id = v.insert_image(png.clone(), "image/png", 200., 100., "picture.png");
        v.select_frames(vec![id]);
        let media = slide_picture(&mut v, &mut host).expect("the picture");
        assert!(slide_picture_editable(&mut v, &mut host));
        let mut owner = Owner {
            doc: 0,
            versions: vec![(media.clone(), aspect(&png), blake3::hash(&png))],
        };
        // Turned a quarter in the Images editor.
        let edited = encode(20, 40, ImageFormat::Png);
        assert!(owner.put_back_in(&mut v, edited.clone().into()));
        let now = slide_picture(&mut v, &mut host).expect("still the picture");
        assert_ne!(now, media);
        assert_eq!(&*v.media(&now).unwrap(), edited.as_slice());
        assert!(v.undo());
        assert_eq!(slide_picture(&mut v, &mut host), Some(media));
        // Another deck doesn't have it.
        let mut other = SlidesView::blank();
        assert!(!owner.put_back_in(&mut other, png.into()));
        assert_eq!(type_of("ppt/media/image1.emf"), "image/x-emf");
    }

    /// Save As writes the picture to a file of its own and leaves the tab a
    /// picture of the document, with its changes still to put back.
    #[test]
    fn save_as_writes_a_copy_and_keeps_the_tab_tied_to_its_document() {
        let png = encode(40, 20, ImageFormat::Png);
        let mut picture =
            crate::picture::Picture::<crate::file::PictureImage>::open("png", png.into()).unwrap();
        picture.command("Rotate right").unwrap();
        let file = File::Other(Box::new(crate::Native {
            notes: Default::default(),
            links: Default::default(),
            draft: Default::default(),
            sharing: None,
            remote: None,
            model: crate::Model::Picture(Box::new(picture)),
            name: "Picture in Report.png".into(),
            path: None,
            original: None,
            zoom: 1.,
            fit: true,
            pages: None,
            styles: vec![],
            origin: Default::default(),
            offset: (0., 0.),
            slides: Default::default(),
            owner: Some(Box::new(Owner {
                doc: 1,
                versions: vec![],
            })),
        }));
        let dir = tempfile::tempdir().unwrap();
        let copy = dir.path().join("copy.png");
        let File::Other(n) = &file else {
            unreachable!()
        };
        assert_eq!(n.save_picture_copy(&copy, None).unwrap().unwrap(), None);
        assert_eq!(aspect(&std::fs::read(&copy).unwrap()), Some(2.));
        assert!(n.owner.is_some() && n.path.is_none());
        assert_eq!(n.name, "Picture in Report.png");
        let crate::Model::Picture(p) = &n.model else {
            unreachable!()
        };
        assert!(p.dirty());
    }

    #[test]
    fn other_formats_open_as_png_and_opaque_photos_as_jpeg() {
        let jpeg = encode(8, 8, ImageFormat::Jpeg);
        assert_eq!(
            editable(&jpeg, "image/jpeg", |_| unreachable!()).unwrap().1,
            "jpg"
        );
        for format in [ImageFormat::Bmp, ImageFormat::Gif, ImageFormat::Tiff] {
            let (bytes, ext) =
                editable(&encode(8, 6, format), "image/x", |_| unreachable!()).unwrap();
            assert_eq!(ext, "png");
            assert_eq!(image::guess_format(&bytes).unwrap(), ImageFormat::Png);
            assert_eq!(aspect(&bytes), Some(0.75));
        }
        let mut webp = Vec::new();
        image::DynamicImage::new_rgb8(8, 8)
            .write_to(&mut Cursor::new(&mut webp), ImageFormat::WebP)
            .unwrap();
        assert_eq!(
            editable(&webp, "image/webp", |_| unreachable!()).unwrap().1,
            "jpg"
        );
        // A drawing is drawn, then kept as PNG.
        let (bytes, ext) = editable(b"<svg/>", "image/svg+xml", |svg| {
            assert_eq!(svg, b"<svg/>");
            Ok(image::RgbaImage::new(4, 2))
        })
        .unwrap();
        assert_eq!((ext, aspect(&bytes)), ("png", Some(0.5)));
        assert!(editable(b"not a picture", "image/png", |_| unreachable!()).is_err());
    }

    #[test]
    fn a_linked_excel_chart_cannot_be_edited() {
        let mut t = crate::document::Tab::blank();
        t.doc
            .layout(&mut office_engine::measure::FixedMeasurer::default());
        let tag = format!("{}{{}}", office_word::view::EXCEL_LINK_PREFIX);
        t.doc.insert_linked_image(
            &tag,
            encode(40, 20, ImageFormat::Png),
            "image/png",
            40.,
            20.,
            "",
        );
        t.doc.select_all();
        assert!(t.doc.state().image.is_some());
        assert!(t.editable_picture().is_none());
    }

    #[test]
    fn a_pasted_picture_goes_in_at_the_caret() {
        let mut t = crate::document::Tab::blank();
        t.doc
            .layout(&mut office_engine::measure::FixedMeasurer::default());
        let limit = t.picture_limit();
        assert!(limit > 1000, "{limit}");
        t.insert_picture(encode(3000, 1500, ImageFormat::Png))
            .unwrap();
        t.doc.select_all();
        let img = t.doc.state().image.expect("the picture");
        assert!(img.width_emu > img.height_emu);
        assert!(t.doc.can_undo());
    }
}
