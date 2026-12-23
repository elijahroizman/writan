mod color;
mod fonts;
mod glyph_font;
mod image_pdf;
pub mod model;
mod ocr_layer;
mod outlines;
mod svg_path;
mod writer;

pub use glyph_font::{glyph_font, GlyphFontInput};
pub use image_pdf::{images_to_pdf, images_to_pdf_slices};
pub use model::*;
pub use ocr_layer::{inject_ocr_text_layer, inject_ocr_text_layer_slices, inspect_pdf};
pub use outlines::{text_outlines, Outline, OutlineRequest};
pub use writer::{render_document_to_pdf, render_document_to_pdf_slices, render_sheet_pages, text_box_to_pdf, TextBoxInput};

#[doc(hidden)]
pub fn shape_fast_vs_slow(
    blobs: &HashMap<String, Vec<u8>>,
    css_font: &str,
    text: &str,
    rtl: Option<bool>,
    small_caps: bool,
    spacing: f64,
) -> Result<(fonts::ShapedSnapshot, fonts::ShapedSnapshot), String> {
    let spec = fonts::FontSpec::parse(css_font);
    let store = fonts::FontStore::new(blobs);
    let mut fast_fonts = fonts::Fonts::new(&store);
    let mut slow_fonts = fonts::Fonts::new(&store);
    let fast = fast_fonts.shape_inner(text, &spec, rtl, small_caps, spacing, true)?.snapshot();
    let slow = slow_fonts.shape_inner(text, &spec, rtl, small_caps, spacing, false)?.snapshot();
    Ok((fast, slow))
}

use std::collections::HashMap;
use std::io::Write;

pub fn unpack_blob_slices(mut buf: &[u8]) -> Result<HashMap<&str, &[u8]>, String> {
    fn read_len(buf: &mut &[u8]) -> Result<usize, String> {
        let (len, rest) = buf.split_at_checked(4).ok_or("Truncated blob pack length")?;
        *buf = rest;
        Ok(u32::from_le_bytes(len.try_into().unwrap()) as usize)
    }
    fn read_bytes<'a>(buf: &mut &'a [u8]) -> Result<&'a [u8], String> {
        let len = read_len(buf)?;
        let (bytes, rest) = buf.split_at_checked(len).ok_or("Truncated blob pack entry")?;
        *buf = rest;
        Ok(bytes)
    }
    let count = read_len(&mut buf)?;
    if count > buf.len() / 8 {
        return Err("Truncated blob pack entries".into());
    }
    let mut blobs = HashMap::new();
    for _ in 0..count {
        let key = std::str::from_utf8(read_bytes(&mut buf)?).map_err(|_| "Invalid UTF-8 blob key")?;
        let bytes = read_bytes(&mut buf)?;
        if blobs.insert(key, bytes).is_some() {
            return Err(format!("Duplicate blob key {key}"));
        }
    }
    if !buf.is_empty() {
        return Err("Trailing data in blob pack".into());
    }
    Ok(blobs)
}

pub fn unpack_blobs(buf: &[u8]) -> Result<HashMap<String, Vec<u8>>, String> {
    Ok(unpack_blob_slices(buf)?.into_iter().map(|(k, v)| (k.to_owned(), v.to_vec())).collect())
}

fn flate(bytes: &[u8]) -> Result<Vec<u8>, String> {
    flate_with(bytes, flate2::Compression::default())
}

fn flate_with(bytes: &[u8], level: flate2::Compression) -> Result<Vec<u8>, String> {
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), level);
    encoder.write_all(bytes).map_err(|e| e.to_string())?;
    encoder.finish().map_err(|e| e.to_string())
}
