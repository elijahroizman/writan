//! One TrueType font made of chosen letters from several fonts, for text in a PDF whose own font
//! isn't in the file (src/editors/pdf/engine). PDFium takes one font for each of the file's fonts
//! and asks it for one glyph for each letter, so the letters it needs are put together here, those
//! of an Arabic word already in the shape that joins their neighbours.

use std::collections::{BTreeMap, HashMap};

use serde::Deserialize;
use ttf_parser::OutlineBuilder;

use crate::fonts::{FontSpec, FontStore, Fonts};

const EM: f64 = 2048.;
/// Glyph 0, for what has no glyph, comes first.
const MAX_GLYPHS: usize = 65_534;
/// How far a glyph is stretched to the width the file gives its letter.
const STRETCH: (f64, f64) = (0.4, 2.5);

#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlyphFontInput {
    /// A CSS font: its families are tried first, in order.
    pub font: String,
    pub glyphs: Vec<GlyphInput>,
    /// The codes are a simple font's, for a symbol encoding: `code` 65 is U+F041.
    #[serde(default)]
    pub symbol: bool,
}

/// What one glyph shows. It becomes glyph n + 1, n being its place in the list.
#[derive(Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct GlyphInput {
    /// One letter, or the few a ligature stands for.
    pub text: String,
    /// The character that finds it, when the font is asked by character.
    pub code: Option<u32>,
    /// Joined to the letter before it, or after it, in reading order.
    #[serde(default)]
    pub before: bool,
    #[serde(default)]
    pub after: bool,
    /// How wide the file says it is, in thousandths of the size. It's stretched to that, so joined letters meet.
    pub width: Option<f64>,
}

/// The font, and the letters no font in the pack has: their glyphs are empty.
pub fn glyph_font(input: &GlyphFontInput, fonts: &HashMap<&str, &[u8]>) -> Result<(Vec<u8>, String), String> {
    if input.glyphs.len() > MAX_GLYPHS {
        return Err("Too many glyphs for one font".into());
    }
    let store = FontStore::new(fonts);
    let mut fonts = Fonts::new(&store);
    let mut spec = FontSpec::parse(&input.font);
    spec.size = EM;
    let mut missing = String::new();
    let mut made = vec![Outline { advance: EM / 2., ..Outline::default() }];
    let mut map = BTreeMap::new();
    for (i, glyph) in input.glyphs.iter().enumerate() {
        let lacks = fonts.uncovered(&glyph.text);
        let has = lacks.is_empty();
        let mut outline = Outline { advance: glyph.width.unwrap_or(500.) * EM / 1000., ..Outline::default() };
        if has {
            outline = shape(&mut fonts, glyph, &spec)?;
        }
        missing.extend(lacks.into_iter().filter(|c| !missing.contains(*c)).collect::<Vec<_>>());
        if let Some(code) = glyph.code.filter(|_| !outline.contours.is_empty() || glyph.text.trim().is_empty()) {
            map.entry(if input.symbol { 0xf000 | (code & 0xff) } else { code }).or_insert(i as u32 + 1);
        }
        made.push(outline);
    }
    Ok((write(&made, &map, input.symbol)?, missing))
}

/// A zero-width joiner makes a letter take the shape it has beside another one.
fn shape(fonts: &mut Fonts<'_>, glyph: &GlyphInput, spec: &FontSpec) -> Result<Outline, String> {
    let joiner = |on| if on { "\u{200d}" } else { "" };
    let text = format!("{}{}{}", joiner(glyph.before), glyph.text, joiner(glyph.after));
    let shaped = fonts.shape(&text, spec, None, false, 0.)?;
    let stretch = match glyph.width {
        Some(width) if shaped.width > 0. && width > 0. => (width * EM / 1000. / shaped.width).clamp(STRETCH.0, STRETCH.1),
        _ => 1.,
    };
    let mut out = Outline { advance: glyph.width.map_or(shaped.width, |w| w * EM / 1000.), stretch, ..Outline::default() };
    fonts.outlines(&shaped, |face, gid, scale, x, y| {
        (out.scale, out.x, out.y) = (scale, x, y);
        face.outline_glyph(gid, &mut out);
    });
    Ok(out)
}

/// A glyph's contours as TrueType keeps them: points on the curve and off it.
#[derive(Default)]
struct Outline {
    contours: Vec<Vec<(i16, i16, bool)>>,
    advance: f64,
    stretch: f64,
    // Where the glyph being added goes.
    scale: f64,
    x: f64,
    y: f64,
    last: (f32, f32),
}

impl Outline {
    fn point(&mut self, x: f32, y: f32, on: bool) {
        let to = |v: f64| v.round().clamp(-16000., 16000.) as i16;
        let point = (to((f64::from(x) * self.scale + self.x) * self.stretch), to(f64::from(y) * self.scale + self.y), on);
        if let Some(contour) = self.contours.last_mut() {
            contour.push(point);
        }
    }

    fn bounds(&self) -> [i16; 4] {
        let points = || self.contours.iter().flatten();
        let least = |v: fn(&(i16, i16, bool)) -> i16| points().map(v).min().unwrap_or(0);
        let most = |v: fn(&(i16, i16, bool)) -> i16| points().map(v).max().unwrap_or(0);
        [least(|p| p.0), least(|p| p.1), most(|p| p.0), most(|p| p.1)]
    }

    fn data(&self) -> Vec<u8> {
        let mut out = Vec::new();
        if self.contours.is_empty() {
            return out;
        }
        put(&mut out, &[self.contours.len() as u16]);
        put(&mut out, &self.bounds().map(|v| v as u16));
        let mut end = 0;
        for contour in &self.contours {
            end += contour.len();
            put(&mut out, &[(end - 1) as u16]);
        }
        put(&mut out, &[0]);
        out.extend(self.contours.iter().flatten().map(|p| u8::from(p.2)));
        for axis in [|p: &(i16, i16, bool)| p.0, |p: &(i16, i16, bool)| p.1] {
            let mut before = 0i16;
            for value in self.contours.iter().flatten().map(axis) {
                put(&mut out, &[value.wrapping_sub(before) as u16]);
                before = value;
            }
        }
        out.resize(out.len().next_multiple_of(4), 0);
        out
    }
}

impl OutlineBuilder for Outline {
    fn move_to(&mut self, x: f32, y: f32) {
        self.contours.push(Vec::new());
        self.point(x, y, true);
        self.last = (x, y);
    }

    fn line_to(&mut self, x: f32, y: f32) {
        self.point(x, y, true);
        self.last = (x, y);
    }

    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.point(x1, y1, false);
        self.point(x, y, true);
        self.last = (x, y);
    }

    /// TrueType has no cubic curves: four quadratic ones follow one closely.
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        const PARTS: u8 = 4;
        let (x0, y0) = self.last;
        let at = |a: f32, b: f32, c: f32, d: f32, t: f32| {
            let s = 1. - t;
            s * s * s * a + 3. * s * s * t * b + 3. * s * t * t * c + t * t * t * d
        };
        let slope = |a: f32, b: f32, c: f32, d: f32, t: f32| {
            let s = 1. - t;
            3. * (s * s * (b - a) + 2. * s * t * (c - b) + t * t * (d - c))
        };
        let step = 1. / f32::from(PARTS);
        for part in 0..PARTS {
            let (t0, t1) = (f32::from(part) * step, f32::from(part + 1) * step);
            // The middle of where the two ends' tangents lead, a quarter of the way being half a part's control.
            let control =
                |a, b, c, d| (at(a, b, c, d, t0) + at(a, b, c, d, t1)) / 2. + (slope(a, b, c, d, t0) - slope(a, b, c, d, t1)) * step / 4.;
            self.point(control(x0, x1, x2, x), control(y0, y1, y2, y), false);
            self.point(at(x0, x1, x2, x, t1), at(y0, y1, y2, y, t1), true);
        }
        self.last = (x, y);
    }

    fn close(&mut self) {
        // TrueType closes a contour itself, so a last point on the first one is one too many.
        if let Some(contour) = self.contours.last_mut() {
            if contour.len() > 1 && contour.first() == contour.last() {
                contour.pop();
            }
        }
    }
}

fn put(out: &mut Vec<u8>, values: &[u16]) {
    out.extend(values.iter().flat_map(|v| v.to_be_bytes()));
}

fn put32(out: &mut Vec<u8>, values: &[u32]) {
    out.extend(values.iter().flat_map(|v| v.to_be_bytes()));
}

fn write(glyphs: &[Outline], map: &BTreeMap<u32, u32>, symbol: bool) -> Result<Vec<u8>, String> {
    let points = |g: &Outline| g.contours.iter().map(Vec::len).sum::<usize>();
    let most = glyphs.iter().map(points).max().unwrap_or(0);
    if most > usize::from(u16::MAX) {
        return Err("A glyph has too many points".into());
    }
    let (mut glyf, mut loca, mut hmtx) = (Vec::new(), Vec::new(), Vec::new());
    let mut bounds = [0i16; 4];
    let mut widest = 0;
    for glyph in glyphs {
        put32(&mut loca, &[glyf.len() as u32]);
        glyf.extend(glyph.data());
        let b = glyph.bounds();
        bounds = [bounds[0].min(b[0]), bounds[1].min(b[1]), bounds[2].max(b[2]), bounds[3].max(b[3])];
        let advance = glyph.advance.round().clamp(0., f64::from(u16::MAX)) as u16;
        widest = widest.max(advance);
        put(&mut hmtx, &[advance, b[0] as u16]);
    }
    put32(&mut loca, &[glyf.len() as u32]);

    let mut cmap = Vec::new();
    // One table of groups of one (format 12): Unicode, or a symbol font's own codes.
    put(&mut cmap, &[0, 1, 3, if symbol { 0 } else { 10 }]);
    put32(&mut cmap, &[12]);
    put(&mut cmap, &[12, 0]);
    put32(&mut cmap, &[16 + 12 * map.len() as u32, 0, map.len() as u32]);
    for (&code, &gid) in map {
        put32(&mut cmap, &[code, code, gid]);
    }

    let mut head = Vec::new();
    put32(&mut head, &[0x0001_0000, 0x0001_0000, 0, 0x5f0f_3cf5]);
    put(&mut head, &[0, EM as u16, 0, 0, 0, 0, 0, 0, 0, 0]);
    put(&mut head, &bounds.map(|v| v as u16));
    put(&mut head, &[0, 8, 2, 1, 0]);

    let count = glyphs.len() as u16;
    let (ascent, descent) = (bounds[3].max((EM * 0.9) as i16), bounds[1].min((EM * -0.25) as i16));
    let mut hhea = Vec::new();
    put(&mut hhea, &[1, 0, ascent as u16, descent as u16, 0, widest, 0, 0, bounds[2] as u16, 1, 0, 0, 0, 0, 0, 0, 0, count]);
    let mut maxp = Vec::new();
    let contours = glyphs.iter().map(|g| g.contours.len()).max().unwrap_or(0);
    put(&mut maxp, &[1, 0, count, most as u16, contours as u16, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0, 0]);

    let tables = [(b"cmap", cmap), (b"glyf", glyf), (b"head", head), (b"hhea", hhea), (b"hmtx", hmtx), (b"loca", loca), (b"maxp", maxp)];
    let sum = |data: &[u8]| {
        data.chunks(4).fold(0u32, |sum, chunk| {
            let mut word = [0; 4];
            word[..chunk.len()].copy_from_slice(chunk);
            sum.wrapping_add(u32::from_be_bytes(word))
        })
    };
    let mut out = Vec::new();
    put32(&mut out, &[0x0001_0000]);
    let search = 16 << tables.len().ilog2();
    put(&mut out, &[tables.len() as u16, search, tables.len().ilog2() as u16, tables.len() as u16 * 16 - search]);
    let mut at = 12 + 16 * tables.len();
    let mut head_at = 0;
    for (tag, data) in &tables {
        out.extend_from_slice(*tag);
        put32(&mut out, &[sum(data), at as u32, data.len() as u32]);
        if *tag == b"head" {
            head_at = at;
        }
        at += data.len().next_multiple_of(4);
    }
    for (_, data) in &tables {
        out.extend_from_slice(data);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    let adjustment = 0xb1b0_afbau32.wrapping_sub(sum(&out));
    out[head_at + 8..head_at + 12].copy_from_slice(&adjustment.to_be_bytes());
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ttf_parser::GlyphId;

    fn make(json: &str) -> (Vec<u8>, String) {
        macro_rules! font {
            ($file:literal) => {
                &include_bytes!(concat!("../../../src/engine/fonts/", $file))[..]
            };
        }
        let fonts = HashMap::from([
            ("liberation-sans:regular", font!("LiberationSans-Regular.woff2")),
            ("noto-arabic:regular", font!("pdf/NotoSansArabic-Regular.woff2")),
        ]);
        glyph_font(&serde_json::from_str(json).unwrap(), &fonts).unwrap()
    }

    fn ink(face: &ttf_parser::Face<'_>, gid: u16) -> Option<ttf_parser::Rect> {
        struct Nothing;
        impl OutlineBuilder for Nothing {
            fn move_to(&mut self, _: f32, _: f32) {}
            fn line_to(&mut self, _: f32, _: f32) {}
            fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
            fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
            fn close(&mut self) {}
        }
        face.outline_glyph(GlyphId(gid), &mut Nothing)
    }

    #[test]
    fn letters_of_two_fonts_go_in_one_and_are_found_by_their_character() {
        let (font, missing) = make(
            r#"{"font":"1px Arial","glyphs":[{"text":"Ж","code":1046},{"text":"ع","code":1593},{"text":"山","code":23665},{"text":" ","code":32}]}"#,
        );
        assert_eq!(missing, "山");
        let face = ttf_parser::Face::parse(&font, 0).unwrap();
        assert_eq!(face.number_of_glyphs(), 5);
        assert_eq!(face.glyph_index('Ж'), Some(GlyphId(1)));
        assert_eq!(face.glyph_index('ع'), Some(GlyphId(2)));
        assert_eq!(face.glyph_index('山'), None, "a letter no font has isn't there");
        assert!(ink(&face, 1).is_some() && ink(&face, 2).is_some() && ink(&face, 3).is_none());
    }

    #[test]
    fn an_arabic_letter_joins_its_neighbours_and_fills_its_width() {
        let (font, _) = make(
            r#"{"font":"1px Arial","glyphs":[{"text":"س","width":600},{"text":"س","width":600,"after":true},{"text":"س","width":600,"before":true,"after":true},{"text":"س","width":600,"before":true}]}"#,
        );
        let face = ttf_parser::Face::parse(&font, 0).unwrap();
        let boxes: Vec<_> = (1..5).map(|gid| ink(&face, gid).unwrap()).collect();
        let width = (EM * 0.6).round() as i16;
        assert_eq!(face.glyph_hor_advance(GlyphId(3)), Some(width as u16));
        // Read from the right: joined to the letter before it on its right, and to the one after it on its left.
        for (i, (left, right)) in [(false, false), (true, false), (true, true), (false, true)].into_iter().enumerate() {
            assert_eq!(boxes[i].x_min <= 0, left, "shape {i} reaches its left edge: {:?}", boxes[i]);
            assert_eq!(boxes[i].x_max >= width, right, "shape {i} reaches its right edge: {:?}", boxes[i]);
        }
    }

    #[test]
    fn a_simple_fonts_codes_are_found_in_its_symbol_table() {
        let (font, _) = make(r#"{"font":"1px Arial","symbol":true,"glyphs":[{"text":"لا","code":65,"width":500}]}"#);
        let face = ttf_parser::Face::parse(&font, 0).unwrap();
        let table = face.tables().cmap.unwrap().subtables.get(0).unwrap();
        assert_eq!((table.platform_id, table.encoding_id), (ttf_parser::PlatformId::Windows, 0));
        assert_eq!(table.glyph_index(0xf041), Some(GlyphId(1)));
    }
}
