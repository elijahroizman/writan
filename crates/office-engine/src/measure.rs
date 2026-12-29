//! Measuring text. The host measures (in the app, a canvas with the same fonts the page draws
//! with), and the engine caches what it asks, since a document repeats most of its words.

use std::collections::HashMap;
use std::hash::Hasher;

use crate::{FxHashMap, FxHasher};

/// A font as the host's text engine names it.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Font {
    /// A CSS font-family list: `"Calibri", "Carlito", sans-serif`.
    pub family: String,
    pub bold: bool,
    pub italic: bool,
    /// Size in hundredths of a pixel, so fonts hash and compare exactly.
    pub size: u32,
}

impl Font {
    pub fn px(&self) -> f64 {
        self.size as f64 / 100.0
    }

    /// The CSS `font` shorthand: what a canvas measures with and a page draws with.
    pub fn css(&self) -> String {
        use std::fmt::Write as _;
        let mut s = String::with_capacity(self.family.len() + 24);
        if self.italic {
            s.push_str("italic ");
        }
        if self.bold {
            s.push_str("bold ");
        }
        let _ = write!(s, "{}px {}", self.size as f64 / 100.0, self.family);
        s
    }
}

/// How far a font reaches above and below the baseline, and the extra space it asks for
/// between lines (its line gap), in pixels.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct Metrics {
    pub ascent: f64,
    pub descent: f64,
    pub gap: f64,
    /// The ascent the page draws the font with, which it rounds.
    pub drawn: f64,
}

impl Metrics {
    pub fn height(&self) -> f64 {
        self.ascent + self.descent
    }
}

/// What measures text: the app's canvas, or a stand-in in tests.
pub trait Measurer {
    /// The advance width of `text` in `font`, in pixels.
    fn width(&mut self, font: &Font, text: &str) -> f64;
    /// Like [`Measurer::width`], called with a 100px `font` and its pre-formatted CSS string so
    /// the WebAssembly host avoids reformatting CSS on every cache miss.
    fn width_100(&mut self, font_100: &Font, _css_100: &str, text: &str) -> f64 {
        self.width(font_100, text)
    }
    fn metrics(&mut self, font: &Font) -> Metrics;
    /// Whether prefix widths of ASCII strings are guaranteed non-decreasing, allowing
    /// exponential + binary search in line splitting.
    fn monotonic_ascii(&self) -> bool {
        false
    }
    /// `text` in parts: every second one is emoji that `font` shows in colors of their own.
    fn colored(&mut self, _font: &Font, text: &str) -> Vec<String> {
        vec![text.to_string()]
    }
    /// Today's date or the time, as Office's field `kind` (`datetime1`…) shows it in `lang`.
    fn date(&self, _kind: &str, _lang: &str) -> Option<String> {
        None
    }
    /// Whether the page draws a box's own shadow fast. WebKit doesn't.
    fn box_shadows(&self) -> bool {
        true
    }
}

/// A font's number in a [`Measure`]'s table.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct FontId(pub u32);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
struct FaceKey {
    family: String,
    bold: bool,
    italic: bool,
}

/// The engine's side of measuring: fonts by number, and a cache of widths in front of the host.
/// Widths are measured once per `(family, bold, italic)` face at 100px and scaled linearly by
/// font size, so headings, body text and footnotes share one cache entry per word. Text with
/// emoji is measured at each size: a Mac's are wider for their size in small text.
pub struct Measure {
    fonts: Vec<Font>,
    ids: HashMap<Font, FontId>,
    font_face: Vec<u32>,
    faces: Vec<(Font, String)>,
    face_ids: HashMap<FaceKey, u32>,
    metrics: Vec<Option<Metrics>>,
    widths: FxHashMap<(u32, u64), f64>,
    prev_widths: FxHashMap<(u32, u64), f64>,
}

impl Default for Measure {
    fn default() -> Measure {
        Measure::new()
    }
}

/// Two generations capped at half the total budget each: rotating drops only the older cold
/// generation while keeping hot words warm (no 200k cliff flush).
const MAX_CACHED: usize = 200_000;
const GEN_CACHED: usize = MAX_CACHED / 2;

impl Measure {
    pub fn new() -> Measure {
        Measure {
            fonts: Vec::new(),
            ids: HashMap::new(),
            font_face: Vec::new(),
            faces: Vec::new(),
            face_ids: HashMap::new(),
            metrics: Vec::new(),
            widths: FxHashMap::default(),
            prev_widths: FxHashMap::default(),
        }
    }

    pub fn font_id(&mut self, font: &Font) -> FontId {
        if let Some(id) = self.ids.get(font) {
            return *id;
        }
        let face_key = FaceKey { family: font.family.clone(), bold: font.bold, italic: font.italic };
        let face_id = *self.face_ids.entry(face_key).or_insert_with(|| {
            let fid = self.faces.len() as u32;
            let f100 = Font { family: font.family.clone(), bold: font.bold, italic: font.italic, size: 10_000 };
            let css = f100.css();
            self.faces.push((f100, css));
            fid
        });
        let id = FontId(self.fonts.len() as u32);
        self.fonts.push(font.clone());
        self.font_face.push(face_id);
        self.metrics.push(None);
        self.ids.insert(font.clone(), id);
        id
    }

    pub fn font(&self, id: FontId) -> &Font {
        &self.fonts[id.0 as usize]
    }

    pub fn metrics(&mut self, host: &mut dyn Measurer, id: FontId) -> Metrics {
        if let Some(m) = self.metrics[id.0 as usize] {
            return m;
        }
        let m = host.metrics(&self.fonts[id.0 as usize]);
        self.metrics[id.0 as usize] = Some(m);
        m
    }

    /// Forgets every measurement (a font finished loading, so text measures differently now).
    pub fn clear(&mut self) {
        self.widths.clear();
        self.prev_widths.clear();
        self.metrics.iter_mut().for_each(|m| *m = None);
    }

    #[inline]
    fn insert_width(&mut self, key: (u32, u64), w100: f64) {
        if self.widths.len() >= GEN_CACHED {
            std::mem::swap(&mut self.widths, &mut self.prev_widths);
            self.widths.clear();
        }
        self.widths.insert(key, w100);
    }

    pub fn width(&mut self, host: &mut dyn Measurer, id: FontId, text: &str) -> f64 {
        if text.is_empty() {
            return 0.0;
        }
        let idx = id.0 as usize;
        if !text.is_ascii() && text.chars().any(is_emoji) {
            // Fonts count down from the top here, where no face's number is.
            let key = (!id.0, hash_str(text));
            if let Some(&w) = self.widths.get(&key) {
                return w;
            }
            let w = self.prev_widths.get(&key).copied().unwrap_or_else(|| host.width(&self.fonts[idx], text));
            self.insert_width(key, w);
            return w;
        }
        let face_id = self.font_face[idx];
        let scale = self.fonts[idx].px() / 100.0;
        let key = (face_id, hash_str(text));
        if let Some(&w100) = self.widths.get(&key) {
            return w100 * scale;
        }
        if let Some(&w100) = self.prev_widths.get(&key) {
            self.insert_width(key, w100);
            return w100 * scale;
        }
        let (ref f100, ref css100) = self.faces[face_id as usize];
        let w100 = host.width_100(f100, css100, text);
        self.insert_width(key, w100);
        w100 * scale
    }
}

/// Whether `c` can be drawn as an emoji, or makes the character before it one (`EMOJI_SIZED` in src/engine/host.ts).
pub(crate) fn is_emoji(c: char) -> bool {
    matches!(c, '\u{20E3}' | '\u{2300}'..='\u{2BFF}' | '\u{FE0F}' | '\u{1F000}'..='\u{1FBFF}')
}

#[inline]
fn hash_str(s: &str) -> u64 {
    let mut h = FxHasher::default();
    h.write_usize(s.len());
    h.write(s.as_bytes());
    h.finish()
}

pub(crate) use crate::Fnv;

/// A stand-in measurer for tests and headless use: every character is `advance` ems wide (spaces
/// half that), with fixed ascent and descent.
#[derive(Clone, Debug)]
pub struct FixedMeasurer {
    pub advance: f64,
    pub ascent: f64,
    pub descent: f64,
}

impl Default for FixedMeasurer {
    fn default() -> FixedMeasurer {
        FixedMeasurer { advance: 0.5, ascent: 0.8, descent: 0.2 }
    }
}

impl Measurer for FixedMeasurer {
    fn width(&mut self, font: &Font, text: &str) -> f64 {
        let px = font.px();
        text.chars().map(|c| if c == ' ' { self.advance * px / 2.0 } else { self.advance * px }).sum()
    }

    fn metrics(&mut self, font: &Font) -> Metrics {
        Metrics { ascent: self.ascent * font.px(), descent: self.descent * font.px(), gap: 0.0, drawn: self.ascent * font.px() }
    }

    fn monotonic_ascii(&self) -> bool {
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Counting(FixedMeasurer, usize);
    impl Measurer for Counting {
        fn width(&mut self, font: &Font, text: &str) -> f64 {
            self.1 += 1;
            self.0.width(font, text)
        }
        fn metrics(&mut self, font: &Font) -> Metrics {
            self.0.metrics(font)
        }
    }

    #[test]
    fn emoji_are_measured_at_their_own_size() {
        // As on a Mac, where one is wider for its size in small text.
        struct Mac(usize);
        impl Measurer for Mac {
            fn width(&mut self, font: &Font, text: &str) -> f64 {
                self.0 += 1;
                font.px() * if font.px() < 24.0 && text.contains('😂') { 1.25 } else { 1.0 }
            }
            fn metrics(&mut self, _: &Font) -> Metrics {
                Metrics::default()
            }
        }
        let (mut host, mut m) = (Mac(0), Measure::new());
        let [small, large] = [1600, 3200].map(|size| m.font_id(&Font { family: "A".into(), bold: false, italic: false, size }));
        for _ in 0..2 {
            assert_eq!([small, large].map(|f| m.width(&mut host, f, "😂")), [20.0, 32.0]);
            assert_eq!([small, large].map(|f| m.width(&mut host, f, "é")), [16.0, 32.0]);
        }
        assert_eq!(host.0, 3, "letters are measured once for every size");
    }

    #[test]
    fn two_gen_cache_keeps_hot_entries_across_rotation() {
        let mut host = Counting(FixedMeasurer::default(), 0);
        let mut m = Measure::new();
        let f = m.font_id(&Font { family: "A".into(), bold: false, italic: false, size: 1000 });
        // Populate hot words in generation 0.
        for i in 0..50 {
            m.width(&mut host, f, &format!("hot_{i}"));
        }
        // Fill past GEN_CACHED to trigger a generation rotation.
        for i in 0..GEN_CACHED {
            m.width(&mut host, f, &format!("cold_{i}"));
        }
        let before = host.1;
        // Hot words live in prev_widths and promote without re-measuring on host!
        for i in 0..50 {
            m.width(&mut host, f, &format!("hot_{i}"));
        }
        assert_eq!(host.1, before, "hot words should survive generation rotation without host misses");
        assert!(m.widths.len() + m.prev_widths.len() <= MAX_CACHED);
    }
}
