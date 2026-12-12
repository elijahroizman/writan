//! Vision's text recognition (VNRecognizeTextRequest), in the languages asked for that it has.

use super::{
    despeckle, lerp, line_height, looks_like_a_word, pick_languages, resize, stretch_contrast,
    unscale, Gray, Plan, Pt, Quad, RawLine, RawWord,
};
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

/// How a page is read, in steps (`read_with_strategy`).
#[derive(Clone, Copy, Debug)]
pub struct Strategy {
    /// Faint text is made dark first, and specks of dust taken out (mod.rs `stretch_contrast`).
    pub contrast: bool,
    /// Pages are read at the fast level, in languages it reads.
    pub fast: Options,
    /// Lines the fast level finds shorter than this, in pixels, are read again from a bigger copy.
    /// 0 never does.
    pub small_text_px: f64,
    /// How tall that copy makes them.
    pub small_text_target_px: f64,
    /// How other languages, and pages the fast level finds nothing on, are read.
    pub accurate: Options,
    /// In other languages, the accurate level reads a copy scaled so lines are this tall, as the
    /// fast level measured them. 0 reads the page as it is.
    pub accurate_line_px: f64,
    /// The smallest text the accurate level looks for on that copy, in pixels.
    pub accurate_min_text_px: f64,
}

pub const STRATEGY: Strategy = Strategy {
    contrast: true,
    fast: Options {
        fast: true,
        correction: true,
        reuse: true,
    },
    small_text_px: 18.0,
    small_text_target_px: 36.0,
    accurate: Options {
        fast: false,
        correction: true,
        reuse: true,
    },
    accurate_line_px: 24.0,
    accurate_min_text_px: 6.0,
};

pub fn plan() -> Plan {
    Plan {
        // Vision scales big pictures down itself; this keeps a huge photo's copy in bounds.
        max_side: 6000,
        good_confidence: 45.0,
        careful: true,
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
    read_with_strategy(gray, langs, careful, STRATEGY)
}

/// Reads at the fast level where it can, as it's many times quicker than the accurate one, and
/// at the accurate level where it can't. Read carefully, the page is read at the accurate level.
pub fn read_with_strategy(
    gray: &Gray,
    langs: &[String],
    careful: bool,
    strategy: Strategy,
) -> Result<Vec<RawLine>, String> {
    let cleaned = strategy
        .contrast
        .then(|| stretch_contrast(gray).map(|g| despeckle(&g)))
        .flatten();
    let gray = cleaned.as_ref().unwrap_or(gray);
    if careful {
        return read_with(gray, langs, strategy.accurate, 6.0);
    }
    let fast_reads = !pick_languages(langs, supported(true)).is_empty() || langs.is_empty();
    // In languages the fast level doesn't read, this still finds where the lines are.
    let quick = read_with(gray, langs, strategy.fast, 6.0)?;
    let Some(height) = line_height(&quick) else {
        return Ok(quick);
    };
    if fast_reads {
        // Sideways text read upright looks like small lines of nonsense; that's for turning.
        if strategy.small_text_px > 0.0 && height < strategy.small_text_px && reads_as_words(&quick)
        {
            let factor = (strategy.small_text_target_px / height).min(3.0);
            let bigger = read_with(&resize(gray, factor), langs, strategy.fast, 6.0)?;
            return Ok(unscale(bigger, factor));
        }
        return Ok(quick);
    }
    if strategy.accurate_line_px > 0.0 && height > strategy.accurate_line_px {
        let factor = strategy.accurate_line_px / height;
        let lines = read_with(
            &resize(gray, factor),
            langs,
            strategy.accurate,
            strategy.accurate_min_text_px,
        )?;
        return Ok(unscale(lines, factor));
    }
    read_with(
        gray,
        langs,
        strategy.accurate,
        strategy.accurate_min_text_px,
    )
}

/// Whether most of what was read looks like words (mod.rs `looks_like_a_word`).
fn reads_as_words(lines: &[RawLine]) -> bool {
    let (words, all) = lines
        .iter()
        .flat_map(|l| &l.words)
        .fold((0, 0), |(w, a), word| {
            let n = word.text.chars().count();
            (w + if looks_like_a_word(&word.text) { n } else { 0 }, a + n)
        });
    words * 2 > all
}

/// The languages the fast level reads.
#[cfg(test)]
pub fn fast_languages() -> Vec<String> {
    supported(true).to_vec()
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

/// Reads `gray` once, looking for text at least `min_text_px` tall.
pub fn read_with(
    gray: &Gray,
    langs: &[String],
    options: Options,
    min_text_px: f64,
) -> Result<Vec<RawLine>, String> {
    autoreleasepool(|_| read_image(gray, langs, options, min_text_px))
}

fn read_image(
    gray: &Gray,
    langs: &[String],
    options: Options,
    min_text_px: f64,
) -> Result<Vec<RawLine>, String> {
    // The fast level finds the lines of languages it doesn't read, without reading them.
    let picked = pick_languages(langs, supported(options.fast));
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
    // The default skips text under 1/32 of the height, which is most of a page's text.
    request.setMinimumTextHeight((min_text_px / height as f64).min(1.0) as f32);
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
