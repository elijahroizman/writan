// Text recognition for scanned pages, as main's ocr.ts. A page that is mostly
// a picture with little text of its own is read in the background, nearest
// the page on screen first, one page at a time. The words join the page's
// text, so they can be found, selected, copied and highlighted. The file is
// not changed. Windows and macOS read with the system's recognition, Linux
// with the tesseract command when it is installed.
//
// Results are kept by page object and shown size, so moving or deleting pages
// keeps them, and turning a page reads it again.
use crate::Workspace;
use crate::file::{File, Model};
use crate::pdf_selection::{Glyph, PageText};
use anyhow::Result;
use gpui::{Context, Task};
use hayro::hayro_syntax::{Pdf, object::ObjectIdentifier};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;
use std::time::Duration;

/// How long the pages stand still before reading goes on.
const STILL: Duration = Duration::from_millis(1500);
/// Pages checked for scans in one background batch.
const CHECK_BATCH: usize = 16;
/// Recognized text kept for one document.
const WORD_BYTES: usize = 16 << 20;

/// A page by its object and the size it is shown at.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct PageKey {
    id: Option<ObjectIdentifier>,
    index: usize,
    size: (i32, i32),
}
pub fn key(pdf: &Pdf, index: usize) -> Option<PageKey> {
    let page = pdf.pages().get(index)?;
    let id = page.raw().obj_id();
    let (w, h) = page.render_dimensions();
    Some(PageKey {
        id,
        // A page without its own object is told apart by its place.
        index: if id.is_some() { 0 } else { index },
        size: (w.round() as i32, h.round() as i32),
    })
}

/// A word read on a page, in display points, and the line it is on.
#[derive(Clone, Debug, PartialEq)]
pub struct Word {
    pub text: String,
    pub rect: [f32; 4],
    pub line: u32,
}

pub type Snapshot = Arc<HashMap<PageKey, Arc<[Word]>>>;

#[derive(Default)]
pub struct Ocr {
    words: Snapshot,
    bytes: usize,
    /// Pages checked, and whether each is a scan.
    checked: HashMap<PageKey, bool>,
    /// Scans that could not be read.
    gave_up: HashSet<PageKey>,
    failures: usize,
    /// No recognition on this system.
    unavailable: bool,
    running: bool,
    /// The document generation a finished run found nothing left to do in.
    idle: Option<u64>,
    job: Option<Task<()>>,
    /// Scans read so far and in all, while reading goes on.
    pub progress: Option<(usize, usize)>,
}
impl Ocr {
    pub fn is_empty(&self) -> bool {
        self.words.is_empty()
    }
    pub fn snapshot(&self) -> Snapshot {
        self.words.clone()
    }
}

/// A page's text with the words recognized on it after its own.
pub fn page_text(pdf: &Pdf, page: usize, ocr: &Ocr) -> PageText {
    merged(pdf, page, &ocr.words)
}
pub trait SnapshotText {
    fn page_text(&self, pdf: &Pdf, page: usize) -> PageText;
}
impl SnapshotText for Snapshot {
    fn page_text(&self, pdf: &Pdf, page: usize) -> PageText {
        merged(pdf, page, self)
    }
}
fn merged(pdf: &Pdf, page: usize, words: &HashMap<PageKey, Arc<[Word]>>) -> PageText {
    let mut text = crate::convert::page_text(pdf, page);
    if let Some(found) = key(pdf, page).and_then(|k| words.get(&k)) {
        join(&mut text, found);
    }
    text
}
// Appends recognized words: a space between words on a line, a line break
// between lines, and each letter's share of its word's box.
fn join(text: &mut PageText, words: &[Word]) {
    if !text.text.is_empty() && !text.text.ends_with('\n') && !words.is_empty() {
        text.text.push('\n');
    }
    let mut line = None;
    for word in words {
        if let Some(l) = line {
            text.text.push(if l == word.line { ' ' } else { '\n' });
        }
        line = Some(word.line);
        let n = word.text.chars().count().max(1) as f32;
        let [l, t, r, b] = word.rect;
        // Hebrew and Arabic words start at the right.
        let rtl = word
            .text
            .chars()
            .any(|c| matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF));
        for (k, c) in word.text.chars().enumerate() {
            let at = text.text.len();
            text.text.push(c);
            let k = if rtl { n - 1. - k as f32 } else { k as f32 };
            let x0 = l + (r - l) * k / n;
            let x1 = l + (r - l) * (k + 1.) / n;
            text.glyphs.push(Glyph {
                bytes: at..text.text.len(),
                rect: [x0, t, x1, b],
            });
        }
    }
}

// Scan detection, as main's isScannedPage: pictures cover at least 30% of
// the page, and it has fewer than 10 letters of its own or they cover less
// than 3% of it.
#[derive(Default)]
struct Stats {
    pictures: f64,
    letters: usize,
    text: f64,
    page: hayro::kurbo::Rect,
}
impl<'a> hayro::hayro_interpret::Device<'a> for Stats {
    fn draw_path(
        &mut self,
        _: &hayro::kurbo::BezPath,
        _: hayro::hayro_interpret::DrawProps<'a>,
        _: &hayro::hayro_interpret::DrawMode,
    ) {
    }
    fn push_clip_path(&mut self, _: &hayro::hayro_interpret::ClipPath) {}
    fn push_transparency_group(
        &mut self,
        _: f32,
        _: Option<hayro::hayro_interpret::SoftMask<'a>>,
        _: hayro::hayro_interpret::BlendMode,
        _: bool,
        _: bool,
    ) {
    }
    fn draw_glyph_run(
        &mut self,
        run: &hayro::hayro_interpret::font::GlyphRun<'_, 'a>,
        props: hayro::hayro_interpret::DrawProps<'a>,
        _: &hayro::hayro_interpret::DrawMode,
    ) {
        for glyph in run.glyphs() {
            let [_, _, c, d, _, _] = (props.transform * glyph.transform()).as_coeffs();
            let size = (1000. * c.hypot(d)).clamp(0., 1000.);
            let visible = glyph.as_unicode().is_some_and(|u| match u {
                hayro::hayro_interpret::hayro_cmap::BfString::Char(ch) => !ch.is_whitespace(),
                hayro::hayro_interpret::hayro_cmap::BfString::String(s) => !s.trim().is_empty(),
            });
            if visible && size.is_finite() {
                self.letters += 1;
                self.text += size * size * 0.5;
            }
        }
    }
    fn draw_image(
        &mut self,
        image: hayro::hayro_interpret::Image<'a, '_>,
        props: hayro::hayro_interpret::ImageDrawProps<'a>,
    ) {
        let r = props
            .transform
            .transform_rect_bbox(hayro::kurbo::Rect::new(
                0.,
                0.,
                image.width().into(),
                image.height().into(),
            ))
            .intersect(self.page);
        if r.is_finite() && r.width() > 0. && r.height() > 0. {
            self.pictures += r.area();
        }
    }
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}
pub fn scanned(pdf: &Pdf, index: usize) -> bool {
    use hayro::hayro_interpret as pdf_i;
    let Some(page) = pdf.pages().get(index) else {
        return false;
    };
    // A page with no pictures in its resources isn't a scan.
    if page.resources().x_objects.is_empty() {
        return false;
    }
    let (w, h) = page.render_dimensions();
    let area = f64::from(w) * f64::from(h);
    if !(area > 0. && area.is_finite()) {
        return false;
    }
    let bounds = hayro::kurbo::Rect::new(0., 0., w.into(), h.into());
    let cache = pdf_i::InterpreterCache::default();
    let mut ctx = pdf_i::Context::new(
        pdf_i::TransformExt::to_kurbo(&page.initial_transform(true)),
        bounds,
        &cache,
        page.xref(),
        Default::default(),
    );
    let mut stats = Stats {
        page: bounds,
        ..Default::default()
    };
    pdf_i::interpret_page(page, &mut ctx, &mut stats);
    stats.pictures / area >= 0.3 && (stats.letters < 10 || stats.text / area < 0.03)
}

/// Main's text recognition languages: Tesseract's code, the name and the
/// language tag macOS and Windows use.
pub const LANGUAGES: [(&str, &str, &str); 12] = [
    ("eng", "English", "en"),
    ("heb", "Hebrew", "he"),
    ("ara", "Arabic", "ar"),
    ("fra", "French", "fr"),
    ("deu", "German", "de"),
    ("spa", "Spanish", "es"),
    ("ita", "Italian", "it"),
    ("por", "Portuguese", "pt"),
    ("rus", "Russian", "ru"),
    ("chi_sim", "Chinese Simplified", "zh-Hans"),
    ("jpn", "Japanese", "ja"),
    ("kor", "Korean", "ko"),
];

pub fn language_name(code: &str) -> &'static str {
    LANGUAGES.iter().find(|l| l.0 == code).map_or("", |l| l.1)
}

/// The languages this computer reads, by Tesseract's codes: those the
/// system's recognition reads on macOS and Windows, and Tesseract's installed
/// ones on Linux.
pub fn system_languages() -> Vec<String> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let tags = writan_services::system_ocr::ocr_languages();
        LANGUAGES
            .iter()
            .filter(|(_, _, tag)| {
                let primary = tag.split('-').next().unwrap_or(tag);
                tags.iter().any(|t| {
                    t.eq_ignore_ascii_case(tag)
                        || t.split('-')
                            .next()
                            .is_some_and(|p| p.eq_ignore_ascii_case(primary))
                })
            })
            .map(|l| l.0.to_owned())
            .collect()
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let Ok(out) = std::process::Command::new("tesseract")
            .arg("--list-langs")
            .output()
        else {
            return vec![];
        };
        let text = String::from_utf8_lossy(&out.stdout);
        LANGUAGES
            .iter()
            .filter(|l| text.lines().any(|line| line.trim() == l.0))
            .map(|l| l.0.to_owned())
            .collect()
    }
}

static CHOSEN: std::sync::RwLock<Vec<String>> = std::sync::RwLock::new(Vec::new());

/// The languages Settings › Scanned PDFs chose, for recognition to read in.
pub fn set_languages(codes: &[String]) {
    if let Ok(mut chosen) = CHOSEN.write() {
        *chosen = codes.to_vec()
    }
}

fn chosen() -> Vec<String> {
    CHOSEN.read().map(|c| c.clone()).unwrap_or_default()
}

/// What recognition found in a grayscale picture: each word's text, box in
/// pixels and line.
pub fn recognize_words(gray: &image::GrayImage) -> Result<Vec<(String, [f32; 4], u32)>> {
    #[cfg(any(windows, target_os = "macos"))]
    {
        let tags: Vec<String> = chosen()
            .iter()
            .filter_map(|c| LANGUAGES.iter().find(|l| l.0 == c))
            .map(|l| l.2.to_owned())
            .collect();
        let page = writan_services::system_ocr::ocr_recognize(
            gray.as_raw(),
            gray.width(),
            gray.height(),
            1,
            &tags,
        )
        .map_err(anyhow::Error::msg)?;
        let value = serde_json::to_value(&page)?;
        let mut out = vec![];
        let mut line = 0;
        let list = |v: &serde_json::Value, k: &str| v[k].as_array().cloned().unwrap_or_default();
        for block in list(&value, "blocks") {
            for para in list(&block, "paragraphs") {
                for l in list(&para, "lines") {
                    for word in list(&l, "words") {
                        let b = &word["bbox"];
                        let f = |k: &str| b[k].as_f64().unwrap_or(0.) as f32;
                        let text = word["text"].as_str().unwrap_or("").trim().to_string();
                        if !text.is_empty() {
                            let (x, y) = (f("x"), f("y"));
                            out.push((text, [x, y, x + f("w"), y + f("h")], line));
                        }
                    }
                    line += 1;
                }
            }
        }
        Ok(out)
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let input = tempfile::Builder::new().suffix(".png").tempfile()?;
        let mut png = std::io::Cursor::new(Vec::new());
        gray.write_to(&mut png, image::ImageFormat::Png)?;
        std::fs::write(input.path(), png.into_inner())?;
        let langs = chosen().join("+");
        let mut tesseract = std::process::Command::new("tesseract");
        tesseract.arg(input.path()).arg("stdout");
        if !langs.is_empty() {
            tesseract.arg("-l").arg(langs);
        }
        let output = tesseract
            .arg("tsv")
            // One thread, so reading in the background leaves the rest of the
            // machine to the app.
            .env("OMP_THREAD_LIMIT", "1")
            .output()
            .map_err(|e| {
                if e.kind() == std::io::ErrorKind::NotFound {
                    anyhow::Error::new(Unavailable)
                } else {
                    anyhow::anyhow!("Couldn't start Tesseract: {e}")
                }
            })?;
        anyhow::ensure!(
            output.status.success(),
            "{}",
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(parse_tsv(&String::from_utf8_lossy(&output.stdout)))
    }
}
/// Recognized words as Word fragments: one per line, read off a picture.
pub fn fragments(words: &[Word]) -> Vec<serde_json::Value> {
    let mut out = vec![];
    let mut k = 0;
    while k < words.len() {
        let line = words[k].line;
        let end = words[k..]
            .iter()
            .position(|w| w.line != line)
            .map_or(words.len(), |n| k + n);
        let part = &words[k..end];
        let x0 = part.iter().map(|w| w.rect[0]).fold(f32::MAX, f32::min);
        let y0 = part.iter().map(|w| w.rect[1]).fold(f32::MAX, f32::min);
        let x1 = part.iter().map(|w| w.rect[2]).fold(f32::MIN, f32::max);
        let y1 = part.iter().map(|w| w.rect[3]).fold(f32::MIN, f32::max);
        let size = (y1 - y0) * 0.8;
        let text = part
            .iter()
            .map(|w| w.text.as_str())
            .collect::<Vec<_>>()
            .join(" ");
        let rtl = text
            .chars()
            .any(|c| matches!(c as u32, 0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF));
        out.push(
            serde_json::json!({"x": x0, "y": y0, "w": x1 - x0, "h": y1 - y0,
            "baseline": y1 - (y1 - y0) * 0.2, "size": size, "rtl": rtl, "ocr": true,
            "spans": [{"text": text, "size": size, "x": x0, "w": x1 - x0}]}),
        );
        k = end;
    }
    out
}

#[derive(Debug)]
pub struct Unavailable;
impl std::fmt::Display for Unavailable {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "Text recognition isn't available")
    }
}
impl std::error::Error for Unavailable {}

// Tesseract's TSV: level 5 rows are words; block, paragraph and line numbers
// tell the lines apart.
#[cfg_attr(any(windows, target_os = "macos"), allow(dead_code))]
fn parse_tsv(tsv: &str) -> Vec<(String, [f32; 4], u32)> {
    let mut out = vec![];
    let mut lines = HashMap::new();
    for row in tsv.lines().skip(1) {
        let f = row.split('\t').collect::<Vec<_>>();
        if f.len() < 12 || f[0] != "5" {
            continue;
        }
        let text = f[11].trim();
        let n = |i: usize| f[i].parse::<f32>().unwrap_or(0.);
        if text.is_empty() || n(8) <= 0. || n(9) <= 0. {
            continue;
        }
        let next = lines.len() as u32;
        let line = *lines.entry((f[2], f[3], f[4])).or_insert(next);
        out.push((
            text.to_string(),
            [n(6), n(7), n(6) + n(8), n(7) + n(9)],
            line,
        ));
    }
    out
}

/// Reads one page: draws it in gray at about 220 dpi, no side over 2800
/// pixels, and leaves out words where the page has text of its own.
pub fn read_page(pdf: &Pdf, index: usize) -> Result<Vec<Word>> {
    let page = pdf
        .pages()
        .get(index)
        .ok_or_else(|| anyhow::anyhow!("Missing page"))?;
    let (w, h) = page.render_dimensions();
    let scale = (220f32 / 72.).min(2800. / w.max(h).max(1.));
    let pixmap = crate::picture::pixmap(pdf, index, w * scale)?;
    let (pw, ph) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
    let rgba = pixmap.data_as_u8_slice();
    let gray = image::GrayImage::from_fn(pw, ph, |x, y| {
        let i = ((y * pw + x) * 4) as usize;
        let (r, g, b) = (rgba[i] as u32, rgba[i + 1] as u32, rgba[i + 2] as u32);
        image::Luma([((r * 299 + g * 587 + b * 114) / 1000) as u8])
    });
    drop(pixmap);
    let found = recognize_words(&gray)?;
    let own = crate::convert::page_text(pdf, index)
        .glyphs
        .into_iter()
        .map(|g| g.rect)
        .collect::<Vec<_>>();
    let (sx, sy) = (w / pw as f32, h / ph as f32);
    Ok(found
        .into_iter()
        .map(|(text, [l, t, r, b], line)| Word {
            text,
            rect: [l * sx, t * sy, r * sx, b * sy],
            line,
        })
        .filter(|word| {
            let [l, t, r, b] = word.rect;
            let (cx, cy) = ((l + r) / 2., (t + b) / 2.);
            r > l
                && b > t
                && !own
                    .iter()
                    .any(|o| cx >= o[0] && cx <= o[2] && cy >= o[1] && cy <= o[3])
        })
        .collect())
}

enum Work {
    Check(Arc<Pdf>, Vec<(usize, PageKey)>),
    Read(Arc<Pdf>, usize, PageKey),
}
enum Next {
    Work(Work),
    /// Everything is checked and read in this document generation.
    Done(u64),
    /// The tab is in the background.
    Pause,
}
enum Done {
    Checked(Vec<(PageKey, bool)>),
    Read(usize, PageKey, Result<Vec<Word>>),
}

impl Workspace {
    /// Starts reading the shown PDF's scans in the background, if any are left.
    pub(crate) fn pump_ocr(&mut self, cx: &mut Context<Self>) {
        let Some(File::Other(n)) = self.tabs.get_mut(self.active) else {
            return;
        };
        let Model::Picture(p) = &mut n.model else {
            return;
        };
        if !p.pdf() {
            return;
        }
        let generation = p.generation;
        let ocr = &mut p.extra.ocr;
        if ocr.running || ocr.unavailable || ocr.idle == Some(generation) {
            return;
        }
        ocr.running = true;
        let id = p.extra.id;
        let executor = cx.background_executor().clone();
        ocr.job = Some(cx.spawn(async move |this, cx| {
            // The pages on screen are drawn first.
            executor.timer(Duration::from_millis(800)).await;
            loop {
                // Reading waits while the pages scroll, so drawing them comes first.
                let Ok(still) = this.update(cx, |a, _| a.pdf_still()) else {
                    return;
                };
                if still < STILL {
                    executor.timer(STILL - still).await;
                    continue;
                }
                let Ok(next) = this.update(cx, |a, _| a.ocr_next(id)) else {
                    return;
                };
                let work = match next {
                    Next::Work(work) => work,
                    // Nothing left to read until the pages change.
                    Next::Done(generation) => {
                        let _ = this.update(cx, |a, _| {
                            if let Some(p) = a.picture_by_id(id) {
                                p.extra.ocr.idle = Some(generation);
                            }
                        });
                        break;
                    }
                    Next::Pause => break,
                };
                let done = executor
                    .spawn(async move {
                        match work {
                            Work::Check(pdf, pages) => Done::Checked(
                                pages
                                    .into_iter()
                                    .map(|(i, k)| (k, scanned(&pdf, i)))
                                    .collect(),
                            ),
                            Work::Read(pdf, i, k) => Done::Read(i, k, read_page(&pdf, i)),
                        }
                    })
                    .await;
                if this.update(cx, |a, cx| a.ocr_done(id, done, cx)).is_err() {
                    return;
                }
            }
            let _ = this.update(cx, |a, cx| {
                if let Some(p) = a.picture_by_id(id) {
                    p.extra.ocr.running = false;
                    p.extra.ocr.progress = None;
                }
                cx.notify();
            });
        }));
    }
    fn pdf_still(&self) -> Duration {
        match self.tabs.get(self.active) {
            Some(File::Other(n)) => n.pages.as_ref().map_or(STILL, |p| p.still()),
            _ => STILL,
        }
    }
    fn picture_by_id(
        &mut self,
        id: u64,
    ) -> Option<&mut crate::picture::Picture<crate::file::PictureImage>> {
        self.tabs
            .iter_mut()
            .find_map(|t| match &mut t.native()?.model {
                Model::Picture(p) if p.extra.id == id => Some(&mut **p),
                _ => None,
            })
    }
    // The next page to check or read, nearest the current page. Reading
    // pauses while the tab is in the background.
    fn ocr_next(&mut self, id: u64) -> Next {
        let Some(File::Other(n)) = self.tabs.get_mut(self.active) else {
            return Next::Pause;
        };
        let Model::Picture(p) = &mut n.model else {
            return Next::Pause;
        };
        if p.extra.id != id {
            return Next::Pause;
        }
        let Some(pdf) = p.document() else {
            return Next::Pause;
        };
        let generation = p.generation;
        let here = p.page;
        let mut order = (0..p.count).collect::<Vec<_>>();
        order.sort_by_key(|i| i.abs_diff(here));
        let keys = order
            .into_iter()
            .filter_map(|i| Some((i, key(&pdf, i)?)))
            .collect::<Vec<_>>();
        let ocr = &mut p.extra.ocr;
        let unchecked = keys
            .iter()
            .filter(|(_, k)| !ocr.checked.contains_key(k))
            .take(CHECK_BATCH)
            .copied()
            .collect::<Vec<_>>();
        if !unchecked.is_empty() {
            return Next::Work(Work::Check(pdf, unchecked));
        }
        let scans = keys
            .iter()
            .filter(|(_, k)| ocr.checked.get(k) == Some(&true))
            .collect::<Vec<_>>();
        let done = scans
            .iter()
            .filter(|(_, k)| ocr.words.contains_key(k) || ocr.gave_up.contains(k))
            .count();
        let next = scans
            .iter()
            .find(|(_, k)| !ocr.words.contains_key(k) && !ocr.gave_up.contains(k))
            .map(|&&(i, k)| (i, k));
        let Some((i, k)) = next.filter(|_| ocr.bytes <= WORD_BYTES) else {
            return Next::Done(generation);
        };
        ocr.progress = Some((done, scans.len()));
        Next::Work(Work::Read(pdf, i, k))
    }
    fn ocr_done(&mut self, id: u64, done: Done, cx: &mut Context<Self>) {
        let Some(p) = self.picture_by_id(id) else {
            return;
        };
        match done {
            Done::Checked(found) => p.extra.ocr.checked.extend(found),
            Done::Read(index, key, Ok(words)) => {
                let ocr = &mut p.extra.ocr;
                ocr.failures = 0;
                ocr.bytes += words.iter().map(|w| w.text.len() + 32).sum::<usize>();
                Arc::make_mut(&mut ocr.words).insert(key, words.into());
                if let Some((done, total)) = &mut ocr.progress {
                    *done = (*done + 1).min(*total);
                }
                // The page's text now has the words. The kept text of other
                // pages comes back from the file when needed.
                if p.document()
                    .is_some_and(|pdf| self::key(&pdf, index) == Some(key))
                {
                    p.texts.clear();
                    crate::pdf_find::page_changed(p, index);
                }
                cx.notify();
            }
            Done::Read(_, key, Err(e)) => {
                let ocr = &mut p.extra.ocr;
                if e.downcast_ref::<Unavailable>().is_some() {
                    ocr.unavailable = true;
                    ocr.progress = None;
                    return;
                }
                // A page that won't read is tried three times, then skipped.
                ocr.failures += 1;
                if ocr.failures >= 3 {
                    ocr.failures = 0;
                    ocr.gave_up.insert(key);
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Word, join, parse_tsv};
    use crate::pdf_selection::PageText;

    #[test]
    fn recognized_words_join_the_page_text_in_lines() {
        let tsv = "level\tpage_num\tblock_num\tpar_num\tline_num\tword_num\tleft\ttop\twidth\theight\tconf\ttext\n\
            1\t1\t0\t0\t0\t0\t0\t0\t100\t100\t-1\t\n\
            5\t1\t1\t1\t1\t1\t10\t10\t40\t10\t96\tHello\n\
            5\t1\t1\t1\t1\t2\t60\t10\t40\t10\t95\tworld\n\
            5\t1\t1\t1\t2\t1\t10\t30\t20\t10\t91\tAgain\n";
        let words = parse_tsv(tsv);
        assert_eq!(words.len(), 3);
        assert_eq!((words[1].2, words[2].2), (0, 1));
        let mut text = PageText {
            text: "7".into(),
            ..Default::default()
        };
        let words = words
            .into_iter()
            .map(|(text, rect, line)| Word { text, rect, line })
            .collect::<Vec<_>>();
        join(&mut text, &words);
        assert_eq!(text.text, "7\nHello world\nAgain");
        // Each letter has its share of the word's box.
        let h = &text.glyphs[0];
        assert_eq!(&text.text[h.bytes.clone()], "H");
        assert_eq!(h.rect, [10., 10., 18., 20.]);
        assert_eq!(text.boxes(2..13).len(), 2);
    }
}
