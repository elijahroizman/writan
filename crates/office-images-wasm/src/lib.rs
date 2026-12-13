//! TIFF picture decoding and Windows metafile (EMF, EMF+, and WMF) to SVG conversion.
//!
//! Built as a separate WebAssembly module loaded on demand when a document or the Images viewer
//! encounters a TIFF, EMF, or WMF picture, so opening normal documents loads none of this code.

mod metafile_decode;
mod tiff_decode;

pub use metafile_decode::{convert_metafile_bytes, MetafileSvg};
pub use tiff_decode::{decode_tiff_bytes, decode_tiff_to_png_bytes, DecodedPicture, EncodedPng};

use wasm_bindgen::prelude::*;

/// Packs payload bytes followed by `width` and `height` as little-endian u32s directly into a JS
/// `Uint8Array`, avoiding an extra full-size copy inside WebAssembly memory.
fn pack_with_size(payload: &[u8], width: u32, height: u32) -> Result<js_sys::Uint8Array, JsError> {
    let total = payload
        .len()
        .checked_add(8)
        .and_then(|n| u32::try_from(n).ok())
        .ok_or_else(|| JsError::new("Decoded picture exceeds buffer limit."))?;
    let out = js_sys::Uint8Array::new_with_length(total);
    let body = out.subarray(0, payload.len() as u32);
    body.copy_from(payload);
    let mut tail = [0u8; 8];
    tail[..4].copy_from_slice(&width.to_le_bytes());
    tail[4..].copy_from_slice(&height.to_le_bytes());
    out.subarray(payload.len() as u32, total).copy_from(&tail);
    Ok(out)
}

/// Decodes the first image page of a TIFF file into upright straight-alpha RGBA8 pixels.
///
/// When `max_size` is provided and positive, images larger than `max_size` along their longer
/// side are downsampled inside WebAssembly before copying pixels back to JavaScript.
///
/// Returns `[RGBA pixels][width: u32 LE][height: u32 LE]`.
#[wasm_bindgen(js_name = decodeTiff)]
pub fn decode_tiff(bytes: &js_sys::Uint8Array, max_size: Option<u32>) -> Result<js_sys::Uint8Array, JsError> {
    let input = bytes.to_vec();
    let decoded = decode_tiff_bytes(&input, max_size.filter(|&v| v > 0)).map_err(|e| JsError::new(&e))?;
    pack_with_size(&decoded.rgba, decoded.width, decoded.height)
}

/// Decodes the first image page of a TIFF directly into PNG bytes without round-tripping pixels
/// through a browser canvas.
///
/// Returns `[PNG bytes][width: u32 LE][height: u32 LE]`.
#[wasm_bindgen(js_name = decodeTiffToPng)]
pub fn decode_tiff_to_png(bytes: &js_sys::Uint8Array) -> Result<js_sys::Uint8Array, JsError> {
    let input = bytes.to_vec();
    let encoded = decode_tiff_to_png_bytes(&input).map_err(|e| JsError::new(&e))?;
    pack_with_size(&encoded.png, encoded.width, encoded.height)
}

/// Converts a Windows metafile (EMF, EMF+, WMF, or gzip-compressed EMZ/WMZ) into self-contained
/// SVG markup.
///
/// Returns `[UTF-8 SVG bytes][width: u32 LE][height: u32 LE]`.
#[wasm_bindgen(js_name = convertMetafileToSvg)]
pub fn convert_metafile_to_svg(bytes: &js_sys::Uint8Array) -> Result<js_sys::Uint8Array, JsError> {
    let input = bytes.to_vec();
    let drawn = convert_metafile_bytes(&input).map_err(|e| JsError::new(&e))?;
    pack_with_size(&drawn.svg, drawn.width, drawn.height)
}
