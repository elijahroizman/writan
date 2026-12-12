//! Text recognition with the system's own engine: Vision on macOS (macos.rs) and
//! Windows.Media.Ocr on Windows (windows.rs). Linux has none, and reads with Tesseract in the
//! frontend instead (src/lib/ocr/tesseract.ts).
//!
//! The frontend sends a page's pixels; this turns the page upright when its text is sideways or
//! upside down, has the engine read it, and sends back words, lines and paragraphs in the shape
//! Tesseract gives (src/lib/ocr/types.ts), boxed on the page as it was sent.

use serde::Serialize;
use std::sync::Mutex;
use std::time::Instant;
use tauri::ipc::{InvokeBody, Request};

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

#[cfg(target_os = "macos")]
use macos as engine;
#[cfg(windows)]
use windows as engine;

#[cfg(not(any(target_os = "macos", windows)))]
mod engine {
    use super::{Gray, Plan, RawLine};

    pub fn read(_: &Gray, _: &[String], _careful: bool) -> Result<Vec<RawLine>, String> {
        Err("This system has no text recognition of its own.".into())
    }
    pub fn plan() -> Plan {
        Plan {
            max_side: u32::MAX,
            good_confidence: 45.0,
            careful: false,
        }
    }
    pub fn languages() -> Vec<String> {
        Vec::new()
    }
}

/// How an engine reads a page.
#[derive(Clone, Copy, Debug)]
pub struct Plan {
    /// The longest side of the picture the engine is given; bigger pages are averaged down.
    pub max_side: u32,
    /// How sure a reading of the upright page has to be to keep it without trying it turned.
    pub good_confidence: f64,
    /// A page the quick reading finds next to nothing on, either way up, is read again
    /// carefully: `read`'s last argument is true.
    pub careful: bool,
}

/// An 8-bit grayscale picture, one byte per pixel, rows top to bottom.
pub struct Gray {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pt {
    pub x: f64,
    pub y: f64,
}

/// The corners of a box as the engine saw it, in pixels from the top left of its picture.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Quad {
    pub tl: Pt,
    pub tr: Pt,
    pub br: Pt,
    pub bl: Pt,
}

impl Quad {
    pub fn rect(x: f64, y: f64, w: f64, h: f64) -> Self {
        Quad {
            tl: Pt { x, y },
            tr: Pt { x: x + w, y },
            br: Pt { x: x + w, y: y + h },
            bl: Pt { x, y: y + h },
        }
    }

    fn map(&self, f: impl Fn(Pt) -> Pt) -> Self {
        Quad {
            tl: f(self.tl),
            tr: f(self.tr),
            br: f(self.br),
            bl: f(self.bl),
        }
    }

    fn bounds(&self) -> BBox {
        let xs = [self.tl.x, self.tr.x, self.br.x, self.bl.x];
        let ys = [self.tl.y, self.tr.y, self.br.y, self.bl.y];
        let x0 = xs.iter().copied().fold(f64::INFINITY, f64::min);
        let y0 = ys.iter().copied().fold(f64::INFINITY, f64::min);
        let x1 = xs.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        let y1 = ys.iter().copied().fold(f64::NEG_INFINITY, f64::max);
        BBox {
            x: x0,
            y: y0,
            w: x1 - x0,
            h: y1 - y0,
        }
    }

    /// From the top edge to the bottom one.
    fn height(&self) -> f64 {
        distance(self.tl, self.bl).max(distance(self.tr, self.br))
    }
}

fn distance(a: Pt, b: Pt) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

fn lerp(a: Pt, b: Pt, t: f64) -> Pt {
    Pt {
        x: a.x + (b.x - a.x) * t,
        y: a.y + (b.y - a.y) * t,
    }
}

/// The languages of `available` that best match `wanted`, in its order: the same tag, or else
/// the same language (`en-US` for `en-GB`).
fn pick_languages(wanted: &[String], available: &[String]) -> Vec<String> {
    let primary = |tag: &str| tag.split('-').next().unwrap_or("").to_ascii_lowercase();
    let mut picked: Vec<String> = Vec::new();
    for tag in wanted {
        let found = available
            .iter()
            .find(|s| s.eq_ignore_ascii_case(tag))
            .or_else(|| available.iter().find(|s| primary(s) == primary(tag)));
        if let Some(found) = found {
            if !picked.contains(found) {
                picked.push(found.clone());
            }
        }
    }
    picked
}

/// Whether `text` reads as a word or a number: letters, or digits, with punctuation only at its
/// ends. A page read the wrong way up gives words like `910Jeq` and `e6P!1q`.
#[cfg_attr(not(any(target_os = "macos", windows)), allow(dead_code))]
fn looks_like_a_word(text: &str) -> bool {
    let core = text
        .trim_start_matches(|c: char| "([{\"'“‘«¿¡".contains(c))
        .trim_end_matches(|c: char| ".,;:!?)]}\"'”’»…".contains(c));
    let Some(first) = core.chars().next() else {
        return false;
    };
    if first.is_alphabetic() {
        // Hyphens and apostrophes join words (well-known, don't); accents and vowel points ride on letters.
        core.chars().all(|c| {
            c.is_alphabetic()
                || "-'’·".contains(c)
                || matches!(c as u32, 0x0300..=0x036F | 0x0591..=0x05C7 | 0x064B..=0x065F)
        })
    } else if first.is_ascii_digit() {
        core.chars()
            .all(|c| c.is_ascii_digit() || ".,:/-%".contains(c))
    } else {
        false
    }
}

/// A line's words, given from left to right, in reading order: a line mostly in Hebrew or
/// Arabic reads from the right, with runs of other words (English, numbers) kept left to right.
#[cfg_attr(not(windows), allow(dead_code))]
fn logical_order(words: Vec<RawWord>) -> Vec<RawWord> {
    let rtl = words.iter().filter(|w| is_rtl(&w.text)).count();
    if rtl * 2 <= words.len() {
        return words;
    }
    let mut runs: Vec<Vec<RawWord>> = Vec::new();
    for word in words {
        match runs.last_mut() {
            Some(run) if !is_rtl(&word.text) && !is_rtl(&run[0].text) => run.push(word),
            _ => runs.push(vec![word]),
        }
    }
    runs.into_iter().rev().flatten().collect()
}

/// A word the engine read. `confidence` is 0 to 100.
pub struct RawWord {
    pub text: String,
    pub quad: Quad,
    pub confidence: f64,
}

/// A line the engine read, in reading order.
pub struct RawLine {
    pub text: String,
    pub quad: Quad,
    pub confidence: f64,
    pub words: Vec<RawWord>,
}

#[derive(Serialize, Clone, Copy, Debug, PartialEq)]
pub struct BBox {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct BaselineLine {
    x0: f64,
    y0: f64,
    x1: f64,
    y1: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Word {
    text: String,
    bbox: BBox,
    baseline: f64,
    baseline_line: BaselineLine,
    oriented_height_px: f64,
    confidence: f64,
    rtl: bool,
    font_size_px: f64,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Line {
    text: String,
    bbox: BBox,
    baseline: f64,
    confidence: f64,
    rtl: bool,
    words: Vec<Word>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Paragraph {
    text: String,
    bbox: BBox,
    confidence: f64,
    rtl: bool,
    lines: Vec<Line>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Block {
    bbox: BBox,
    confidence: f64,
    paragraphs: Vec<Paragraph>,
}

/// What a page reads as. The frontend adds its number and size in points.
#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Page {
    width_px: u32,
    height_px: u32,
    text: String,
    mean_confidence: f64,
    /// How far the page was turned clockwise to read it: 0, 90, 180 or 270.
    detected_rotation: u32,
    elapsed_ms: f64,
    blocks: Vec<Block>,
}

fn is_rtl(text: &str) -> bool {
    text.chars().any(|c| {
        matches!(c as u32,
            0x0590..=0x08FF | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
    })
}

/// Pixels in `channels` 1 (gray) or 4 (RGBA, over white) as gray.
fn to_gray(width: u32, height: u32, channels: u32, data: &[u8]) -> Result<Gray, String> {
    let count = width as usize * height as usize;
    if width == 0 || height == 0 || data.len() != count * channels as usize {
        return Err("The picture to recognize is the wrong size.".into());
    }
    let pixels = match channels {
        1 => data.to_vec(),
        4 => data
            .as_chunks::<4>()
            .0
            .iter()
            .map(|p| {
                let luma = (299 * p[0] as u32 + 587 * p[1] as u32 + 114 * p[2] as u32) / 1000;
                let alpha = p[3] as u32;
                ((luma * alpha + 255 * (255 - alpha)) / 255) as u8
            })
            .collect(),
        _ => return Err("The picture to recognize is the wrong size.".into()),
    };
    Ok(Gray {
        width,
        height,
        pixels,
    })
}

/// Fewer than this many dark pixels is a blank page.
fn has_ink(gray: &Gray) -> bool {
    gray.pixels.iter().filter(|&&p| p <= 230).take(40).count() >= 40
}

/// A smaller copy whose longer side is at most `max_side`, averaging the pixels it covers.
fn shrink(gray: &Gray, max_side: u32) -> (Gray, f64) {
    let longest = gray.width.max(gray.height);
    if longest <= max_side {
        return (
            Gray {
                width: gray.width,
                height: gray.height,
                pixels: gray.pixels.clone(),
            },
            1.0,
        );
    }
    let scale = max_side as f64 / longest as f64;
    let width = ((gray.width as f64 * scale).floor() as u32).max(1);
    let height = ((gray.height as f64 * scale).floor() as u32).max(1);
    let mut pixels = Vec::with_capacity(width as usize * height as usize);
    for y in 0..height {
        let sy0 = (y as f64 / scale) as u32;
        let sy1 = (((y + 1) as f64 / scale) as u32).clamp(sy0 + 1, gray.height);
        for x in 0..width {
            let sx0 = (x as f64 / scale) as u32;
            let sx1 = (((x + 1) as f64 / scale) as u32).clamp(sx0 + 1, gray.width);
            let mut sum = 0u32;
            for sy in sy0..sy1 {
                let row = sy as usize * gray.width as usize;
                for sx in sx0..sx1 {
                    sum += gray.pixels[row + sx as usize] as u32;
                }
            }
            pixels.push((sum / ((sy1 - sy0) * (sx1 - sx0))) as u8);
        }
    }
    (
        Gray {
            width,
            height,
            pixels,
        },
        width as f64 / gray.width as f64,
    )
}

/// A copy `factor` times the size, each pixel blended from the four nearest.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn resize(gray: &Gray, factor: f64) -> Gray {
    let width = ((gray.width as f64 * factor).round() as u32).max(1);
    let height = ((gray.height as f64 * factor).round() as u32).max(1);
    let (sw, sh) = (gray.width as usize, gray.height as usize);
    let mut pixels = Vec::with_capacity(width as usize * height as usize);
    for y in 0..height {
        let sy = ((y as f64 + 0.5) / factor - 0.5).clamp(0.0, (sh - 1) as f64);
        let (y0, fy) = (sy as usize, sy.fract());
        let y1 = (y0 + 1).min(sh - 1);
        for x in 0..width {
            let sx = ((x as f64 + 0.5) / factor - 0.5).clamp(0.0, (sw - 1) as f64);
            let (x0, fx) = (sx as usize, sx.fract());
            let x1 = (x0 + 1).min(sw - 1);
            let p = |x: usize, y: usize| gray.pixels[y * sw + x] as f64;
            let top = p(x0, y0) * (1.0 - fx) + p(x1, y0) * fx;
            let bottom = p(x0, y1) * (1.0 - fx) + p(x1, y1) * fx;
            pixels.push((top * (1.0 - fy) + bottom * fy).round() as u8);
        }
    }
    Gray {
        width,
        height,
        pixels,
    }
}

/// Faint text made dark: the paper (the most common shade, when it's light) becomes white and
/// the darkest five hundredths of a percent black. A page with any black text is left alone.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn stretch_contrast(gray: &Gray) -> Option<Gray> {
    let mut counts = [0usize; 256];
    for &p in &gray.pixels {
        counts[p as usize] += 1;
    }
    let paper = (0..256).max_by_key(|&v| counts[v]).unwrap_or(255);
    let mut seen = 0;
    let dark = (0..256)
        .find(|&v| {
            seen += counts[v];
            seen * 2000 >= gray.pixels.len()
        })
        .unwrap_or(0);
    // Dark paper, or text that's dark already.
    if paper < 128 || dark < 64 || paper <= dark + 16 {
        return None;
    }
    let (dark, paper) = (dark as f64, paper as f64);
    let map: Vec<u8> = (0..256)
        .map(|v| ((v as f64 - dark) / (paper - dark) * 255.0).clamp(0.0, 255.0) as u8)
        .collect();
    Some(Gray {
        width: gray.width,
        height: gray.height,
        pixels: gray.pixels.iter().map(|&p| map[p as usize]).collect(),
    })
}

/// Specks of dust taken out: each pixel the middle of the nine around it.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn despeckle(gray: &Gray) -> Gray {
    let (w, h) = (gray.width as usize, gray.height as usize);
    let mut pixels = gray.pixels.clone();
    for y in 1..h.saturating_sub(1) {
        for x in 1..w.saturating_sub(1) {
            let mut around = [0u8; 9];
            for (i, value) in around.iter_mut().enumerate() {
                *value = gray.pixels[(y + i / 3 - 1) * w + x + i % 3 - 1];
            }
            around.sort_unstable();
            pixels[y * w + x] = around[4];
        }
    }
    Gray {
        width: gray.width,
        height: gray.height,
        pixels,
    }
}

/// The typical height of the lines, in pixels.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn line_height(lines: &[RawLine]) -> Option<f64> {
    let mut heights: Vec<f64> = lines.iter().map(|l| l.quad.height()).collect();
    heights.sort_by(f64::total_cmp);
    heights.get(heights.len() / 2).copied()
}

/// Lines read from a copy `factor` times the size, boxed on the original.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn unscale(lines: Vec<RawLine>, factor: f64) -> Vec<RawLine> {
    let back = |p: Pt| Pt {
        x: p.x / factor,
        y: p.y / factor,
    };
    lines
        .into_iter()
        .map(|line| RawLine {
            quad: line.quad.map(back),
            words: line
                .words
                .into_iter()
                .map(|word| RawWord {
                    quad: word.quad.map(back),
                    ..word
                })
                .collect(),
            ..line
        })
        .collect()
}

/// `gray` turned `rotation` degrees clockwise.
fn rotate(gray: &Gray, rotation: u32) -> Gray {
    let (w, h) = (gray.width as usize, gray.height as usize);
    let src = &gray.pixels;
    match rotation {
        90 => {
            let mut pixels = vec![0; w * h];
            // Output (x, y) is source (y, h - 1 - x); the output is h wide.
            for y in 0..w {
                for x in 0..h {
                    pixels[y * h + x] = src[(h - 1 - x) * w + y];
                }
            }
            Gray {
                width: gray.height,
                height: gray.width,
                pixels,
            }
        }
        180 => Gray {
            width: gray.width,
            height: gray.height,
            pixels: src.iter().rev().copied().collect(),
        },
        270 => {
            let mut pixels = vec![0; w * h];
            // Output (x, y) is source (w - 1 - y, x).
            for y in 0..w {
                for x in 0..h {
                    pixels[y * h + x] = src[x * w + (w - 1 - y)];
                }
            }
            Gray {
                width: gray.height,
                height: gray.width,
                pixels,
            }
        }
        _ => Gray {
            width: gray.width,
            height: gray.height,
            pixels: src.clone(),
        },
    }
}

/// Where a point of the picture turned `rotation` clockwise lies on the `width` × `height`
/// picture before it was turned.
fn unrotate(p: Pt, rotation: u32, width: f64, height: f64) -> Pt {
    match rotation {
        90 => Pt {
            x: p.y,
            y: height - p.x,
        },
        180 => Pt {
            x: width - p.x,
            y: height - p.y,
        },
        270 => Pt {
            x: width - p.y,
            y: p.x,
        },
        _ => p,
    }
}

/// How much readable text a reading has: its characters, weighted by confidence.
fn score(lines: &[RawLine]) -> f64 {
    lines
        .iter()
        .flat_map(|line| &line.words)
        .map(|word| {
            word.text.chars().filter(|c| c.is_alphanumeric()).count() as f64 * word.confidence
                / 100.0
        })
        .sum()
}

fn mean_confidence(lines: &[RawLine]) -> f64 {
    let (sum, chars) =
        lines
            .iter()
            .flat_map(|line| &line.words)
            .fold((0.0, 0usize), |(sum, chars), word| {
                let n = word.text.chars().count();
                (sum + word.confidence * n as f64, chars + n)
            });
    if chars == 0 {
        0.0
    } else {
        sum / chars as f64
    }
}

/// A reading of the page upright is kept when it has at least this much text, as sure as the
/// plan's `good_confidence`.
const GOOD_CHARS: f64 = 20.0;

/// Reads `gray` upright, and turned when that reads little, keeping the turn that reads most.
fn read_turned(
    gray: &Gray,
    good_confidence: f64,
    read: &mut impl FnMut(&Gray) -> Result<Vec<RawLine>, String>,
) -> Result<(Vec<RawLine>, u32), String> {
    let upright = read(gray)?;
    let upright_score = score(&upright);
    if upright_score >= GOOD_CHARS && mean_confidence(&upright) >= good_confidence {
        return Ok((upright, 0));
    }
    let mut best = (upright, 0, upright_score);
    for rotation in [90, 270, 180] {
        let lines = read(&rotate(gray, rotation))?;
        let lines_score = score(&lines);
        if lines_score > best.2 * 1.5 {
            let good = lines_score >= GOOD_CHARS && mean_confidence(&lines) >= good_confidence;
            best = (lines, rotation, lines_score);
            // A turn that reads well is the one.
            if good {
                break;
            }
        }
    }
    Ok((best.0, best.1))
}

/// Lines that continue one another: little space between them, text of about the same height,
/// and overlapping across the page. Measured as the engine saw them, upright.
fn same_paragraph(above: &RawLine, below: &RawLine) -> bool {
    let a = above.quad.bounds();
    let b = below.quad.bounds();
    let (ha, hb) = (a.h.max(1.0), b.h.max(1.0));
    let gap = b.y - (a.y + a.h);
    gap > -0.5 * ha
        && gap < 0.8 * ha.max(hb)
        && ha.max(hb) / ha.min(hb) < 1.5
        && b.x < a.x + a.w
        && b.x + b.w > a.x
}

fn union(boxes: impl IntoIterator<Item = BBox>) -> BBox {
    let mut out: Option<(f64, f64, f64, f64)> = None;
    for b in boxes {
        let (x0, y0, x1, y1) = out.unwrap_or((b.x, b.y, b.x + b.w, b.y + b.h));
        out = Some((
            x0.min(b.x),
            y0.min(b.y),
            x1.max(b.x + b.w),
            y1.max(b.y + b.h),
        ));
    }
    let (x0, y0, x1, y1) = out.unwrap_or_default();
    BBox {
        x: x0,
        y: y0,
        w: x1 - x0,
        h: y1 - y0,
    }
}

fn mean(values: impl IntoIterator<Item = f64>) -> f64 {
    let (sum, n) = values
        .into_iter()
        .fold((0.0, 0usize), |(sum, n), v| (sum + v, n + 1));
    if n == 0 {
        0.0
    } else {
        sum / n as f64
    }
}

/// Words, lines and paragraphs as Tesseract gives them, boxed on the page as it was sent.
/// `to_page` takes a point of the picture the engine read to the page.
fn layout(lines: Vec<RawLine>, to_page: impl Fn(Pt) -> Pt) -> (Vec<Block>, String) {
    let mut groups: Vec<Vec<RawLine>> = Vec::new();
    for line in lines {
        if line.words.is_empty() {
            continue;
        }
        match groups.last_mut() {
            Some(group) if same_paragraph(group.last().unwrap(), &line) => group.push(line),
            _ => groups.push(vec![line]),
        }
    }
    let mut blocks = Vec::new();
    for group in groups {
        let lines: Vec<Line> = group
            .into_iter()
            .map(|line| {
                let font_size_px = line.quad.height().max(1.0);
                let words: Vec<Word> = line
                    .words
                    .into_iter()
                    .map(|word| {
                        let quad = word.quad.map(&to_page);
                        // The baseline sits about a fifth of the way up from the box's bottom,
                        // above the descenders.
                        let start = lerp(quad.tl, quad.bl, 0.8);
                        let end = lerp(quad.tr, quad.br, 0.8);
                        Word {
                            rtl: is_rtl(&word.text),
                            text: word.text,
                            bbox: quad.bounds(),
                            baseline: (start.y + end.y) / 2.0,
                            baseline_line: BaselineLine {
                                x0: start.x,
                                y0: start.y,
                                x1: end.x,
                                y1: end.y,
                            },
                            oriented_height_px: quad.height().max(1.0),
                            confidence: word.confidence,
                            font_size_px,
                        }
                    })
                    .collect();
                let quad = line.quad.map(&to_page);
                Line {
                    rtl: is_rtl(&line.text),
                    text: line.text,
                    bbox: quad.bounds(),
                    baseline: mean(words.iter().map(|w| w.baseline)),
                    confidence: line.confidence,
                    words,
                }
            })
            .collect();
        let text = lines
            .iter()
            .map(|l| l.text.as_str())
            .collect::<Vec<_>>()
            .join("\n");
        let bbox = union(lines.iter().map(|l| l.bbox));
        let confidence = mean(lines.iter().map(|l| l.confidence));
        blocks.push(Block {
            bbox,
            confidence,
            paragraphs: vec![Paragraph {
                rtl: is_rtl(&text),
                text,
                bbox,
                confidence,
                lines,
            }],
        });
    }
    let text = blocks
        .iter()
        .map(|b| b.paragraphs[0].text.as_str())
        .collect::<Vec<_>>()
        .join("\n\n");
    (blocks, text)
}

fn recognize_gray(
    gray: &Gray,
    langs: &[String],
    plan: Plan,
    read: &mut impl FnMut(&Gray, &[String], bool) -> Result<Vec<RawLine>, String>,
) -> Result<Page, String> {
    let start = Instant::now();
    let (width, height) = (gray.width, gray.height);
    let mut page = Page {
        width_px: width,
        height_px: height,
        text: String::new(),
        mean_confidence: 0.0,
        detected_rotation: 0,
        elapsed_ms: 0.0,
        blocks: Vec::new(),
    };
    if has_ink(gray) {
        let (small, scale) = shrink(gray, plan.max_side);
        let (mut lines, mut rotation) =
            read_turned(&small, plan.good_confidence, &mut |g| read(g, langs, false))?;
        if plan.careful && score(&lines) < GOOD_CHARS {
            let careful = read(&small, langs, true)?;
            if score(&careful) > score(&lines) {
                (lines, rotation) = (careful, 0);
            }
        }
        page.mean_confidence = mean_confidence(&lines);
        let (w, h) = (small.width as f64, small.height as f64);
        let (blocks, text) = layout(lines, |p| {
            let p = unrotate(p, rotation, w, h);
            Pt {
                x: p.x / scale,
                y: p.y / scale,
            }
        });
        page.blocks = blocks;
        page.text = text;
        page.detected_rotation = rotation;
    }
    page.elapsed_ms = start.elapsed().as_secs_f64() * 1000.0;
    Ok(page)
}

/// One page at a time: a page someone stopped waiting for still finishes, and shouldn't have a
/// second one beside it in memory.
static BUSY: Mutex<()> = Mutex::new(());

/// Reads the text in a picture. The body is its pixels; `x-width`, `x-height` and `x-channels`
/// (1 for gray, 4 for RGBA) describe them, and `x-langs` lists the languages to expect as
/// comma-separated BCP 47 tags, most likely first.
#[tauri::command(async)]
pub fn ocr_recognize(request: Request<'_>) -> Result<Page, String> {
    let header = |name: &str| request.headers().get(name).and_then(|v| v.to_str().ok());
    let number = |name: &str| -> Result<u32, String> {
        header(name)
            .and_then(|v| v.parse().ok())
            .ok_or_else(|| "The picture to recognize is the wrong size.".into())
    };
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("Expected the picture's pixels.".into());
    };
    let langs: Vec<String> = header("x-langs")
        .unwrap_or_default()
        .split(',')
        .map(str::trim)
        .filter(|tag| !tag.is_empty())
        .map(str::to_owned)
        .collect();
    let gray = to_gray(
        number("x-width")?,
        number("x-height")?,
        number("x-channels")?,
        bytes,
    )?;
    let _busy = BUSY.lock().unwrap_or_else(|e| e.into_inner());
    // Only the languages offered, as the system names them.
    let langs = pick_languages(&langs, &offered());
    recognize_gray(&gray, &langs, engine::plan(), &mut engine::read)
}

/// Languages the system reads that Writan doesn't offer with it: Arabic, which Vision reads only
/// at its slow accurate level, slower than Tesseract did. Left out on Windows too, to match.
const NOT_OFFERED: &[&str] = &["ar", "ars"];

/// The languages Writan reads with the system's recognition, as BCP 47 tags; none on Linux.
fn offered() -> Vec<String> {
    engine::languages()
        .into_iter()
        .filter(|tag| {
            let primary = tag.split('-').next().unwrap_or("").to_ascii_lowercase();
            !NOT_OFFERED.contains(&primary.as_str())
        })
        .collect()
}

#[tauri::command(async)]
pub fn ocr_languages() -> Vec<String> {
    offered()
}

#[cfg(test)]
mod tests {
    use super::*;

    const PLAN: Plan = Plan {
        max_side: 1000,
        good_confidence: 45.0,
        careful: false,
    };

    fn word(text: &str, x: f64, y: f64, w: f64, h: f64) -> RawWord {
        RawWord {
            text: text.into(),
            quad: Quad::rect(x, y, w, h),
            confidence: 90.0,
        }
    }

    fn line(words: Vec<RawWord>) -> RawLine {
        let quad = {
            let b = union(words.iter().map(|w| w.quad.bounds()));
            Quad::rect(b.x, b.y, b.w, b.h)
        };
        RawLine {
            text: words
                .iter()
                .map(|w| w.text.as_str())
                .collect::<Vec<_>>()
                .join(" "),
            quad,
            confidence: 90.0,
            words,
        }
    }

    #[test]
    fn rotations_map_back_to_the_page() {
        let gray = Gray {
            width: 3,
            height: 2,
            pixels: vec![0, 1, 2, 3, 4, 5],
        };
        for rotation in [0, 90, 180, 270] {
            let turned = rotate(&gray, rotation);
            let (w, h) = (turned.width as usize, turned.height as usize);
            for y in 0..h {
                for x in 0..w {
                    // The centre of a pixel of the turned picture lands on the centre of the
                    // pixel of the page it came from.
                    let p = unrotate(
                        Pt {
                            x: x as f64 + 0.5,
                            y: y as f64 + 0.5,
                        },
                        rotation,
                        3.0,
                        2.0,
                    );
                    let source = gray.pixels[p.y as usize * 3 + p.x as usize];
                    assert_eq!(turned.pixels[y * w + x], source, "{rotation}° at {x},{y}");
                }
            }
        }
    }

    #[test]
    fn rgba_is_read_over_white() {
        let gray = to_gray(2, 1, 4, &[0, 0, 0, 255, 0, 0, 0, 0]).unwrap();
        assert_eq!(gray.pixels, [0, 255]);
        assert!(to_gray(2, 1, 4, &[0; 7]).is_err());
        assert!(to_gray(2, 1, 3, &[0; 6]).is_err());
    }

    #[test]
    fn shrinking_keeps_the_proportions() {
        let gray = Gray {
            width: 400,
            height: 100,
            pixels: vec![128; 40_000],
        };
        let (small, scale) = shrink(&gray, 100);
        assert_eq!((small.width, small.height), (100, 25));
        assert_eq!(scale, 0.25);
        assert!(small.pixels.iter().all(|&p| p == 128));
        assert_eq!(shrink(&gray, 400).1, 1.0);
    }

    #[test]
    fn lines_close_together_make_a_paragraph() {
        let lines = vec![
            line(vec![
                word("A", 10.0, 10.0, 20.0, 20.0),
                word("title", 40.0, 10.0, 80.0, 20.0),
            ]),
            line(vec![word("First", 10.0, 80.0, 60.0, 20.0)]),
            line(vec![word("second", 10.0, 105.0, 60.0, 20.0)]),
            line(vec![word("Elsewhere", 400.0, 130.0, 90.0, 20.0)]),
        ];
        let (blocks, text) = layout(lines, |p| p);
        assert_eq!(text, "A title\n\nFirst\nsecond\n\nElsewhere");
        assert_eq!(blocks.len(), 3);
        assert_eq!(blocks[1].paragraphs[0].lines.len(), 2);
        let first = &blocks[0].paragraphs[0].lines[0].words[0];
        assert_eq!(
            first.bbox,
            BBox {
                x: 10.0,
                y: 10.0,
                w: 20.0,
                h: 20.0
            }
        );
        assert_eq!(first.baseline, 26.0);
        assert_eq!(first.oriented_height_px, 20.0);
    }

    #[test]
    fn sideways_pages_are_turned_and_boxed_on_the_page() {
        // A page 100 wide and 200 tall, whose text reads upright once turned 90° clockwise.
        let gray = Gray {
            width: 100,
            height: 200,
            pixels: vec![0; 20_000],
        };
        let mut seen = Vec::new();
        let page = recognize_gray(&gray, &[], PLAN, &mut |g, _, _| {
            seen.push((g.width, g.height));
            Ok(if g.width == 200 && seen.len() == 2 {
                vec![line(vec![
                    word("Sideways", 10.0, 20.0, 80.0, 10.0),
                    word("writing", 100.0, 20.0, 40.0, 10.0),
                    word("everywhere", 150.0, 20.0, 40.0, 10.0),
                ])]
            } else {
                vec![line(vec![word("x", 0.0, 0.0, 5.0, 5.0)])]
            })
        })
        .unwrap();
        // The first turn reads well, so the others aren't tried.
        assert_eq!(seen, [(100, 200), (200, 100)]);
        assert_eq!(page.detected_rotation, 90);
        assert_eq!(page.text, "Sideways writing everywhere");
        let word = &page.blocks[0].paragraphs[0].lines[0].words[0];
        // Turned back, the word runs down the page's left side.
        assert_eq!(
            word.bbox,
            BBox {
                x: 20.0,
                y: 110.0,
                w: 10.0,
                h: 80.0
            }
        );
        assert_eq!(
            (word.baseline_line.x0, word.baseline_line.y0),
            (28.0, 190.0)
        );
    }

    #[test]
    fn upright_text_is_read_once_and_blank_pages_not_at_all() {
        let gray = Gray {
            width: 300,
            height: 100,
            pixels: vec![0; 30_000],
        };
        let calls = std::cell::Cell::new(0);
        let mut read = |_: &Gray, _: &[String], _: bool| {
            calls.set(calls.get() + 1);
            Ok(vec![line(vec![word(
                "Plenty of readable text on this page",
                0.0,
                0.0,
                200.0,
                20.0,
            )])])
        };
        let page = recognize_gray(&gray, &[], PLAN, &mut read).unwrap();
        assert_eq!(page.detected_rotation, 0);
        assert_eq!(calls.get(), 1);
        let blank = Gray {
            width: 300,
            height: 100,
            pixels: vec![255; 30_000],
        };
        let page = recognize_gray(&blank, &[], PLAN, &mut read).unwrap();
        assert!(page.blocks.is_empty());
        assert_eq!(calls.get(), 1);
    }

    #[test]
    fn resizing_and_faint_text() {
        let gray = Gray {
            width: 4,
            height: 2,
            pixels: vec![0, 100, 200, 250, 0, 100, 200, 250],
        };
        let big = resize(&gray, 2.0);
        assert_eq!((big.width, big.height), (8, 4));
        assert_eq!((big.pixels[0], big.pixels[7]), (0, 250));
        let small = resize(&gray, 0.5);
        assert_eq!((small.width, small.height), (2, 1));

        // Gray ink on gray paper.
        let mut pixels = vec![236u8; 1000];
        pixels[..50].fill(168);
        let faint = Gray {
            width: 100,
            height: 10,
            pixels,
        };
        let dark = stretch_contrast(&faint).unwrap();
        assert_eq!((dark.pixels[0], dark.pixels[999]), (0, 255));
        // Black text needs nothing.
        let mut pixels = vec![255u8; 1000];
        pixels[..50].fill(0);
        let black = Gray {
            width: 100,
            height: 10,
            pixels,
        };
        assert!(stretch_contrast(&black).is_none());
        // Thin black text: few black pixels, more gray ones at its edges.
        let mut pixels = vec![255u8; 10_000];
        pixels[..5].fill(0);
        pixels[5..200].fill(150);
        let thin = Gray {
            width: 100,
            height: 100,
            pixels,
        };
        assert!(stretch_contrast(&thin).is_none());
        // A lone speck goes; a thick line stays.
        let mut pixels = vec![255u8; 100];
        pixels[33] = 0;
        pixels[60..90].fill(0);
        let clean = despeckle(&Gray {
            width: 10,
            height: 10,
            pixels,
        });
        assert_eq!((clean.pixels[33], clean.pixels[74]), (255, 0));
    }

    #[test]
    fn languages_match_by_tag_then_language() {
        let available: Vec<String> = ["en-US", "fr-FR", "zh-Hans", "zh-Hant"]
            .map(String::from)
            .into();
        let wanted: Vec<String> = ["en-GB", "he", "zh-Hans", "fr-FR", "en"]
            .map(String::from)
            .into();
        assert_eq!(
            pick_languages(&wanted, &available),
            ["en-US", "zh-Hans", "fr-FR"]
        );
    }

    #[test]
    fn words_upside_down_dont_look_like_words() {
        for word in [
            "dog.",
            "(lazy",
            "well-known",
            "don’t",
            "שלום",
            "مرحبا",
            "2026",
            "3.5%",
            "“Hi,”",
        ] {
            assert!(looks_like_a_word(word), "{word}");
        }
        for word in ["910Jeq", "e6P!1q", "•uounl", "pe)ilem", "", "."] {
            assert!(!looks_like_a_word(word), "{word}");
        }
    }

    #[test]
    fn right_to_left_lines_read_from_the_right() {
        let order = |texts: &[&str]| {
            let words = texts.iter().map(|t| word(t, 0.0, 0.0, 1.0, 1.0)).collect();
            logical_order(words)
                .into_iter()
                .map(|w| w.text)
                .collect::<Vec<_>>()
        };
        // As Windows gives them, left to right.
        assert_eq!(order(&["עולם", "שלום"]), ["שלום", "עולם"]);
        assert_eq!(
            order(&["Writan", "2026", "את", "אוהב", "אני"]),
            ["אני", "אוהב", "את", "Writan", "2026"]
        );
        assert_eq!(
            order(&["Hello", "world", "שלום"]),
            ["Hello", "world", "שלום"]
        );
    }

    #[test]
    fn hebrew_and_arabic_are_right_to_left() {
        assert!(is_rtl("שלום"));
        assert!(is_rtl("مرحبا"));
        assert!(!is_rtl("hello"));
    }
}

#[cfg(all(test, any(target_os = "macos", windows)))]
mod accuracy;
