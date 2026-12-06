use office_pdf::{unpack_blob_slices, ImagePdfPageInput, OcrPageLayer, PdfDocumentInput};
use wasm_bindgen::prelude::*;

fn byte_array(bytes: &[u8]) -> js_sys::Uint8Array {
    let out = js_sys::Uint8Array::new_with_length(bytes.len() as u32);
    out.copy_from(bytes);
    out
}

#[wasm_bindgen(js_name = renderDocumentToPdf)]
pub fn render_document_to_pdf(
    doc_json: &str,
    media_pack: &js_sys::Uint8Array,
    font_pack: &js_sys::Uint8Array,
) -> Result<js_sys::Uint8Array, JsError> {
    let doc: PdfDocumentInput = serde_json::from_str(doc_json)?;
    let out = {
        let media_buf = media_pack.to_vec();
        let font_buf = font_pack.to_vec();
        let media = unpack_blob_slices(&media_buf).map_err(|e| JsError::new(&e))?;
        let fonts = unpack_blob_slices(&font_buf).map_err(|e| JsError::new(&e))?;
        office_pdf::render_document_to_pdf_slices(&doc, &media, &fonts).map_err(|e| JsError::new(&e))?
    };
    Ok(byte_array(&out))
}

#[wasm_bindgen(js_name = imagesToPdf)]
pub fn images_to_pdf(
    pages_json: &str,
    media_pack: &js_sys::Uint8Array,
    font_pack: &js_sys::Uint8Array,
) -> Result<js_sys::Uint8Array, JsError> {
    let pages: Vec<ImagePdfPageInput> = serde_json::from_str(pages_json)?;
    let out = {
        let media_buf = media_pack.to_vec();
        let font_buf = font_pack.to_vec();
        let media = unpack_blob_slices(&media_buf).map_err(|e| JsError::new(&e))?;
        let fonts = unpack_blob_slices(&font_buf).map_err(|e| JsError::new(&e))?;
        office_pdf::images_to_pdf_slices(&pages, &media, &fonts).map_err(|e| JsError::new(&e))?
    };
    Ok(byte_array(&out))
}

#[wasm_bindgen(js_name = inspectPdf)]
pub fn inspect_pdf_wasm(pdf_bytes: &js_sys::Uint8Array) -> Result<String, JsError> {
    let pdf_buf = pdf_bytes.to_vec();
    let info = office_pdf::inspect_pdf(&pdf_buf).map_err(|e| JsError::new(&e))?;
    Ok(serde_json::to_string(&info)?)
}

#[wasm_bindgen(js_name = injectOcrTextLayer)]
pub fn inject_ocr_text_layer_wasm(
    pdf_bytes: &js_sys::Uint8Array,
    layers_json: &str,
    font_pack: &js_sys::Uint8Array,
    allow_signed: Option<bool>,
) -> Result<js_sys::Uint8Array, JsError> {
    let layers: Vec<OcrPageLayer> = serde_json::from_str(layers_json)?;
    let out = {
        let pdf_buf = pdf_bytes.to_vec();
        let font_buf = font_pack.to_vec();
        let fonts = unpack_blob_slices(&font_buf).map_err(|e| JsError::new(&e))?;
        office_pdf::inject_ocr_text_layer_slices(&pdf_buf, &layers, &fonts, allow_signed.unwrap_or(false)).map_err(|e| JsError::new(&e))?
    };
    Ok(byte_array(&out))
}
