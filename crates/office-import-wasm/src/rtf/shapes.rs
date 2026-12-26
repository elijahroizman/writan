//! Pictures and shapes. A shape's properties are the ones old Office files have, by name.

use office_legacy::package::Package;
use office_legacy::paint::{Pattern, Pictures};
use office_legacy::picture::{bitmap, placeable};
use office_legacy::shape::{prop, Props, Rect};

use crate::word::art;
use crate::word::model::*;

const EMU: i64 = 635;

/// A picture as it's read (`\pict`).
#[derive(Clone, Default)]
pub struct Pict {
    pub kind: &'static str,
    /// Its own size, the size it's shown at in twips, its scale in percent, and what's cut off it: left, top, right, bottom.
    pub size: (i32, i32),
    pub goal: (i32, i32),
    pub scale: (Option<i32>, Option<i32>),
    pub crop: [i32; 4],
    pub data: Vec<u8>,
    /// Half of a byte that hasn't its other half yet.
    pub half: Option<u8>,
}

/// How many dots wide and high a picture says it is.
fn dots(data: &[u8]) -> Option<(u16, u16)> {
    let word = |at: usize| Some(u16::from_be_bytes(data.get(at..at + 2)?.try_into().ok()?));
    match data {
        [0x89, b'P', ..] => Some((word(18)?, word(22)?)),
        [b'G', b'I', ..] => Some((word(6)?.swap_bytes(), word(8)?.swap_bytes())),
        [0xFF, 0xD8, ..] => {
            let mut at = 2;
            loop {
                // Each part has its length after its name, and the one for the picture's frame its size too.
                match data.get(at..at + 2)? {
                    [0xFF, 0xC0..=0xCF] if !matches!(data[at + 1], 0xC4 | 0xC8 | 0xCC) => return Some((word(at + 7)?, word(at + 5)?)),
                    [0xFF, _] => at += 2 + word(at + 2)?.max(2) as usize,
                    _ => return None,
                }
            }
        }
        _ => None,
    }
}

/// The document's pictures, each written into the package as it's found.
pub struct Media {
    pub package: Package,
    count: usize,
}

impl Media {
    pub fn new(package: Package) -> Media {
        Media { package, count: 0 }
    }

    fn write(&mut self, p: &Pict) -> Option<String> {
        let data = &p.data[..];
        let made;
        // What it is counts, not what it says it is.
        let (extension, data) = match data {
            [0x89, b'P', b'N', b'G', ..] => ("png", data),
            [0xFF, 0xD8, ..] => ("jpeg", data),
            [b'G', b'I', b'F', b'8', ..] => ("gif", data),
            [0xD7, 0xCD, 0xC6, 0x9A, ..] => ("wmf", data),
            [1, 0, 0, 0, ..] if data.get(40..44) == Some(b" EMF") => ("emf", data),
            _ if p.kind == "wmf" && data.len() > 18 => {
                // It's drawn in hundredths of a millimeter.
                let side = |v: i32, goal: i32| if v > 0 { v } else { goal.saturating_mul(127) / 72 };
                let bounds = Rect { left: 0, top: 0, right: side(p.size.0, p.goal.0), bottom: side(p.size.1, p.goal.1) };
                made = [&placeable(bounds, (bounds.right.saturating_mul(360), bounds.bottom.saturating_mul(360)))[..], data].concat();
                ("wmf", &made[..])
            }
            _ if p.kind == "dib" => {
                let (extension, file) = bitmap(data)?;
                made = file;
                (extension, &made[..])
            }
            _ => return None,
        };
        self.count += 1;
        let name = format!("image{}.{extension}", self.count);
        self.package.media(&name, extension, data).ok()?;
        Some(name)
    }

    /// A picture in the line.
    pub fn picture(&mut self, p: &Pict) -> Option<Drawing> {
        let file = self.write(p)?;
        let full = |goal: i32, size: i32| match (goal, size) {
            (0, size) if matches!(p.kind, "wmf" | "emf") => size as i64 * 72 / 127,
            // Dots, at 96 to an inch.
            (0, size) => size as i64 * 15,
            (goal, _) => goal as i64,
        };
        let mut sizes = [full(p.goal.0, p.size.0), full(p.goal.1, p.size.1)];
        if sizes.iter().any(|s| *s <= 0) {
            let (w, h) = dots(&p.data)?;
            sizes = [w as i64 * 15, h as i64 * 15];
        }
        let sizes = sizes.map(|s| s.max(1));
        let [l, t, r, b] = p.crop.map(|c| c as i64);
        let shown =
            |full: i64, cut: i64, scale: Option<i32>| (full - cut).max(1) * scale.unwrap_or(100).clamp(1, 10_000) as i64 / 100 * EMU;
        let share = |cut: i64, full: i64| (cut * 100_000 / full).clamp(-1_000_000, 1_000_000) as i32;
        Some(Drawing {
            width: shown(sizes[0], l + r, p.scale.0),
            height: shown(sizes[1], t + b, p.scale.1),
            anchor: None,
            name: String::new(),
            description: String::new(),
            link: None,
            content: Shown::Picture(Picture {
                file,
                crop: [share(l, sizes[0]), share(t, sizes[1]), share(r, sizes[0]), share(b, sizes[1])],
                ..Picture::default()
            }),
        })
    }
}

/// A shape as it's read (`\shp`), or a group of them (`\shpgrp`).
#[derive(Default)]
pub struct ShapeIn {
    pub rect: Rect,
    /// `column`, `margin` or `page`; `paragraph`, `margin` or `page`. A property can say otherwise.
    pub h_from: Option<&'static str>,
    pub v_from: Option<&'static str>,
    pub wrap: i32,
    pub side: i32,
    pub behind: bool,
    pub order: i32,
    pub props: Vec<(String, String)>,
    pub pictures: Vec<(String, Pict)>,
    pub text: Option<Vec<Block>>,
    pub group: Option<Vec<ShapeIn>>,
}

/// The numbers of properties that hold one, by name.
const NUMBERS: &[(&str, u16)] = &[
    ("rotation", prop::ROTATION),
    ("dxTextLeft", prop::TEXT_LEFT),
    ("dyTextTop", prop::TEXT_TOP),
    ("dxTextRight", prop::TEXT_RIGHT),
    ("dyTextBottom", prop::TEXT_BOTTOM),
    ("WrapText", prop::WRAP),
    ("anchorText", prop::TEXT_ANCHOR),
    ("txflTextFlow", prop::TEXT_FLOW),
    ("cdirFont", prop::TEXT_DIRECTION),
    ("gtextSize", prop::ART_SIZE),
    ("cropFromTop", prop::CROP_TOP),
    ("cropFromBottom", prop::CROP_BOTTOM),
    ("cropFromLeft", prop::CROP_LEFT),
    ("cropFromRight", prop::CROP_RIGHT),
    ("geoLeft", prop::GEO_LEFT),
    ("geoTop", prop::GEO_TOP),
    ("geoRight", prop::GEO_RIGHT),
    ("geoBottom", prop::GEO_BOTTOM),
    ("shapePath", prop::SHAPE_PATH),
    ("adjustValue", prop::ADJUST),
    ("adjust2Value", prop::ADJUST + 1),
    ("adjust3Value", prop::ADJUST + 2),
    ("adjust4Value", prop::ADJUST + 3),
    ("adjust5Value", prop::ADJUST + 4),
    ("adjust6Value", prop::ADJUST + 5),
    ("adjust7Value", prop::ADJUST + 6),
    ("adjust8Value", prop::ADJUST + 7),
    ("fillType", prop::FILL_TYPE),
    ("fillColor", prop::FILL_COLOR),
    ("fillOpacity", prop::FILL_OPACITY),
    ("fillBackColor", prop::FILL_BACK),
    ("fillBackOpacity", prop::FILL_BACK_OPACITY),
    ("fillAngle", prop::FILL_ANGLE),
    ("fillFocus", prop::FILL_FOCUS),
    ("fillToLeft", prop::FILL_TO_LEFT),
    ("fillToTop", prop::FILL_TO_TOP),
    ("fillToRight", prop::FILL_TO_RIGHT),
    ("fillToBottom", prop::FILL_TO_BOTTOM),
    ("lineColor", prop::LINE_COLOR),
    ("lineOpacity", prop::LINE_OPACITY),
    ("lineWidth", prop::LINE_WIDTH),
    ("lineStyle", prop::LINE_STYLE),
    ("lineDashing", prop::LINE_DASH),
    ("lineStartArrowhead", prop::LINE_START),
    ("lineEndArrowhead", prop::LINE_END),
    ("lineStartArrowWidth", prop::LINE_START_WIDTH),
    ("lineStartArrowLength", prop::LINE_START_LENGTH),
    ("lineEndArrowWidth", prop::LINE_END_WIDTH),
    ("lineEndArrowLength", prop::LINE_END_LENGTH),
    ("lineJoinStyle", prop::LINE_JOIN),
    ("lineEndCapStyle", prop::LINE_CAP),
    ("shadowColor", prop::SHADOW_COLOR),
    ("shadowOpacity", prop::SHADOW_OPACITY),
    ("shadowOffsetX", prop::SHADOW_X),
    ("shadowOffsetY", prop::SHADOW_Y),
];

/// Those that are one of the flags kept together in a number, and which.
const FLAGS: &[(&str, u16, u32)] = &[
    ("fFilled", prop::FILL_FLAGS, 0x10),
    ("fLine", prop::LINE_FLAGS, 0x8),
    ("fShadow", prop::SHADOW_FLAGS, 0x2),
    ("fFitShapeToText", prop::TEXT_FLAGS, 0x2),
    ("gtextFBold", prop::ART_FLAGS, 0x20),
    ("gtextFItalic", prop::ART_FLAGS, 0x10),
];

/// An array as those files keep it, from `4;3;(0,0);(10,0);(10,10)` or `2;4;16384;1;1;24576`.
fn array(value: &str, pairs: bool) -> Option<Vec<u8>> {
    let mut parts = value.split(';');
    let size: u16 = parts.next()?.trim().parse().ok()?;
    let _count = parts.next()?;
    let mut items = Vec::new();
    let mut count = 0u16;
    for part in parts.map(str::trim).filter(|p| !p.is_empty()).take(60_000) {
        for n in part.trim_matches(['(', ')']).split(',') {
            let n: i32 = n.trim().parse().unwrap_or(0);
            // Always four bytes for a point's sides, so none is cut.
            items.extend(if pairs { n.to_le_bytes().to_vec() } else { (n as u16).to_le_bytes().to_vec() });
        }
        count += 1;
    }
    let size = if pairs { 8 } else { size.min(2) };
    Some([&count.to_le_bytes()[..], &count.to_le_bytes(), &size.to_le_bytes(), &items].concat())
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().chain([0]).flat_map(u16::to_le_bytes).collect()
}

struct Fills(Option<String>);

impl Pictures for Fills {
    fn picture(&mut self, _: &Props, _: u16) -> Option<String> {
        self.0.clone()
    }

    fn pattern(&mut self, _: &Props, _: u16, _: [u8; 3], _: [u8; 3]) -> Option<Pattern> {
        None
    }
}

impl ShapeIn {
    fn get(&self, name: &str) -> Option<&str> {
        self.props.iter().rev().find(|p| p.0 == name).map(|p| p.1.trim())
    }

    fn number(&self, name: &str) -> Option<i64> {
        self.get(name)?.parse().ok()
    }

    fn picture(&self, name: &str) -> Option<&Pict> {
        self.pictures.iter().find(|p| p.0 == name).map(|p| &p.1)
    }

    fn flip(&self) -> (bool, bool) {
        let is = |name| self.number(name).is_some_and(|v| v != 0);
        (is("fFlipH") || is("fRelFlipH"), is("fFlipV") || is("fRelFlipV"))
    }

    fn shown(self, media: &mut Media, (width, height): (i64, i64), depth: usize) -> Option<Shown> {
        if self.group.is_some() {
            let side = |a: &str, b: &str| (self.number(a).unwrap_or(0), self.number(b).unwrap_or(0));
            let ((left, right), (top, bottom)) = (side("groupLeft", "groupRight"), side("groupTop", "groupBottom"));
            let (w, h) = ((right - left).clamp(1, 1 << 40), (bottom - top).clamp(1, 1 << 40));
            let mut members = Vec::new();
            for s in self.group.unwrap_or_default().into_iter().filter(|_| depth < 16) {
                let at = |name| s.number(name).unwrap_or(0).clamp(-(1 << 40), 1 << 40);
                let (x, y) = (at("relLeft"), at("relTop"));
                let (mw, mh) = ((at("relRight") - x).max(0), (at("relBottom") - y).max(0));
                let name = s.get("wzName").unwrap_or("").to_string();
                let size = ((mw as f64 * width as f64 / w as f64) as i64, (mh as f64 * height as f64 / h as f64) as i64);
                let Some(content) = s.shown(media, size, depth + 1) else { continue };
                members.push(Member { x, y, width: mw, height: mh, name, content });
            }
            return (!members.is_empty()).then_some(Shown::Group { x: left, y: top, width: w, height: h, members });
        }
        let (flip, turn) = (self.flip(), self.number("rotation").unwrap_or(0) as f64 / 65_536.0);
        let turn = if flip.0 != flip.1 { -turn } else { turn };
        if let Some(file) = self.picture("pib").and_then(|p| media.write(p)) {
            let crop = ["cropFromLeft", "cropFromTop", "cropFromRight", "cropFromBottom"]
                .map(|n| (self.number(n).unwrap_or(0).clamp(-(1 << 20), 1 << 20) * 100_000 / 65_536) as i32);
            return Some(Shown::Picture(Picture { file, crop, rotation: turn, flip, ..Picture::default() }));
        }
        // Kept here, since the properties only borrow what's longer than a number.
        let points = self.get("pVerticies").and_then(|v| array(v, true));
        let segments = self.get("pSegmentInfo").and_then(|v| array(v, false));
        let (words, font) = (self.get("gtextUNICODE").map(wide), self.get("gtextFont").map(wide));
        let mut props = Props::default();
        for (id, data) in [(prop::VERTICES, &points), (prop::SEGMENTS, &segments), (prop::ART_TEXT, &words), (prop::ART_FONT, &font)] {
            if let Some(data) = data {
                props.put_data(id, data);
            }
        }
        for (name, value) in &self.props {
            let Ok(value) = value.trim().parse::<i64>() else { continue };
            if let Some((_, id)) = NUMBERS.iter().find(|n| n.0 == name) {
                props.put(*id, value as u32);
            } else if let Some((_, id, bit)) = FLAGS.iter().find(|n| n.0 == name) {
                props.put(*id, bit << 16 | if value != 0 { *bit } else { 0 });
            }
        }
        let kind = self.number("shapeType").unwrap_or(1).clamp(0, 255) as u16;
        let mut fills = Fills(self.picture("fillBlip").and_then(|p| media.write(p)).map(|f| format!("media/{f}")));
        let mut shape = art::shape(kind, &props, turn, flip, (width, height), &mut fills);
        shape.text = shape.text.or(self.text);
        Some(Shown::Shape(shape))
    }

    pub fn drawing(self, media: &mut Media) -> Option<Drawing> {
        let r = self.rect;
        let (width, height) = ((r.right as i64 - r.left as i64) * EMU, (r.bottom as i64 - r.top as i64) * EMU);
        let pick =
            |name: &str, names: [&'static str; 6]| self.number(name).and_then(|v| names.get(v as usize).copied()).filter(|n| !n.is_empty());
        let side = ["bothSides", "left", "right", "largest"].get(self.side as usize).copied().unwrap_or("bothSides");
        let gap = |name: &str, default: i64| self.number(name).unwrap_or(default).clamp(0, 1 << 31);
        let anchor = Anchor {
            h_from: pick("posrelh", ["margin", "page", "column", "character", "", ""]).or(self.h_from).unwrap_or("column"),
            v_from: pick("posrelv", ["margin", "page", "paragraph", "line", "", ""]).or(self.v_from).unwrap_or("paragraph"),
            h: pick("posh", ["", "left", "center", "right", "inside", "outside"]).map_or(Place::At(r.left as i64 * EMU), Place::Align),
            v: pick("posv", ["", "top", "center", "bottom", "inside", "outside"]).map_or(Place::At(r.top as i64 * EMU), Place::Align),
            wrap: match self.wrap {
                1 => Wrap::TopAndBottom,
                2 => Wrap::Square(side),
                4 => Wrap::Tight(side),
                5 => Wrap::Through(side),
                _ => Wrap::None,
            },
            behind: self.behind || self.number("fBehindDocument").is_some_and(|v| v != 0),
            distance: [
                gap("dyWrapDistTop", 0),
                gap("dyWrapDistBottom", 0),
                gap("dxWrapDistLeft", 114_300),
                gap("dxWrapDistRight", 114_300),
            ],
            order: self.order.max(0) as u32 + 1,
            in_cell: self.number("fLayoutInCell") != Some(0),
            overlap: self.number("fAllowOverlap") != Some(0),
        };
        let in_line = self.number("fPseudoInline").is_some_and(|v| v != 0);
        let text = |name: &str| self.get(name).unwrap_or("").to_string();
        let (name, description) = (text("wzName"), text("wzDescription"));
        let link = self.get("pihlShape").filter(|l| !l.is_empty()).map(str::to_string);
        let content = self.shown(media, (width, height), 0)?;
        (width >= 0 && height >= 0).then_some(Drawing {
            width,
            height,
            anchor: (!in_line).then_some(anchor),
            name,
            description,
            link,
            content,
        })
    }
}
