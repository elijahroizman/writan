//! Legacy binary PowerPoint (`.ppt`) conversion. This uses `office_oxide`, whose readers and
//! writers are much larger than the editing engine's own code, so it is a separate WebAssembly
//! module loaded only when a `.ppt` file is opened or converted.

mod outline;

use wasm_bindgen::prelude::*;

fn byte_array(bytes: &[u8]) -> js_sys::Uint8Array {
    let out = js_sys::Uint8Array::new_with_length(bytes.len() as u32);
    out.copy_from(bytes);
    out
}

/// Converts a legacy binary PowerPoint file (`.ppt`, a compound document) to `.pptx` bytes.
#[wasm_bindgen(js_name = convertLegacyPpt)]
pub fn convert_legacy_ppt(bytes: &js_sys::Uint8Array) -> Result<js_sys::Uint8Array, JsError> {
    let out = convert_ppt_bytes(bytes.to_vec()).map_err(|e| JsError::new(&e))?;
    Ok(byte_array(&out))
}

#[doc(hidden)]
pub fn convert_ppt_bytes(mut bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    outline::number_empty_texts(&mut bytes);
    let doc = office_oxide::Document::from_reader(std::io::Cursor::new(bytes), office_oxide::DocumentFormat::Ppt)
        .map_err(|e| format!("couldn't read this PowerPoint file: {e}"))?;
    if doc.format() != office_oxide::DocumentFormat::Ppt {
        return Err("this isn't a PowerPoint file".into());
    }
    // A PowerPoint 95 file has a stream of the same name in another format, which reads as no slides.
    if doc.as_ppt().is_none_or(|p| p.slides.is_empty()) {
        return Err("Writan can't read any slides in this file. It may be from PowerPoint 95 or older. \
                    Open it in PowerPoint or LibreOffice and save it as .pptx, and Writan can open that."
            .into());
    }
    let ir = doc.to_ir();
    drop(doc);
    let mut out = std::io::Cursor::new(Vec::new());
    office_oxide::create::create_from_ir_to_writer(&ir, office_oxide::DocumentFormat::Pptx, &mut out)
        .map_err(|e| format!("couldn't convert this PowerPoint file to .pptx: {e}"))?;
    Ok(out.into_inner())
}

#[cfg(test)]
mod tests {
    use super::*;

    const LEGACY: &[u8] = include_bytes!("../../../tests/stress/samples/legacy.ppt");
    const NO_SLIDES: &[u8] = include_bytes!("../../../tests/stress/samples/legacy-no-slides.ppt");

    #[test]
    fn a_file_with_no_slides_is_refused() {
        assert!(convert_ppt_bytes(LEGACY.to_vec()).is_ok());
        assert!(convert_ppt_bytes(NO_SLIDES.to_vec()).unwrap_err().contains("PowerPoint 95"));
    }

    #[test]
    fn text_after_an_empty_placeholder_is_kept() {
        let pptx = convert_ppt_bytes(LEGACY.to_vec()).unwrap();
        let doc = office_oxide::Document::from_reader(std::io::Cursor::new(pptx), office_oxide::DocumentFormat::Pptx).unwrap();
        let text = doc.plain_text();
        for kept in ["Quarterly results", "Sales rose in the north", "The plan for next year", "Hire two people"] {
            assert!(text.contains(kept), "{kept:?} is missing from {text:?}");
        }
    }

    #[test]
    fn damaged_files_do_not_panic() {
        for n in 0..LEGACY.len() / 7 {
            let mut bytes = LEGACY.to_vec();
            bytes[n * 7] ^= 0xFF;
            outline::number_empty_texts(&mut bytes);
            outline::number_empty_texts(&mut bytes[..n * 7]);
        }
    }
}
