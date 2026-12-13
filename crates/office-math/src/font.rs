//! The math font: an OpenType font with a MATH table (Writan ships Latin Modern Math). Its
//! constants place scripts, fractions and radicals, its variants and assemblies stretch fences
//! and accents, and its outlines are what's drawn, so the screen and a PDF show the same shapes.

use std::collections::HashMap;
use std::sync::{Mutex, OnceLock};

use ttf_parser::{math, Face, GlyphId};

/// A glyph outline step in font units, y up.
#[derive(Copy, Clone, Debug)]
pub enum Seg {
    Move(f32, f32),
    Line(f32, f32),
    Quad(f32, f32, f32, f32),
    Cubic(f32, f32, f32, f32, f32, f32),
    Close,
}

/// A glyph's ink box in font units, y up.
#[derive(Copy, Clone, Debug, Default)]
pub struct Ink {
    pub x_min: f64,
    pub y_min: f64,
    pub x_max: f64,
    pub y_max: f64,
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

pub struct MathFont {
    face: Face<'static>,
    pub upem: f64,
    pub c: Constants,
    /// The x-height, for placing text-mode accents and the like.
    pub x_height: f64,
    /// Outlines and ink boxes, by glyph, made the first time each glyph is drawn or measured.
    /// A document reuses a few hundred glyphs at most, and the font has a few thousand, so the
    /// cache stays small without a limit.
    glyphs: Mutex<HashMap<u16, Glyph>>,
}

/// A glyph's outline and ink box.
type Glyph = (std::sync::Arc<[Seg]>, Ink);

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
        let upem = face.units_per_em() as f64;
        let x_height = face.x_height().map(|h| h as f64).unwrap_or(upem * 0.43);
        Some(MathFont { face, upem, c, x_height, glyphs: Mutex::new(HashMap::new()) })
    }

    /// The glyph for a character, if the font has one.
    pub fn glyph(&self, ch: char) -> Option<u16> {
        self.face.glyph_index(ch).map(|g| g.0)
    }

    pub fn advance(&self, gid: u16) -> f64 {
        self.face.glyph_hor_advance(GlyphId(gid)).unwrap_or(0) as f64
    }

    pub fn italic_correction(&self, gid: u16) -> f64 {
        self.glyph_info().and_then(|i| i.italic_corrections).and_then(|t| t.get(GlyphId(gid))).map(|v| v.value as f64).unwrap_or(0.0)
    }

    /// Where an accent over this glyph centres, from its left edge.
    pub fn top_accent(&self, gid: u16) -> Option<f64> {
        self.glyph_info().and_then(|i| i.top_accent_attachments).and_then(|t| t.get(GlyphId(gid))).map(|v| v.value as f64)
    }

    /// A glyph drawn bigger than its box says (a large operator), whose scripts don't use its
    /// height or depth.
    pub fn is_extended_shape(&self, gid: u16) -> bool {
        self.glyph_info().and_then(|i| i.extended_shapes).is_some_and(|c| c.contains(GlyphId(gid)))
    }

    fn glyph_info(&self) -> Option<math::GlyphInfo<'static>> {
        self.face.tables().math.and_then(|m| m.glyph_info)
    }

    pub fn ink(&self, gid: u16) -> Ink {
        self.with_glyph(gid, |_, ink| ink)
    }

    /// Runs `f` with the glyph's outline and ink box.
    pub fn with_glyph<T>(&self, gid: u16, f: impl FnOnce(&[Seg], Ink) -> T) -> T {
        let mut cache = self.glyphs.lock().unwrap_or_else(|e| e.into_inner());
        let (segs, ink) = cache.entry(gid).or_insert_with(|| {
            let mut b = Builder(Vec::new());
            let ink = self
                .face
                .outline_glyph(GlyphId(gid), &mut b)
                .map(|r| Ink { x_min: r.x_min as f64, y_min: r.y_min as f64, x_max: r.x_max as f64, y_max: r.y_max as f64 })
                .unwrap_or_default();
            (b.0.into(), ink)
        });
        let (segs, ink) = (segs.clone(), *ink);
        drop(cache);
        f(&segs, ink)
    }

    /// A version of `gid` at least `size` font units tall (`vertical`) or wide: the smallest
    /// bigger variant, or else pieces assembled to that size. `None` when the glyph doesn't grow.
    pub fn stretch(&self, gid: u16, size: f64, vertical: bool) -> Option<Stretched> {
        let variants = self.face.tables().math?.variants?;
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
            if let Some(pieces) = assemble(&a, size, self.c.min_connector_overlap) {
                return Some(Stretched::Assembly { pieces: pieces.0, size: pieces.1, italic: a.italics_correction.value as f64 });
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
    let parts: Vec<math::GlyphPart> = a.parts.into_iter().collect();
    if parts.is_empty() {
        return None;
    }
    let fixed: Vec<&math::GlyphPart> = parts.iter().filter(|p| !p.part_flags.extender()).collect();
    let ext: Vec<&math::GlyphPart> = parts.iter().filter(|p| p.part_flags.extender()).collect();
    let fixed_len: f64 = fixed.iter().map(|p| p.full_advance as f64).sum();
    let ext_len: f64 = ext.iter().map(|p| p.full_advance as f64).sum();
    // With `r` repeats there are n parts and n - 1 joins, each overlapping at least min_overlap.
    let mut repeats = 0usize;
    loop {
        let n = fixed.len() + ext.len() * repeats;
        let longest = fixed_len + ext_len * repeats as f64 - min_overlap * (n.saturating_sub(1)) as f64;
        if longest >= size || ext.is_empty() || repeats > 400 {
            break;
        }
        repeats += 1;
    }
    let seq: Vec<&math::GlyphPart> =
        parts.iter().flat_map(|p| std::iter::repeat_n(p, if p.part_flags.extender() { repeats } else { 1 })).collect();
    let joins = seq.len().saturating_sub(1);
    let total: f64 = seq.iter().map(|p| p.full_advance as f64).sum();
    let mut overlap = if joins > 0 { ((total - size) / joins as f64).max(min_overlap) } else { 0.0 };
    // A join can't overlap more than the connectors it joins.
    for w in seq.windows(2) {
        let most = (w[0].end_connector_length.min(w[1].start_connector_length) as f64).max(min_overlap);
        overlap = overlap.min(most);
    }
    let mut pieces = Vec::with_capacity(seq.len());
    let mut at = 0.0;
    for (i, p) in seq.iter().enumerate() {
        if i > 0 {
            at -= overlap;
        }
        pieces.push(Piece { gid: p.glyph_id.0, offset: at });
        at += p.full_advance as f64;
    }
    Some((pieces, at))
}

struct Builder(Vec<Seg>);

impl ttf_parser::OutlineBuilder for Builder {
    fn move_to(&mut self, x: f32, y: f32) {
        self.0.push(Seg::Move(x, y));
    }
    fn line_to(&mut self, x: f32, y: f32) {
        self.0.push(Seg::Line(x, y));
    }
    fn quad_to(&mut self, x1: f32, y1: f32, x: f32, y: f32) {
        self.0.push(Seg::Quad(x1, y1, x, y));
    }
    fn curve_to(&mut self, x1: f32, y1: f32, x2: f32, y2: f32, x: f32, y: f32) {
        self.0.push(Seg::Cubic(x1, y1, x2, y2, x, y));
    }
    fn close(&mut self) {
        self.0.push(Seg::Close);
    }
}
