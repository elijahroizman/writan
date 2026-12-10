//! Equations outside Word and slides, as WebAssembly: Markdown's `$...$` and the equation
//! editor's preview drawn as SVG, and TeX written as Office Math for inserting into a document.
//! Only the math layer is linked, so it stays small.

use office_math::{render, tex, OmmlTarget};
use wasm_bindgen::prelude::*;

/// Takes the math font's bytes. Answers whether it could be read.
#[wasm_bindgen(js_name = setMathFont)]
pub fn set_math_font(bytes: Vec<u8>) -> bool {
    office_math::set_font(bytes)
}

/// TeX as an SVG at `size` pixels per em in `color` (any SVG colour), as JSON:
/// `{ svg, width, height, depth }` with `depth` how far the SVG reaches below the text baseline,
/// or `{ error }` when the TeX can't be read.
#[wasm_bindgen(js_name = texToSvg)]
pub fn tex_to_svg(src: &str, display: bool, size: f64, color: &str) -> String {
    let math = match tex::parse(src, display) {
        Ok(m) => m,
        Err(e) => return serde_json::json!({ "error": e }).to_string(),
    };
    let Some(l) = office_math::layout(&math, size) else {
        return serde_json::json!({ "error": "The math font isn't loaded." }).to_string();
    };
    let (svg, width, height, depth) = render::svg(&l, color, (size * 0.05).max(1.0));
    serde_json::json!({ "svg": svg, "width": width, "height": height, "depth": depth }).to_string()
}

/// TeX as Office Math for Word (`"word"`) or a slide (`"slides"`), as JSON:
/// `{ omml, linear, fingerprint }`, or `{ error }`.
#[wasm_bindgen(js_name = texToOmml)]
pub fn tex_to_omml(src: &str, display: bool, font_size_pt: f64, color: &str, target: &str) -> String {
    let rgb = u32::from_str_radix(color.trim_start_matches('#'), 16).unwrap_or(0);
    let target = if target == "slides" { OmmlTarget::Slides } else { OmmlTarget::Word };
    match office_math::tex_to_omml(src, display, font_size_pt, rgb, target) {
        Ok(o) => serde_json::json!({ "omml": o.xml, "linear": o.linear, "fingerprint": o.fingerprint }).to_string(),
        Err(e) => serde_json::json!({ "error": e }).to_string(),
    }
}
