//! Old binary PowerPoint (`.ppt`) files, converted to `.pptx`.
//!
//! It reads the file from Microsoft's published formats: [MS-PPT] for the deck, [MS-ODRAW] for what's
//! drawn on it, and [MS-CFB] for the file around them. It's a WebAssembly module of its own, loaded
//! only when a `.ppt` file is opened or converted.
//!
//! - [`file`] finds the newest copy of each part of the deck, and [`records`] reads what they're made of.
//! - [`deck`], [`shape`], [`style`] and [`text`] are the deck as the file has it.
//! - [`write`] and [`part`] write the `.pptx`, with [`geometry`], [`paint`] and [`picture`] for shapes.
//!   [`modern`] reads the little that newer versions keep only in their own way.

mod color;
mod deck;
mod file;
mod geometry;
mod modern;
mod package;
mod paint;
mod part;
mod picture;
mod records;
mod shape;
mod style;
mod text;
mod write;
mod xml;

#[cfg(test)]
mod tests;

use wasm_bindgen::prelude::*;

use text::Now;

fn byte_array(bytes: &[u8]) -> js_sys::Uint8Array {
    let out = js_sys::Uint8Array::new_with_length(bytes.len() as u32);
    out.copy_from(bytes);
    out
}

/// Converts a legacy binary PowerPoint file (`.ppt`, a compound document) to `.pptx` bytes.
#[wasm_bindgen(js_name = convertLegacyPpt)]
pub fn convert_legacy_ppt(bytes: &js_sys::Uint8Array) -> Result<js_sys::Uint8Array, JsError> {
    let date = js_sys::Date::new_0();
    let now = Now {
        year: date.get_full_year(),
        month: date.get_month() + 1,
        day: date.get_date(),
        weekday: date.get_day(),
        hour: date.get_hours(),
        minute: date.get_minutes(),
        second: date.get_seconds(),
    };
    let out = convert(bytes.to_vec(), now).map_err(|e| JsError::new(&e))?;
    Ok(byte_array(&out))
}

/// Converts a file, with dates that follow today's showing one that never changes.
#[doc(hidden)]
pub fn convert_ppt_bytes(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    convert(bytes, Now { year: 2026, month: 1, day: 2, weekday: 5, hour: 9, minute: 30, second: 0 })
}

fn convert(bytes: Vec<u8>, now: Now) -> Result<Vec<u8>, String> {
    let mut file = file::File::open(bytes)?;
    let pictures = std::mem::take(&mut file.pictures);
    let mut deck = deck::Deck::read(&file);
    // A PowerPoint 95 file has a stream of the same name in another format, which reads as no slides.
    if deck.slides.is_empty() {
        return Err("Writan can't read any slides in this file. It may be from PowerPoint 95 or older. \
                    Open it in PowerPoint or LibreOffice and save it as .pptx, and Writan can open that."
            .into());
    }
    // PowerPoint itself is slow long before this many.
    if deck.slides.len() > 10_000 {
        return Err("this presentation has too many slides to open".into());
    }
    write::write(&mut deck, &pictures, now)
}
