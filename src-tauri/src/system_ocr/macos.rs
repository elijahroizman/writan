//! Vision's text recognition (VNRecognizeTextRequest), in the languages asked for that it has.

use super::{lerp, pick_languages, Gray, Pt, Quad, RawLine, RawWord};
use objc2::rc::autoreleasepool;
use objc2::AnyThread;
use objc2_core_foundation::{CFData, CGPoint};
use objc2_core_graphics::{
    CGBitmapInfo, CGColorRenderingIntent, CGColorSpace, CGDataProvider, CGImage,
};
use objc2_foundation::{NSArray, NSDictionary, NSRange, NSString};
use objc2_vision::{
    VNImageRequestHandler, VNRecognizeTextRequest, VNRecognizedText, VNRectangleObservation,
    VNRequest, VNRequestTextRecognitionLevel,
};

const FAILED: &str = "macOS couldn't read the page.";

/// How sure a reading of the upright page has to be to keep it (mod.rs `read_turned`).
pub const GOOD_CONFIDENCE: f64 = 45.0;

/// Vision scales big pictures down itself; this only keeps a huge photo's copy in bounds.
pub fn max_side() -> u32 {
    6000
}

fn supported(request: &VNRecognizeTextRequest) -> Vec<String> {
    // SAFETY: a plain method call on a request.
    unsafe { request.supportedRecognitionLanguagesAndReturnError() }
        .map(|list| list.iter().map(|tag| tag.to_string()).collect())
        .unwrap_or_default()
}

/// The languages Vision reads, as BCP 47 tags.
pub fn languages() -> Vec<String> {
    autoreleasepool(|_| {
        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
        supported(&request)
    })
}

pub fn recognize(gray: &Gray, langs: &[String]) -> Result<Vec<RawLine>, String> {
    autoreleasepool(|_| read(gray, langs))
}

fn read(gray: &Gray, langs: &[String]) -> Result<Vec<RawLine>, String> {
    let (width, height) = (gray.width as usize, gray.height as usize);
    let data = CFData::from_bytes(&gray.pixels);
    let provider = CGDataProvider::with_cf_data(Some(&data)).ok_or(FAILED)?;
    let space = CGColorSpace::new_device_gray().ok_or(FAILED)?;
    // SAFETY: the provider holds width × height bytes, one 8-bit gray pixel each, and there's
    // no decode array.
    let image = unsafe {
        CGImage::new(
            width,
            height,
            8,
            8,
            width,
            Some(&space),
            CGBitmapInfo(0),
            Some(&provider),
            std::ptr::null(),
            false,
            CGColorRenderingIntent::RenderingIntentDefault,
        )
    }
    .ok_or(FAILED)?;

    let request = VNRecognizeTextRequest::new();
    request.setRecognitionLevel(VNRequestTextRecognitionLevel::Accurate);
    request.setUsesLanguageCorrection(true);
    // Text a few pixels tall still counts; the default skips text under 1/32 of the height.
    request.setMinimumTextHeight((6.0 / height as f32).min(1.0));
    let supported = supported(&request);
    let picked = pick_languages(langs, &supported);
    if !picked.is_empty() {
        let tags: Vec<_> = picked.iter().map(|tag| NSString::from_str(tag)).collect();
        request.setRecognitionLanguages(&NSArray::from_retained_slice(&tags));
    }
    // One language is read as that language; with more, Vision works out which each line is in.
    request.setAutomaticallyDetectsLanguage(picked.len() != 1);

    // SAFETY: the options dictionary is empty.
    let handler = unsafe {
        VNImageRequestHandler::initWithCGImage_options(
            VNImageRequestHandler::alloc(),
            &image,
            &NSDictionary::new(),
        )
    };
    let base: &VNRequest = &request;
    handler
        .performRequests_error(&NSArray::from_slice(&[base]))
        .map_err(|error| format!("{FAILED} {}", error.localizedDescription()))?;

    let (w, h) = (width as f64, height as f64);
    // Vision measures from the bottom left, as a fraction of the picture.
    let point = |p: CGPoint| Pt {
        x: p.x * w,
        y: (1.0 - p.y) * h,
    };
    // SAFETY: corner getters on a finished observation.
    let quad = |o: &VNRectangleObservation| unsafe {
        Quad {
            tl: point(o.topLeft()),
            tr: point(o.topRight()),
            br: point(o.bottomRight()),
            bl: point(o.bottomLeft()),
        }
    };
    let mut lines = Vec::new();
    for observation in request.results().map(|r| r.to_vec()).unwrap_or_default() {
        let Some(best) = observation.topCandidates(1).firstObject() else {
            continue;
        };
        let text = best.string().to_string();
        let confidence = f64::from(best.confidence()) * 100.0;
        let line_quad = quad(&observation);
        let words = words(&best, &text, line_quad, confidence, &quad);
        if words.is_empty() {
            continue;
        }
        lines.push(RawLine {
            text: text.trim().to_owned(),
            quad: line_quad,
            confidence,
            words,
        });
    }
    Ok(lines)
}

/// The line's words, each boxed by Vision, or by its share of the line when Vision can't.
fn words(
    candidate: &VNRecognizedText,
    text: &str,
    line: Quad,
    confidence: f64,
    quad: &impl Fn(&VNRectangleObservation) -> Quad,
) -> Vec<RawWord> {
    let total = text.encode_utf16().count().max(1) as f64;
    let mut words = Vec::new();
    let mut at = 0usize;
    for part in text.split_inclusive(char::is_whitespace) {
        let start = at;
        at += part.encode_utf16().count();
        let word = part.trim_end();
        if word.is_empty() {
            continue;
        }
        let length = word.encode_utf16().count();
        // SAFETY: the range lies within the candidate's string.
        let boxed = unsafe { candidate.boundingBoxForRange_error(NSRange::new(start, length)) };
        let word_quad = match boxed {
            Ok(observation) => quad(&observation),
            Err(_) => {
                let (from, to) = (start as f64 / total, (start + length) as f64 / total);
                Quad {
                    tl: lerp(line.tl, line.tr, from),
                    tr: lerp(line.tl, line.tr, to),
                    br: lerp(line.bl, line.br, to),
                    bl: lerp(line.bl, line.br, from),
                }
            }
        };
        words.push(RawWord {
            text: word.to_owned(),
            quad: word_quad,
            confidence,
        });
    }
    words
}
