use std::borrow::Borrow;
use std::cell::{OnceCell, RefCell};
use std::collections::{BTreeMap, HashMap};
use std::hash::{DefaultHasher, Hash, Hasher};
use std::ops::Range;
use std::rc::Rc;

use pdf_writer::{
    types::{CidFontType, FontFlags, SystemInfo, UnicodeCmap},
    Content, Filter, Finish, Name, Pdf, Rect, Ref, Str,
};
use rustybuzz::{Direction, Feature, ShapePlan, UnicodeBuffer};
use subsetter::GlyphRemapper;
use ttf_parser::{Face, GlyphId, Tag};
use unicode_bidi::{bidi_class, BidiClass, Level, ParagraphBidiInfo};
use unicode_script::{Script, UnicodeScript};
use unicode_segmentation::UnicodeSegmentation;

use crate::flate;
use crate::writer::is_drawn;

#[derive(Clone)]
pub(crate) struct FontSpec {
    pub size: f64,
    families: Vec<String>,
    bold: bool,
    italic: bool,
}

/// The bundled font a family name stands for: the font itself, one with the same metrics, or the
/// generic family's.
fn bundled_key(name: &str) -> Option<&'static str> {
    Some(match name {
        "calibri" | "aptos" | "carlito" => "carlito",
        "cambria" | "caladea" => "caladea",
        "arial" | "helvetica" | "segoe ui" | "liberation sans" | "sans-serif" | "system-ui" => "liberation-sans",
        "arial narrow" | "liberation sans narrow" | "writan sans narrow" => "writan-sans-narrow",
        "times new roman" | "times" | "georgia" | "liberation serif" | "serif" => "liberation-serif",
        "courier new" | "courier" | "liberation mono" | "monospace" => "liberation-mono",
        "noto sans arabic" => "noto-arabic",
        "cambria math" | "noto sans math" => "noto-math",
        "noto sans" => "noto-sans",
        _ => return None,
    })
}

/// Names the page always has, its bundled fonts and generic families, so it never draws an
/// installed font of that name. The Noto fonts are bundled for PDFs only: the page draws an
/// installed Noto Sans.
fn is_bundled_name(name: &str) -> bool {
    matches!(
        name,
        "carlito"
            | "caladea"
            | "liberation sans"
            | "liberation serif"
            | "liberation mono"
            | "writan sans narrow"
            | "sans-serif"
            | "serif"
            | "monospace"
            | "system-ui"
    )
}

/// The font pack key prefix of a font installed on the computer (src/lib/pdf/fonts.ts), which
/// comes before the bundled font that stands for it.
const SYSTEM_PREFIX: &str = "system/";

/// A CSS family's keys in the font pack, in the order they're tried: the installed font of that
/// name, then the bundled font that stands for it.
fn push_family_keys(family: &str, out: &mut Vec<String>) {
    let name = family.trim_matches([' ', '\'', '"']).to_ascii_lowercase();
    if name.is_empty() {
        return;
    }
    if !is_bundled_name(&name) {
        out.push(format!("{SYSTEM_PREFIX}{name}"));
    }
    match bundled_key(&name) {
        Some(key) => out.push(key.into()),
        None => out.push(name.replace(' ', "-")),
    }
}

fn family_list(input: &str) -> Vec<String> {
    let mut quote = None;
    let mut start = 0;
    let mut families = Vec::new();
    for (i, ch) in input.char_indices() {
        match (ch, quote) {
            (ch, Some(end)) if ch == end => quote = None,
            ('"' | '\'', None) => quote = Some(ch),
            (',', None) => {
                push_family_keys(&input[start..i], &mut families);
                start = i + 1;
            }
            _ => {}
        }
    }
    push_family_keys(&input[start..], &mut families);
    families
}

impl FontSpec {
    pub fn parse(css: &str) -> Self {
        let (mut size, mut families, mut bold, mut italic) = (16., vec![], false, false);
        let mut tail = css.trim_start();
        while !tail.is_empty() {
            let end = tail.find(|ch: char| ch.is_whitespace() || ch == '/').unwrap_or(tail.len());
            let token = &tail[..end];
            tail = tail[end..].trim_start();
            let px = token.strip_suffix("px").and_then(|v| v.parse::<f64>().ok());
            let pt = token.strip_suffix("pt").and_then(|v| v.parse::<f64>().ok());
            if let Some(value) = px.or(pt.map(|v| v * 4. / 3.)) {
                if value.is_finite() && value > 0. && value <= 1e6 {
                    size = value;
                }
                if let Some(line_height) = tail.strip_prefix('/') {
                    let line_height = line_height.trim_start();
                    tail = line_height.find(char::is_whitespace).map_or("", |i| &line_height[i..]);
                }
                families = family_list(tail.trim());
                break;
            }
            if token == "bold" || token == "bolder" || token.parse::<u16>().is_ok_and(|n| n >= 600) {
                bold = true;
            }
            if matches!(token, "italic" | "oblique") {
                italic = true;
            }
            if end == 0 {
                break;
            }
        }
        Self { size, families, bold, italic }
    }

    pub fn from_family(family: &str, size: f64, bold: bool, italic: bool) -> Self {
        Self { size, families: family_list(family), bold, italic }
    }
}

const WOFF2_SIGNATURE: &[u8; 4] = b"wOF2";

/// How much decoded WOFF2 is kept between exports. All 24 bundled fonts come to 8.7 MiB, so a
/// session's fonts all stay; a document with many fonts of its own lets the oldest go.
const DECODED_FONT_BYTES: usize = 24 * 1024 * 1024;

/// A decoded font, by a hash and the length of the WOFF2 it came from.
type DecodedFont = (u64, usize, Rc<[u8]>);

thread_local! {
    /// WOFF2 fonts decoded in this module instance, by a hash and the length of their compressed
    /// bytes, least recently used first. Each export builds a new FontStore, so without this every
    /// export decompressed each font it used again.
    static DECODED_FONTS: RefCell<Vec<DecodedFont>> = const { RefCell::new(Vec::new()) };
}

/// The TrueType inside a WOFF2 font, decoded once per module instance. None when it can't be decoded.
fn decode_woff2(raw: &[u8]) -> Option<Rc<[u8]>> {
    let mut hasher = DefaultHasher::new();
    raw.hash(&mut hasher);
    let key = (Hasher::finish(&hasher), raw.len());
    let known = DECODED_FONTS.with_borrow_mut(|cache| {
        let at = cache.iter().position(|(hash, len, _)| (*hash, *len) == key)?;
        let entry = cache.remove(at);
        let font = Rc::clone(&entry.2);
        cache.push(entry);
        Some(font)
    });
    if known.is_some() {
        return known;
    }
    let decoded: Rc<[u8]> = wuff::decompress_woff2(raw).ok()?.into();
    // A font bigger than half the budget would push most others out: it's decoded each time instead.
    if decoded.len() > DECODED_FONT_BYTES / 2 {
        return Some(decoded);
    }
    DECODED_FONTS.with_borrow_mut(|cache| {
        cache.push((key.0, key.1, Rc::clone(&decoded)));
        let mut total: usize = cache.iter().map(|(_, _, font)| font.len()).sum();
        while total > DECODED_FONT_BYTES && cache.len() > 1 {
            total -= cache.remove(0).2.len();
        }
    });
    Some(decoded)
}

struct FontBlob<'a> {
    key: &'a str,
    raw: &'a [u8],
    decoded: OnceCell<Option<Rc<[u8]>>>,
}

impl<'a> FontBlob<'a> {
    fn resolve(&self) -> Option<&[u8]> {
        if self.raw.starts_with(WOFF2_SIGNATURE) {
            self.decoded.get_or_init(|| decode_woff2(self.raw)).as_deref()
        } else {
            Some(self.raw)
        }
    }
}

pub(crate) struct FontStore<'a> {
    blobs: Vec<FontBlob<'a>>,
}

impl<'a> FontStore<'a> {
    pub fn new<K: Borrow<str> + Ord, V: AsRef<[u8]>>(blobs: &'a HashMap<K, V>) -> Self {
        let mut entries: Vec<FontBlob<'a>> =
            blobs.iter().map(|(k, v)| FontBlob { key: k.borrow(), raw: v.as_ref(), decoded: OnceCell::new() }).collect();
        entries.sort_unstable_by_key(|entry| entry.key);
        Self { blobs: entries }
    }
}

enum FontSlot<'a> {
    Unloaded,
    Loaded(Box<Font<'a>>),
    Invalid,
}

struct Font<'a> {
    bytes: &'a [u8],
    face: rustybuzz::Face<'a>,
    postscript_name: String,
    remapper: GlyphRemapper,
    unicode: Vec<BTreeMap<u16, String>>,
}

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct FontId {
    face: usize,
    encoding: usize,
}

impl FontId {
    pub fn resource_name(self, bases: &BTreeMap<usize, String>) -> String {
        let base = &bases[&self.face];
        if self.encoding == 0 {
            base.clone()
        } else {
            format!("{base}_{}", self.encoding)
        }
    }
}

/// Ordered variant slot indices for a single family (e.g. `[bold, regular]`).
/// When the preferred variant fails to load, the next variant in the same family is tried.
#[derive(Clone, Copy)]
struct CandidateFamily {
    slots: [usize; 4],
    len: u8,
}

impl CandidateFamily {
    fn slice(&self) -> &[usize] {
        &self.slots[..usize::from(self.len)]
    }
}

type CandidateEntry = ((Vec<String>, bool, bool), (Rc<[CandidateFamily]>, usize));

/// A shape plan is made once per font, direction, script and small capitals: making one reads the
/// font's layout tables, which takes longer than shaping a line.
type PlanKey = (usize, Direction, rustybuzz::Script, bool);

/// Text shaped before, with everything its shape depends on. Shaping the same text the same way
/// again gives the same glyphs, and the same encodings, as a glyph keeps the encoding it was given.
struct ShapedEntry {
    text: Box<str>,
    families: Vec<String>,
    size: u64,
    bold: bool,
    italic: bool,
    rtl: Option<bool>,
    small_caps: bool,
    spacing: u64,
    fast: bool,
    shaped: Rc<ShapedText>,
}

impl ShapedEntry {
    fn matches(&self, text: &str, spec: &FontSpec, rtl: Option<bool>, small_caps: bool, spacing: f64, fast: bool) -> bool {
        &*self.text == text
            && self.size == spec.size.to_bits()
            && self.bold == spec.bold
            && self.italic == spec.italic
            && self.rtl == rtl
            && self.small_caps == small_caps
            && self.spacing == spacing.to_bits()
            && self.fast == fast
            && self.families == spec.families
    }
}

/// How much shaped text is remembered before it's all let go.
const SHAPED_TEXT_BYTES: usize = 4 * 1024 * 1024;
const SHAPED_ENTRIES: usize = 32 * 1024;

pub(crate) struct Fonts<'a> {
    store: &'a FontStore<'a>,
    slots: Vec<FontSlot<'a>>,
    by_pair: HashMap<(&'a str, &'a str), usize>,
    candidate_cache: Vec<CandidateEntry>,
    plans: HashMap<PlanKey, ShapePlan>,
    shaped: HashMap<u64, Vec<ShapedEntry>>,
    shaped_entries: usize,
    shaped_bytes: usize,
}

#[derive(Clone, Copy)]
struct Glyph {
    encoding: usize,
    gid: GlyphId,
    cid: u16,
    x: f64,
    y: f64,
    nominal_advance: f64,
}

struct Cluster {
    font: usize,
    size: f64,
    glyphs: Range<usize>,
    actual_text: Option<String>,
}

pub(crate) struct ShapedText {
    pub width: f64,
    pub ascent: f64,
    pub descent: f64,
    /// Some of it is in no font there is, and drawn as a placeholder.
    pub missing: bool,
    clusters: Vec<Cluster>,
    // Keep all clusters' glyphs together, rather than allocating once per character.
    glyphs: Vec<Glyph>,
}

#[derive(PartialEq, Eq)]
struct RunStyle {
    font: usize,
    script: Script,
    caps: Caps,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Caps {
    Normal,
    Native,
    Synthetic,
}

const SMALL_CAPS: Tag = Tag::from_bytes(b"smcp");

struct Run {
    range: Range<usize>,
    style: RunStyle,
}

/// A single script covered by the primary face needs no bidi or fallback runs.
/// Keep script changes and directional controls on the full shaping path.
fn covered_ltr_script(face: &rustybuzz::Face<'_>, text: &str) -> Option<Script> {
    let mut script = Script::Common;
    for ch in text.chars() {
        face.glyph_index(ch)?;
        let next = if ch.is_ascii() {
            if !ch.is_ascii_alphabetic() {
                continue;
            }
            Script::Latin
        } else {
            use BidiClass::*;
            if !matches!(bidi_class(ch), L | EN | ES | ET | CS | NSM | ON | WS) {
                return None;
            }
            ch.script()
        };
        if matches!(next, Script::Common | Script::Inherited | Script::Unknown) {
            continue;
        }
        if script != Script::Common && script != next {
            return None;
        }
        script = next;
    }
    Some(script)
}

impl<'a> Fonts<'a> {
    pub fn len(&self) -> usize {
        self.slots.len()
    }

    pub fn new(store: &'a FontStore<'a>) -> Self {
        let mut by_pair = HashMap::new();
        for (idx, blob) in store.blobs.iter().enumerate() {
            // The variant is the last part: a family name can itself hold a colon.
            if let Some((family, variant)) = blob.key.rsplit_once(':') {
                by_pair.insert((family, variant), idx);
            }
        }
        let slots = (0..store.blobs.len()).map(|_| FontSlot::Unloaded).collect();
        Self {
            store,
            slots,
            by_pair,
            candidate_cache: Vec::new(),
            plans: HashMap::new(),
            shaped: HashMap::new(),
            shaped_entries: 0,
            shaped_bytes: 0,
        }
    }

    fn ensure_loaded(&mut self, idx: usize) -> Option<&Font<'a>> {
        if matches!(self.slots[idx], FontSlot::Unloaded) {
            let blob = &self.store.blobs[idx];
            let loaded = blob.resolve().and_then(|bytes| {
                let face = rustybuzz::Face::from_slice(bytes, 0)?;
                let tables = face.tables();
                if tables.glyf.is_none() && tables.cff.is_none() {
                    return None;
                }
                if !embedding_allowed(&face) {
                    return None;
                }
                // An installed font is checked before any text is shaped with it: one the subsetter
                // refuses would otherwise fail the whole export instead of falling back.
                if blob.key.starts_with(SYSTEM_PREFIX) && subsetter::subset(bytes, 0, &GlyphRemapper::new()).is_err() {
                    return None;
                }
                let postscript_name = face
                    .names()
                    .into_iter()
                    .filter(|name| name.name_id == ttf_parser::name_id::POST_SCRIPT_NAME)
                    .find_map(|name| {
                        // Apple's own fonts, such as Helvetica, give it only in Mac Roman, which
                        // is ASCII for a PostScript name.
                        let mac_roman = name.platform_id == ttf_parser::PlatformId::Macintosh && name.encoding_id == 0;
                        name.to_string()
                            .or_else(|| (mac_roman && name.name.is_ascii()).then(|| String::from_utf8_lossy(name.name).into_owned()))
                    })
                    .unwrap_or_else(|| blob.key.replace(':', "-"));
                Some(Box::new(Font { bytes, face, postscript_name, remapper: GlyphRemapper::new(), unicode: vec![BTreeMap::new()] }))
            });
            self.slots[idx] = match loaded {
                Some(font) => FontSlot::Loaded(font),
                None => FontSlot::Invalid,
            };
        }
        match &self.slots[idx] {
            FontSlot::Loaded(font) => Some(font),
            FontSlot::Invalid | FontSlot::Unloaded => None,
        }
    }

    fn first_valid_in_family(&mut self, family: CandidateFamily) -> Option<usize> {
        family.slice().iter().copied().find(|&idx| self.ensure_loaded(idx).is_some())
    }

    fn first_valid(&mut self, candidates: &[CandidateFamily]) -> Option<usize> {
        for &family in candidates {
            if let Some(idx) = self.first_valid_in_family(family) {
                return Some(idx);
            }
        }
        (0..self.slots.len()).find(|&idx| self.ensure_loaded(idx).is_some())
    }

    fn candidates(&mut self, spec: &FontSpec) -> (Rc<[CandidateFamily]>, usize) {
        if let Some((_, (cached, explicit))) = self
            .candidate_cache
            .iter()
            .find(|((families, bold, italic), _)| *bold == spec.bold && *italic == spec.italic && families == &spec.families)
        {
            return (Rc::clone(cached), *explicit);
        }
        let variants = match (spec.bold, spec.italic) {
            (true, true) => &["bold-italic", "bold", "italic", "regular"][..],
            (true, false) => &["bold", "regular"],
            (false, true) => &["italic", "regular"],
            (false, false) => &["regular"],
        };
        let mut seen_families = Vec::new();
        let mut groups = Vec::new();
        let mut explicit = 0;
        let explicit_len = spec.families.len();
        for (i, family) in
            spec.families.iter().map(String::as_str).chain(["liberation-sans", "noto-arabic", "noto-math", "noto-sans"]).enumerate()
        {
            if i == explicit_len {
                explicit = groups.len();
            }
            if seen_families.contains(&family) {
                continue;
            }
            seen_families.push(family);
            let mut slots = [0usize; 4];
            let mut len = 0u8;
            for variant in variants {
                if let Some(&font) = self.by_pair.get(&(family, *variant)) {
                    slots[usize::from(len)] = font;
                    len += 1;
                }
            }
            if len > 0 {
                groups.push(CandidateFamily { slots, len });
            }
        }
        if groups.is_empty() {
            groups.extend((0..self.slots.len()).map(|idx| CandidateFamily { slots: [idx, 0, 0, 0], len: 1 }));
        }
        let resolved: Rc<[CandidateFamily]> = Rc::from(groups);
        if self.candidate_cache.len() < 64 {
            self.candidate_cache.push(((spec.families.clone(), spec.bold, spec.italic), (Rc::clone(&resolved), explicit)));
        }
        (resolved, explicit)
    }

    fn choose_font(&mut self, candidates: &[CandidateFamily], text: &str, small: bool, explicit_families: usize) -> Option<usize> {
        let mut best: Option<(usize, usize)> = None;
        let check = |face: &rustybuzz::Face<'_>| {
            text.chars()
                .filter(|&ch| !is_format_only(ch))
                .filter(|&ch| {
                    if small {
                        ch.to_uppercase().any(|upper| face.glyph_index(upper).is_none())
                    } else {
                        face.glyph_index(ch).is_none()
                    }
                })
                .count()
        };
        let is_arabic = !text.is_ascii() && text.chars().any(|ch| ch.script() == Script::Arabic);
        let (explicit, fallbacks) = candidates.split_at(explicit_families);
        // Promote bundled Arabic ahead of WOFF2 fallbacks without copying the candidate list.
        let arabic = if is_arabic {
            let is_woff2 = |fam: &CandidateFamily| fam.slice().iter().any(|&idx| self.store.blobs[idx].raw.starts_with(WOFF2_SIGNATURE));
            fallbacks.first().filter(|fam| is_woff2(fam)).and_then(|_| {
                fallbacks
                    .iter()
                    .position(|fam| fam.slice().iter().any(|&idx| self.store.blobs[idx].key.starts_with("noto-arabic:")) && is_woff2(fam))
            })
        } else {
            None
        };
        let promoted = arabic.map(|idx| &fallbacks[idx]);
        let rest = fallbacks.iter().enumerate().filter_map(|(i, fam)| (Some(i) != arabic).then_some(fam));
        for &family in explicit.iter().chain(promoted).chain(rest) {
            let Some(font) = self.first_valid_in_family(family) else {
                continue;
            };
            let Some(loaded) = self.ensure_loaded(font) else {
                continue;
            };
            let missing = check(&loaded.face);
            if missing == 0 {
                return Some(font);
            }
            if best.is_none_or(|(_, best_missing)| missing < best_missing) {
                best = Some((font, missing));
            }
        }
        if best.is_some() {
            return best.map(|(idx, _)| idx);
        }
        for font in 0..self.slots.len() {
            let Some(loaded) = self.ensure_loaded(font) else {
                continue;
            };
            let missing = check(&loaded.face);
            if missing == 0 {
                return Some(font);
            }
            if best.is_none_or(|(_, best_missing)| missing < best_missing) {
                best = Some((font, missing));
            }
        }
        best.map(|(idx, _)| idx)
    }

    pub fn shape(
        &mut self,
        text: &str,
        spec: &FontSpec,
        rtl: Option<bool>,
        small_caps: bool,
        spacing: f64,
    ) -> Result<Rc<ShapedText>, String> {
        self.shape_inner(text, spec, rtl, small_caps, spacing, true)
    }

    pub(crate) fn shape_inner(
        &mut self,
        text: &str,
        spec: &FontSpec,
        rtl: Option<bool>,
        small_caps: bool,
        spacing: f64,
        allow_fast_path: bool,
    ) -> Result<Rc<ShapedText>, String> {
        if text.is_empty() {
            return self.shape_uncached(text, spec, rtl, small_caps, spacing, allow_fast_path).map(Rc::new);
        }
        let mut hasher = DefaultHasher::new();
        (text, &spec.families, spec.size.to_bits(), spec.bold, spec.italic, rtl, small_caps, spacing.to_bits(), allow_fast_path)
            .hash(&mut hasher);
        let hash = Hasher::finish(&hasher);
        if let Some(entry) =
            self.shaped.get(&hash).and_then(|list| list.iter().find(|e| e.matches(text, spec, rtl, small_caps, spacing, allow_fast_path)))
        {
            return Ok(Rc::clone(&entry.shaped));
        }
        let shaped = Rc::new(self.shape_uncached(text, spec, rtl, small_caps, spacing, allow_fast_path)?);
        if self.shaped_entries >= SHAPED_ENTRIES || self.shaped_bytes + text.len() > SHAPED_TEXT_BYTES {
            self.shaped.clear();
            self.shaped_entries = 0;
            self.shaped_bytes = 0;
        }
        self.shaped_entries += 1;
        self.shaped_bytes += text.len();
        self.shaped.entry(hash).or_default().push(ShapedEntry {
            text: text.into(),
            families: spec.families.clone(),
            size: spec.size.to_bits(),
            bold: spec.bold,
            italic: spec.italic,
            rtl,
            small_caps,
            spacing: spacing.to_bits(),
            fast: allow_fast_path,
            shaped: Rc::clone(&shaped),
        });
        Ok(shaped)
    }

    fn shape_uncached(
        &mut self,
        text: &str,
        spec: &FontSpec,
        rtl: Option<bool>,
        small_caps: bool,
        spacing: f64,
        allow_fast_path: bool,
    ) -> Result<ShapedText, String> {
        let mut shaped = ShapedText { width: 0., ascent: 0., descent: 0., missing: false, clusters: Vec::new(), glyphs: Vec::new() };
        if text.is_empty() {
            return Ok(shaped);
        }
        let (candidates, explicit_families) = self.candidates(spec);
        let Some(primary_idx) = self.first_valid(&candidates) else {
            return Err("PDF text requires a valid TrueType font in the font pack".into());
        };
        let (ascent, descent, primary_script) = {
            let primary = match &self.slots[primary_idx] {
                FontSlot::Loaded(font) => &font.face,
                _ => unreachable!("first_valid loaded primary_idx"),
            };
            let unit = spec.size / f64::from(primary.units_per_em());
            let ascent = f64::from(primary.ascender()) * unit;
            let descent = f64::from(-i32::from(primary.descender())) * unit;
            let primary_script = if allow_fast_path && !small_caps && rtl != Some(true) { covered_ltr_script(primary, text) } else { None };
            (ascent, descent, primary_script)
        };
        shaped.ascent = ascent;
        shaped.descent = descent;

        if let Some(script) = primary_script {
            self.shape_run(
                text,
                Run { range: 0..text.len(), style: RunStyle { font: primary_idx, script, caps: Caps::Normal } },
                spec.size,
                false,
                spacing,
                &mut shaped,
            );
            return Ok(shaped);
        }

        let bidi = ParagraphBidiInfo::new(text, rtl.map(|rtl| if rtl { Level::rtl() } else { Level::ltr() }));
        let (levels, visual_runs) = bidi.visual_runs(0..text.len());
        for bidi_run in visual_runs {
            let rtl = levels[bidi_run.start].is_rtl();
            let first_strong = text[bidi_run.clone()]
                .chars()
                .map(|ch| ch.script())
                .find(|s| !matches!(s, Script::Common | Script::Inherited | Script::Unknown));
            let preferred_font = text[bidi_run.clone()]
                .graphemes(true)
                .find(|grapheme| grapheme.chars().any(|ch| !matches!(ch.script(), Script::Common | Script::Inherited | Script::Unknown)))
                .and_then(|grapheme| self.choose_font(&candidates, grapheme, false, explicit_families));
            let mut runs = Vec::<Run>::new();
            let mut script = first_strong.unwrap_or(Script::Common);
            for (offset, grapheme) in text[bidi_run.clone()].grapheme_indices(true) {
                let start = bidi_run.start + offset;
                let end = start + grapheme.len();
                let small = small_caps && grapheme.chars().any(char::is_lowercase);
                let is_neutral = grapheme
                    .chars()
                    .all(|ch| is_format_only(ch) || matches!(ch.script(), Script::Common | Script::Inherited | Script::Unknown));
                let font = if !small && is_neutral {
                    preferred_font
                        .filter(|&pref| {
                            self.ensure_loaded(pref).is_some_and(|loaded| {
                                grapheme.chars().all(|ch| is_format_only(ch) || loaded.face.glyph_index(ch).is_some())
                            })
                        })
                        .or_else(|| self.choose_font(&candidates, grapheme, small, explicit_families))
                        .unwrap_or(primary_idx)
                } else {
                    self.choose_font(&candidates, grapheme, small, explicit_families).unwrap_or(primary_idx)
                };
                let caps = if !small {
                    Caps::Normal
                } else if self
                    .ensure_loaded(font)
                    .is_some_and(|loaded| loaded.face.tables().gsub.is_some_and(|table| table.features.find(SMALL_CAPS).is_some()))
                {
                    Caps::Native
                } else {
                    Caps::Synthetic
                };
                if let Some(strong) =
                    grapheme.chars().map(|ch| ch.script()).find(|s| !matches!(s, Script::Common | Script::Inherited | Script::Unknown))
                {
                    script = strong;
                }
                let style = RunStyle { font, script, caps };
                if let Some(previous) = runs.last_mut().filter(|run| run.style == style) {
                    previous.range.end = end;
                } else {
                    runs.push(Run { range: start..end, style });
                }
            }
            if rtl {
                runs.reverse();
            }
            for run in runs {
                self.shape_run(text, run, spec.size, rtl, spacing, &mut shaped);
            }
        }
        Ok(shaped)
    }

    /// Calls `place` with each glyph of `shaped`, for its outline: x to the right and y up from where the text starts.
    pub fn outlines(&self, shaped: &ShapedText, mut place: impl FnMut(&Face<'_>, GlyphId, f64, f64, f64)) {
        for cluster in &shaped.clusters {
            let FontSlot::Loaded(font) = &self.slots[cluster.font] else {
                continue;
            };
            let scale = cluster.size / f64::from(font.face.units_per_em());
            for glyph in &shaped.glyphs[cluster.glyphs.clone()] {
                place(&font.face, glyph.gid, scale, glyph.x, -glyph.y);
            }
        }
    }

    /// Advance widths omit side bearings and marks can sit beyond the line metrics.
    pub fn ink_fits(&self, shaped: &ShapedText, [x, baseline, sx]: [f64; 3], [cx, cy, cw, ch]: [f64; 4]) -> bool {
        shaped.clusters.iter().all(|cluster| {
            let FontSlot::Loaded(font) = &self.slots[cluster.font] else {
                return false;
            };
            // Read the TrueType bounds directly. Tracing each outline here dominates
            // the cost of exporting long sheets with repeated letters and digits.
            let Some(glyf) = font.face.tables().glyf else {
                return false;
            };
            let unit = cluster.size / f64::from(font.face.units_per_em());
            shaped.glyphs[cluster.glyphs.clone()].iter().all(|glyph| {
                let Some(bounds) = glyf.bbox(glyph.gid) else {
                    return false;
                };
                let gx = x + glyph.x * sx;
                let gy = baseline + glyph.y;
                gx + f64::from(bounds.x_min) * unit * sx >= cx
                    && gx + f64::from(bounds.x_max) * unit * sx <= cx + cw
                    && gy - f64::from(bounds.y_max) * unit >= cy
                    && gy - f64::from(bounds.y_min) * unit <= cy + ch
            })
        })
    }

    /// Every glyph of shaped text: where the middle of its cluster is, on the cluster's first one,
    /// then its face, itself, where it goes and its scale.
    #[allow(clippy::type_complexity)]
    pub fn outline(&self, shaped: &ShapedText, each: &mut dyn FnMut(Option<f64>, &rustybuzz::Face<'_>, GlyphId, [f64; 2], f64)) {
        for cluster in &shaped.clusters {
            let FontSlot::Loaded(font) = &self.slots[cluster.font] else { continue };
            let glyphs = &shaped.glyphs[cluster.glyphs.clone()];
            let start = glyphs.iter().map(|g| g.x).fold(f64::MAX, f64::min);
            let end = glyphs.iter().map(|g| g.x + g.nominal_advance).fold(f64::MIN, f64::max);
            for (i, g) in glyphs.iter().enumerate() {
                let middle = (i == 0).then_some((start + end) / 2.0);
                each(middle, &font.face, g.gid, [g.x, g.y], cluster.size / f64::from(font.face.units_per_em()));
            }
        }
    }

    fn shape_run(&mut self, text: &str, run: Run, size: f64, rtl: bool, spacing: f64, shaped: &mut ShapedText) {
        let FontSlot::Loaded(font) = &mut self.slots[run.style.font] else {
            unreachable!("shape_run called for unloaded font slot");
        };
        let size = if run.style.caps == Caps::Synthetic { size * 0.78 } else { size };
        let unit = size / f64::from(font.face.units_per_em());
        let input = &text[run.range.clone()];
        let mut buffer = UnicodeBuffer::new();
        for (start, grapheme) in input.grapheme_indices(true) {
            for ch in grapheme.chars() {
                if run.style.caps == Caps::Synthetic {
                    for upper in ch.to_uppercase() {
                        buffer.add(upper, start as u32);
                    }
                } else {
                    buffer.add(ch, start as u32);
                }
            }
        }
        buffer.set_direction(if rtl { Direction::RightToLeft } else { Direction::LeftToRight });
        if let Ok(script) = run.style.script.short_name().parse() {
            buffer.set_script(script);
        }
        buffer.set_flags(rustybuzz::BufferFlags::REMOVE_DEFAULT_IGNORABLES);
        buffer.guess_segment_properties();
        let native_caps = run.style.caps == Caps::Native;
        let small_caps = [Feature::new(SMALL_CAPS, 1, ..)];
        let features = if native_caps { &small_caps[..] } else { &[] };
        let (direction, script) = (buffer.direction(), buffer.script());
        // An unknown script or a language isn't part of the plan's key: shape those with a new plan.
        let result = if script == rustybuzz::script::UNKNOWN || buffer.language().is_some() {
            rustybuzz::shape(&font.face, features, buffer)
        } else {
            let plan = self
                .plans
                .entry((run.style.font, direction, script, native_caps))
                .or_insert_with(|| ShapePlan::new(&font.face, direction, Some(script), None, features));
            rustybuzz::shape_with_plan(&font.face, plan, buffer)
        };
        let infos = result.glyph_infos();
        let ShapedText { width: cursor, clusters, glyphs, missing, .. } = shaped;
        clusters.reserve(infos.len());
        glyphs.reserve(infos.len());
        let positions = result.glyph_positions();
        let mut boundaries: Vec<usize> = infos.iter().map(|info| info.cluster as usize).collect();
        boundaries.sort_unstable();
        boundaries.dedup();
        boundaries.push(input.len());

        let mut start = 0;
        while start < infos.len() {
            let cluster = infos[start].cluster;
            let end = start + infos[start..].partition_point(|info| info.cluster == cluster);
            let from = cluster as usize;
            let to = boundaries[boundaries.partition_point(|&offset| offset <= from)];
            let original = &input[if from == boundaries[0] { 0 } else { from }..to];
            let mut actual = end - start > 1 || original.chars().count() > 1 || run.style.caps == Caps::Synthetic;
            let glyph_start = glyphs.len();
            // Attach the Unicode to the advancing glyph rather than a zero-width mark.
            // Keep all shaped coordinates, and show the base first within the cluster.
            let base = positions[start..end].iter().position(|pos| pos.x_advance != 0).unwrap_or(0);
            for (index, (info, pos)) in infos[start..end].iter().zip(&positions[start..end]).enumerate() {
                let mut gid = info.glyph_id as u16;
                let mut advance = pos.x_advance;
                if gid == 0 {
                    if let Some(replacement) = font.face.glyph_index('\u{fffd}').or_else(|| font.face.glyph_index('?')) {
                        gid = replacement.0;
                        advance = i32::from(font.face.glyph_hor_advance(replacement).unwrap_or(0));
                    }
                    actual = true;
                    *missing = true;
                }
                let nominal = f64::from(font.face.glyph_hor_advance(GlyphId(gid)).unwrap_or(0)) * unit;
                let cid = font.remapper.remap(gid);
                let mapping = if index == base { original } else { "\u{200b}" };
                let encoding = font.map_unicode(cid, mapping);
                let adv = f64::from(advance) * unit;
                glyphs.push(Glyph {
                    gid: GlyphId(gid),
                    encoding,
                    cid,
                    x: *cursor + f64::from(pos.x_offset) * unit,
                    y: -f64::from(pos.y_offset) * unit,
                    nominal_advance: nominal,
                });
                *cursor += adv;
            }
            glyphs[glyph_start..=glyph_start + base].rotate_right(1);
            *cursor += original.chars().filter(|&ch| ch == ' ').count() as f64 * spacing;
            clusters.push(Cluster {
                font: run.style.font,
                size,
                glyphs: glyph_start..glyphs.len(),
                actual_text: actual.then(|| original.to_owned()),
            });
            start = end;
        }
    }

    /// The letters of `text` that no font here has a glyph for, once each.
    pub fn uncovered(&mut self, text: &str) -> Vec<char> {
        let mut out = Vec::new();
        for ch in text.chars().filter(|&ch| is_drawn(ch)) {
            if !out.contains(&ch)
                && !(0..self.slots.len()).any(|idx| self.ensure_loaded(idx).is_some_and(|f| f.face.glyph_index(ch).is_some()))
            {
                out.push(ch);
            }
        }
        out
    }

    pub fn used(&self) -> impl Iterator<Item = (usize, usize)> + '_ {
        self.slots.iter().enumerate().filter_map(|(id, slot)| match slot {
            FontSlot::Loaded(font) if !font.unicode[0].is_empty() => Some((id, font.unicode.len())),
            _ => None,
        })
    }

    pub fn embed(&self, pdf: &mut Pdf, next: &mut Ref) -> Result<BTreeMap<FontId, Ref>, String> {
        let mut refs = BTreeMap::new();
        for (index, _) in self.used() {
            let FontSlot::Loaded(font) = &self.slots[index] else {
                unreachable!("used() only yields loaded font slots");
            };
            let cid = next.bump();
            let descriptor = next.bump();
            let file = next.bump();
            let subset =
                subsetter::subset(font.bytes, 0, &font.remapper).map_err(|e| format!("Could not subset {}: {e}", font.postscript_name))?;
            let mut hash = DefaultHasher::new();
            subset.hash(&mut hash);
            let mut tag = [b'A'; 6];
            let mut i = Hasher::finish(&hash);
            for letter in &mut tag {
                *letter += (i % 26) as u8;
                i /= 26;
            }
            let mut name = tag.to_vec();
            name.push(b'+');
            name.extend(font.postscript_name.bytes());
            let name = Name(&name);

            let subset_face = Face::parse(&subset, 0).map_err(|e| e.to_string())?;
            let units = 1000. / f32::from(subset_face.units_per_em());
            // CFF outlines, as Noto Sans CJK has them, go in as the bare table.
            let cff = subset_face.raw_face().table(Tag::from_bytes(b"CFF "));
            if let Some(cff) = cff {
                pdf.stream(file, &flate(cff)?).filter(Filter::FlateDecode).pair(Name(b"Subtype"), Name(b"CIDFontType0C"));
            } else {
                let subset_data = flate(&subset)?;
                pdf.stream(file, &subset_data).filter(Filter::FlateDecode).pair(Name(b"Length1"), subset.len() as i32);
            }

            let info = SystemInfo { registry: Str(b"Adobe"), ordering: Str(b"Identity"), supplement: 0 };
            for (encoding, map) in font.unicode.iter().enumerate() {
                let font_ref = next.bump();
                let to_unicode = next.bump();
                refs.insert(FontId { face: index, encoding }, font_ref);
                let mut cmap = UnicodeCmap::new(Name(b"Adobe-Identity-UCS"), info);
                for (&gid, text) in map {
                    cmap.pair_with_multiple(gid, text.chars());
                }
                let cmap = flate(&cmap.finish())?;
                pdf.stream(to_unicode, &cmap).filter(Filter::FlateDecode);
                pdf.type0_font(font_ref)
                    .base_font(name)
                    .encoding_predefined(Name(b"Identity-H"))
                    .descendant_font(cid)
                    .to_unicode(to_unicode);
            }
            let mut descendant = pdf.cid_font(cid);
            descendant
                .subtype(if cff.is_some() { CidFontType::Type0 } else { CidFontType::Type2 })
                .base_font(name)
                .system_info(info)
                .font_descriptor(descriptor)
                .default_width(1000.);
            if cff.is_none() {
                descendant.cid_to_gid_map_predefined(Name(b"Identity"));
            }
            descendant.widths().consecutive(
                0,
                (0..subset_face.number_of_glyphs()).map(|gid| f32::from(subset_face.glyph_hor_advance(GlyphId(gid)).unwrap_or(0)) * units),
            );
            descendant.finish();

            let mut flags = FontFlags::SYMBOLIC;
            flags.set(FontFlags::FIXED_PITCH, font.face.is_monospaced());
            flags.set(FontFlags::ITALIC, font.face.is_italic());
            let bb = font.face.global_bounding_box();
            let mut about = pdf.font_descriptor(descriptor);
            about
                .name(name)
                .flags(flags)
                .bbox(Rect::new(
                    f32::from(bb.x_min) * units,
                    f32::from(bb.y_min) * units,
                    f32::from(bb.x_max) * units,
                    f32::from(bb.y_max) * units,
                ))
                .italic_angle(font.face.italic_angle())
                .ascent(f32::from(font.face.ascender()) * units)
                .descent(f32::from(font.face.descender()) * units)
                .cap_height(f32::from(font.face.capital_height().unwrap_or(font.face.ascender())) * units)
                .stem_v(if font.face.is_bold() { 120. } else { 80. });
            if cff.is_some() {
                about.font_file3(file);
            } else {
                about.font_file2(file);
            }
        }
        Ok(refs)
    }
}

/// Whether the font's licence lets a PDF hold a subset of its outlines (the OS/2 table's fsType).
/// A font that says no is passed over for the next font in the list, as a missing one is.
fn embedding_allowed(face: &ttf_parser::Face<'_>) -> bool {
    // permissions() is None for flags the specification doesn't allow together, such as Restricted
    // with Preview and Print in a version 3 table: those count as a refusal.
    face.tables().os2.is_none_or(|os2| {
        os2.permissions().is_some_and(|p| p != ttf_parser::Permissions::Restricted)
            && os2.is_subsetting_allowed()
            && os2.is_outline_embedding_allowed()
    })
}

impl Font<'_> {
    // Distinct strings (or Arabic dots shared by several letters) can shape to
    // the same glyph. Give them separate CMaps over the same embedded subset.
    fn map_unicode(&mut self, gid: u16, text: &str) -> usize {
        let encoding = self.unicode.iter().position(|map| map.get(&gid).is_none_or(|value| value == text)).unwrap_or_else(|| {
            self.unicode.push(BTreeMap::new());
            self.unicode.len() - 1
        });
        self.unicode[encoding].entry(gid).or_insert_with(|| text.to_owned());
        encoding
    }
}

// Default-ignorable controls affect shaping or bidi, but do not need a cmap entry.
pub(crate) fn is_format_only(ch: char) -> bool {
    matches!(ch, '\u{00ad}' | '\u{061c}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2060}'..='\u{206f}' | '\u{fe00}'..='\u{fe0f}' | '\u{e0100}'..='\u{e01ef}')
}

enum TjItem {
    Bytes(Vec<u8>),
    Adjust(f32),
}

struct TextBatch {
    key: (FontId, f64),
    y: f64,
    pen_x: f64,
    items: Vec<TjItem>,
}

fn flush_batch(
    content: &mut Content,
    batch: Option<TextBatch>,
    sy: f64,
    active_font: &mut Option<(FontId, f64)>,
    names: &BTreeMap<usize, String>,
) {
    let Some(batch) = batch else {
        return;
    };
    if *active_font != Some(batch.key) {
        content.set_font(Name(batch.key.0.resource_name(names).as_bytes()), batch.key.1 as f32);
        *active_font = Some(batch.key);
    }
    let _ = sy;
    if batch.items.len() == 1 {
        if let TjItem::Bytes(bytes) = &batch.items[0] {
            content.show(Str(bytes));
            return;
        }
    }
    let mut positioned = content.show_positioned();
    let mut items = positioned.items();
    for item in &batch.items {
        match item {
            TjItem::Bytes(bytes) => {
                items.show(Str(bytes));
            }
            TjItem::Adjust(adj) => {
                items.adjust(*adj);
            }
        }
    }
}

impl ShapedText {
    pub fn write(&self, content: &mut Content, names: &BTreeMap<usize, String>, at: [f64; 2], scale: [f64; 2]) {
        self.write_spaced(content, names, at, scale, 0.);
    }

    /// How much wider the text is with `letter` more space after each character.
    pub fn spacing_width(&self, letter: f64) -> f64 {
        letter * self.clusters.len() as f64
    }

    /// [`ShapedText::write`] with `letter` more space after each character.
    pub fn write_spaced(
        &self,
        content: &mut Content,
        names: &BTreeMap<usize, String>,
        [x, baseline]: [f64; 2],
        [sx, sy]: [f64; 2],
        letter: f64,
    ) {
        let sx = if sx.is_finite() { sx.clamp(1e-6, 1e6) } else { 1. };
        let sy = if sy.is_finite() { sy.clamp(1e-6, 1e6) } else { 1. };
        content.set_horizontal_scaling((100. * sx) as f32);
        let mut active_font = None;
        let mut batch: Option<TextBatch> = None;
        for (i, cluster) in self.clusters.iter().enumerate() {
            let x = x + letter * i as f64 * sx;
            if let Some(actual) = cluster.actual_text.as_deref() {
                flush_batch(content, batch.take(), sy, &mut active_font, names);
                begin_actual_text(content, actual);
                for glyph in &self.glyphs[cluster.glyphs.clone()] {
                    let id = FontId { face: cluster.font, encoding: glyph.encoding };
                    let key = (id, cluster.size);
                    if active_font != Some(key) {
                        content.set_font(Name(id.resource_name(names).as_bytes()), cluster.size as f32);
                        active_font = Some(key);
                    }
                    let (gx, gy) = ((x + glyph.x * sx) as f32, (baseline + glyph.y * sy) as f32);
                    if gx.is_finite() && gy.is_finite() {
                        content.set_text_matrix([1., 0., 0., -(sy as f32), gx, gy]);
                        content.show(Str(&glyph.cid.to_be_bytes()));
                    }
                }
                content.end_marked_content();
                continue;
            }
            for glyph in &self.glyphs[cluster.glyphs.clone()] {
                let id = FontId { face: cluster.font, encoding: glyph.encoding };
                let key = (id, cluster.size);
                let gx = x + glyph.x * sx;
                let gy = baseline + glyph.y * sy;
                if !(gx as f32).is_finite() || !(gy as f32).is_finite() {
                    continue;
                }
                let can_extend = batch.as_ref().is_some_and(|b| {
                    b.key == key && (gy - b.y).abs() < 1e-3 && (gx - b.pen_x) > -0.5 * cluster.size && (gx - b.pen_x) < 3.0 * cluster.size
                });
                if can_extend {
                    let b = batch.as_mut().unwrap();
                    let scale = cluster.size * sx;
                    let dx = gx - b.pen_x;
                    let adj = if scale.abs() > f64::EPSILON { (-dx / scale * 1000.0) as f32 } else { 0. };
                    let mut extra = 0.;
                    if adj.is_finite() && adj.abs() >= 0.5 {
                        b.items.push(TjItem::Adjust(adj));
                        extra = -(f64::from(adj) / 1000.0) * scale;
                    }
                    if let Some(TjItem::Bytes(bytes)) = b.items.last_mut() {
                        bytes.extend_from_slice(&glyph.cid.to_be_bytes());
                    } else {
                        b.items.push(TjItem::Bytes(glyph.cid.to_be_bytes().to_vec()));
                    }
                    b.pen_x += extra + glyph.nominal_advance * sx;
                } else {
                    flush_batch(content, batch.take(), sy, &mut active_font, names);
                    if active_font != Some(key) {
                        content.set_font(Name(id.resource_name(names).as_bytes()), cluster.size as f32);
                        active_font = Some(key);
                    }
                    content.set_text_matrix([1., 0., 0., -(sy as f32), gx as f32, gy as f32]);
                    batch = Some(TextBatch {
                        key,
                        y: gy,
                        pen_x: gx + glyph.nominal_advance * sx,
                        items: vec![TjItem::Bytes(glyph.cid.to_be_bytes().to_vec())],
                    });
                }
            }
        }
        flush_batch(content, batch, sy, &mut active_font, names);
    }
}

#[derive(Debug, PartialEq)]
pub struct ShapedGlyphSnapshot {
    pub encoding: usize,
    pub cid: u16,
    pub x_bits: u64,
    pub y_bits: u64,
    pub nominal_advance_bits: u64,
}

#[derive(Debug, PartialEq)]
pub struct ShapedClusterSnapshot {
    pub font: usize,
    pub size_bits: u64,
    pub actual_text: Option<String>,
    pub glyphs: Vec<ShapedGlyphSnapshot>,
}

#[derive(Debug, PartialEq)]
pub struct ShapedSnapshot {
    pub width: f64,
    pub ascent: f64,
    pub descent: f64,
    pub clusters: Vec<ShapedClusterSnapshot>,
}

impl ShapedText {
    pub(crate) fn snapshot(&self) -> ShapedSnapshot {
        ShapedSnapshot {
            width: self.width,
            ascent: self.ascent,
            descent: self.descent,
            clusters: self
                .clusters
                .iter()
                .map(|c| ShapedClusterSnapshot {
                    font: c.font,
                    size_bits: c.size.to_bits(),
                    actual_text: c.actual_text.clone(),
                    glyphs: self.glyphs[c.glyphs.clone()]
                        .iter()
                        .map(|g| ShapedGlyphSnapshot {
                            encoding: g.encoding,
                            cid: g.cid,
                            x_bits: g.x.to_bits(),
                            y_bits: g.y.to_bits(),
                            nominal_advance_bits: g.nominal_advance.to_bits(),
                        })
                        .collect(),
                })
                .collect(),
        }
    }
}

fn begin_actual_text(content: &mut Content, text: &str) {
    let bytes: Vec<_> = [0xfe, 0xff].into_iter().chain(text.encode_utf16().flat_map(u16::to_be_bytes)).collect();
    content.begin_marked_content_with_properties(Name(b"Span")).properties().pair(Name(b"ActualText"), Str(&bytes));
}

#[cfg(test)]
mod tests {
    use super::*;

    fn blobs() -> HashMap<String, Vec<u8>> {
        macro_rules! font {
            ($file:literal) => {
                include_bytes!(concat!("../../../src/engine/fonts/", $file)).to_vec()
            };
        }
        HashMap::from([
            ("carlito:regular".into(), font!("Carlito-Regular.woff2")),
            ("carlito:bold-italic".into(), font!("Carlito-BoldItalic.woff2")),
            ("liberation-sans:regular".into(), font!("LiberationSans-Regular.woff2")),
            ("noto-arabic:regular".into(), font!("pdf/NotoSansArabic-Regular.woff2")),
            ("noto-sans:regular".into(), font!("pdf/NotoSans-Regular.woff2")),
        ])
    }

    /// The TrueType inside a bundled WOFF2 font, as an installed font would be.
    fn ttf(woff2: &[u8]) -> Vec<u8> {
        wuff::decompress_woff2(woff2).unwrap()
    }

    /// The pack key of the font that drew the first letter of `text` in `css`.
    fn drawn_with(blobs: &HashMap<String, Vec<u8>>, css: &str, text: &str) -> String {
        let store = FontStore::new(blobs);
        let mut fonts = Fonts::new(&store);
        let shaped = fonts.shape(text, &FontSpec::parse(css), None, false, 0.).unwrap();
        store.blobs[shaped.clusters[0].font].key.to_string()
    }

    fn with_fs_type(mut font: Vec<u8>, fs_type: u16) -> Vec<u8> {
        let raw = ttf_parser::RawFace::parse(&font, 0).unwrap();
        let os2 = raw.table_records.into_iter().find(|r| &r.tag.to_bytes() == b"OS/2").unwrap().offset as usize;
        font[os2 + 8..os2 + 10].copy_from_slice(&fs_type.to_be_bytes());
        font
    }

    const TIMES: &str = "16px \"Times New Roman\", \"Liberation Serif\", serif";

    /// The document's own font, when the computer has it and sent it, comes before the bundled
    /// font with its metrics. Without it the bundled font draws.
    #[test]
    fn installed_font_comes_before_its_bundled_stand_in() {
        let serif = include_bytes!("../../../src/engine/fonts/LiberationSerif-Regular.woff2").to_vec();
        let installed = ttf(include_bytes!("../../../src/engine/fonts/Caladea-Regular.woff2"));
        let mut blobs = HashMap::from([("liberation-serif:regular".to_string(), serif)]);
        assert_eq!(drawn_with(&blobs, TIMES, "Essay"), "liberation-serif:regular");
        blobs.insert("system/times new roman:regular".into(), installed.clone());
        assert_eq!(drawn_with(&blobs, TIMES, "Essay"), "system/times new roman:regular");
        // A bold run takes the installed regular face over the bundled family, as the page does.
        assert_eq!(drawn_with(&blobs, &format!("bold {TIMES}"), "Essay"), "system/times new roman:regular");
        // Bundled and generic names never look for an installed font.
        let mut keys = Vec::new();
        push_family_keys("\"Carlito\"", &mut keys);
        push_family_keys(" sans-serif", &mut keys);
        push_family_keys("Calibri Light", &mut keys);
        push_family_keys("Arial Narrow", &mut keys);
        push_family_keys("Writan Sans Narrow", &mut keys);
        // The Noto fonts are bundled for PDFs only, so the page draws an installed Noto Sans.
        push_family_keys("Noto Sans", &mut keys);
        assert_eq!(
            keys,
            [
                "carlito",
                "liberation-sans",
                "system/calibri light",
                "calibri-light",
                "system/arial narrow",
                "writan-sans-narrow",
                "writan-sans-narrow",
                "system/noto sans",
                "noto-sans"
            ]
        );
    }

    /// A font whose licence forbids embedding, or embedding a subset, is passed over for the
    /// bundled font.
    #[test]
    fn fonts_that_forbid_embedding_are_passed_over() {
        let serif = include_bytes!("../../../src/engine/fonts/LiberationSerif-Regular.woff2").to_vec();
        let installed = ttf(include_bytes!("../../../src/engine/fonts/Caladea-Regular.woff2"));
        for (fs_type, allowed) in
            [(0x0000, true), (0x0008, true), (0x0004, true), (0x0002, false), (0x0006, false), (0x0108, false), (0x0208, false)]
        {
            let blobs = HashMap::from([
                ("liberation-serif:regular".to_string(), serif.clone()),
                ("system/times new roman:regular".to_string(), with_fs_type(installed.clone(), fs_type)),
            ]);
            let expected = if allowed { "system/times new roman:regular" } else { "liberation-serif:regular" };
            assert_eq!(drawn_with(&blobs, TIMES, "Essay"), expected, "fsType {fs_type:#06x}");
        }
    }

    const TEXTS: [&str; 9] =
        ["Hello, world", "office", "مرحبا بالعالم", "abc مرحبا 123", "Ǆemal ﬁne", "x", "Hello, world", "Ελληνικά", "مرحبا"];

    /// Shaping text again, from the memo, gives what shaping it afresh gives, in any order.
    #[test]
    fn remembered_shapes_match_fresh_ones() {
        let blobs = blobs();
        let store_a = FontStore::new(&blobs);
        let store_b = FontStore::new(&blobs);
        let mut cached = Fonts::new(&store_a);
        let mut fresh = Fonts::new(&store_b);
        let specs =
            [FontSpec::parse("16px Calibri"), FontSpec::parse("bold italic 11pt Carlito, sans-serif"), FontSpec::parse("20px Arial")];
        for round in 0..3 {
            for (i, text) in TEXTS.iter().enumerate() {
                let spec = &specs[(i + round) % specs.len()];
                for (rtl, small_caps, spacing) in [(None, false, 0.), (Some(true), false, 1.5), (Some(false), true, 0.)] {
                    let a = cached.shape(text, spec, rtl, small_caps, spacing).unwrap().snapshot();
                    let b = fresh.shape_uncached(text, spec, rtl, small_caps, spacing, true).unwrap().snapshot();
                    assert_eq!(a, b, "{text:?} round {round}");
                }
            }
        }
        assert!(cached.shaped_entries > 0);
        // The fonts end up with the same glyphs and Unicode maps, so they embed the same.
        assert_eq!(cached.used().collect::<Vec<_>>(), fresh.used().collect::<Vec<_>>());
        for (a, b) in cached.slots.iter().zip(&fresh.slots) {
            match (a, b) {
                (FontSlot::Loaded(a), FontSlot::Loaded(b)) => assert_eq!(a.unicode, b.unicode),
                (FontSlot::Unloaded, FontSlot::Unloaded) | (FontSlot::Invalid, FontSlot::Invalid) => {}
                _ => panic!("mismatched font slot states"),
            }
        }
    }

    /// A plan made for one text shapes another of the same font, direction and script as a new
    /// plan would.
    #[test]
    fn shared_plans_shape_like_new_ones() {
        let blobs = blobs();
        let store = FontStore::new(&blobs);
        let mut fonts = Fonts::new(&store);
        let buffer = |text: &str, rtl: bool| {
            let mut buffer = UnicodeBuffer::new();
            buffer.push_str(text);
            buffer.set_direction(if rtl { Direction::RightToLeft } else { Direction::LeftToRight });
            buffer.set_flags(rustybuzz::BufferFlags::REMOVE_DEFAULT_IGNORABLES);
            buffer.guess_segment_properties();
            buffer
        };
        let smcp = [Feature::new(SMALL_CAPS, 1, ..)];
        for idx in 0..fonts.len() {
            let font = fonts.ensure_loaded(idx).expect("bundled WOFF2 font must load");
            for (first, second, rtl) in [("office", "ﬁnal affix", false), ("مرحبا", "بالعالم ١٢٣", true), ("Hello", "Ελληνικά", false)]
            {
                for features in [&[][..], &smcp[..]] {
                    let probe = buffer(first, rtl);
                    let plan = ShapePlan::new(&font.face, probe.direction(), Some(probe.script()), None, features);
                    let other = buffer(second, rtl);
                    if other.script() != probe.script() {
                        continue;
                    }
                    let planned = rustybuzz::shape_with_plan(&font.face, &plan, other);
                    let direct = rustybuzz::shape(&font.face, features, buffer(second, rtl));
                    let infos = |g: &rustybuzz::GlyphBuffer| g.glyph_infos().iter().map(|i| (i.glyph_id, i.cluster)).collect::<Vec<_>>();
                    let positions = |g: &rustybuzz::GlyphBuffer| {
                        g.glyph_positions().iter().map(|p| (p.x_advance, p.y_advance, p.x_offset, p.y_offset)).collect::<Vec<_>>()
                    };
                    assert_eq!(infos(&planned), infos(&direct), "{second:?}");
                    assert_eq!(positions(&planned), positions(&direct), "{second:?}");
                }
            }
        }
    }

    #[test]
    fn woff2_decoding_is_lazy_and_raw_ttf_passes_through() {
        let blobs = blobs();
        let store = FontStore::new(&blobs);
        let mut fonts = Fonts::new(&store);
        let spec = FontSpec::parse("16px Calibri");
        let shaped_woff2 = fonts.shape("Hello, world", &spec, None, false, 0.).unwrap().snapshot();
        let decoded_count = store.blobs.iter().filter(|b| b.decoded.get().is_some()).count();
        assert_eq!(decoded_count, 1, "only the primary font should be decoded for ASCII text");

        // Passing raw TrueType bytes skips WOFF2 decompression and shapes identically.
        let raw_ttf = wuff::decompress_woff2(&blobs["carlito:regular"]).unwrap();
        let mut raw_map = blobs.clone();
        raw_map.insert("carlito:regular".to_string(), raw_ttf);
        let raw_store = FontStore::new(&raw_map);
        let mut raw_fonts = Fonts::new(&raw_store);
        let shaped_ttf = raw_fonts.shape("Hello, world", &spec, None, false, 0.).unwrap().snapshot();
        assert_eq!(raw_store.blobs.iter().filter(|b| b.decoded.get().is_some()).count(), 0);
        assert_eq!(shaped_woff2, shaped_ttf);
    }

    #[test]
    fn woff2_fonts_decode_once_across_stores() {
        let blobs = blobs();
        let spec = FontSpec::parse("16px Calibri");
        let first_store = FontStore::new(&blobs);
        let mut first = Fonts::new(&first_store);
        let shaped_first = first.shape("Hello again", &spec, None, false, 0.).unwrap().snapshot();
        let second_store = FontStore::new(&blobs);
        let mut second = Fonts::new(&second_store);
        let shaped_second = second.shape("Hello again", &spec, None, false, 0.).unwrap().snapshot();
        assert_eq!(shaped_first, shaped_second);
        let at = first_store.blobs.iter().position(|b| b.key == "carlito:regular").unwrap();
        let a = first_store.blobs[at].decoded.get().unwrap().as_ref().unwrap();
        let b = second_store.blobs[at].decoded.get().unwrap().as_ref().unwrap();
        assert!(Rc::ptr_eq(a, b), "the second store should reuse the first store's decoded font");
    }

    #[test]
    fn all_bundled_woff2_fonts_decode_and_subset() {
        let dir = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src/engine/fonts");
        let mut files = Vec::new();
        for sub in ["", "pdf"] {
            for entry in std::fs::read_dir(dir.join(sub)).unwrap() {
                let path = entry.unwrap().path();
                if path.extension().and_then(|e| e.to_str()) == Some("woff2") {
                    files.push(path);
                }
            }
        }
        assert_eq!(files.len(), 28, "expected 28 bundled WOFF2 font files");
        for path in files {
            let woff2 = std::fs::read(&path).unwrap();
            assert!(woff2.starts_with(WOFF2_SIGNATURE), "{} missing wOF2 header", path.display());
            let map = HashMap::from([("test:regular".to_string(), woff2)]);
            let store = FontStore::new(&map);
            let mut fonts = Fonts::new(&store);
            let font = fonts.ensure_loaded(0).unwrap_or_else(|| panic!("failed to load {}", path.display()));
            let mut remapper = GlyphRemapper::new();
            remapper.remap(0);
            if let Some(gid) = font.face.glyph_index('A').or_else(|| font.face.glyph_index(' ')) {
                remapper.remap(gid.0);
            }
            let subset = subsetter::subset(font.bytes, 0, &remapper).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
            assert!(Face::parse(&subset, 0).is_ok(), "{} subset invalid", path.display());
        }
    }

    /// The page exporter draws text itself, from the system's fonts, when it has a character outside
    /// `RASTER_TEXT_RE`'s list. One listed that no bundled font has would print as "?".
    #[test]
    fn the_exporter_lists_only_characters_the_bundled_fonts_have() {
        let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../src");
        let source = std::fs::read_to_string(root.join("lib/pdf/exporter.ts")).unwrap();
        let list = source.split_once("const RASTER_TEXT_RE =").unwrap().1.split_once("[^").unwrap().1.split_once("]/u").unwrap().0;
        let code = |s: &str| u32::from_str_radix(s.trim_matches(['{', '}']), 16).unwrap();
        // Each range, and each lone character: \u2500, \u25A0-\u25A1, \u{1D400}-\u{1D7FF}.
        let mut ranges: Vec<(u32, u32)> = Vec::new();
        let mut through = false;
        for part in list.split("\\u").skip(1) {
            let last = code(part.trim_end_matches('-'));
            match ranges.last_mut() {
                Some(range) if through => range.1 = last,
                _ => ranges.push((last, last)),
            }
            through = part.ends_with('-');
        }
        assert!(ranges.len() > 20 && ranges.contains(&(0, 0x52f)), "{ranges:x?}");

        let fonts = ["LiberationSans-Regular", "pdf/NotoSans-Regular", "pdf/NotoSansArabic-Regular", "pdf/NotoSansMath-Regular"]
            .map(|name| ("test:regular".to_string(), std::fs::read(root.join(format!("engine/fonts/{name}.woff2"))).unwrap()))
            .map(|font| HashMap::from([font]));
        let stores = fonts.each_ref().map(FontStore::new);
        let mut fonts = stores.each_ref().map(Fonts::new);
        // Symbols and punctuation: the blocks with characters documents use and fonts often lack.
        let missing: Vec<char> = ranges
            .iter()
            .flat_map(|&(from, to)| from.max(0x2010)..=to.min(0x2bff))
            .filter_map(char::from_u32)
            .filter(|ch| !is_format_only(*ch) && !matches!(ch.script(), Script::Unknown | Script::Inherited))
            .filter(|ch| !fonts.iter_mut().any(|f| f.ensure_loaded(0).unwrap().face.glyph_index(*ch).is_some()))
            .collect();
        assert!(missing.is_empty(), "no bundled font has {missing:?}");
    }

    #[test]
    fn arabic_fallback_skips_decoding_unrelated_liberation_sans() {
        let blobs = blobs();
        let store = FontStore::new(&blobs);
        let mut fonts = Fonts::new(&store);
        let shaped = fonts.shape("مرحبا", &FontSpec::parse("16px Calibri"), Some(true), false, 0.).unwrap();
        assert!(shaped.width > 0.);
        let lib_blob = store.blobs.iter().find(|b| b.key == "liberation-sans:regular").unwrap();
        assert!(lib_blob.decoded.get().is_none(), "Liberation Sans should not be decoded for Arabic fallback");
    }

    #[test]
    fn corrupt_bold_variant_falls_back_to_same_family_regular() {
        let blobs = HashMap::from([
            ("carlito:bold".to_string(), b"wOF2corrupt-bold".to_vec()),
            ("carlito:regular".to_string(), include_bytes!("../../../src/engine/fonts/Carlito-Regular.woff2").to_vec()),
            ("liberation-sans:regular".to_string(), include_bytes!("../../../src/engine/fonts/LiberationSans-Regular.woff2").to_vec()),
        ]);
        let store = FontStore::new(&blobs);
        let mut fonts = Fonts::new(&store);
        let shaped = fonts.shape("Hello", &FontSpec::parse("bold 16px Calibri"), None, false, 0.).unwrap();
        let carlito_regular = store.blobs.iter().position(|b| b.key == "carlito:regular").unwrap();
        let lib_regular = store.blobs.iter().find(|b| b.key == "liberation-sans:regular").unwrap();
        assert_eq!(shaped.clusters[0].font, carlito_regular);
        assert!(lib_regular.decoded.get().is_none());
    }

    #[test]
    fn corrupt_woff2_falls_back_or_errors_cleanly() {
        let mut blobs = HashMap::from([
            ("carlito:regular".to_string(), b"wOF2corrupt-data".to_vec()),
            ("liberation-sans:regular".to_string(), include_bytes!("../../../src/engine/fonts/LiberationSans-Regular.woff2").to_vec()),
        ]);
        let store = FontStore::new(&blobs);
        let mut fonts = Fonts::new(&store);
        let shaped = fonts.shape("Hello", &FontSpec::parse("16px Calibri"), None, false, 0.).unwrap();
        assert!(shaped.width > 0.);

        blobs.remove("liberation-sans:regular");
        let bad_store = FontStore::new(&blobs);
        let mut bad_fonts = Fonts::new(&bad_store);
        assert!(bad_fonts.shape("Hello", &FontSpec::parse("16px Calibri"), None, false, 0.).is_err());
    }
}
