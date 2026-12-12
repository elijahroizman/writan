//! Windows' text recognition (Windows.Media.Ocr). It reads one language at a time: the first one
//! asked for that Windows has, or else the languages of the person's Windows settings.

use super::{logical_order, looks_like_a_word, pick_languages, Gray, Plan, Quad, RawLine, RawWord};
use windows::core::HSTRING;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;

/// Windows gives no confidence, so a word counts as sure when it looks like a word, and unsure
/// when it doesn't, as on a page read the wrong way up (mod.rs `read_turned`).
fn confidence(word: &str) -> f64 {
    if looks_like_a_word(word) {
        90.0
    } else {
        10.0
    }
}

fn failed(error: windows::core::Error) -> String {
    format!("Windows couldn't read the page: {}", error.message())
}

/// Windows reads at one speed. Most of an upright page's words look like words; a page upside
/// down still reads as half words (`eul`, `ssone`), so it takes more than half to keep the
/// upright reading.
pub fn plan() -> Plan {
    Plan {
        max_side: OcrEngine::MaxImageDimension().unwrap_or(2600),
        good_confidence: 75.0,
        careful_below: None,
    }
}

/// The languages Windows has text recognition for, as BCP 47 tags.
pub fn languages() -> Vec<String> {
    OcrEngine::AvailableRecognizerLanguages()
        .and_then(|list| {
            list.into_iter()
                .map(|language| language.LanguageTag().map(|tag| tag.to_string()))
                .collect::<windows::core::Result<Vec<String>>>()
        })
        .unwrap_or_default()
}

fn engine(langs: &[String]) -> Result<OcrEngine, String> {
    for tag in pick_languages(langs, &languages()) {
        let language = Language::CreateLanguage(&HSTRING::from(tag)).map_err(failed)?;
        if let Ok(engine) = OcrEngine::TryCreateFromLanguage(&language) {
            return Ok(engine);
        }
    }
    OcrEngine::TryCreateFromUserProfileLanguages().map_err(|_| {
        "Windows can't read text in your languages. Add a language in Settings › Time & language."
            .into()
    })
}

pub fn read(gray: &Gray, langs: &[String], _careful: bool) -> Result<Vec<RawLine>, String> {
    let engine = engine(langs)?;
    let buffer = CryptographicBuffer::CreateFromByteArray(&gray.pixels).map_err(failed)?;
    let bitmap = SoftwareBitmap::CreateCopyFromBuffer(
        &buffer,
        BitmapPixelFormat::Gray8,
        gray.width as i32,
        gray.height as i32,
    )
    .map_err(failed)?;
    let result = engine
        .RecognizeAsync(&bitmap)
        .and_then(|operation| operation.join())
        .map_err(failed)?;
    let mut lines = Vec::new();
    for line in result.Lines().map_err(failed)? {
        let mut words = Vec::new();
        for word in line.Words().map_err(failed)? {
            let text = word.Text().map_err(failed)?.to_string();
            let rect = word.BoundingRect().map_err(failed)?;
            if text.trim().is_empty() {
                continue;
            }
            let text = text.trim().to_owned();
            words.push(RawWord {
                confidence: confidence(&text),
                text,
                quad: Quad::rect(
                    rect.X.into(),
                    rect.Y.into(),
                    rect.Width.into(),
                    rect.Height.into(),
                ),
            });
        }
        // Windows gives a right-to-left line's words from left to right.
        let words = logical_order(words);
        let Some(first) = words.first() else {
            continue;
        };
        let bounds = words.iter().fold(first.quad.bounds(), |b, w| {
            let q = w.quad.bounds();
            super::union([b, q])
        });
        let confidence = super::mean(words.iter().map(|w| w.confidence));
        lines.push(RawLine {
            text: words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" "),
            quad: Quad::rect(bounds.x, bounds.y, bounds.w, bounds.h),
            confidence,
            words,
        });
    }
    Ok(lines)
}
