//! Vision's text recognition (VNRecognizeTextRequest), in the languages asked for that it has.

use super::{lerp, pick_languages, Gray, Plan, Pt, Quad, RawLine, RawWord};
use objc2::rc::{autoreleasepool, Retained};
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
use std::cell::RefCell;
use std::sync::OnceLock;

const FAILED: &str = "macOS couldn't read the page.";

/// How Vision reads a page.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Options {
    /// The fast level instead of the accurate one.
    pub fast: bool,
    /// Vision's language correction, which fixes words against a dictionary.
    pub correction: bool,
    /// One request kept for every page, rather than a new one each time.
    pub reuse: bool,
}

/// The first reading of a page.
pub const QUICK: Options = Options {
    fast: false,
    correction: true,
    reuse: true,
};

/// The second reading of a page the first wasn't sure of (`Plan::careful_below`).
pub const CAREFUL: Options = Options {
    fast: false,
    correction: true,
    reuse: true,
};

pub fn plan() -> Plan {
    Plan {
        // Vision scales big pictures down itself; this keeps a huge photo's copy in bounds.
        max_side: 6000,
        good_confidence: 45.0,
        careful_below: None,
    }
}

fn level(fast: bool) -> VNRequestTextRecognitionLevel {
    if fast {
        VNRequestTextRecognitionLevel::Fast
    } else {
        VNRequestTextRecognitionLevel::Accurate
    }
}

/// The languages each level reads, asked once.
fn supported(fast: bool) -> &'static [String] {
    static LISTS: [OnceLock<Vec<String>>; 2] = [OnceLock::new(), OnceLock::new()];
    LISTS[usize::from(fast)].get_or_init(|| {
        autoreleasepool(|_| {
            let request = VNRecognizeTextRequest::new();
            request.setRecognitionLevel(level(fast));
            // SAFETY: a plain method call on a fresh request.
            unsafe { request.supportedRecognitionLanguagesAndReturnError() }
                .map(|list| list.iter().map(|tag| tag.to_string()).collect())
                .unwrap_or_default()
        })
    })
}

/// The languages Vision reads, as BCP 47 tags.
pub fn languages() -> Vec<String> {
    supported(false).to_vec()
}

pub fn read(gray: &Gray, langs: &[String], careful: bool) -> Result<Vec<RawLine>, String> {
    read_with(gray, langs, if careful { CAREFUL } else { QUICK })
}

/// Requests kept for reuse, by how they read and in which languages.
type Kept = Vec<(Options, Vec<String>, Retained<VNRecognizeTextRequest>)>;

thread_local! {
    static REQUESTS: RefCell<Kept> = const { RefCell::new(Vec::new()) };
}

fn request(options: Options, picked: &[String]) -> Retained<VNRecognizeTextRequest> {
    let make = || {
        let request = VNRecognizeTextRequest::new();
        request.setRecognitionLevel(level(options.fast));
        request.setUsesLanguageCorrection(options.correction);
        if !picked.is_empty() {
            let tags: Vec<_> = picked.iter().map(|tag| NSString::from_str(tag)).collect();
            request.setRecognitionLanguages(&NSArray::from_retained_slice(&tags));
        }
        // One language is read as that language; with more, Vision works out which each line
        // is in.
        request.setAutomaticallyDetectsLanguage(picked.len() != 1);
        request
    };
    if !options.reuse {
        return make();
    }
    REQUESTS.with_borrow_mut(|kept| {
        if let Some((_, _, request)) = kept.iter().find(|(o, p, _)| *o == options && p == picked) {
            return request.clone();
        }
        let request = make();
        kept.push((options, picked.to_vec(), request.clone()));
        request
    })
}

pub fn read_with(gray: &Gray, langs: &[String], options: Options) -> Result<Vec<RawLine>, String> {
    autoreleasepool(|_| read_image(gray, langs, options))
}

fn read_image(gray: &Gray, langs: &[String], mut options: Options) -> Result<Vec<RawLine>, String> {
    let mut picked = pick_languages(langs, supported(options.fast));
    // The fast level reads fewer languages; the others are read at the accurate one.
    if options.fast && picked.is_empty() && !pick_languages(langs, supported(false)).is_empty() {
        options.fast = false;
        picked = pick_languages(langs, supported(false));
    }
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

    let request = request(options, &picked);
    // Text a few pixels tall still counts; the default skips text under 1/32 of the height.
    request.setMinimumTextHeight((6.0 / height as f32).min(1.0));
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
