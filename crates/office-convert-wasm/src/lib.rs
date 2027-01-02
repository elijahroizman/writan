//! Conversions for the app's conversion worker, as WebAssembly: between Word, PowerPoint, Excel,
//! CSV and Markdown (`convertDocument`, `toMarkdown`), and editable Word documents rebuilt from
//! OCR results (`ocrToDocx`) and from a PDF's page layout (`pdfToDocx`). It also names new documents
//! (`nameDocument`).
//!
//! It reads and writes every format, so it's kept apart from the editors' modules
//! (`office-word-wasm`, `office-slides-wasm`, `office-sheets-wasm`), which each link one.

use office_wasm::{byte_array, err, shared_bytes};
use wasm_bindgen::prelude::*;

mod convert;
mod name;
mod ocr_docx;
mod pdf_docx;

pub use convert::{convert_document, notes_to_docx, to_markdown};
#[doc(hidden)]
pub use convert::{
    convert_inner, document_to_markdown, markdown_to_word, markdown_to_word_with, notes_to_docx_inner, to_markdown_inner, MarkdownPicture,
};
#[doc(hidden)]
pub use name::name_document;
#[doc(hidden)]
pub use ocr_docx::ocr_document_to_docx;
#[doc(hidden)]
pub use pdf_docx::{pdf_document_to_docx, pdf_document_to_docx_by_models, Models};

/// A name for a new document from its text as Markdown, or nothing when it isn't clear. `model` is the
/// network that finds it (`src/lib/nameModel.bin`).
#[wasm_bindgen(js_name = nameDocument)]
pub fn name_document_js(text: &str, model: &[u8]) -> Option<String> {
    name::name_document(text, model)
}

/// Reconstructs an editable Word document from structured OCR results.
#[wasm_bindgen(js_name = ocrToDocx)]
pub fn ocr_to_docx(json: &str) -> Result<js_sys::Uint8Array, JsError> {
    let out = ocr_docx::ocr_document_to_docx(json).map_err(err)?;
    Ok(byte_array(&out))
}

/// Rebuilds an editable Word document from a PDF's page layout (`layout` in the PDF worker),
/// with the pictures' encoded bytes in `media` at the offsets the layout gives. `model` is the
/// network that finds tables (`src/lib/tableModel.bin`); without it they're found by rule. `math` is
/// the one that reads formulas (`src/lib/mathModel.bin`), which only pages with `glyphs` need.
#[wasm_bindgen(js_name = pdfToDocx)]
pub fn pdf_to_docx(
    json: &str,
    media: &js_sys::Uint8Array,
    model: Option<Vec<u8>>,
    math: Option<Vec<u8>>,
) -> Result<js_sys::Uint8Array, JsError> {
    let models = pdf_docx::Models { tables: model.as_deref(), math: math.as_deref() };
    let media_len = media.length() as usize;
    let out = pdf_docx::pdf_document_to_docx_with(json, media_len, models, |offset, length| {
        shared_bytes(&media.subarray(offset as u32, (offset + length) as u32))
    })
    .map_err(err)?;
    Ok(byte_array(&out))
}
