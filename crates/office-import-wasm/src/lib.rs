//! Files from other apps and older versions of Office, converted to Office's current formats:
//! `.doc`, `.rtf` and `.odt` to `.docx`, `.xls`, `.xlsb` and `.ods` to `.xlsx`, and `.odp` to `.pptx`.
//!
//! A WebAssembly module of its own, loaded only when such a file is opened or converted. Old
//! PowerPoint files have theirs (`office-ppt-wasm`), and both use `office-legacy`.
//!
//! - [`doc`] and [`rtf`] make a [`word`] document, and so does [`odt`], from the package in [`odf`].
//! - [`sheet`] has the three kinds of workbook.
//! - [`odp`] has presentations.

pub mod doc;
pub mod odf;
pub mod odp;
pub mod odt;
pub mod rtf;
pub mod sheet;
mod unique;
pub mod word;

use wasm_bindgen::prelude::*;

/// Converts a file to `.docx`, `.xlsx` or `.pptx` bytes. `format` is its extension, without the dot.
#[wasm_bindgen(js_name = importDocument)]
pub fn import_document(bytes: &js_sys::Uint8Array, format: &str) -> Result<js_sys::Uint8Array, JsError> {
    let out = convert_bytes(bytes.to_vec(), format).map_err(|e| JsError::new(&e))?;
    let array = js_sys::Uint8Array::new_with_length(out.len() as u32);
    array.copy_from(&out);
    Ok(array)
}

pub fn convert_bytes(bytes: Vec<u8>, format: &str) -> Result<Vec<u8>, String> {
    match format {
        "doc" => doc::convert(bytes),
        "rtf" => rtf::convert(bytes),
        "odt" => odt::convert(bytes),
        "xls" => sheet::convert_xls(bytes),
        "xlsb" => sheet::convert_xlsb(bytes),
        "ods" => sheet::convert_ods(bytes),
        "odp" => odp::convert(bytes),
        _ => Err(format!("Writan doesn't convert .{format} files")),
    }
}
