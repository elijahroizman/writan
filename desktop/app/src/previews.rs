// Home's previews, as main's src/lib/previews: a small picture of a file's
// first page, slide or sheet, drawn while it's open, so Home's Recent cards
// show what each file looks like. A preview is drawn a moment after a file
// opens or saves, only when it has no unsaved changes, and only when the file
// changed since its last preview. The page is painted as PDF export paints
// it and turned into pixels off the main thread. One PNG per recent file is
// kept in the profile, and a file that leaves the Recent list loses its own.
use crate::{File, Model, Workspace, paint::Host};
use gpui::{Context, Window};
use std::{
    path::{Path, PathBuf},
    time::Duration,
};

/// Main waits this long after opening, and after saving, before drawing.
const FIRST_DELAY: Duration = Duration::from_millis(1500);
/// While a PDF's pages are being drawn, the preview waits this long again,
/// up to `WAITS` times, so it doesn't decode a page beside them.
const WAIT: Duration = Duration::from_millis(500);
const WAITS: u32 = 20;
/// Wide enough for a card on a 2× screen.
const WIDTH: f32 = 360.;

fn dir() -> Option<PathBuf> {
    crate::storage::profile().map(|p| p.join("previews"))
}

fn key(file: &Path) -> String {
    blake3::hash(file.to_string_lossy().as_bytes()).to_hex()[..16].to_owned()
}

/// What the file on disk is now: its size and time. A new one draws again.
fn stamp(file: &Path) -> Option<String> {
    let meta = std::fs::metadata(file).ok()?;
    let modified = meta
        .modified()
        .ok()?
        .duration_since(std::time::UNIX_EPOCH)
        .ok()?
        .as_millis();
    Some(format!("{}-{modified}", meta.len()))
}

/// Every preview there is, by file key: read once when Home shows, and again
/// after a preview is drawn.
pub fn index() -> std::collections::HashMap<String, PathBuf> {
    let mut out = std::collections::HashMap::new();
    for entry in dir()
        .and_then(|d| std::fs::read_dir(d).ok())
        .into_iter()
        .flatten()
        .flatten()
    {
        let name = entry.file_name().to_string_lossy().into_owned();
        if let Some((k, _)) = name.split_once('-') {
            out.insert(k.to_owned(), entry.path());
        }
    }
    out
}

/// `file`'s preview in an index.
pub fn find<'a>(
    index: &'a std::collections::HashMap<String, PathBuf>,
    file: &Path,
) -> Option<&'a PathBuf> {
    index.get(&key(file))
}

/// The preview of `file`, when one was drawn: `<key>-<stamp>.png`, so a new
/// picture is a new file and never an old one from an image cache.
fn stored(file: &Path) -> Option<PathBuf> {
    let prefix = format!("{}-", key(file));
    std::fs::read_dir(dir()?)
        .ok()?
        .flatten()
        .map(|e| e.path())
        .find(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.starts_with(&prefix))
        })
}

fn path_for(file: &Path, stamp: &str) -> Option<PathBuf> {
    Some(dir()?.join(format!(
        "{}-{}.png",
        key(file),
        blake3::hash(stamp.as_bytes()).to_hex()[..12].to_owned()
    )))
}

/// Deletes the previews of files no longer on the Recent list.
pub fn prune(recent: &[PathBuf]) {
    let Some(dir) = dir() else { return };
    let keep: Vec<String> = recent.iter().map(|p| key(p)).collect();
    for entry in std::fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if !keep.iter().any(|k| name.starts_with(&format!("{k}-"))) {
            let _ = std::fs::remove_file(entry.path());
        }
    }
}

/// What the page looks like in PDF, to raster off the main thread.
enum Source {
    Pdf(Vec<u8>),
    /// An open PDF's own parsed document, so the file isn't copied and parsed again.
    Document(std::sync::Arc<hayro::hayro_syntax::Pdf>),
    /// The first page as the tab drew it for the screen, in BGRA.
    Drawn(std::sync::Arc<gpui::RenderImage>),
    Image(Vec<u8>),
}

/// The first page as a one-page PDF, or the file's own bytes.
fn source(file: &mut File, host: &mut Host) -> Option<Source> {
    match file {
        File::Word(t) => {
            let p = t.doc.paint(host, 0);
            t.styles.extend(t.doc.new_styles());
            let page = office_pdf::PdfPageInput {
                width_pt: p.width * 0.75,
                height_pt: p.height * 0.75,
                scale_x: 0.75,
                scale_y: 0.75,
                offset_x_pt: 0.,
                offset_y_pt: 0.,
                clip_rect_px: None,
                items: serde_json::from_value(serde_json::to_value(p.items).ok()?).ok()?,
                svgs: vec![],
            };
            let r = crate::pdf::render(vec![page], &t.styles, &t.doc.doc);
            r.ok().map(Source::Pdf)
        }
        File::Other(n) => match &mut n.model {
            Model::Slides(v) => {
                let first = (0..v.slides().len()).find(|i| !v.slides()[*i].hidden)?;
                let slide = v.paint(host, first);
                n.styles.extend(v.new_styles());
                let page = office_pdf::PdfPageInput {
                    width_pt: slide.width * 0.75,
                    height_pt: slide.height * 0.75,
                    scale_x: 0.75,
                    scale_y: 0.75,
                    offset_x_pt: 0.,
                    offset_y_pt: 0.,
                    clip_rect_px: None,
                    items: serde_json::from_value(serde_json::to_value(slide.items).ok()?).ok()?,
                    svgs: vec![],
                };
                crate::pdf::render(vec![page], &n.styles, &v.doc)
                    .ok()
                    .map(Source::Pdf)
            }
            Model::Sheet(v) => {
                let (mut pages, styles, media) =
                    crate::sheet_pdf::pages(v, &mut n.styles, host).ok()?;
                pages.truncate(1);
                crate::pdf::render_with(pages, &styles, media)
                    .ok()
                    .map(Source::Pdf)
            }
            Model::Picture(p) if p.pdf() => {
                let drawn = n
                    .pages
                    .as_ref()
                    .and_then(|pages| pages.first_page(WIDTH as u32));
                match (drawn, p.document()) {
                    (Some(image), _) => Some(Source::Drawn(image)),
                    (None, Some(doc)) => Some(Source::Document(doc)),
                    (None, None) => p.bytes("pdf").ok().map(Source::Pdf),
                }
            }
            Model::Picture(_) => n
                .path
                .as_ref()
                .and_then(|p| std::fs::read(p).ok())
                .map(Source::Image),
            _ => None,
        },
    }
}

/// The picture, `WIDTH` wide, as PNG.
fn raster(source: Source) -> Option<Vec<u8>> {
    let image = match source {
        Source::Pdf(bytes) => {
            let pdf = hayro::hayro_syntax::Pdf::new(bytes).ok()?;
            return first_page(&pdf);
        }
        Source::Document(pdf) => return first_page(&pdf),
        Source::Drawn(page) => return drawn_page(&page),
        Source::Image(bytes) => image::load_from_memory(&bytes).ok()?,
    };
    let thumb = image.thumbnail(WIDTH as u32, WIDTH as u32);
    let mut out = std::io::Cursor::new(Vec::new());
    thumb.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// A page drawn for the screen, scaled to `WIDTH` wide, as PNG.
fn drawn_page(page: &gpui::RenderImage) -> Option<Vec<u8>> {
    let size = page.size(0);
    let (w, h) = (size.width.0 as u32, size.height.0 as u32);
    let bgra = image::ImageBuffer::<image::Rgba<u8>, _>::from_raw(w, h, page.as_bytes(0)?)?;
    let height = (WIDTH * h as f32 / w.max(1) as f32).round().max(1.) as u32;
    let mut thumb = image::imageops::thumbnail(&bgra, WIDTH as u32, height);
    // GPUI keeps pixels as BGRA.
    for pixel in thumb.pixels_mut() {
        pixel.0.swap(0, 2)
    }
    let mut out = std::io::Cursor::new(Vec::new());
    thumb.write_to(&mut out, image::ImageFormat::Png).ok()?;
    Some(out.into_inner())
}

/// A PDF's first page, `WIDTH` wide, as PNG.
fn first_page(pdf: &hayro::hayro_syntax::Pdf) -> Option<Vec<u8>> {
    let page = pdf.pages().first()?;
    let (width, _) = page.render_dimensions();
    let scale = WIDTH / width;
    let settings = hayro::PixmapSettings {
        x_scale: scale,
        y_scale: scale,
        bg_color: hayro::vello_cpu::color::palette::css::WHITE,
    };
    hayro::render(
        page,
        &hayro::RenderCache::new(),
        &Default::default(),
        &Default::default(),
        &settings,
    )
    .into_png()
    .ok()
}

impl Workspace {
    /// Draws tab `index`'s preview a moment from now, if it still needs one then.
    pub fn schedule_preview(&mut self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(path) = self.tabs.get(index).and_then(File::path).cloned() else {
            return;
        };
        self.preview_after(path, FIRST_DELAY, WAITS, window, cx)
    }

    fn preview_after(
        &mut self,
        path: PathBuf,
        delay: Duration,
        waits: u32,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            cx.background_executor().timer(delay).await;
            let _ = this.update_in(cx, |this, w, cx| this.draw_preview(path, waits, w, cx));
        })
        .detach()
    }

    fn draw_preview(&mut self, path: PathBuf, waits: u32, w: &mut Window, cx: &mut Context<Self>) {
        let path = path.as_path();
        // Only a file on the Recent list, with nothing unsaved, whose picture is out of date.
        if !self.prefs.recent.iter().any(|p| p == path) {
            return;
        }
        let Some(i) = self
            .tabs
            .iter()
            .position(|t| t.path().map(PathBuf::as_path) == Some(path))
        else {
            return;
        };
        if self.tabs[i].dirty(cx) {
            return;
        }
        let (Some(stamp), Some(_)) = (stamp(path), dir()) else {
            return;
        };
        let Some(target) = path_for(path, &stamp) else {
            return;
        };
        if target.exists() {
            return;
        }
        // A PDF's preview comes from its first page as drawn on screen, or
        // is drawn once no page is: two at once would hold two decoded scans.
        if let File::Other(n) = &self.tabs[i]
            && let Some(pages) = &n.pages
            && pages.busy()
            && waits > 0
        {
            return self.preview_after(path.to_path_buf(), WAIT, waits - 1, w, cx);
        }
        let mut host = Host(w.text_system().clone());
        let Some(source) = source(&mut self.tabs[i], &mut host) else {
            return;
        };
        let old = stored(path);
        cx.spawn_in(w, async move |this, cx| {
            let png = cx
                .background_executor()
                .spawn(async move { raster(source) })
                .await;
            let Some(png) = png else { return };
            let saved = target
                .parent()
                .is_some_and(|d| std::fs::create_dir_all(d).is_ok())
                && std::fs::write(&target, png).is_ok();
            if saved && let Some(old) = old.filter(|o| *o != target) {
                let _ = std::fs::remove_file(old);
            }
            let _ = this.update(cx, |this, cx| {
                this.previews = None;
                cx.notify()
            });
        })
        .detach()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_pdf_page_becomes_a_card_sized_picture() {
        let mut word = crate::Tab::blank();
        word.doc.insert_text("Preview");
        let bytes = word
            .pdf(&mut office_engine::measure::FixedMeasurer::default())
            .unwrap();
        let png = raster(Source::Pdf(bytes)).unwrap();
        let image = image::load_from_memory(&png).unwrap();
        assert_eq!(image.width(), WIDTH as u32);
        assert!(image.height() > image.width());
    }

    #[test]
    fn a_drawn_page_becomes_a_card_sized_picture() {
        // A red page 720 by 932 pixels, in GPUI's BGRA.
        let page = image::RgbaImage::from_pixel(720, 932, image::Rgba([0, 0, 255, 255]));
        let page = gpui::RenderImage::new([image::Frame::new(page)]);
        let png = drawn_page(&page).unwrap();
        let image = image::load_from_memory(&png).unwrap().into_rgba8();
        assert_eq!(image.dimensions(), (WIDTH as u32, 466));
        assert_eq!(image.get_pixel(10, 10).0, [255, 0, 0, 255]);
    }

    #[test]
    fn each_file_has_its_own_key() {
        assert_ne!(key(Path::new("/a/b.docx")), key(Path::new("/a/c.docx")));
        assert_eq!(key(Path::new("/a/b.docx")).len(), 16);
    }
}
