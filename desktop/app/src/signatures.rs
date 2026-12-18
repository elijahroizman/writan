// Signatures and initials you've made, kept on this computer in the app's
// profile, never in a document until placed. Each is a PNG with see-through
// paper, as on main. The pad makes one by drawing or from a picture.
use crate::{Context, Window, Workspace};
use anyhow::{Context as _, Result, ensure};
use std::io::Write as _;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

/// The oldest of a kind goes once there are more than this many.
const MAX_PER_KIND: usize = 6;
/// The pad's drawing area, in its own pixels.
pub const PAD_W: f32 = 640.;
pub const PAD_H: f32 = 220.;
pub const INKS: [u32; 3] = [0x000000, 0x1f3a93, 0x2f6fed];

#[derive(Clone, Debug, serde::Serialize, serde::Deserialize)]
pub struct Entry {
    pub id: String,
    pub initials: bool,
    pub width: u32,
    pub height: u32,
}
pub struct Saved {
    pub id: String,
    pub initials: bool,
    pub width: u32,
    pub height: u32,
    pub png: Vec<u8>,
}

fn dir() -> Option<PathBuf> {
    crate::storage::profile().map(|p| p.join("signatures"))
}
/// Saved signatures and initials, newest first.
pub fn list() -> Vec<Entry> {
    dir().map(|d| list_in(&d)).unwrap_or_default()
}
fn list_in(dir: &Path) -> Vec<Entry> {
    std::fs::read(dir.join("index.json"))
        .ok()
        .and_then(|b| serde_json::from_slice::<Vec<Entry>>(&b).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.id.chars().all(|c| c.is_ascii_alphanumeric()) && !e.id.is_empty())
        .collect()
}
// The index is replaced whole, through a temporary file, so a crash leaves
// the old one or the new one.
fn write_list(dir: &Path, list: &[Entry]) -> Result<()> {
    std::fs::create_dir_all(dir)?;
    let mut f = tempfile::NamedTempFile::new_in(dir)?;
    f.write_all(&serde_json::to_vec(list)?)?;
    f.persist(dir.join("index.json"))?;
    *SHOWN.lock().unwrap_or_else(|e| e.into_inner()) = None;
    Ok(())
}

/// A saved signature and its picture, as the Sign section shows it.
pub type Shown = Arc<[(Entry, Option<Arc<gpui::Image>>)]>;
// Read once and again after each change, not on every frame.
static SHOWN: Mutex<Option<(PathBuf, Shown)>> = Mutex::new(None);

/// Saved signatures and their pictures, newest first.
pub fn shown() -> Shown {
    let Some(dir) = dir() else {
        return Arc::new([]);
    };
    let mut cache = SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, list)) = cache.as_ref()
        && *at == dir
    {
        return list.clone();
    }
    let list: Shown = list_in(&dir)
        .into_iter()
        .map(|e| {
            let png = std::fs::read(dir.join(format!("{}.png", e.id))).ok();
            let image =
                png.map(|png| Arc::new(gpui::Image::from_bytes(gpui::ImageFormat::Png, png)));
            (e, image)
        })
        .collect();
    *cache = Some((dir, list.clone()));
    list
}
pub fn load(id: &str) -> Result<Saved> {
    let entry = list()
        .into_iter()
        .find(|e| e.id == id)
        .context("That signature is gone")?;
    let png = std::fs::read(
        dir()
            .context("No profile directory")?
            .join(format!("{id}.png")),
    )?;
    Ok(Saved {
        id: entry.id,
        initials: entry.initials,
        width: entry.width,
        height: entry.height,
        png,
    })
}
pub fn add(initials: bool, png: Vec<u8>, width: u32, height: u32) -> Result<Saved> {
    add_in(
        &dir().context("No profile directory")?,
        initials,
        png,
        width,
        height,
    )
}
fn add_in(dir: &Path, initials: bool, png: Vec<u8>, width: u32, height: u32) -> Result<Saved> {
    std::fs::create_dir_all(dir)?;
    let id = crate::annotation::unique_name()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>();
    crate::document::write_new(&dir.join(format!("{id}.png")), &png)?;
    let mut entries = list_in(dir);
    let same = entries.iter().filter(|e| e.initials == initials).count();
    if same >= MAX_PER_KIND
        && let Some(old) = entries.iter().rposition(|e| e.initials == initials)
    {
        let old = entries.remove(old);
        let _ = std::fs::remove_file(dir.join(format!("{}.png", old.id)));
    }
    entries.insert(
        0,
        Entry {
            id: id.clone(),
            initials,
            width,
            height,
        },
    );
    write_list(dir, &entries)?;
    Ok(Saved {
        id,
        initials,
        width,
        height,
        png,
    })
}
pub fn forget(id: &str) -> Result<()> {
    forget_in(&dir().context("No profile directory")?, id)
}
fn forget_in(dir: &Path, id: &str) -> Result<()> {
    let mut entries = list_in(dir);
    entries.retain(|e| e.id != id);
    write_list(dir, &entries)?;
    let _ = std::fs::remove_file(dir.join(format!("{id}.png")));
    Ok(())
}
/// Today's date as the system writes it.
pub fn today() -> String {
    let now = time::OffsetDateTime::now_local().unwrap_or_else(|_| time::OffsetDateTime::now_utc());
    let d = now.date();
    if cfg!(target_os = "windows") || std::env::var("LANG").is_ok_and(|l| l.starts_with("en_US")) {
        format!("{}/{}/{}", d.month() as u8, d.day(), d.year())
    } else {
        format!("{:02}/{:02}/{}", d.day(), d.month() as u8, d.year())
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Mode {
    Draw,
    Type,
    Picture,
}

/// main's four handwriting styles, with the system fonts that draw each
/// on macOS, Windows and Linux.
pub const SCRIPTS: [(&str, &[&str]); 4] = [
    (
        "Flowing",
        &[
            "/System/Library/Fonts/Supplemental/SnellRoundhand.ttc",
            "C:\\Windows\\Fonts\\segoesc.ttf",
        ],
    ),
    (
        "Neat",
        &[
            "/System/Library/Fonts/Supplemental/Bradley Hand Bold.ttf",
            "C:\\Windows\\Fonts\\segoepr.ttf",
            "/usr/share/fonts/truetype/comic-neue/ComicNeue-Regular.ttf",
            "/usr/share/fonts/opentype/comic-neue/ComicNeue-Regular.otf",
        ],
    ),
    (
        "Formal",
        &[
            "/System/Library/Fonts/Supplemental/Apple Chancery.ttf",
            "C:\\Windows\\Fonts\\LHANDW.TTF",
            "C:\\Windows\\Fonts\\PALSCRI.TTF",
        ],
    ),
    (
        "Marker",
        &[
            "/System/Library/Fonts/Noteworthy.ttc",
            "C:\\Windows\\Fonts\\Inkfree.ttf",
            "/usr/share/fonts/truetype/comic-neue/ComicNeue-Bold.ttf",
        ],
    ),
];
// URW's chancery face ships with Ghostscript on most Linux systems.
const LINUX_SCRIPT: [&str; 3] = [
    "/usr/share/fonts/opentype/urw-base35/Z003-MediumItalic.otf",
    "/usr/share/fonts/urw-base35/Z003-MediumItalic.otf",
    "/usr/share/fonts/OTF/Z003-MediumItalic.otf",
];

fn script_font(style: usize) -> std::sync::Arc<Vec<u8>> {
    use std::sync::{Arc, Mutex, OnceLock};
    type Fonts = Vec<Option<Arc<Vec<u8>>>>;
    static FONTS: OnceLock<Mutex<Fonts>> = OnceLock::new();
    let fonts = FONTS.get_or_init(|| Mutex::new(vec![None; SCRIPTS.len()]));
    let mut fonts = fonts.lock().unwrap_or_else(|e| e.into_inner());
    let style = style.min(SCRIPTS.len() - 1);
    if let Some(font) = &fonts[style] {
        return font.clone();
    }
    let found = SCRIPTS[style]
        .1
        .iter()
        .chain(LINUX_SCRIPT.iter())
        .map(|path| {
            // Windows may live on another drive.
            match (path.strip_prefix("C:\\Windows"), std::env::var("WINDIR")) {
                (Some(rest), Ok(dir)) => format!("{dir}{rest}"),
                _ => path.to_string(),
            }
        })
        .find_map(|path| std::fs::read(path).ok())
        .filter(|data| ttf_parser::Face::parse(data, 0).is_ok())
        .or_else(|| {
            // No handwriting face: the bundled italic serif.
            crate::pdf::fonts()
                .remove("caladea:italic")
                .and_then(|w| wuff::decompress_woff2(&w).ok())
        })
        .unwrap_or_default();
    let font = Arc::new(found);
    fonts[style] = Some(font.clone());
    font
}

/// A typed name in a handwriting face, in ink on see-through paper.
pub fn typed(text: &str, style: usize, ink: u32, initials: bool) -> Result<image::RgbaImage> {
    use hayro::vello_cpu::{
        Pixmap, RenderContext, Resources,
        color::{AlphaColor, Srgb},
        kurbo::BezPath,
    };
    struct Pen<'a> {
        path: &'a mut BezPath,
        x: f64,
        y: f64,
        scale: f64,
    }
    impl ttf_parser::OutlineBuilder for Pen<'_> {
        fn move_to(&mut self, x: f32, y: f32) {
            self.path.move_to((
                self.x + x as f64 * self.scale,
                self.y - y as f64 * self.scale,
            ));
        }
        fn line_to(&mut self, x: f32, y: f32) {
            self.path.line_to((
                self.x + x as f64 * self.scale,
                self.y - y as f64 * self.scale,
            ));
        }
        fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
            let p = |x: f32, y: f32| {
                (
                    self.x + x as f64 * self.scale,
                    self.y - y as f64 * self.scale,
                )
            };
            self.path.quad_to(p(x1, y1), p(x, y));
        }
        fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
            let p = |x: f32, y: f32| {
                (
                    self.x + x as f64 * self.scale,
                    self.y - y as f64 * self.scale,
                )
            };
            self.path.curve_to(p(x1, y1), p(x2, y2), p(x, y));
        }
        fn close(&mut self) {
            self.path.close_path();
        }
    }
    let text = text.trim();
    ensure!(!text.is_empty(), "Type your name");
    let data = script_font(style);
    let face = ttf_parser::Face::parse(&data, 0).context("No handwriting font")?;
    let size = if initials { 240. } else { 192. };
    let scale = size / face.units_per_em() as f64;
    let advance = |c: char| {
        face.glyph_index(c)
            .and_then(|g| face.glyph_hor_advance(g))
            .unwrap_or(face.units_per_em() / 2) as f64
            * scale
    };
    let width: f64 = text.chars().take(80).map(advance).sum();
    let (w, h) = ((width + size).ceil(), (size * 1.8).ceil());
    ensure!(w < 16000., "That name is too long");
    let mut path = BezPath::new();
    let mut x = size / 2.;
    for c in text.chars().take(80) {
        if let Some(g) = face.glyph_index(c) {
            let mut pen = Pen {
                path: &mut path,
                x,
                y: h * 0.68,
                scale,
            };
            face.outline_glyph(g, &mut pen);
        }
        x += advance(c);
    }
    let [r, g, b] = [16, 8, 0].map(|s| ((ink >> s) & 0xff) as f32 / 255.);
    let mut ctx = RenderContext::new(w as u16, h as u16);
    ctx.set_paint(AlphaColor::<Srgb>::new([r, g, b, 1.]));
    ctx.fill_path(&path);
    ctx.flush();
    let mut pixmap = Pixmap::new(w as u16, h as u16);
    ctx.render(&mut pixmap, &mut Resources::new());
    let mut image = image::RgbaImage::new(w as u32, h as u32);
    for (dst, src) in image
        .pixels_mut()
        .zip(pixmap.data_as_u8_slice().as_chunks::<4>().0)
    {
        let a = src[3];
        if a > 0 {
            let un = |c: u8| ((c as u32 * 255 + a as u32 / 2) / a as u32).min(255) as u8;
            *dst = image::Rgba([un(src[0]), un(src[1]), un(src[2]), a]);
        }
    }
    Ok(image)
}

/// The pad that makes a new signature or initials.
pub struct Pad {
    pub initials: bool,
    pub mode: Mode,
    pub ink: u32,
    pub strokes: Vec<Vec<[f32; 2]>>,
    pub drawing: bool,
    pub picture: Option<image::RgbaImage>,
    /// Make white paper see-through in a picture.
    pub knock_out: bool,
    pub bounds: gpui::Bounds<gpui::Pixels>,
    /// The name being typed and the handwriting style.
    pub name: Option<gpui::Entity<crate::InputState>>,
    pub style: usize,
    /// Each style's picture of the typed name, for the text it was made from.
    pub previews: Option<(String, u32, Vec<std::sync::Arc<gpui::Image>>)>,
}
impl Pad {
    pub fn new(initials: bool, w: &mut Window, cx: &mut Context<Workspace>) -> Self {
        use gpui::AppContext as _;
        let placeholder = if initials {
            "Your initials"
        } else {
            "Your name"
        };
        let name = cx.new(|cx| crate::InputState::new(w, cx).placeholder(placeholder));
        Self {
            name: Some(name),
            style: 0,
            previews: None,
            initials,
            mode: Mode::Draw,
            ink: INKS[0],
            strokes: vec![],
            drawing: false,
            picture: None,
            knock_out: true,
            bounds: Default::default(),
        }
    }
    pub fn ready(&self) -> bool {
        match self.mode {
            Mode::Draw => self.strokes.iter().any(|s| !s.is_empty()),
            Mode::Type => self
                .previews
                .as_ref()
                .is_some_and(|p| !p.0.trim().is_empty()),
            Mode::Picture => self.picture.is_some(),
        }
    }
    /// Draws the typed name in each style when the name or ink changed.
    pub fn refresh_previews(&mut self, text: &str) {
        if self
            .previews
            .as_ref()
            .is_some_and(|p| p.0 == text && p.1 == self.ink)
        {
            return;
        }
        let images = (0..SCRIPTS.len())
            .filter_map(|style| {
                let image = typed(text, style, self.ink, self.initials).ok()?;
                let (x, y, w, h) = trim(&image)?;
                let cropped = image::imageops::crop_imm(&image, x, y, w, h).to_image();
                let png = crate::image_edit::encode(&cropped, image::ImageFormat::Png).ok()?;
                Some(std::sync::Arc::new(gpui::Image::from_bytes(
                    gpui::ImageFormat::Png,
                    png,
                )))
            })
            .collect::<Vec<_>>();
        self.previews = Some((text.to_string(), self.ink, images));
    }
    /// The signature as a PNG with see-through paper, cropped to the ink.
    pub fn render(&self) -> Result<(Vec<u8>, u32, u32)> {
        let image = match self.mode {
            Mode::Draw => {
                let mut canvas = image::RgbaImage::new(PAD_W as u32 * 2, PAD_H as u32 * 2);
                for stroke in self.strokes.iter().filter(|s| !s.is_empty()) {
                    let points = stroke.iter().map(|p| [p[0] * 2., p[1] * 2.]).collect();
                    let edit = crate::image_edit::ImageEdit::Stroke {
                        highlight: false,
                        color: self.ink,
                        width: 6.4,
                        points,
                    };
                    canvas = edit.apply(canvas)?;
                }
                canvas
            }
            Mode::Type => {
                let text = self
                    .previews
                    .as_ref()
                    .map(|p| p.0.clone())
                    .unwrap_or_default();
                typed(&text, self.style, self.ink, self.initials)?
            }
            Mode::Picture => {
                let mut picture = self.picture.clone().context("Choose a picture")?;
                if self.knock_out {
                    knock_out(&mut picture);
                }
                picture
            }
        };
        let (x, y, w, h) = trim(&image).context("The pad is empty")?;
        let cropped = image::imageops::crop_imm(&image, x, y, w, h).to_image();
        let png = crate::image_edit::encode(&cropped, image::ImageFormat::Png)?;
        Ok((png, w, h))
    }
}

/// Makes near-white paper see-through, fading the edges of the ink.
pub fn knock_out(image: &mut image::RgbaImage) {
    for p in image.pixels_mut() {
        let light = p.0[..3].iter().map(|c| *c as u32).min().unwrap_or(0);
        if light > 200 {
            let a = (240u32.saturating_sub(light) * 255 / 40).min(255);
            p.0[3] = (p.0[3] as u32 * a / 255) as u8;
        }
    }
}

// The smallest box around everything that isn't see-through, with a margin.
fn trim(image: &image::RgbaImage) -> Option<(u32, u32, u32, u32)> {
    let (mut l, mut t, mut r, mut b) = (u32::MAX, u32::MAX, 0, 0);
    for (x, y, p) in image.enumerate_pixels() {
        if p.0[3] > 8 {
            l = l.min(x);
            t = t.min(y);
            r = r.max(x);
            b = b.max(y);
        }
    }
    if l > r || t > b {
        return None;
    }
    let pad = 4;
    let (l, t) = (l.saturating_sub(pad), t.saturating_sub(pad));
    let (r, b) = (
        (r + pad).min(image.width() - 1),
        (b + pad).min(image.height() - 1),
    );
    Some((l, t, r - l + 1, b - t + 1))
}

pub fn read_picture(bytes: &[u8]) -> Result<image::RgbaImage> {
    let image = crate::picture::decode(bytes)?;
    ensure!(
        image.width() > 0 && image.height() > 0,
        "That picture is empty"
    );
    // Big photos shrink to a sensible signature size.
    let scale = (1200. / image.width() as f32)
        .min(600. / image.height() as f32)
        .min(1.);
    let image = if scale < 1. {
        image.resize(
            (image.width() as f32 * scale) as u32,
            (image.height() as f32 * scale) as u32,
            image::imageops::FilterType::Triangle,
        )
    } else {
        image
    };
    Ok(image.into_rgba8())
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn drawn_signatures_are_cropped_and_see_through() -> Result<()> {
        let pad = Pad {
            initials: false,
            mode: Mode::Draw,
            ink: 0,
            strokes: vec![vec![[100., 100.], [200., 120.]]],
            drawing: false,
            picture: None,
            knock_out: true,
            bounds: Default::default(),
            name: None,
            style: 0,
            previews: None,
        };
        let (png, w, h) = pad.render()?;
        assert!(w < 260 && w > 190 && h < 70, "{w} x {h}");
        let image = image::load_from_memory(&png)?.into_rgba8();
        assert_eq!(image.get_pixel(0, 0).0[3], 0);
        let mut photo = image::RgbaImage::from_pixel(10, 10, image::Rgba([250, 250, 250, 255]));
        photo.put_pixel(5, 5, image::Rgba([10, 10, 10, 255]));
        knock_out(&mut photo);
        assert_eq!(photo.get_pixel(0, 0).0[3], 0);
        assert_eq!(photo.get_pixel(5, 5).0[3], 255);
        // A typed name draws ink in every style, even without a script font.
        for style in 0..SCRIPTS.len() {
            let name = typed("Ada Lovelace", style, 0x1f3a93, false)?;
            assert!(
                name.pixels().any(|p| p.0[3] > 200 && p.0[2] > 100),
                "style {style}"
            );
        }
        assert!(typed("  ", 0, 0, false).is_err());
        Ok(())
    }

    #[test]
    fn a_second_signature_is_kept_and_one_can_be_forgotten() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let first = add_in(dir.path(), false, b"one".to_vec(), 10, 4)?;
        let second = add_in(dir.path(), false, b"two".to_vec(), 10, 4)?;
        let ids = |d: &Path| list_in(d).into_iter().map(|e| e.id).collect::<Vec<_>>();
        assert_eq!(ids(dir.path()), [second.id.clone(), first.id.clone()]);
        forget_in(dir.path(), &first.id)?;
        assert_eq!(ids(dir.path()), vec![second.id.clone()]);
        assert!(!dir.path().join(format!("{}.png", first.id)).exists());
        assert!(dir.path().join(format!("{}.png", second.id)).exists());
        Ok(())
    }
}
