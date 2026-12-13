//! Equations outside Word and slides, as WebAssembly: Markdown's `$...$` and the equation
//! editor's preview drawn as SVG, and TeX written as Office Math for inserting into a document.
//! Only the math layer is linked (without `office-core` or `serde_json`), so it stays small.

use std::fmt::Write as _;

use office_math::{render, tex, OmmlTarget};
use wasm_bindgen::prelude::*;

/// Takes the math font's bytes. Answers whether it could be read.
#[wasm_bindgen(js_name = setMathFont)]
pub fn set_math_font(bytes: Vec<u8>) -> bool {
    office_math::set_font(bytes)
}

/// Drops cached scaled glyph paths when a Markdown tab closes.
#[wasm_bindgen(js_name = clearMathCache)]
pub fn clear_math_cache() {
    office_math::clear_cache();
}

/// TeX as an SVG at `size` pixels per em in `color` (any SVG colour).
///
/// Returns `"{width} {height} {depth}\n<svg ...>...</svg>"`, or `"!{error}"` on failure.
/// When `align_baseline` is true (Markdown), embeds `style="vertical-align:-{depth}px"` on the
/// root `<svg>`; otherwise embeds `style="display:block"` (equation editor preview).
#[wasm_bindgen(js_name = texToSvg)]
pub fn tex_to_svg(src: &str, display: bool, size: f64, color: &str, align_baseline: bool) -> String {
    let math = match tex::parse(src, display) {
        Ok(m) => m,
        Err(e) => return format!("!{e}"),
    };
    let Some(l) = office_math::layout(&math, size) else {
        return "!The math font isn't loaded.".into();
    };
    let pad = (size * 0.05).max(1.0);
    let bottom = l.ink[3].max(l.descent) + pad;
    let mut style = String::new();
    let style_ref = if align_baseline {
        style.push_str("vertical-align:");
        render::push_number(&mut style, -bottom);
        style.push_str("px");
        style.as_str()
    } else {
        "display:block"
    };
    let (svg, width, height, depth) = render::svg_styled(&l, color, pad, Some(style_ref));
    let mut out = String::with_capacity(svg.len() + 32);
    render::push_number(&mut out, width);
    out.push(' ');
    render::push_number(&mut out, height);
    out.push(' ');
    render::push_number(&mut out, depth);
    out.push('\n');
    out.push_str(&svg);
    out
}

/// TeX as Office Math for Word (`"word"`) or a slide (`"slides"`).
///
/// Returns `"{fingerprint_utf16_len} {linear_utf16_len}\n{fingerprint}{linear}{omml}"`, or
/// `"!{error}"` on failure, avoiding JSON escaping and `serde_json` overhead.
#[wasm_bindgen(js_name = texToOmml)]
pub fn tex_to_omml(src: &str, display: bool, font_size_pt: f64, color: &str, target: &str) -> String {
    let rgb = u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0);
    let target = if target == "slides" { OmmlTarget::Slides } else { OmmlTarget::Word };
    match office_math::tex_to_omml(src, display, font_size_pt, rgb, target) {
        Ok(o) => {
            let fp_len = o.fingerprint.encode_utf16().count();
            let lin_len = o.linear.encode_utf16().count();
            let mut out = String::with_capacity(o.fingerprint.len() + o.linear.len() + o.xml.len() + 24);
            let _ = writeln!(out, "{fp_len} {lin_len}");
            out.push_str(&o.fingerprint);
            out.push_str(&o.linear);
            out.push_str(&o.xml);
            out
        }
        Err(e) => format!("!{e}"),
    }
}
