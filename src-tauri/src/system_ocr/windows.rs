//! Windows' text recognition (Windows.Media.Ocr). It reads one language at a time: the first one
//! asked for that Windows has, or else the languages of the person's Windows settings.

use super::{pick_languages, Gray, Quad, RawLine, RawWord};
use windows::core::HSTRING;
use windows::Globalization::Language;
use windows::Graphics::Imaging::{BitmapPixelFormat, SoftwareBitmap};
use windows::Media::Ocr::OcrEngine;
use windows::Security::Cryptography::CryptographicBuffer;

/// Windows gives no confidence, so every word it reads counts as this sure.
const CONFIDENCE: f64 = 90.0;

fn failed(error: windows::core::Error) -> String {
    format!("Windows couldn't read the page: {}", error.message())
}

pub fn max_side() -> u32 {
    OcrEngine::MaxImageDimension().unwrap_or(2600)
}

fn engine(langs: &[String]) -> Result<OcrEngine, String> {
    let available = OcrEngine::AvailableRecognizerLanguages()
        .and_then(|list| {
            list.into_iter()
                .map(|language| language.LanguageTag().map(|tag| tag.to_string()))
                .collect::<windows::core::Result<Vec<String>>>()
        })
        .map_err(failed)?;
    for tag in pick_languages(langs, &available) {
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

pub fn recognize(gray: &Gray, langs: &[String]) -> Result<Vec<RawLine>, String> {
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
            words.push(RawWord {
                text: text.trim().to_owned(),
                quad: Quad::rect(
                    rect.X.into(),
                    rect.Y.into(),
                    rect.Width.into(),
                    rect.Height.into(),
                ),
                confidence: CONFIDENCE,
            });
        }
        let Some(first) = words.first() else {
            continue;
        };
        let bounds = words.iter().fold(first.quad.bounds(), |b, w| {
            let q = w.quad.bounds();
            super::union([b, q])
        });
        lines.push(RawLine {
            text: line.Text().map_err(failed)?.to_string().trim().to_owned(),
            quad: Quad::rect(bounds.x, bounds.y, bounds.w, bounds.h),
            confidence: CONFIDENCE,
            words,
        });
    }
    Ok(lines)
}
