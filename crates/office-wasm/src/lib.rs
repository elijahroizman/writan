//! The document engine as the app uses it: WebAssembly classes for each kind of document, which
//! open bytes, draw pages as display lists (JSON), take editing commands and save.
//!
//! Text is measured by the app (`Host`), with the same fonts the page draws in, so what the
//! engine lays out is exactly what shows.

use office_engine::measure::{Font, Measurer, Metrics};
use wasm_bindgen::prelude::*;

/// Generates the shared `collabStart`/`collabStop`/`collabTake`/`collabReceive`/`collabPending`
/// and `save` bindings (and optional presence/remoteOverlay bindings) for a WASM document wrapper.
macro_rules! impl_wasm_doc_common {
    ($ty:ty) => {
        #[wasm_bindgen]
        impl $ty {
            /// Starts sharing the document as copy `client` (see `office_engine::collab`).
            #[wasm_bindgen(js_name = collabStart)]
            pub fn collab_start(&mut self, client: &str) {
                self.view.collab_start(client);
            }

            #[wasm_bindgen(js_name = collabStop)]
            pub fn collab_stop(&mut self) {
                self.view.collab_stop();
            }

            /// The changes made here since the last call, as JSON for the relay, if there are any.
            #[wasm_bindgen(js_name = collabTake)]
            pub fn collab_take(&mut self) -> Option<String> {
                self.view.collab_take().map(|v| v.to_string())
            }

            /// Applies a change from the relay (JSON); returns whether the document changed.
            #[wasm_bindgen(js_name = collabReceive)]
            pub fn collab_receive(&mut self, op: &str) -> bool {
                serde_json::from_str(op).is_ok_and(|op| self.view.collab_receive(&op))
            }

            /// Whether changes made here haven't come back from the relay yet.
            #[wasm_bindgen(js_name = collabPending)]
            pub fn collab_pending(&self) -> bool {
                self.view.collab_pending()
            }

            pub fn save(&mut self) -> Result<Vec<u8>, JsError> {
                self.view.save().map_err(err)
            }
        }
    };
    ($ty:ty, presence) => {
        impl_wasm_doc_common!($ty);

        #[wasm_bindgen]
        impl $ty {
            /// Where this copy's caret is, for the others (see the view's `collab_presence`).
            #[wasm_bindgen(js_name = collabPresence)]
            pub fn collab_presence(&self) -> String {
                self.view.collab_presence().to_string()
            }

            /// Where another copy's caret and selection show here, from what its `collabPresence` gave.
            #[wasm_bindgen(js_name = remoteOverlay)]
            pub fn remote_overlay(&mut self, presence: &str) -> String {
                let Ok(presence) = serde_json::from_str(presence) else { return "null".into() };
                let mut m = JsMeasurer(&self.host);
                json(&self.view.remote_overlay(&mut m, &presence))
            }
        }
    };
}
pub(crate) use impl_wasm_doc_common;

mod convert;
mod ocr_docx;
mod pdf_docx;
mod sheets;
mod slides;
mod word;

pub use convert::{convert_document, to_markdown};
#[doc(hidden)]
pub use convert::{convert_inner, document_to_markdown, markdown_to_word, to_markdown_inner};
#[doc(hidden)]
pub use ocr_docx::ocr_document_to_docx;
#[doc(hidden)]
pub use pdf_docx::pdf_document_to_docx;
pub use sheets::SheetsDoc;
pub use slides::SlidesDoc;
pub use word::WordDoc;
#[doc(hidden)]
pub use word::{byte_offset, utf16_offset};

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

#[wasm_bindgen]
extern "C" {
    /// The app's side: measures text with a canvas.
    pub type Host;

    /// The advance width of `text` in the CSS font `font`.
    #[wasm_bindgen(method)]
    fn width(this: &Host, font: &str, text: &str) -> f64;

    /// The font's ascent, descent and line gap, as `[ascent, descent, gap]`.
    #[wasm_bindgen(method)]
    fn metrics(this: &Host, font: &str) -> Vec<f64>;
}

/// The host as the engine's measurer.
pub(crate) struct JsMeasurer<'a>(pub &'a Host);

impl Measurer for JsMeasurer<'_> {
    fn width(&mut self, font: &Font, text: &str) -> f64 {
        self.0.width(&font.css(), text)
    }

    fn width_100(&mut self, _font_100: &Font, css_100: &str, text: &str) -> f64 {
        self.0.width(css_100, text)
    }

    fn metrics(&mut self, font: &Font) -> Metrics {
        let m = self.0.metrics(&font.css());
        Metrics {
            ascent: m.first().copied().unwrap_or(font.px() * 0.8),
            descent: m.get(1).copied().unwrap_or(font.px() * 0.2),
            gap: m.get(2).copied().unwrap_or(0.0),
        }
    }
}

pub(crate) fn json<T: serde::Serialize>(v: &T) -> String {
    serde_json::to_string(v).unwrap_or_else(|_| "null".into())
}

pub(crate) fn err(e: impl std::fmt::Display) -> JsError {
    JsError::new(&e.to_string())
}

/// Copies bytes straight into the JavaScript array handed back, without first making another
/// full-size Rust vector inside WebAssembly memory.
pub(crate) fn byte_array(bytes: &[u8]) -> js_sys::Uint8Array {
    let out = js_sys::Uint8Array::new_with_length(bytes.len() as u32);
    out.copy_from(bytes);
    out
}

/// Copies JavaScript bytes once into shared Rust memory. Taking the array itself, rather than a
/// borrowed slice, avoids wasm-bindgen first copying it into temporary WebAssembly memory: that
/// temporary peak never comes down, because WebAssembly memory does not shrink.
pub(crate) fn shared_bytes(bytes: &js_sys::Uint8Array) -> std::sync::Arc<[u8]> {
    let mut data = std::sync::Arc::new_uninit_slice(bytes.length() as usize);
    bytes.copy_to_uninit(std::sync::Arc::get_mut(&mut data).expect("a new Arc is unique"));
    // SAFETY: `copy_to_uninit` panics on a length mismatch and otherwise writes every byte.
    unsafe { data.assume_init() }
}

/// What kind of document some bytes are: `word`, `slides`, `sheets` or `csv`.
#[wasm_bindgen]
pub fn detect(bytes: &[u8], name: &str) -> Option<String> {
    office_core::detect(bytes, Some(name)).ok().map(|k| match k {
        office_core::Kind::Word => "word".into(),
        office_core::Kind::Slides => "slides".into(),
        office_core::Kind::Sheets => "sheets".into(),
        office_core::Kind::Csv => "csv".into(),
    })
}
