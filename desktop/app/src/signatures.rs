// Signatures and initials you've made, kept on this computer in the app's
// profile, never in a document until placed. Each is a PNG with see-through
// paper, as on main. The pad makes one by drawing or from a picture.
use crate::{Context, Window, Workspace};
use anyhow::{Context as _, Result, ensure};
use std::path::PathBuf;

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
    dir()
        .and_then(|d| std::fs::read(d.join("index.json")).ok())
        .and_then(|b| serde_json::from_slice::<Vec<Entry>>(&b).ok())
        .unwrap_or_default()
        .into_iter()
        .filter(|e| e.id.chars().all(|c| c.is_ascii_alphanumeric()) && !e.id.is_empty())
        .collect()
}
fn write_list(list: &[Entry]) -> Result<()> {
    let dir = dir().context("No profile directory")?;
    std::fs::create_dir_all(&dir)?;
    crate::document::write_new(&dir.join("index.json"), &serde_json::to_vec(list)?)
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
/// The signature's picture, for showing it in the Sign section.
pub fn picture(id: &str) -> Option<Vec<u8>> {
    std::fs::read(dir()?.join(format!("{id}.png"))).ok()
}
pub fn add(initials: bool, png: Vec<u8>, width: u32, height: u32) -> Result<Saved> {
    let dir = dir().context("No profile directory")?;
    std::fs::create_dir_all(&dir)?;
    let id = crate::annotation::unique_name()
        .chars()
        .filter(char::is_ascii_alphanumeric)
        .collect::<String>();
    crate::document::write_new(&dir.join(format!("{id}.png")), &png)?;
    let mut entries = list();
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
    write_list(&entries)?;
    Ok(Saved {
        id,
        initials,
        width,
        height,
        png,
    })
}
pub fn forget(id: &str) -> Result<()> {
    let mut entries = list();
    entries.retain(|e| e.id != id);
    write_list(&entries)?;
    if let Some(dir) = dir() {
        let _ = std::fs::remove_file(dir.join(format!("{id}.png")));
    }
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
    Picture,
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
}
impl Pad {
    pub fn new(initials: bool, _: &mut Window, _: &mut Context<Workspace>) -> Self {
        Self {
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
            Mode::Picture => self.picture.is_some(),
        }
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
        Ok(())
    }
}
