use office_pdf::{unpack_blob_slices, GlyphFontInput, ImagePdfPageInput, OcrPageLayer, PdfDocumentInput, TextBoxInput};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;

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

/// Renders packed sheet pages (see `office-sheets`' `printPage`) into the page transforms and
/// styles of `doc_json`; the document's `items` are empty and only one page's bytes are copied
/// into the wasm at a time.
#[wasm_bindgen(js_name = renderSheetPages)]
pub fn render_sheet_pages(doc_json: &str, pages: &js_sys::Array, font_pack: &js_sys::Uint8Array) -> Result<js_sys::Uint8Array, JsError> {
    let doc: PdfDocumentInput = serde_json::from_str(doc_json)?;
    let packed = doc.pages.iter().map(|p| 1 + p.parts.iter().filter(|part| part.packed).count()).sum::<usize>();
    if pages.length() as usize != packed {
        return Err(JsError::new("Sheet page count does not match the document"));
    }
    let out = {
        let font_buf = font_pack.to_vec();
        let fonts = unpack_blob_slices(&font_buf).map_err(|e| JsError::new(&e))?;
        office_pdf::render_sheet_pages(&doc, &fonts, |index| {
            pages.get(index as u32).dyn_into::<js_sys::Uint8Array>().ok().map(|a| a.to_vec())
        })
        .map_err(|e| JsError::new(&e))?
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

/// The outlines of texts, for WordArt: `[{ font, text, rtl }]` to `[{ width, d } | null]`.
#[wasm_bindgen(js_name = textOutlines)]
pub fn text_outlines(requests: &str, font_pack: &js_sys::Uint8Array) -> Result<String, JsError> {
    let requests: Vec<office_pdf::OutlineRequest> = serde_json::from_str(requests)?;
    let font_buf = font_pack.to_vec();
    let fonts = unpack_blob_slices(&font_buf).map_err(|e| JsError::new(&e))?;
    Ok(serde_json::to_string(&office_pdf::text_outlines(&requests, &fonts))?)
}

#[wasm_bindgen(js_name = inspectPdf)]
pub fn inspect_pdf_wasm(pdf_bytes: &js_sys::Uint8Array, password: &str) -> Result<String, JsError> {
    let pdf_buf = pdf_bytes.to_vec();
    let info = office_pdf::inspect_pdf(&pdf_buf, password).map_err(|e| JsError::new(&e))?;
    Ok(serde_json::to_string(&info)?)
}

#[wasm_bindgen(js_name = injectOcrTextLayer)]
pub fn inject_ocr_text_layer_wasm(
    pdf_bytes: &js_sys::Uint8Array,
    layers_json: &str,
    font_pack: &js_sys::Uint8Array,
    allow_signed: bool,
    password: &str,
) -> Result<js_sys::Uint8Array, JsError> {
    let layers: Vec<OcrPageLayer> = serde_json::from_str(layers_json)?;
    let out = {
        let pdf_buf = pdf_bytes.to_vec();
        let font_buf = font_pack.to_vec();
        let fonts = unpack_blob_slices(&font_buf).map_err(|e| JsError::new(&e))?;
        office_pdf::inject_ocr_text_layer(&pdf_buf, &layers, &fonts, allow_signed, password).map_err(|e| JsError::new(&e))?
    };
    Ok(byte_array(&out))
}

/// A form field's or text box's text as a one-page PDF (`office-pdf`'s `text_box_to_pdf`):
/// `[pdf, letters no font in the pack has]`.
#[wasm_bindgen(js_name = textBoxToPdf)]
pub fn text_box_to_pdf(box_json: &str, font_pack: &js_sys::Uint8Array) -> Result<js_sys::Array, JsError> {
    let input: TextBoxInput = serde_json::from_str(box_json)?;
    let font_buf = font_pack.to_vec();
    let fonts = unpack_blob_slices(&font_buf).map_err(|e| JsError::new(&e))?;
    let (pdf, missing) = office_pdf::text_box_to_pdf(&input, &fonts).map_err(|e| JsError::new(&e))?;
    Ok(js_sys::Array::of2(&byte_array(&pdf), &JsValue::from_str(&missing)))
}

/// One TrueType font made of chosen letters from the pack's fonts (`office-pdf`'s `glyph_font`):
/// `[font, letters no font in the pack has]`.
#[wasm_bindgen(js_name = glyphFont)]
pub fn glyph_font(input_json: &str, font_pack: &js_sys::Uint8Array) -> Result<js_sys::Array, JsError> {
    let input: GlyphFontInput = serde_json::from_str(input_json)?;
    let font_buf = font_pack.to_vec();
    let fonts = unpack_blob_slices(&font_buf).map_err(|e| JsError::new(&e))?;
    let (font, missing) = office_pdf::glyph_font(&input, &fonts).map_err(|e| JsError::new(&e))?;
    Ok(js_sys::Array::of2(&byte_array(&font), &JsValue::from_str(&missing)))
}
