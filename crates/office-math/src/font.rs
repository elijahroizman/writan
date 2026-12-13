//! The math font: an OpenType font with a MATH table (Writan ships Latin Modern Math). Its
//! constants place scripts, fractions and radicals, its variants and assemblies stretch fences
//! and accents, and its outlines are what's drawn, so the screen and a PDF show the same shapes.

use std::sync::{Mutex, MutexGuard, OnceLock};

use ttf_parser::{math, Face, GlyphId};

/// Packed outline opcodes stored in [`GlyphCache::ops`].
pub(crate) const OP_MOVE: u8 = 0;
pub(crate) const OP_LINE: u8 = 1;
pub(crate) const OP_QUAD: u8 = 2;
pub(crate) const OP_CUBIC: u8 = 3;
pub(crate) const OP_CLOSE: u8 = 4;

const EMPTY_SLOT: u16 = u16::MAX;

/// A glyph's cached metrics and slice bounds inside [`GlyphCache::ops`] / [`GlyphCache::coords`].
#[derive(Copy, Clone, Debug, Default)]
pub(crate) struct GlyphSlot {
    pub advance: f32,
    pub italic: f32,
    /// `f32::NAN` when the font has no top-accent attachment point for this glyph.
    pub top_accent: f32,
    pub x_min: i16,
    pub y_min: i16,
    pub x_max: i16,
    pub y_max: i16,
    pub ops_start: u32,
    pub ops_len: u16,
    pub coords_start: u32,
    pub extended: bool,
}

impl GlyphSlot {
    #[inline]
    pub fn top_accent(&self) -> Option<f64> {
        (!self.top_accent.is_nan()).then_some(self.top_accent as f64)
    }

    #[inline]
    pub fn has_ink(&self) -> bool {
        self.x_max > self.x_min
    }
}

/// One piece of a stretched glyph, `offset` font units from the start along the stretch.
#[derive(Copy, Clone, Debug)]
pub struct Piece {
    pub gid: u16,
    pub offset: f64,
}

/// The MATH table's layout constants, in font units (percentages as fractions).
#[derive(Clone, Debug, Default)]
pub struct Constants {
    pub script_scale: f64,
    pub script_script_scale: f64,
    pub delimited_sub_formula_min_height: f64,
    pub display_operator_min_height: f64,
    pub axis_height: f64,
    pub accent_base_height: f64,
    pub subscript_shift_down: f64,
    pub subscript_top_max: f64,
    pub subscript_baseline_drop_min: f64,
    pub superscript_shift_up: f64,
    pub superscript_shift_up_cramped: f64,
    pub superscript_bottom_min: f64,
    pub superscript_baseline_drop_max: f64,
    pub sub_superscript_gap_min: f64,
    pub superscript_bottom_max_with_subscript: f64,
    pub space_after_script: f64,
    pub upper_limit_gap_min: f64,
    pub upper_limit_baseline_rise_min: f64,
    pub lower_limit_gap_min: f64,
    pub lower_limit_baseline_drop_min: f64,
    pub stack_top_shift_up: f64,
    pub stack_top_display_style_shift_up: f64,
    pub stack_bottom_shift_down: f64,
    pub stack_bottom_display_style_shift_down: f64,
    pub stack_gap_min: f64,
    pub stack_display_style_gap_min: f64,
    pub stretch_stack_gap_above_min: f64,
    pub stretch_stack_gap_below_min: f64,
    pub fraction_numerator_shift_up: f64,
    pub fraction_numerator_display_style_shift_up: f64,
    pub fraction_denominator_shift_down: f64,
    pub fraction_denominator_display_style_shift_down: f64,
    pub fraction_numerator_gap_min: f64,
    pub fraction_num_display_style_gap_min: f64,
    pub fraction_rule_thickness: f64,
    pub fraction_denominator_gap_min: f64,
    pub fraction_denom_display_style_gap_min: f64,
    pub overbar_vertical_gap: f64,
    pub overbar_rule_thickness: f64,
    pub overbar_extra_ascender: f64,
    pub underbar_vertical_gap: f64,
    pub underbar_rule_thickness: f64,
    pub underbar_extra_descender: f64,
    pub radical_vertical_gap: f64,
    pub radical_display_style_vertical_gap: f64,
    pub radical_rule_thickness: f64,
    pub radical_extra_ascender: f64,
    pub radical_kern_before_degree: f64,
    pub radical_kern_after_degree: f64,
    pub radical_degree_bottom_raise: f64,
    pub min_connector_overlap: f64,
}

/// Flat-indexed cache of lazily loaded glyph metrics and packed outlines.
///
/// Only glyphs actually drawn or measured enter `slots`, `ops`, and `coords`. `index` maps a
/// glyph ID to its dense slot in O(1) without hashing or per-glyph heap allocations.
pub(crate) struct GlyphCache {
    index: Box<[u16]>,
    slots: Vec<GlyphSlot>,
    pub ops: Vec<u8>,
    pub coords: Vec<i16>,
}

impl GlyphCache {
    fn new(num_glyphs: u16) -> Self {
        Self { index: vec![EMPTY_SLOT; num_glyphs as usize].into_boxed_slice(), slots: Vec::new(), ops: Vec::new(), coords: Vec::new() }
    }

    /// Returns the cached slot for `gid`, outlining and indexing it on first use.
    #[inline]
    pub fn slot(&mut self, font: &MathFont, gid: u16) -> GlyphSlot {
        let i = gid as usize;
        if let Some(&idx) = self.index.get(i) {
            if idx != EMPTY_SLOT {
                return self.slots[idx as usize];
            }
        }
        self.load(font, gid)
    }

    #[cold]
    fn load(&mut self, font: &MathFont, gid: u16) -> GlyphSlot {
        let g = GlyphId(gid);
        let ops_start = self.ops.len() as u32;
        let coords_start = self.coords.len() as u32;
        let mut builder = ArenaBuilder { ops: &mut self.ops, coords: &mut self.coords };
        let rect = font.face.outline_glyph(g, &mut builder);
        let ops_len = (self.ops.len() as u32 - ops_start).min(u16::MAX as u32) as u16;
        let (x_min, y_min, x_max, y_max) = rect.map(|r| (r.x_min, r.y_min, r.x_max, r.y_max)).unwrap_or((0, 0, 0, 0));
        let advance = font.face.glyph_hor_advance(g).unwrap_or(0) as f32;
        let info = font.glyph_info;
        let italic = info.and_then(|i| i.italic_corrections).and_then(|t| t.get(g)).map(|v| v.value as f32).unwrap_or(0.0);
        let top_accent = info.and_then(|i| i.top_accent_attachments).and_then(|t| t.get(g)).map(|v| v.value as f32).unwrap_or(f32::NAN);
        let extended = info.and_then(|i| i.extended_shapes).is_some_and(|c| c.contains(g));
        let slot = GlyphSlot { advance, italic, top_accent, x_min, y_min, x_max, y_max, ops_start, ops_len, coords_start, extended };
        if let Some(entry) = self.index.get_mut(gid as usize) {
            if self.slots.len() < EMPTY_SLOT as usize {
                *entry = self.slots.len() as u16;
                self.slots.push(slot);
            }
        }
        slot
    }

    #[inline]
    pub fn outline(&self, slot: GlyphSlot) -> (&[u8], &[i16]) {
        let os = slot.ops_start as usize;
        let cs = slot.coords_start as usize;
        (&self.ops[os..os + slot.ops_len as usize], &self.coords[cs..])
    }
}

pub struct MathFont {
    face: Face<'static>,
    glyph_info: Option<math::GlyphInfo<'static>>,
    variants: Option<math::Variants<'static>>,
    /// Direct glyph IDs for ASCII characters (0 when absent).
    ascii: [u16; 128],
    /// Direct glyph IDs for math-italic Latin letters (`A..=Z` at 0..26, `a..=z` at 26..52).
    ascii_italic: [u16; 52],
    pub upem: f64,
    pub c: Constants,
    /// The x-height, for placing text-mode accents and the like.
    pub x_height: f64,
    cache: Mutex<GlyphCache>,
}

static FONT: OnceLock<MathFont> = OnceLock::new();

/// Takes the math font's bytes. The first font given stays for the life of the module; later
/// calls are ignored. Answers whether a font is in place.
pub fn set_font(bytes: Vec<u8>) -> bool {
    if FONT.get().is_some() {
        return true;
    }
    let data: &'static [u8] = Box::leak(bytes.into_boxed_slice());
    match MathFont::parse(data) {
        Some(f) => {
            let _ = FONT.set(f);
            true
        }
        None => false,
    }
}

/// The math font, once it has been given.
pub fn font() -> Option<&'static MathFont> {
    FONT.get()
}

impl MathFont {
    fn parse(data: &'static [u8]) -> Option<MathFont> {
        let face = Face::parse(data, 0).ok()?;
        let table = face.tables().math?;
        let k = table.constants?;
        let v = |m: math::MathValue| m.value as f64;
        let c = Constants {
            script_scale: k.script_percent_scale_down() as f64 / 100.0,
            script_script_scale: k.script_script_percent_scale_down() as f64 / 100.0,
            delimited_sub_formula_min_height: k.delimited_sub_formula_min_height() as f64,
            display_operator_min_height: k.display_operator_min_height() as f64,
            axis_height: v(k.axis_height()),
            accent_base_height: v(k.accent_base_height()),
            subscript_shift_down: v(k.subscript_shift_down()),
            subscript_top_max: v(k.subscript_top_max()),
            subscript_baseline_drop_min: v(k.subscript_baseline_drop_min()),
            superscript_shift_up: v(k.superscript_shift_up()),
            superscript_shift_up_cramped: v(k.superscript_shift_up_cramped()),
            superscript_bottom_min: v(k.superscript_bottom_min()),
            superscript_baseline_drop_max: v(k.superscript_baseline_drop_max()),
            sub_superscript_gap_min: v(k.sub_superscript_gap_min()),
            superscript_bottom_max_with_subscript: v(k.superscript_bottom_max_with_subscript()),
            space_after_script: v(k.space_after_script()),
            upper_limit_gap_min: v(k.upper_limit_gap_min()),
            upper_limit_baseline_rise_min: v(k.upper_limit_baseline_rise_min()),
            lower_limit_gap_min: v(k.lower_limit_gap_min()),
            lower_limit_baseline_drop_min: v(k.lower_limit_baseline_drop_min()),
            stack_top_shift_up: v(k.stack_top_shift_up()),
            stack_top_display_style_shift_up: v(k.stack_top_display_style_shift_up()),
            stack_bottom_shift_down: v(k.stack_bottom_shift_down()),
            stack_bottom_display_style_shift_down: v(k.stack_bottom_display_style_shift_down()),
            stack_gap_min: v(k.stack_gap_min()),
            stack_display_style_gap_min: v(k.stack_display_style_gap_min()),
            stretch_stack_gap_above_min: v(k.stretch_stack_gap_above_min()),
            stretch_stack_gap_below_min: v(k.stretch_stack_gap_below_min()),
            fraction_numerator_shift_up: v(k.fraction_numerator_shift_up()),
            fraction_numerator_display_style_shift_up: v(k.fraction_numerator_display_style_shift_up()),
            fraction_denominator_shift_down: v(k.fraction_denominator_shift_down()),
            fraction_denominator_display_style_shift_down: v(k.fraction_denominator_display_style_shift_down()),
            fraction_numerator_gap_min: v(k.fraction_numerator_gap_min()),
            fraction_num_display_style_gap_min: v(k.fraction_num_display_style_gap_min()),
            fraction_rule_thickness: v(k.fraction_rule_thickness()),
            fraction_denominator_gap_min: v(k.fraction_denominator_gap_min()),
            fraction_denom_display_style_gap_min: v(k.fraction_denom_display_style_gap_min()),
            overbar_vertical_gap: v(k.overbar_vertical_gap()),
            overbar_rule_thickness: v(k.overbar_rule_thickness()),
            overbar_extra_ascender: v(k.overbar_extra_ascender()),
            underbar_vertical_gap: v(k.underbar_vertical_gap()),
            underbar_rule_thickness: v(k.underbar_rule_thickness()),
            underbar_extra_descender: v(k.underbar_extra_descender()),
            radical_vertical_gap: v(k.radical_vertical_gap()),
            radical_display_style_vertical_gap: v(k.radical_display_style_vertical_gap()),
            radical_rule_thickness: v(k.radical_rule_thickness()),
            radical_extra_ascender: v(k.radical_extra_ascender()),
            radical_kern_before_degree: v(k.radical_kern_before_degree()),
            radical_kern_after_degree: v(k.radical_kern_after_degree()),
            radical_degree_bottom_raise: k.radical_degree_bottom_raise_percent() as f64 / 100.0,
            min_connector_overlap: table.variants.map(|v| v.min_connector_overlap as f64).unwrap_or(0.0),
        };
        let mut ascii = [0u16; 128];
        for (i, slot) in ascii.iter_mut().enumerate().skip(0x20) {
            *slot = face.glyph_index(i as u8 as char).map_or(0, |g| g.0);
        }
        let mut ascii_italic = [0u16; 52];
        for i in 0..26u32 {
            let up = char::from_u32(0x1D434 + i).unwrap();
            ascii_italic[i as usize] = face.glyph_index(up).map_or(0, |g| g.0);
            let lo = if i == 7 { 'ℎ' } else { char::from_u32(0x1D44E + i).unwrap() };
            ascii_italic[26 + i as usize] = face.glyph_index(lo).map_or(0, |g| g.0);
        }
        let upem = face.units_per_em() as f64;
        let x_height = face.x_height().map(|h| h as f64).unwrap_or(upem * 0.43);
        let num_glyphs = face.number_of_glyphs();
        Some(MathFont {
            face,
            glyph_info: table.glyph_info,
            variants: table.variants,
            ascii,
            ascii_italic,
            upem,
            c,
            x_height,
            cache: Mutex::new(GlyphCache::new(num_glyphs)),
        })
    }

    pub(crate) fn lock_cache(&self) -> MutexGuard<'_, GlyphCache> {
        self.cache.lock().unwrap_or_else(|e| e.into_inner())
    }

    /// The glyph for a character, if the font has one.
    #[inline]
    pub fn glyph(&self, ch: char) -> Option<u16> {
        let u = ch as u32;
        if u < 128 {
            let g = self.ascii[u as usize];
            return (g != 0).then_some(g);
        }
        self.face.glyph_index(ch).map(|g| g.0)
    }

    /// Fast lookup for an ASCII Latin letter in math italic.
    #[inline]
    pub(crate) fn italic_ascii_glyph(&self, ch: char) -> Option<u16> {
        let idx = match ch {
            'A'..='Z' => (ch as u8 - b'A') as usize,
            'a'..='z' => 26 + (ch as u8 - b'a') as usize,
            _ => return None,
        };
        let g = self.ascii_italic[idx];
        (g != 0).then_some(g)
    }

    /// A version of `gid` at least `size` font units tall (`vertical`) or wide: the smallest
    /// bigger variant, or else pieces assembled to that size. `None` when the glyph doesn't grow.
    pub fn stretch(&self, gid: u16, size: f64, vertical: bool) -> Option<Stretched> {
        let variants = self.variants?;
        let constructions = if vertical { variants.vertical_constructions } else { variants.horizontal_constructions };
        let c = constructions.get(GlyphId(gid))?;
        let mut last = None;
        for v in c.variants {
            last = Some(v.variant_glyph.0);
            if v.advance_measurement as f64 >= size {
                return Some(Stretched::Glyph(v.variant_glyph.0));
            }
        }
        if let Some(a) = c.assembly {
            if let Some((pieces, total)) = assemble(&a, size, self.c.min_connector_overlap) {
                return Some(Stretched::Assembly { pieces, size: total, italic: a.italics_correction.value as f64 });
            }
        }
        last.map(Stretched::Glyph)
    }
}

/// A stretched glyph: one bigger glyph, or pieces laid end to end.
#[derive(Clone, Debug)]
pub enum Stretched {
    Glyph(u16),
    Assembly { pieces: Vec<Piece>, size: f64, italic: f64 },
}

/// Lays an assembly's parts end to end to reach `size`: repeat the extenders as few times as
/// covers it with the least overlap, then share out the overlap evenly so it ends exactly there.
fn assemble(a: &math::GlyphAssembly, size: f64, min_overlap: f64) -> Option<(Vec<Piece>, f64)> {
    let mut fixed_count = 0usize;
    let mut ext_count = 0usize;
    let mut fixed_len = 0.0f64;
    let mut ext_len = 0.0f64;
    for p in a.parts {
        if p.part_flags.extender() {
            ext_count += 1;
            ext_len += p.full_advance as f64;
        } else {
            fixed_count += 1;
            fixed_len += p.full_advance as f64;
        }
    }
    if fixed_count + ext_count == 0 {
        return None;
    }
    let mut repeats = 0usize;
    if ext_count > 0 {
        while repeats <= 400 {
            let n = fixed_count + ext_count * repeats;
            let longest = fixed_len + ext_len * repeats as f64 - min_overlap * n.saturating_sub(1) as f64;
            if longest >= size {
                break;
            }
            repeats += 1;
        }
    }
    let total_parts = fixed_count + ext_count * repeats;
    let total_adv = fixed_len + ext_len * repeats as f64;
    let joins = total_parts.saturating_sub(1);
    let mut overlap = if joins > 0 { ((total_adv - size) / joins as f64).max(min_overlap) } else { 0.0 };
    // A join can't overlap more than the connectors it joins.
    let mut prev_end: Option<u16> = None;
    for p in a.parts {
        let count = if p.part_flags.extender() { repeats } else { 1 };
        for _ in 0..count {
            if let Some(pe) = prev_end {
                let most = (pe.min(p.start_connector_length) as f64).max(min_overlap);
                overlap = overlap.min(most);
            }
            prev_end = Some(p.end_connector_length);
        }
    }
    let mut pieces = Vec::with_capacity(total_parts);
    let mut at = 0.0;
    for p in a.parts {
        let count = if p.part_flags.extender() { repeats } else { 1 };
        for _ in 0..count {
            if !pieces.is_empty() {
                at -= overlap;
            }
            pieces.push(Piece { gid: p.glyph_id.0, offset: at });
            at += p.full_advance as f64;
        }
    }
    Some((pieces, at))
}

struct ArenaBuilder<'a> {
    ops: &'a mut Vec<u8>,
    coords: &'a mut Vec<i16>,
}

#[inline]
fn to_i16(v: f32) -> i16 {
    v.round().clamp(i16::MIN as f32, i16::MAX as f32) as i16
}

impl ttf_parser::OutlineBuilder for ArenaBuilder<'_> {
    fn move_to(&mut self, x: f32, y: f32) {
        self.ops.push(OP_MOVE);
        self.coords.extend_from_slice(&[to_i16(x), to_i16(y)]);
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.ops.push(OP_LINE);
        self.coords.extend_from_slice(&[to_i16(x), to_i16(y)]);
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.ops.push(OP_QUAD);
        self.coords.extend_from_slice(&[to_i16(x1), to_i16(y1), to_i16(x), to_i16(y)]);
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.ops.push(OP_CUBIC);
        self.coords.extend_from_slice(&[to_i16(x1), to_i16(y1), to_i16(x2), to_i16(y2), to_i16(x), to_i16(y)]);
    }
    fn close(&mut self) {
        self.ops.push(OP_CLOSE);
    }
}
