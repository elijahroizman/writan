//! Pictures as fills: stretched over a box or tiled across it, cropped, and as clear as they say.

use office_core::opc::Package;
use office_core::units::parse_bool;
use office_core::xml::{ns, Element};
use office_engine::display::{r, Item, Layer};

use super::fills::{percent, Area};

/// Whose relationships a picture's id is one of.
#[derive(Clone, Debug, PartialEq)]
pub enum Owner {
    /// The part the shape is in.
    Shape,
    /// The layout's or master's, for what a placeholder inherits.
    Part(String),
    Theme,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Picture {
    pub id: String,
    pub owner: Owner,
    crop: Option<[f64; 4]>,
    place: Place,
    /// 1 is solid.
    alpha: f64,
    /// It turns with the shape it fills, or stays level on the slide.
    turns: bool,
}

#[derive(Clone, Debug, PartialEq)]
enum Place {
    /// Over the box, less these shares of it from each side (left, top, right, bottom).
    Stretch([f64; 4]),
    Tile {
        /// Pixels to move them.
        by: [f64; 2],
        scale: [f64; 2],
        /// Whether every other one is turned over, across and down.
        flip: [bool; 2],
        /// Where in the box the first one goes: 0, 0.5 or 1 of the way across and down.
        align: [f64; 2],
    },
}

/// A picture that was found: its media id, and its own size in pixels where that can be told.
#[derive(Clone, Debug)]
pub struct Found {
    pub media: String,
    pub size: Option<(f64, f64)>,
}

/// The most copies of a picture drawn one by one, for tiles that aren't all the same.
const MAX_COPIES: f64 = 400.0;

impl Picture {
    /// Reads a `blipFill`. None without an embedded picture, and for a theme's in two colors: that
    /// one is a gray texture to color with them, so without them the one color it's used with is closer.
    pub fn parse(xml: &Element, owner: Owner) -> Option<Picture> {
        let blip = xml.child(ns::A, "blip")?;
        if owner == Owner::Theme && blip.child(ns::A, "duotone").is_some() {
            return None;
        }
        let sides = |e: &Element| ["l", "t", "r", "b"].map(|k| e.attr(k).and_then(percent).unwrap_or(0.0));
        let place = match xml.child(ns::A, "tile") {
            Some(t) => {
                let px = |k: &str| {
                    (t.attr(k).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite()).unwrap_or(0.0) / 9525.0).clamp(-1e5, 1e5)
                };
                let scale = |k: &str| t.attr(k).and_then(percent).unwrap_or(1.0).abs().max(0.001);
                let flip = t.attr("flip").unwrap_or("none");
                let align = t.attr("algn").unwrap_or("tl");
                let along = |near: char, far: char| match align {
                    "ctr" => 0.5,
                    a if a.contains(near) => 0.0,
                    a if a.contains(far) => 1.0,
                    _ => 0.5,
                };
                Place::Tile {
                    by: [px("tx"), px("ty")],
                    scale: [scale("sx"), scale("sy")],
                    flip: [flip.contains('x'), flip.contains('y')],
                    align: [along('l', 'r'), along('t', 'b')],
                }
            }
            None => Place::Stretch(xml.path(ns::A, &["stretch", "fillRect"]).map(sides).unwrap_or_default()),
        };
        Some(Picture {
            id: blip.attr_ns(ns::R, "embed")?.to_string(),
            owner,
            crop: xml.child(ns::A, "srcRect").map(sides).filter(|c| c.iter().any(|v| *v != 0.0)),
            place,
            alpha: blip.child(ns::A, "alphaModFix").and_then(|a| a.attr("amt")).and_then(percent).unwrap_or(1.0).clamp(0.0, 1.0),
            turns: xml.attr("rotWithShape").and_then(parse_bool).unwrap_or(true),
        })
    }

    /// A picture over the whole box.
    pub fn whole(crop: Option<[f64; 4]>) -> Picture {
        Picture { id: String::new(), owner: Owner::Shape, crop, place: Place::Stretch([0.0; 4]), alpha: 1.0, turns: true }
    }

    /// Whether how big it is matters.
    pub fn tiles(&self) -> bool {
        matches!(self.place, Place::Tile { .. })
    }

    /// The picture over `a`, and whether it reaches past it.
    pub fn items(&self, a: &Area, found: &Found) -> (Vec<Item>, bool) {
        if self.alpha <= 0.0 || a.w <= 0.0 || a.h <= 0.0 {
            return (Vec::new(), false);
        }
        let level = !self.turns && (a.rot != 0.0 || a.flip_h || a.flip_v);
        let (items, past) = if level {
            // Drawn over the box around the turned shape, and turned back.
            let (s, c) = a.rot.to_radians().sin_cos();
            let (w, h) = ((a.w * c).abs() + (a.h * s).abs(), (a.w * s).abs() + (a.h * c).abs());
            let (items, _) = self.place(&Area { w, h, ..Default::default() }, found);
            let turned = Item::Group {
                x: r(a.x + (a.w - w) / 2.0),
                y: r(a.y + (a.h - h) / 2.0),
                w: r(w),
                h: r(h),
                rot: r(if a.flip_h != a.flip_v { a.rot } else { -a.rot }),
                fh: a.flip_h,
                fv: a.flip_v,
                clip: false,
                id: None,
                items,
            };
            (vec![turned], true)
        } else {
            self.place(a, found)
        };
        if self.alpha >= 1.0 {
            return (items, past);
        }
        let mut items = items;
        for item in &mut items {
            super::draw::shift(item, -a.x, -a.y);
        }
        let clear = Layer { x: r(a.x), y: r(a.y), w: r(a.w), h: r(a.h), alpha: Some(self.alpha), items, ..Default::default() };
        (vec![Item::Layer(Box::new(clear))], past)
    }

    fn place(&self, a: &Area, found: &Found) -> (Vec<Item>, bool) {
        let image = |x: f64, y: f64, w: f64, h: f64| Item::Image {
            x: r(x),
            y: r(y),
            w: r(w),
            h: r(h),
            media: found.media.clone(),
            crop: self.crop,
            id: None,
        };
        let (by, scale, flip, align, size) = match (&self.place, found.size) {
            (Place::Tile { by, scale, flip, align }, Some(size)) => (by, scale, flip, align, size),
            (Place::Stretch([l, t, rr, b]), _) => {
                let (w, h) = (a.w * (1.0 - l - rr), a.h * (1.0 - t - b));
                if w <= 0.0 || h <= 0.0 {
                    return (Vec::new(), false);
                }
                let past = [l, t, rr, b].iter().any(|v| **v < 0.0);
                return (vec![image(a.x + a.w * l, a.y + a.h * t, w, h)], past);
            }
            // One whose size can't be told covers the box once.
            _ => return (vec![image(a.x, a.y, a.w, a.h)], false),
        };
        let shown = |i: usize| self.crop.map_or(1.0, |c| (1.0 - c[i] - c[i + 2]).max(0.01));
        let (tw, th) = ((size.0 * scale[0] * shown(0)).max(1.0), (size.1 * scale[1] * shown(1)).max(1.0));
        // From the box's corner to that of a tile at or before it.
        let start = |room: f64, tile: f64, align: f64, by: f64, flip: bool| {
            let every = if flip { 2.0 * tile } else { tile };
            let at = ((room - tile) * align + by).rem_euclid(every);
            if at > 0.0 {
                at - every
            } else {
                0.0
            }
        };
        let (tx, ty) = (start(a.w, tw, align[0], by[0], flip[0]), start(a.h, th, align[1], by[1], flip[1]));
        let (across, down) = (((a.w - tx) / tw).ceil(), ((a.h - ty) / th).ceil());
        if (*flip == [false; 2] && self.crop.is_none()) || across * down > MAX_COPIES {
            let tile = Item::Tile {
                x: r(a.x),
                y: r(a.y),
                w: r(a.w),
                h: r(a.h),
                media: found.media.clone(),
                tx: r(tx),
                ty: r(ty),
                tw: r(tw),
                th: r(th),
            };
            return (vec![tile], false);
        }
        // Each a little over the next, as what's behind shows between edges that only meet.
        let (iw, ih) = (tw + 2.0, th + 2.0);
        let mut out = Vec::new();
        for j in 0..down as usize {
            for i in 0..across as usize {
                let (x, y) = (a.x + tx + i as f64 * tw, a.y + ty + j as f64 * th);
                let (fh, fv) = (flip[0] && i % 2 == 1, flip[1] && j % 2 == 1);
                out.push(if fh || fv {
                    let items = vec![image(0.0, 0.0, iw, ih)];
                    Item::Group { x: r(x), y: r(y), w: r(iw), h: r(ih), rot: 0.0, fh, fv, clip: false, id: None, items }
                } else {
                    image(x, y, iw, ih)
                });
            }
        }
        (out, true)
    }
}

/// A picture's own size in pixels at 96 to the inch, from its first bytes: PNG, JPEG, GIF and BMP,
/// which are what tiles are.
pub fn size(bytes: &[u8]) -> Option<(f64, f64)> {
    let be = |at: usize, n: usize| bytes.get(at..at + n).map(|b| b.iter().fold(0u32, |v, b| v << 8 | *b as u32));
    let le = |at: usize, n: usize| bytes.get(at..at + n).map(|b| b.iter().rev().fold(0u32, |v, b| v << 8 | *b as u32));
    let sized = |w: u32, h: u32, dpi: (f64, f64)| {
        // A density no picture has is one that wasn't set.
        let per = |v: f64| if (10.0..=5000.0).contains(&v) { 96.0 / v } else { 1.0 };
        (w > 0 && h > 0).then(|| (w as f64 * per(dpi.0), h as f64 * per(dpi.1)))
    };
    const NONE: (f64, f64) = (0.0, 0.0);
    if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        let mut dpi = NONE;
        let mut at = 8;
        while let (Some(len), Some(kind)) = (be(at, 4), bytes.get(at + 4..at + 8)) {
            if kind == b"pHYs" && bytes.get(at + 16) == Some(&1) {
                let per = |v: u32| v as f64 * 0.0254;
                dpi = (per(be(at + 8, 4)?), per(be(at + 12, 4)?));
            }
            if kind == b"IDAT" || kind == b"pHYs" {
                break;
            }
            at = at.checked_add(len as usize)?.checked_add(12)?;
        }
        return sized(be(16, 4)?, be(20, 4)?, dpi);
    }
    if bytes.starts_with(b"GIF8") {
        return sized(le(6, 2)?, le(8, 2)?, NONE);
    }
    if bytes.starts_with(b"BM") {
        let per = |v: u32| v as f64 * 0.0254;
        return sized(le(18, 4)?, (le(22, 4)? as i32).unsigned_abs(), (per(le(38, 4)?), per(le(42, 4)?)));
    }
    if bytes.starts_with(&[0xff, 0xd8]) {
        let mut dpi = NONE;
        let mut at = 2;
        loop {
            if *bytes.get(at)? != 0xff {
                return None;
            }
            let marker = *bytes.get(at + 1)?;
            match marker {
                0xff => {
                    at += 1;
                    continue;
                }
                0x01 | 0xd0..=0xd8 => {
                    at += 2;
                    continue;
                }
                0xc0..=0xcf if !matches!(marker, 0xc4 | 0xc8 | 0xcc) => return sized(be(at + 7, 2)?, be(at + 5, 2)?, dpi),
                0xe0 if bytes.get(at + 4..at + 9) == Some(b"JFIF\0") => {
                    let per = match bytes.get(at + 11)? {
                        1 => 1.0,
                        2 => 2.54,
                        _ => 0.0,
                    };
                    dpi = (be(at + 12, 2)? as f64 * per, be(at + 14, 2)? as f64 * per);
                }
                0xd9 | 0xda => return None,
                _ => {}
            }
            at += 2 + be(at + 2, 2)? as usize;
        }
    }
    None
}

/// The part of `part`'s theme, for a master.
pub fn theme_part(pkg: &Package, master: &str) -> Option<String> {
    pkg.related(master, "theme").ok()?.into_iter().next().map(|(_, part)| part)
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_core::xml::parse_element;

    fn picture(inner: &str) -> Picture {
        let xml = format!(r#"<a:blipFill xmlns:a="{}" xmlns:r="{}"><a:blip r:embed="rId1"/>{inner}</a:blipFill>"#, ns::A, ns::R);
        Picture::parse(&parse_element(&xml).unwrap(), Owner::Shape).unwrap()
    }

    fn found() -> Found {
        Found { media: "m".into(), size: Some((40.0, 20.0)) }
    }

    const BOX: Area = Area { x: 0.0, y: 0.0, w: 200.0, h: 100.0, rot: 0.0, flip_h: false, flip_v: false };

    #[test]
    fn a_stretched_picture_can_reach_past_the_box_or_stop_short() {
        let (items, past) =
            picture(r#"<a:srcRect t="50000"/><a:stretch><a:fillRect l="-10000" r="25000"/></a:stretch>"#).items(&BOX, &found());
        assert!(past);
        assert!(
            matches!(&items[..], [Item::Image { x: -20.0, y: 0.0, w: 170.0, h: 100.0, crop: Some([0.0, 0.5, 0.0, 0.0]), .. }]),
            "{items:?}"
        );
    }

    #[test]
    fn tiles_start_where_they_line_up() {
        let tile = |xml: &str| match &picture(xml).items(&BOX, &found()).0[0] {
            Item::Tile { tx, ty, tw, th, .. } => [*tx, *ty, *tw, *th],
            other => panic!("{other:?}"),
        };
        assert_eq!(tile(r#"<a:tile sx="50000" sy="100000" algn="tl"/>"#), [0.0, 0.0, 20.0, 20.0]);
        // The middle of one is on the middle of the box: at 80 and 40.
        assert_eq!(tile(r#"<a:tile sx="100000" sy="100000" algn="ctr"/>"#), [0.0, 0.0, 40.0, 20.0]);
        assert_eq!(tile(r#"<a:tile sx="75000" sy="150000" algn="br"/>"#), [-10.0, -20.0, 30.0, 30.0]);
        assert_eq!(tile(r#"<a:tile tx="95250" algn="tl"/>"#), [-30.0, 0.0, 40.0, 20.0]);
        // Ones turned over are drawn one by one.
        let (items, past) = picture(r#"<a:tile flip="x" algn="tl"/>"#).items(&BOX, &found());
        assert!(past && items.len() == 25, "{items:?}");
        assert!(matches!(items[0], Item::Image { x: 0.0, .. }) && matches!(items[1], Item::Group { x: 40.0, fh: true, fv: false, .. }));
    }

    #[test]
    fn reads_how_big_a_picture_is() {
        let mut png = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR\0\0\0\xc8\0\0\0\x64\x08\x06\0\0\0crc4".to_vec();
        assert_eq!(size(&png), Some((200.0, 100.0)));
        // 7559 pixels to the meter is 192 to the inch.
        png.extend(b"\0\0\0\x09pHYs\0\0\x1d\x87\0\0\x1d\x87\x01crc4");
        let (w, h) = size(&png).unwrap();
        assert!((w - 100.0).abs() < 0.01 && (h - 50.0).abs() < 0.01);
        let jpeg = b"\xff\xd8\xff\xe0\0\x10JFIF\0\x01\x01\x01\0\x48\0\x48\0\0\xff\xc0\0\x11\x08\0\x64\0\xc8\x03";
        let (w, h) = size(jpeg).unwrap();
        assert!((w - 266.67).abs() < 0.01 && (h - 133.33).abs() < 0.01, "72 to the inch");
        assert_eq!(size(b"\xff\xd8\xff"), None);
        assert_eq!(size(b"<svg/>"), None);
    }
}
