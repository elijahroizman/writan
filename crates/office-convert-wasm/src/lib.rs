//! Conversions for the app's conversion worker, as WebAssembly: between Word, PowerPoint, Excel,
//! CSV and Markdown (`convertDocument`, `toMarkdown`), and editable Word documents rebuilt from
//! OCR results (`ocrToDocx`) and from a PDF's page layout (`pdfToDocx`).
//!
//! It reads and writes every format, so it's kept apart from the editors' modules
//! (`office-word-wasm`, `office-slides-wasm`, `office-sheets-wasm`), which each link one.

use office_wasm::err;
use wasm_bindgen::prelude::*;

mod convert;
mod ocr_docx;
mod pdf_docx;

pub use convert::{convert_document, to_markdown};
#[doc(hidden)]
pub use convert::{convert_inner, document_to_markdown, markdown_to_word, to_markdown_inner};
#[doc(hidden)]
pub use ocr_docx::ocr_document_to_docx;
#[doc(hidden)]
pub use pdf_docx::pdf_document_to_docx;

/// Reconstructs an editable Word document from structured OCR results.
#[wasm_bindgen(js_name = ocrToDocx)]
pub fn ocr_to_docx(json: &str) -> Result<Vec<u8>, JsError> {
    ocr_docx::ocr_document_to_docx(json).map_err(err)
}

/// Rebuilds an editable Word document from a PDF's page layout (`layout` in the PDF worker),
/// with the pictures' encoded bytes in `media` at the offsets the layout gives.
#[wasm_bindgen(js_name = pdfToDocx)]
pub fn pdf_to_docx(json: &str, media: &[u8]) -> Result<Vec<u8>, JsError> {
    pdf_docx::pdf_document_to_docx(json, media).map_err(err)
}
