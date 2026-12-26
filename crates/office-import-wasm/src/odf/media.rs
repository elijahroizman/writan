//! A document's pictures: each goes into the new package once, when something first shows it.

use std::collections::HashMap;

use office_legacy::package::Package;

use super::{Element, File};

#[derive(Clone, Debug)]
pub struct Picture {
    /// Its name in the package's `media` folder.
    pub file: String,
    /// How large it is by itself, in points.
    pub size: Option<(f64, f64)>,
}

pub struct Media {
    pub parts: File,
    pub package: Package,
    done: HashMap<String, Option<Picture>>,
    count: usize,
}

impl Media {
    pub fn new(parts: File, package: Package) -> Media {
        Media { parts, package, done: HashMap::new(), count: 0 }
    }

    /// The picture a `draw:image` or `draw:fill-image` shows.
    pub fn image(&mut self, e: &Element) -> Option<Picture> {
        match e.attr("xlink:href").filter(|h| !h.is_empty()) {
            Some(name) => {
                if let Some(done) = self.done.get(name) {
                    return done.clone();
                }
                let picture = self.parts.part(name).and_then(|data| self.add(data));
                self.done.insert(name.to_string(), picture.clone());
                picture
            }
            None => {
                let data = base64(&e.child("office:binary-data")?.text());
                self.add(data)
            }
        }
    }

    /// The best of a frame's pictures: it can have one for programs that don't know the first.
    pub fn best<'a>(&mut self, images: impl Iterator<Item = &'a Element>) -> Option<Picture> {
        let mut out: Option<Picture> = None;
        for image in images.take(8) {
            if let Some(picture) = self.image(image) {
                // Office draws an SVG only next to a picture of another kind.
                if !picture.file.ends_with(".svg") {
                    return Some(picture);
                }
                out = out.or(Some(picture));
            }
        }
        out
    }

    fn add(&mut self, data: Vec<u8>) -> Option<Picture> {
        let data = if data.starts_with(b"VCLMTF") { super::svm::to_emf(&data)? } else { data };
        let extension = kind(&data)?;
        self.count += 1;
        let file = format!("image{}.{extension}", self.count);
        self.package.media(&file, extension, &data).ok()?;
        Some(Picture { size: size(extension, &data).filter(|s| s.0 > 0.0 && s.1 > 0.0), file })
    }
}

fn kind(data: &[u8]) -> Option<&'static str> {
    Some(match data {
        [0x89, b'P', b'N', b'G', ..] => "png",
        [0xFF, 0xD8, ..] => "jpeg",
        [b'G', b'I', b'F', b'8', ..] => "gif",
        [b'I', b'I', 42, 0, ..] | [b'M', b'M', 0, 42, ..] => "tiff",
        [b'B', b'M', ..] => "bmp",
        [0xD7, 0xCD, 0xC6, 0x9A, ..] | [1, 0, 9, 0, 0, 3 | 1, ..] => "wmf",
        [1, 0, 0, 0, ..] if data.get(40..44) == Some(b" EMF") => "emf",
        _ if data[..data.len().min(4096)].windows(4).any(|w| w == b"<svg") => "svg",
        _ => return None,
    })
}

/// A picture's own size in points, by its dots and how many of them an inch has.
fn size(kind: &str, data: &[u8]) -> Option<(f64, f64)> {
    let be16 = |at: usize| Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?) as f64);
    let be32 = |at: usize| Some(u32::from_be_bytes(data.get(at..at + 4)?.try_into().ok()?) as f64);
    let le16 = |at: usize| Some(i16::from_le_bytes(data.get(at..at + 2)?.try_into().ok()?) as f64);
    let le32 = |at: usize| Some(i32::from_le_bytes(data.get(at..at + 4)?.try_into().ok()?) as f64);
    // A screen's 96 to an inch where the file doesn't say.
    let dots = |(w, h): (f64, f64), per_inch: Option<(f64, f64)>| {
        let (x, y) = per_inch.filter(|p| p.0 > 1.0 && p.1 > 1.0).unwrap_or((96.0, 96.0));
        Some((w * 72.0 / x, h * 72.0 / y))
    };
    match kind {
        "png" => {
            let mut at = 8;
            let mut density = None;
            while let Some(length) = be32(at) {
                match data.get(at + 4..at + 8)? {
                    b"pHYs" if data.get(at + 16) == Some(&1) => {
                        density = Some((be32(at + 8)? * 0.0254, be32(at + 12)? * 0.0254));
                        break;
                    }
                    b"IDAT" => break,
                    _ => at = at.checked_add(length as usize + 12)?,
                }
            }
            dots((be32(16)?, be32(20)?), density)
        }
        "jpeg" => {
            let mut at = 2;
            let mut density = None;
            loop {
                let marker = *data.get(at + 1)?;
                if data[at] != 0xFF {
                    return None;
                }
                let length = be16(at + 2)? as usize;
                match marker {
                    0xE0 if data.get(at + 4..at + 8) == Some(b"JFIF") => {
                        let (x, y) = (be16(at + 12)?, be16(at + 14)?);
                        density = match data.get(at + 11) {
                            Some(1) => Some((x, y)),
                            Some(2) => Some((x * 2.54, y * 2.54)),
                            _ => None,
                        };
                    }
                    0xC0..=0xC3 | 0xC5..=0xC7 | 0xC9..=0xCB | 0xCD..=0xCF => return dots((be16(at + 7)?, be16(at + 5)?), density),
                    0xD9 | 0xDA => return None,
                    _ => {}
                }
                at += length + 2;
            }
        }
        "gif" => dots((le16(6)?, le16(8)?), None),
        "bmp" => dots((le32(18)?, le32(22)?.abs()), Some((le32(38)? * 0.0254, le32(42)? * 0.0254))),
        "wmf" => {
            let per_inch = le16(14).filter(|n| *n > 0.0 && data[0] == 0xD7)?;
            Some(((le16(10)? - le16(6)?).abs() * 72.0 / per_inch, (le16(12)? - le16(8)?).abs() * 72.0 / per_inch))
        }
        // Its frame, in hundredths of a millimeter.
        "emf" => Some(((le32(32)? - le32(24)?).abs() * 72.0 / 2540.0, (le32(36)? - le32(28)?).abs() * 72.0 / 2540.0)),
        "svg" => {
            let root = super::xml::parse(data).ok()?;
            let side = |name| {
                root.attr(name).and_then(|v| {
                    if v.ends_with(|c: char| c.is_ascii_digit()) {
                        v.parse::<f64>().ok().map(|n| n * 0.75)
                    } else {
                        super::points(v)
                    }
                })
            };
            side("width").zip(side("height"))
        }
        _ => None,
    }
}

fn base64(text: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(text.len() / 4 * 3);
    let (mut held, mut bits) = (0u32, 0);
    for c in text.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            _ => continue,
        };
        held = held << 6 | v as u32;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push((held >> bits) as u8);
        }
    }
    out
}
