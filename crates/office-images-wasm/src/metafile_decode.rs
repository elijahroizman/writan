//! Windows metafile (EMF, EMF+, WMF, and gzip-compressed EMZ/WMZ) to SVG conversion.
//!
//! EMF and EMF+ go through `metafile-emf` + `metafile-svg` (full GDI and GDI+ playback with
//! resource limits). WMF goes through `wmf-core` (MS-WMF playback with standard object-table
//! reuse when deleting selected objects).

use flate2::read::GzDecoder;
use metafile_core::{MetafileError, Rect, RenderOptions, ResourceLimits};
use metafile_emf::EmfPlaybackResult;
use metafile_svg::SvgRenderer;
use std::borrow::Cow;
use std::io::Read;

/// Maximum input bytes accepted (plain or gunzipped).
const MAX_INPUT_BYTES: usize = 64 * 1024 * 1024;
/// Maximum natural size for a metafile without a declared physical frame (such as a non-placeable
/// WMF whose logical coordinates are in twips).
const MAX_NATURAL: f64 = 1600.0;
/// Maximum output SVG width or height in CSS pixels.
const MAX_DISPLAY_DIM: f64 = 16_384.0;
/// Maximum SVG output size from WMF conversion.
const MAX_SVG_BYTES: usize = 64 * 1024 * 1024;

/// How many times an EMF is mended and played again before it's given up on.
const MAX_MENDS: usize = 16;

/// Rendered SVG markup and CSS pixel display dimensions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MetafileSvg {
    pub svg: Vec<u8>,
    pub width: u32,
    pub height: u32,
}

/// Converts a Windows metafile (EMF, EMF+, WMF, EMZ, or WMZ) into self-contained SVG markup.
pub fn convert_metafile_bytes(bytes: &[u8]) -> Result<MetafileSvg, String> {
    let data = maybe_gunzip(bytes)?;
    if data.len() < 18 || data.len() > MAX_INPUT_BYTES {
        return Err("This drawing is not a valid Windows metafile.".into());
    }

    if is_emf(&data) {
        convert_emf(&data)
    } else if is_wmf(&data) {
        convert_wmf(&data)
    } else {
        Err("This drawing is not a Windows metafile.".into())
    }
}

fn convert_emf(data: &[u8]) -> Result<MetafileSvg, String> {
    let limits = ResourceLimits {
        max_input_bytes: MAX_INPUT_BYTES,
        max_dimension: MAX_DISPLAY_DIM as u32,
        max_pixels: (MAX_DISPLAY_DIM as u64) * (MAX_DISPLAY_DIM as u64),
        max_svg_bytes: MAX_SVG_BYTES,
        // Enough to hear about what was left out (`leaves_out`) after hundreds of notes on smoothing.
        max_diagnostics: 10_000,
        ..ResourceLimits::default()
    };
    // Every pass below goes over the records and may copy them, so the library's limit holds first.
    if emf_records(data).take(limits.max_records + 1).count() > limits.max_records {
        return Err("This drawing has too many records.".into());
    }
    let options = RenderOptions { strict: false, limits };

    let (data, cutouts) = draw_cutouts(draw_fills(data));
    let (res, renderer) = play_emf(&drop_ignored_sizes(data), &options)?;

    let (width, height) = display_size(res.physical_size, res.output_bounds.or_else(|| renderer.drawing_bounds()));
    let svg = renderer
        .finish(res.output_bounds, Some((f64::from(width), f64::from(height))))
        .map_err(|e| format!("couldn't build SVG from EMF metafile: {e}"))?;
    let svg = svg.replace(" stroke=\"none\" stroke-width=\"0\" stroke-linecap=\"butt\" stroke-linejoin=\"miter\"", " stroke=\"none\"");

    let svg = if cutouts { mask_images(&svg) } else { svg };
    let svg = pass_on_baselines(clip_images(&nest_clips(&svg)).into_owned());

    Ok(MetafileSvg { svg: svg.into_bytes(), width, height })
}

/// `metafile-svg` writes a clip inside a clip as a clipped group in the `<clipPath>`. SVG allows no
/// groups there, so browsers clip everything away. A clip on the `<clipPath>` itself means the same.
fn nest_clips(svg: &str) -> Cow<'_, str> {
    const GROUP: &str = "\"><g clip-path=\"url(#clip";
    if !svg.contains(GROUP) {
        return Cow::Borrowed(svg);
    }
    let mut out = String::with_capacity(svg.len());
    let mut rest = svg;
    while let Some(at) = rest.find("<clipPath ") {
        let Some(end) = rest[at..].find("</clipPath>").map(|e| at + e) else { break };
        out.push_str(&rest[..at]);
        let clip = &rest[at..end];
        match (clip.split_once(GROUP), clip.strip_suffix("</g>")) {
            (Some((open, inner)), Some(_)) => {
                out.push_str(open);
                out.push_str("\" clip-path=\"url(#clip");
                out.push_str(&inner[..inner.len() - "</g>".len()]);
            }
            _ => out.push_str(clip),
        }
        rest = &rest[end..];
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// `metafile-svg` clips a bitmap on the `<image>` that also has the bitmap's `transform`, which then
/// moves and scales the clip too. A clip on a group around it is measured in the drawing.
fn clip_images(svg: &str) -> Cow<'_, str> {
    let mut out = String::new();
    let mut rest = svg;
    while let Some(at) = rest.find("<image ") {
        let Some(end) = rest[at..].find("/>").map(|e| at + e) else { break };
        let image = &rest[at..end];
        let after_transform = image.find(" transform=\"").and_then(|t| Some(t + image[t + 12..].find('"')? + 13));
        match after_transform.map(|t| image.split_at(t)).filter(|(_, clip)| !clip.is_empty()) {
            Some((image, clip)) => {
                out.push_str(&rest[..at]);
                out.push_str("<g");
                out.push_str(clip);
                out.push('>');
                out.push_str(image);
                out.push_str("/></g>");
            }
            None => out.push_str(&rest[..end + 2]),
        }
        rest = &rest[end + 2..];
    }
    if out.is_empty() {
        return Cow::Borrowed(svg);
    }
    out.push_str(rest);
    Cow::Owned(out)
}

/// `metafile-svg` says on the `<text>` that its position is the top of the letters, then places each
/// letter in a `<tspan>`. WebKitGTK doesn't pass that on to them, so it drew the text a line too high,
/// where a table cell's clip cuts it off.
fn pass_on_baselines(mut svg: String) -> String {
    if svg.contains("<tspan ") {
        if let Some(open) = svg.find('>') {
            svg.insert_str(open + 1, "<style>tspan{dominant-baseline:inherit}</style>");
        }
    }
    svg
}

const EMR_COMMENT: u32 = 70;
const EMR_BITBLT: u32 = 76;
const EMR_STRETCHDIBITS: u32 = 81;
const EMR_EXTTEXTOUT: std::ops::RangeInclusive<u32> = 83..=84;
/// A record type that doesn't exist, which playback passes over.
const EMR_NOTHING: u32 = 0x7fff;
const EMF_PLUS_HEADER: u16 = 0x4001;
/// What follows, up to the next EMF+ record, is drawn with ordinary records only.
const EMF_PLUS_GET_DC: u16 = 0x4004;

/// Excel fills a table's cells and draws its grid with `BitBlt`s that copy the brush and have no
/// bitmap, which `metafile-emf` passes over. Each becomes the rectangle it is, in the room its
/// record has: save the state, take the pen that draws nothing, draw it, and put the state back.
fn draw_fills(data: &[u8]) -> Cow<'_, [u8]> {
    const PATCOPY: u32 = 0x00f0_0021;
    let mut out = Cow::Borrowed(data);
    for range in emf_records(data) {
        let record = &data[range.clone()];
        // The operation is at 40, and the size of the bitmap's header at 88.
        if u32_at(record, 0) != Some(EMR_BITBLT) || u32_at(record, 40) != Some(PATCOPY) || u32_at(record, 88) != Some(0) {
            continue;
        }
        let [x, y, width, height] = [24, 28, 32, 36].map(|at| u32_at(record, at).unwrap_or(0));
        let null_pen = 0x8000_0008;
        let drawn = [33, 8, 37, 12, null_pen, 43, 24, x, y, x.wrapping_add(width), y.wrapping_add(height), 34, 12, u32::MAX];
        let rest = record.len() - drawn.len() * 4;
        let place = &mut out.to_mut()[range];
        for (at, value) in drawn.into_iter().chain([EMR_NOTHING, rest as u32]).enumerate() {
            place[at * 4..at * 4 + 4].copy_from_slice(&value.to_le_bytes());
        }
    }
    out
}

/// Windows draws a picture that isn't a rectangle, such as an option button's circle, as two bitmaps in
/// one place: one of two colors that turns what's under the picture black (`SRCAND`), then the picture,
/// black around it (`SRCPAINT`). The first's other color is white, or the one that's there already.
/// `metafile-emf` draws only bitmaps that are copied, so both become that, the first in white where it
/// was black, and black elsewhere: a mask for the second (`mask_images`). Also says whether there were any.
fn draw_cutouts(mut data: Cow<'_, [u8]>) -> (Cow<'_, [u8]>, bool) {
    const SRCCOPY: u32 = 0x00cc_0020;
    const SRCPAINT: u32 = 0x00ee_0086;
    const SRCAND: u32 = 0x0088_00c6;
    let mut found = Vec::new();
    let mut last: Option<(std::ops::Range<usize>, WholeBitmap)> = None;
    for range in emf_records(&data) {
        let record = &data[range.clone()];
        let bitmap = WholeBitmap::read(record);
        if let (Some((mask_at, mask)), Some(picture)) = (last.take(), &bitmap) {
            if (mask.operation, mask.bits, picture.operation) == (SRCAND, 1, SRCPAINT) && picture.bits >= 24 && mask.place == picture.place
            {
                found.push((mask_at, mask, range.start));
            }
        }
        last = bitmap.map(|b| (range, b));
    }
    for (at, mask, picture) in &found {
        let data = data.to_mut();
        data[picture + 68..picture + 72].copy_from_slice(&SRCCOPY.to_le_bytes());
        let record = &mut data[at.clone()];
        let [x, y, width, height] = mask.place;
        let [header, header_len, bits, bits_len] = mask.parts.map(|v| v as u32);
        let copied = [x, y, 0, 0, width, height, header, header_len, bits, bits_len, 0, SRCCOPY, width, height];
        record[..4].copy_from_slice(&EMR_STRETCHDIBITS.to_le_bytes());
        for (i, value) in copied.into_iter().enumerate() {
            record[24 + i * 4..28 + i * 4].copy_from_slice(&value.to_le_bytes());
        }
        let colors = mask.parts[0] + 40;
        for color in record[colors..colors + 8].as_chunks_mut::<4>().0 {
            let shows = color[..3] == [0; 3];
            color[..3].fill(if shows { 0xff } else { 0 });
        }
    }
    (data, !found.is_empty())
}

/// A bitmap that a record draws all of, at its own size, and that `metafile-emf` can read.
struct WholeBitmap {
    operation: u32,
    /// Where it's drawn: x, y, width and height.
    place: [u32; 4],
    bits: u32,
    /// Where its header and pixels are in the record, each with its length.
    parts: [usize; 4],
}

impl WholeBitmap {
    fn read(record: &[u8]) -> Option<WholeBitmap> {
        let at = |at: usize| u32_at(record, at);
        // The operation, the place, the source's corner, how its colors are given, and the parts.
        let (operation, place, corner, usage, parts) = match at(0)? {
            EMR_BITBLT => (40, [24, 28, 32, 36], [44, 48], 80, 84),
            EMR_STRETCHDIBITS if at(40) == at(72) && at(44) == at(76) => (68, [24, 28, 72, 76], [32, 36], 64, 48),
            _ => return None,
        };
        let [x, y, width, height] = place.map(at);
        let (width, height) = (width?, height?);
        let [header, header_len, start, len] = [0, 4, 8, 12].map(|i| at(parts + i).map(|v| v as usize));
        let (header, header_len, start, len) = (header?, header_len?, start?, len?);
        let info = record.get(header..header.checked_add(header_len)?)?;
        let bits = u32_at(info, 12)?.checked_sub(1)? >> 16;
        let colors = if bits == 1 { 8 } else { 0 };
        let row = (u64::from(width) * u64::from(bits)).div_ceil(32) * 4;
        let needed = row.checked_mul(u64::from(height))?;
        let said = u32_at(info, 20)?;
        let whole = corner.map(at) == [Some(0); 2]
            && at(usage) == Some(0)
            && matches!(bits, 1 | 24 | 32)
            && u32_at(info, 0) == Some(40)
            && header_len == 40 + colors
            && [u32_at(info, 4)?, u32_at(info, 8)?, u32_at(info, 16)?] == [width, height, 0]
            && (1..=MAX_DISPLAY_DIM as u32).contains(&width)
            && (1..=MAX_DISPLAY_DIM as u32).contains(&height)
            && (said == 0 || u64::from(said) >= needed)
            && matches!(u32_at(info, 32)?, 0 | 2)
            && len as u64 >= needed
            && record.get(start..start.checked_add(len)?).is_some();
        whole.then_some(WholeBitmap {
            operation: at(operation)?,
            place: [x?, y?, width, height],
            bits,
            parts: [header, header_len, start, len],
        })
    }
}

/// Makes the first of two bitmaps in the same place the mask of the second, as `draw_cutouts` left them.
fn mask_images(svg: &str) -> String {
    /// An image, what places and clips it, and where it ends.
    fn image_at(svg: &str, at: usize) -> Option<(&str, &str, usize)> {
        let end = at + svg[at..].find("/>")? + 2;
        let image = &svg[at..end];
        Some((image, &image[image.find(" transform=\"")?..], end))
    }
    let mut out = String::with_capacity(svg.len());
    let (mut rest, mut masks) = (svg, 0);
    while let Some(at) = rest.find("<image ") {
        let Some((mask, place, end)) = image_at(rest, at) else { break };
        out.push_str(&rest[..at]);
        let next = rest[end..].starts_with("<image ").then(|| image_at(rest, end)).flatten();
        rest = match next.filter(|(_, next_place, _)| *next_place == place) {
            Some((picture, _, end)) => {
                out.push_str(&format!("<mask id=\"cutout{masks}\">{mask}</mask><g mask=\"url(#cutout{masks})\">{picture}</g>"));
                masks += 1;
                &rest[end..]
            }
            None => {
                out.push_str(mask);
                &rest[end..]
            }
        };
    }
    out.push_str(rest);
    out
}

/// A drawing's window and viewport sizes scale it only in the two mapping modes made for that.
/// Windows ignores them in any other, as in the picture Word saves of an embedded document, but
/// `metafile-emf` scales by them, which shrinks the drawing to nothing.
fn drop_ignored_sizes(mut data: Cow<'_, [u8]>) -> Cow<'_, [u8]> {
    const SET_WINDOW_SIZE: u32 = 9;
    const SET_VIEWPORT_SIZE: u32 = 11;
    const SET_MAP_MODE: u32 = 17;
    const SCALE_VIEWPORT_SIZE: u32 = 31;
    const SCALE_WINDOW_SIZE: u32 = 32;
    const SAVE_DC: u32 = 33;
    const RESTORE_DC: u32 = 34;
    let scales = |mode: u32| matches!(mode, 7 | 8);
    let (mut mode, mut saved, mut ignored) = (1, Vec::new(), Vec::new());
    for range in emf_records(&data) {
        let record = &data[range.clone()];
        let value = u32_at(record, 8).unwrap_or(0);
        match u32_at(record, 0) {
            Some(SET_MAP_MODE) => mode = value,
            Some(SAVE_DC) => saved.push(mode),
            Some(RESTORE_DC) => {
                // Counted back from the last one saved, or by its number.
                let value = value as i32;
                let to = if value < 0 { saved.len().checked_sub(value.unsigned_abs() as usize) } else { (value as usize).checked_sub(1) };
                if let Some(&was) = to.and_then(|to| saved.get(to)) {
                    mode = was;
                    saved.truncate(to.unwrap_or(0));
                }
            }
            Some(SET_WINDOW_SIZE | SET_VIEWPORT_SIZE | SCALE_VIEWPORT_SIZE | SCALE_WINDOW_SIZE) if !scales(mode) => {
                ignored.push(range.start)
            }
            _ => {}
        }
    }
    for start in ignored {
        data.to_mut()[start..start + 4].copy_from_slice(&EMR_NOTHING.to_le_bytes());
    }
    data
}

type Played = (EmfPlaybackResult, SvgRenderer);

fn play(data: &[u8], options: &RenderOptions) -> Result<Played, MetafileError> {
    let mut renderer = SvgRenderer::new(options.limits.clone());
    let res = metafile_emf::playback(data, options, &mut renderer)?;
    Ok((res, renderer))
}

/// Plays an EMF. Most EMF+ files are "dual": they hold the whole drawing as ordinary records too.
/// EMF+ draws gradients and see-through colors, so it goes first, but `metafile-emf` can't play all
/// of it. The ordinary records are played where that side fails, draws nothing, or leaves something
/// out that they have.
fn play_emf(data: &[u8], options: &RenderOptions) -> Result<Played, String> {
    let played = play(data, options);
    let drawn = |(_, renderer): &Played| renderer.drawing_bounds().is_some();
    if emf_records(data).any(|r| is_dual_emf_plus(&data[r]))
        && played.as_ref().map_or(true, |p| !drawn(p) || leaves_out(p) || has_text_apart(data))
    {
        if let Ok((plain, left_out)) = play_mended(without_emf_plus(data), options) {
            let whole = !left_out && !leaves_out(&plain) && !has_unplayed(data);
            if drawn(&plain) && (whole || !played.as_ref().is_ok_and(drawn)) {
                return Ok(plain);
            }
        }
    }
    match played {
        Ok(played) => Ok(played),
        Err(_) => play_mended(data.to_vec(), options).map(|(played, _)| played),
    }
}

/// Whether playback says it passed over something it should have drawn.
fn leaves_out((res, _): &Played) -> bool {
    res.diagnostics.iter().any(|d| matches!(d.code.as_str(), "emfplus_unsupported_semantics" | "unsupported_bitmap" | "bitmap_rop"))
}

/// Whether the ordinary records draw something `metafile-emf` passes over: filled and inverted
/// regions, copied, masked and blended bitmaps, gradients, small text and text in batches, angle
/// arcs, mixed lines and curves, and bitmap brushes.
fn has_unplayed(data: &[u8]) -> bool {
    const LEAVE_AS_IS: u32 = 0x00aa_0029;
    emf_records(data).any(|r| {
        let record = &data[r];
        match u32_at(record, 0) {
            // Office ends a drawing with a BitBlt that changes nothing.
            Some(EMR_BITBLT) => u32_at(record, 40) != Some(LEAVE_AS_IS),
            Some(kind) => matches!(kind, 41 | 53 | 56 | 71..=74 | 77..=80 | 92..=94 | 96 | 97 | 108 | 114 | 116 | 118),
            None => false,
        }
    })
}

/// Whether an EMF+ file has text only in its ordinary records, as in the charts Office saves.
fn has_text_apart(data: &[u8]) -> bool {
    let mut apart = false;
    emf_records(data).any(|r| {
        let record = &data[r];
        if is_emf_plus(record) {
            apart = last_emf_plus(record) == Some(EMF_PLUS_GET_DC);
        }
        apart && u32_at(record, 0).is_some_and(|kind| EMR_EXTTEXTOUT.contains(&kind))
    })
}

/// The type of the last EMF+ record in a comment.
fn last_emf_plus(comment: &[u8]) -> Option<u16> {
    let end = comment.len().min(12 + u32_at(comment, 8)? as usize);
    let (mut at, mut last) = (16, None);
    while at + 12 <= end {
        last = Some(u16::from_le_bytes([comment[at], comment[at + 1]]));
        at = at.checked_add((u32_at(comment, at + 4)? as usize).max(12))?;
    }
    last
}

fn without_emf_plus(data: &[u8]) -> Vec<u8> {
    let mut plain = data.to_vec();
    for r in emf_records(data).filter(|r| is_emf_plus(&data[r.clone()])) {
        plain[r.start..r.start + 4].copy_from_slice(&EMR_NOTHING.to_le_bytes());
    }
    plain
}

/// Plays an EMF, mending the record playback stops at and starting over. Also says whether any
/// record was left out.
fn play_mended(mut data: Vec<u8>, options: &RenderOptions) -> Result<(Played, bool), String> {
    let mut left_out = false;
    for mends in 0..MAX_MENDS {
        match play(&data, options) {
            // Mended down to nothing isn't a picture.
            Ok((_, renderer)) if mends > 0 && renderer.drawing_bounds().is_none() => break,
            Ok(played) => return Ok((played, left_out)),
            Err(e) => match mend(&mut data, &e) {
                Some(Mend::Clamped) => {}
                Some(Mend::LeftOut) => left_out = true,
                None => return Err(format!("couldn't convert EMF metafile: {e}")),
            },
        }
    }
    Err("couldn't convert EMF metafile: its records can't be drawn".into())
}

enum Mend {
    Clamped,
    LeftOut,
}

/// Changes the record playback stopped at so that it gets further, since one it can't play stops
/// the whole picture. A bitmap whose source rectangle is larger than the bitmap loses the part that
/// isn't there, as in Windows. Any other record is left out. None when there's nothing to change, or
/// it isn't certain which record it was.
fn mend(data: &mut [u8], error: &MetafileError) -> Option<Mend> {
    let at_fault = match *error {
        MetafileError::InvalidObjectHandle { record_index, .. }
        | MetafileError::ObjectInUse { record_index, .. }
        | MetafileError::InvalidRestoreDc { record_index, .. }
        | MetafileError::InvalidBitmap { record_index, .. }
        | MetafileError::UnsupportedBitmap { record_index, .. } => emf_records(data).nth(record_index),
        MetafileError::InvalidEmfPlus { outer_record_index, .. } => emf_records(data).nth(outer_record_index),
        // A record that's too short gives only an offset, which can be in the next record.
        _ => None,
    };
    // The header says what the file is.
    let record = &mut data[at_fault.filter(|r| r.start > 0)?];
    if u32_at(record, 0) == Some(EMR_NOTHING) {
        return None;
    }
    if clamp_source(record) {
        return Some(Mend::Clamped);
    }
    record[..4].copy_from_slice(&EMR_NOTHING.to_le_bytes());
    Some(Mend::LeftOut)
}

fn u32_at(bytes: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
}

/// Where each record is.
fn emf_records(data: &[u8]) -> impl Iterator<Item = std::ops::Range<usize>> + '_ {
    let mut at = 0;
    std::iter::from_fn(move || {
        let len = u32_at(data, at + 4)? as usize;
        let start = at;
        at = at.checked_add(len).filter(|&end| len >= 8 && end <= data.len())?;
        Some(start..at)
    })
}

fn is_emf_plus(record: &[u8]) -> bool {
    u32_at(record, 0) == Some(EMR_COMMENT) && record.get(12..16) == Some(b"EMF+")
}

/// The comment that starts an EMF+ file with its header (record type 0x4001), whose first flag is "dual".
fn is_dual_emf_plus(record: &[u8]) -> bool {
    is_emf_plus(record) && record.get(16..18) == Some(&EMF_PLUS_HEADER.to_le_bytes()) && record.get(18).is_some_and(|flags| flags & 1 == 1)
}

/// Cuts a bitmap record's source rectangle to the bitmap, and where it's drawn by as much. False
/// when it isn't such a record or there's nothing to cut.
fn clamp_source(record: &mut [u8]) -> bool {
    if u32_at(record, 0) != Some(EMR_STRETCHDIBITS) {
        return false;
    }
    let int = |at: usize| u32_at(record, at).map(|v| v as i32);
    let Some(header) = u32_at(record, 48).map(|v| v as usize) else { return false };
    let (Some(columns), Some(rows)) = (header.checked_add(4).and_then(int), header.checked_add(8).and_then(int)) else { return false };
    let mut cut = Vec::new();
    // The offsets of an axis's destination, its source start, source size and destination size.
    for (to, from, size, drawn, most) in [(24, 32, 40, 72, columns), (28, 36, 44, 76, rows.saturating_abs())] {
        let (Some(to_at), Some(start), Some(len), Some(drawn_len)) = (int(to), int(from), int(size), int(drawn)) else { return false };
        let kept = most.saturating_sub(start);
        if start < 0 || len <= 0 || kept <= 0 {
            return false;
        }
        if len <= kept {
            continue;
        }
        let drawn_kept = (f64::from(drawn_len) * f64::from(kept) / f64::from(len)).round() as i32;
        cut.push((size, kept));
        cut.push((drawn, drawn_kept));
        // Rows usually count from the bottom, so the missing ones are at the top.
        if from == 36 && rows > 0 {
            cut.push((to, to_at.saturating_add(drawn_len.saturating_sub(drawn_kept))));
        }
    }
    for &(at, value) in &cut {
        record[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    !cut.is_empty()
}

fn convert_wmf(data: &[u8]) -> Result<MetafileSvg, String> {
    let player = wmf_core::converter::SVGPlayer::new();
    let converter = wmf_core::converter::WMFConverter::new(data, player);
    let raw_svg = converter.run().map_err(|e| format!("couldn't convert WMF metafile: {e}"))?;
    if raw_svg.len() > MAX_SVG_BYTES {
        return Err("Converted WMF SVG exceeds size limit.".into());
    }
    let markup = String::from_utf8(raw_svg).map_err(|_| "Converted WMF SVG is not valid UTF-8.".to_string())?;
    let Some(end_tag) = markup.find('>') else {
        return Err("Converted WMF SVG has no root element.".into());
    };
    let root = &markup[..=end_tag];
    if !root.starts_with("<svg") {
        return Err("Converted WMF output is not an SVG.".into());
    }

    let physical = placeable_wmf_size(data);
    let vb_bounds = parse_viewbox_size(root).map(|(w, h)| Rect { left: 0.0, top: 0.0, right: w, bottom: h });
    let (width, height) = display_size(physical, vb_bounds);

    let mut sized = String::with_capacity(markup.len() + 64);
    sized.push_str("<svg");
    sized.push_str(&format!(" width=\"{width}\" height=\"{height}\" preserveAspectRatio=\"none\""));
    // Keep the rest of the root attributes (xmlns, viewBox, etc.) without duplicating width/height.
    let rest_attrs = strip_attr(strip_attr(&root[4..end_tag], "width").as_str(), "height");
    sized.push_str(&rest_attrs);
    sized.push('>');
    sized.push_str(&markup[end_tag + 1..]);

    Ok(MetafileSvg { svg: sized.into_bytes(), width, height })
}

fn is_emf(bytes: &[u8]) -> bool {
    bytes.len() >= 44 && u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) == 1 && &bytes[40..44] == b" EMF"
}

fn is_wmf(bytes: &[u8]) -> bool {
    if bytes.len() >= 22 && u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) == 0x9ac6_cdd7 {
        return true;
    }
    if bytes.len() >= 18 {
        let mt_type = u16::from_le_bytes([bytes[0], bytes[1]]);
        let header_size = u16::from_le_bytes([bytes[2], bytes[3]]);
        let version = u16::from_le_bytes([bytes[4], bytes[5]]);
        return (mt_type == 1 || mt_type == 2) && header_size == 9 && (version == 0x0100 || version == 0x0300);
    }
    false
}

/// Placeable WMF header bounding box in CSS pixels (96 DPI).
fn placeable_wmf_size(bytes: &[u8]) -> Option<(f64, f64)> {
    if bytes.len() < 22 || u32::from_le_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) != 0x9ac6_cdd7 {
        return None;
    }
    let left = f64::from(i16::from_le_bytes([bytes[6], bytes[7]]));
    let top = f64::from(i16::from_le_bytes([bytes[8], bytes[9]]));
    let right = f64::from(i16::from_le_bytes([bytes[10], bytes[11]]));
    let bottom = f64::from(i16::from_le_bytes([bytes[12], bytes[13]]));
    let inch = f64::from(u16::from_le_bytes([bytes[14], bytes[15]]));
    let inch = if inch > 0.0 { inch } else { 1440.0 };
    let w = (right - left).abs() / inch * 96.0;
    let h = (bottom - top).abs() / inch * 96.0;
    (w > 0.0 && h > 0.0).then_some((w, h))
}

fn parse_viewbox_size(root: &str) -> Option<(f64, f64)> {
    let needle = "viewBox=\"";
    let start = root.find(needle)? + needle.len();
    let end = root[start..].find('"')? + start;
    let nums: Vec<f64> = root[start..end]
        .split(|c: char| c.is_ascii_whitespace() || c == ',')
        .filter(|s| !s.is_empty())
        .filter_map(|s| s.parse::<f64>().ok())
        .collect();
    if nums.len() >= 4 && nums[2] > 0.0 && nums[3] > 0.0 {
        Some((nums[2], nums[3]))
    } else {
        None
    }
}

fn strip_attr(attrs: &str, name: &str) -> String {
    let needle = format!(" {name}=\"");
    let mut out = attrs.to_string();
    while let Some(pos) = out.find(&needle) {
        let val_start = pos + needle.len();
        if let Some(rel_end) = out[val_start..].find('"') {
            out.replace_range(pos..=val_start + rel_end, "");
        } else {
            break;
        }
    }
    out
}

fn maybe_gunzip(bytes: &[u8]) -> Result<Cow<'_, [u8]>, String> {
    if bytes.len() >= 2 && bytes[0] == 0x1f && bytes[1] == 0x8b {
        let mut decoder = GzDecoder::new(bytes).take((MAX_INPUT_BYTES + 1) as u64);
        let mut out = Vec::new();
        decoder.read_to_end(&mut out).map_err(|e| format!("couldn't decompress compressed metafile: {e}"))?;
        if out.len() > MAX_INPUT_BYTES {
            return Err("Compressed metafile exceeds size limit.".into());
        }
        Ok(Cow::Owned(out))
    } else {
        Ok(Cow::Borrowed(bytes))
    }
}

fn display_size(physical_size: Option<(f64, f64)>, bounds: Option<Rect>) -> (u32, u32) {
    let (raw_w, raw_h) = match physical_size {
        Some((w, h)) if w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0 => {
            if w > MAX_DISPLAY_DIM || h > MAX_DISPLAY_DIM {
                let scale = MAX_DISPLAY_DIM / w.max(h);
                (w * scale, h * scale)
            } else {
                (w, h)
            }
        }
        _ => {
            let (bw, bh) = bounds
                .map(|r| {
                    let n = r.normalized();
                    (n.width(), n.height())
                })
                .filter(|&(w, h)| w.is_finite() && h.is_finite() && w > 0.0 && h > 0.0)
                .unwrap_or((400.0, 300.0));
            let scale = (MAX_NATURAL / bw.max(bh)).min(1.0);
            (bw * scale, bh * scale)
        }
    };
    (raw_w.round().max(1.0) as u32, raw_h.round().max(1.0) as u32)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::write::GzEncoder;
    use flate2::Compression;
    use std::io::Write;

    fn colorref(r: u8, g: u8, b: u8) -> i32 {
        i32::from(r) | (i32::from(g) << 8) | (i32::from(b) << 16)
    }

    fn emf_record(rec_type: u32, ints: &[i32]) -> Vec<u8> {
        let len = (8 + ints.len() * 4) as u32;
        let mut out = Vec::with_capacity(len as usize);
        out.extend_from_slice(&rec_type.to_le_bytes());
        out.extend_from_slice(&len.to_le_bytes());
        for &v in ints {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    /// Mirrors the red/blue EMF fixture from tests/stress/ui/image-formats.mjs.
    fn sample_emf(w: i32, h: i32) -> Vec<u8> {
        emf(w, h, &red_and_blue(w, h))
    }

    fn red_and_blue(w: i32, h: i32) -> Vec<Vec<u8>> {
        let null_pen = 0x8000_0008_u32 as i32;
        vec![
            emf_record(37, &[null_pen]),
            emf_record(39, &[1, 0, colorref(220, 40, 40), 0]),
            emf_record(37, &[1]),
            emf_record(43, &[0, 0, w / 2, h]),
            emf_record(39, &[2, 0, colorref(40, 120, 220), 0]),
            emf_record(37, &[2]),
            emf_record(43, &[w / 2, 0, w, h]),
        ]
    }

    /// An EMF of `records` and the one that ends it.
    fn emf(w: i32, h: i32, records: &[Vec<u8>]) -> Vec<u8> {
        let end = emf_record(14, &[0, 16, 20]);
        let body = records.iter().chain([&end]);
        let body_len: usize = body.clone().map(Vec::len).sum();
        let mut header = vec![0u8; 88];
        header[0..4].copy_from_slice(&1u32.to_le_bytes());
        header[4..8].copy_from_slice(&88u32.to_le_bytes());
        for (i, v) in [0, 0, w - 1, h - 1].into_iter().enumerate() {
            header[8 + i * 4..12 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        let frame_w = ((f64::from(w) * 2540.0) / 96.0).round() as i32;
        let frame_h = ((f64::from(h) * 2540.0) / 96.0).round() as i32;
        for (i, v) in [0, 0, frame_w, frame_h].into_iter().enumerate() {
            header[24 + i * 4..28 + i * 4].copy_from_slice(&v.to_le_bytes());
        }
        header[40..44].copy_from_slice(&0x464d_4520u32.to_le_bytes());
        header[44..48].copy_from_slice(&0x10000u32.to_le_bytes());
        header[48..52].copy_from_slice(&((88 + body_len) as u32).to_le_bytes());
        header[52..56].copy_from_slice(&((records.len() + 2) as u32).to_le_bytes());
        header[56..58].copy_from_slice(&3u16.to_le_bytes());
        header[72..76].copy_from_slice(&1024i32.to_le_bytes());
        header[76..80].copy_from_slice(&768i32.to_le_bytes());
        header[80..84].copy_from_slice(&271i32.to_le_bytes());
        header[84..88].copy_from_slice(&203i32.to_le_bytes());
        let mut out = header;
        for r in body {
            out.extend_from_slice(r);
        }
        out
    }

    fn wmf_record(func: u16, words: &[u16]) -> Vec<u8> {
        let size_words = (3 + words.len()) as u32;
        let mut out = Vec::with_capacity(6 + words.len() * 2);
        out.extend_from_slice(&size_words.to_le_bytes());
        out.extend_from_slice(&func.to_le_bytes());
        for &w in words {
            out.extend_from_slice(&w.to_le_bytes());
        }
        out
    }

    /// Mirrors the red/blue placeable WMF fixture from tests/stress/ui/image-formats.mjs.
    fn sample_wmf(w: u16, h: u16) -> Vec<u8> {
        let brush = |r: u8, g: u8, b: u8| {
            let c = colorref(r, g, b) as u32;
            wmf_record(0x02fc, &[0, (c & 0xffff) as u16, (c >> 16) as u16, 0])
        };
        let records = [
            wmf_record(0x020b, &[0, 0]),
            wmf_record(0x020c, &[h, w]),
            wmf_record(0x02fa, &[5, 0, 0, 0, 0]),
            wmf_record(0x012d, &[0]),
            brush(220, 40, 40),
            wmf_record(0x012d, &[1]),
            wmf_record(0x041b, &[h, w / 2, 0, 0]),
            wmf_record(0x01f0, &[1]),
            brush(40, 120, 220),
            wmf_record(0x012d, &[1]),
            wmf_record(0x041b, &[h, w, 0, w / 2]),
            wmf_record(0x0000, &[]),
        ];
        let total_words = 9u32 + records.iter().map(|r| (r.len() / 2) as u32).sum::<u32>();
        let max_record = records.iter().map(|r| (r.len() / 2) as u32).max().unwrap_or(3);
        let mut header = vec![0u8; 18];
        header[0..2].copy_from_slice(&1u16.to_le_bytes());
        header[2..4].copy_from_slice(&9u16.to_le_bytes());
        header[4..6].copy_from_slice(&0x300u16.to_le_bytes());
        header[6..10].copy_from_slice(&total_words.to_le_bytes());
        header[10..12].copy_from_slice(&2u16.to_le_bytes());
        header[12..16].copy_from_slice(&max_record.to_le_bytes());

        let mut placeable = vec![0u8; 22];
        placeable[0..4].copy_from_slice(&0x9ac6_cdd7u32.to_le_bytes());
        placeable[10..12].copy_from_slice(&(w as i16).to_le_bytes());
        placeable[12..14].copy_from_slice(&(h as i16).to_le_bytes());
        placeable[14..16].copy_from_slice(&96u16.to_le_bytes());
        let mut sum = 0u16;
        for chunk in placeable[..20].as_chunks::<2>().0 {
            sum ^= u16::from_le_bytes([chunk[0], chunk[1]]);
        }
        placeable[20..22].copy_from_slice(&sum.to_le_bytes());

        let mut out = placeable;
        out.extend_from_slice(&header);
        for r in records {
            out.extend_from_slice(&r);
        }
        out
    }

    #[test]
    fn converts_emf_and_emz_to_svg() {
        let emf = sample_emf(48, 32);
        let drawn = convert_metafile_bytes(&emf).unwrap();
        assert_eq!((drawn.width, drawn.height), (48, 32));
        let svg = std::str::from_utf8(&drawn.svg).unwrap();
        assert!(svg.starts_with("<svg "), "{svg}");
        assert!(svg.contains("width=\"48\""), "{svg}");
        assert!(svg.contains("height=\"32\""), "{svg}");
        assert!(svg.contains("preserveAspectRatio=\"none\""), "{svg}");
        assert!(svg.contains("#dc2828") || svg.contains("rgb(220,40,40)"), "{svg}");
        assert!(svg.contains("#2878dc") || svg.contains("rgb(40,120,220)"), "{svg}");

        // Compressed .emz works identically.
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&emf).unwrap();
        let emz = gz.finish().unwrap();
        let drawn_gz = convert_metafile_bytes(&emz).unwrap();
        assert_eq!(drawn_gz, drawn);
    }

    #[test]
    fn converts_wmf_and_wmz_to_svg() {
        let wmf = sample_wmf(48, 32);
        let drawn = convert_metafile_bytes(&wmf).unwrap();
        assert_eq!((drawn.width, drawn.height), (48, 32));
        let svg = std::str::from_utf8(&drawn.svg).unwrap();
        assert!(svg.starts_with("<svg "), "{svg}");
        assert!(svg.contains("width=\"48\""), "{svg}");
        assert!(svg.contains("height=\"32\""), "{svg}");
        assert!(svg.contains("preserveAspectRatio=\"none\""), "{svg}");
        assert!(svg.contains("#DC2828") || svg.contains("#dc2828") || svg.contains("rgb(220,40,40)"), "{svg}");
        assert!(svg.contains("#2878DC") || svg.contains("#2878dc") || svg.contains("rgb(40,120,220)"), "{svg}");

        // Compressed .wmz works identically.
        let mut gz = GzEncoder::new(Vec::new(), Compression::default());
        gz.write_all(&wmf).unwrap();
        let wmz = gz.finish().unwrap();
        let drawn_gz = convert_metafile_bytes(&wmz).unwrap();
        assert_eq!(drawn_gz, drawn);
    }

    #[test]
    fn rejects_invalid_metafiles() {
        assert!(convert_metafile_bytes(b"not a metafile at all").is_err());
        assert!(convert_metafile_bytes(&[]).is_err());
        assert!(convert_metafile_bytes(&[0xd7, 0xcd, 0xc6, 0x9a, 0, 0]).is_err());
    }

    fn svg_of(records: &[Vec<u8>]) -> String {
        String::from_utf8(convert_metafile_bytes(&emf(60, 40, records)).unwrap().svg).unwrap()
    }

    /// A 2×2 red bitmap whose source rectangle claims `columns` × `rows`, drawn 30 × 20 from (0, 0).
    fn bitmap(columns: i32, rows: i32) -> Vec<u8> {
        let mut ints = vec![0, 0, 59, 39, 0, 0, 0, 0, columns, rows, 80, 40, 120, 16, 0, 0x00cc_0020, 30, 20];
        ints.extend([40, 2, 2, 1 | 32 << 16, 0, 16, 0, 0, 0, 0]);
        ints.extend([0xdc_2828; 4]);
        emf_record(EMR_STRETCHDIBITS, &ints)
    }

    /// Clips to a path of one ellipse, inside the clip there is.
    fn clip_to_ellipse(right: i32) -> Vec<Vec<u8>> {
        vec![emf_record(59, &[]), emf_record(42, &[0, 0, right, 40]), emf_record(60, &[]), emf_record(67, &[1])]
    }

    #[test]
    fn a_clip_in_a_clip_is_written_as_svg_allows() {
        let svg = svg_of(&[clip_to_ellipse(50), clip_to_ellipse(30), red_and_blue(60, 40)].concat());
        assert!(!svg.contains("<g clip-path"), "{svg}");
        assert!(svg.contains("<clipPath id=\"clip1\" clip-path=\"url(#clip0)\"><path"), "{svg}");
        assert_eq!(svg.matches("<clipPath").count(), svg.matches("</clipPath>").count());
    }

    /// `EMR_EXTTEXTOUTW` of "ab" at (5, 10), which is the top of its letters, 8 apart.
    fn text() -> Vec<u8> {
        let mut ints = vec![0, 0, 59, 39, 1, 0, 0, 5, 10, 2, 76, 0, 0, 0, 0, 0, 80];
        ints.extend([i32::from(b'a') | i32::from(b'b') << 16, 8, 8]);
        emf_record(*EMR_EXTTEXTOUT.end(), &ints)
    }

    #[test]
    fn letters_placed_one_by_one_keep_the_texts_baseline() {
        let svg = svg_of(&[text()]);
        assert!(svg.contains("dominant-baseline=\"text-before-edge\"") && svg.contains("<tspan x=\"13\" y=\"10\">b</tspan>"), "{svg}");
        assert!(svg.contains("<style>tspan{dominant-baseline:inherit}</style>"), "{svg}");
    }

    #[test]
    fn a_clipped_bitmap_is_clipped_in_the_drawing() {
        let svg = svg_of(&[clip_to_ellipse(50), vec![bitmap(2, 2)]].concat());
        let image = &svg[svg.find("<g clip-path=\"url(#clip0)\"><image ").expect("a clipped group")..];
        let image = &image["<g clip-path=\"url(#clip0)\">".len()..image.find("</g>").unwrap()];
        assert!(image.contains("transform=") && !image.contains("clip-path"), "{image}");
    }

    #[test]
    fn a_bitmap_smaller_than_its_source_rectangle_is_drawn() {
        assert!(svg_of(&[bitmap(2, 2)]).contains("matrix(30 0 0 20 0 0)"));
        // A third of the columns isn't there, and then a third of the rows, which are the top ones.
        assert!(svg_of(&[bitmap(3, 2)]).contains("matrix(20 0 0 20 0 0)"));
        assert!(svg_of(&[bitmap(2, 3)]).contains("matrix(30 0 0 13 0 7)"));
    }

    #[test]
    fn a_bad_record_leaves_the_rest_of_the_picture() {
        let mut records = red_and_blue(60, 40);
        records.insert(4, emf_record(37, &[99]));
        let svg = svg_of(&records);
        assert!(svg.contains("#dc2828") && svg.contains("#2878dc"), "{svg}");
        // Nothing left to draw is still an error.
        assert!(convert_metafile_bytes(&emf(60, 40, &[emf_record(37, &[99])])).is_err());
    }

    #[test]
    fn a_brush_copied_by_bitblt_fills_its_rectangle() {
        let mut fill = vec![0; 23];
        fill[4..9].copy_from_slice(&[10, 5, 20, 15, 0x00f0_0021]);
        let brush = [emf_record(39, &[1, 0, colorref(220, 40, 40), 0]), emf_record(37, &[1])];
        let svg = svg_of(&[brush.to_vec(), vec![emf_record(EMR_BITBLT, &fill)], vec![emf_record(43, &[40, 0, 50, 10])]].concat());
        let paths: Vec<_> = svg.split("<path ").skip(1).collect();
        assert!(
            paths[0].contains("M 10 5 L 30 5 L 30 20 L 10 20") && paths[0].contains("#dc2828") && paths[0].contains("stroke=\"none\""),
            "{svg}"
        );
        // The pen is back for the rectangle after it.
        assert!(!paths[1].contains("stroke=\"none\""), "{svg}");
    }

    /// A 2×2 picture drawn at (`x`, 6) as two bitmaps, the first of which turns its left column black.
    fn cutout(x: i32) -> [Vec<u8>; 2] {
        let mut mask = vec![1, 6, 2, 7, x, 6, 2, 2, 0x0088_00c6, 0, 0, 0, 0, 0, 0, 0, 0, 0, 0, 100, 48, 148, 8];
        mask.extend([40, 2, 2, 1 | 1 << 16, 0, 8, 0, 0, 0, 0, 0, 0x00d8_e4f8, 0x40, 0x40]);
        let mut picture = vec![1, 6, 2, 7, x, 6, 0, 0, 2, 2, 80, 40, 120, 16, 0, 0x00ee_0086, 2, 2];
        picture.extend([40, 2, 2, 1 | 32 << 16, 0, 16, 0, 0, 0, 0, 0x00dc_2828, 0, 0x00dc_2828, 0]);
        [emf_record(EMR_BITBLT, &mask), emf_record(EMR_STRETCHDIBITS, &picture)]
    }

    #[test]
    fn a_picture_with_a_mask_is_cut_out() {
        let pixels = |image: &str| {
            let data = image.split_once("base64,").unwrap().1.split('"').next().unwrap();
            let png = unbase64(data);
            let mut reader = png::Decoder::new(&png[..]).read_info().unwrap();
            let mut out = vec![0; reader.output_buffer_size()];
            reader.next_frame(&mut out).unwrap();
            out
        };
        let (white, black, red) = ([255; 4], [0, 0, 0, 255], [0xdc, 0x28, 0x28, 255]);
        let svg = svg_of(&[red_and_blue(60, 40), cutout(1).to_vec(), cutout(9).to_vec()].concat());
        for (i, x) in [(0, 1), (1, 9)] {
            let (mask, picture) =
                svg.split_once(&format!("<mask id=\"cutout{i}\">")).and_then(|(_, m)| m.split_once("</mask>")).expect("a mask");
            let picture = picture.strip_prefix(&format!("<g mask=\"url(#cutout{i})\">")).and_then(|p| p.split_once("</g>")).unwrap().0;
            assert_eq!(pixels(mask), [white, black, white, black].concat(), "it shows where the bitmap was black");
            assert_eq!(pixels(picture), [red, black, red, black].concat());
            assert!([mask, picture].iter().all(|p| p.contains(&format!("matrix(2 0 0 2 {x} 6)"))), "{svg}");
        }
        // One without the other isn't a picture with a mask, and neither are two in different places.
        let ([mask, _], [_, elsewhere]) = (cutout(1), cutout(9));
        assert!(!svg_of(&[red_and_blue(60, 40), vec![mask, elsewhere]].concat()).contains("<image"));
    }

    fn unbase64(text: &str) -> Vec<u8> {
        const DIGITS: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let (mut out, mut held, mut bits) = (Vec::new(), 0u32, 0);
        for digit in text.bytes().filter_map(|b| DIGITS.iter().position(|d| *d == b)) {
            (held, bits) = (held << 6 | digit as u32, bits + 6);
            if bits >= 8 {
                bits -= 8;
                out.push((held >> bits) as u8);
            }
        }
        out
    }

    #[test]
    fn a_window_size_scales_only_in_a_scaling_mode() {
        let sized = |before: &[Vec<u8>]| {
            svg_of(&[before, &[emf_record(9, &[120, 80])], &[emf_record(11, &[60, 40])], &red_and_blue(60, 40)].concat())
        };
        let (whole, half) = ("M 0 0 L 30 0 L 30 40 L 0 40", "M 0 0 L 15 0 L 15 20 L 0 20");
        assert!(sized(&[]).contains(whole), "{}", sized(&[]));
        assert!(sized(&[emf_record(17, &[8])]).contains(half));
        // The mode goes back with the rest of the state.
        assert!(sized(&[emf_record(33, &[]), emf_record(17, &[8]), emf_record(34, &[-1])]).contains(whole));
    }

    /// An EMF+ comment holding records of a type, flags and data.
    fn emf_plus(records: &[(u16, u16, &[u8])]) -> Vec<u8> {
        let mut data = b"EMF+".to_vec();
        for (kind, flags, body) in records {
            data.extend(kind.to_le_bytes());
            data.extend(flags.to_le_bytes());
            data.extend((12 + body.len() as u32).to_le_bytes());
            data.extend((body.len() as u32).to_le_bytes());
            data.extend(*body);
        }
        let mut ints = vec![data.len() as i32];
        ints.extend(data.as_chunks::<4>().0.iter().map(|c| i32::from_le_bytes(*c)));
        emf_record(EMR_COMMENT, &ints)
    }

    #[test]
    fn a_dual_file_is_drawn_from_its_ordinary_records_when_emf_plus_falls_short() {
        let header: Vec<u8> = [0xdbc0_1002u32, 1, 96, 96].iter().flat_map(|v| v.to_le_bytes()).collect();
        // FillRects in green: a solid color, one rectangle.
        let mut green = 0xff28_a028u32.to_le_bytes().to_vec();
        green.extend([1u32.to_le_bytes(), 0f32.to_le_bytes(), 0f32.to_le_bytes(), 60f32.to_le_bytes(), 40f32.to_le_bytes()].concat());
        let fill = (0x400a, 0x8000, &green[..]);
        let dual = |records: &[(u16, u16, &[u8])]| {
            let start = [&[(EMF_PLUS_HEADER, 1, &header[..])], records].concat();
            [vec![emf_plus(&start)], red_and_blue(60, 40), vec![emf_plus(&[(0x4002, 0, &[])])]].concat()
        };
        let good = svg_of(&dual(&[fill]));
        assert!(good.contains("#28a028") && !good.contains("#dc2828"), "{good}");
        // A bad EMF+ record, and an EMF+ side that draws nothing.
        for records in [&[fill, (0x400a, 0x8000, &[0u8; 4][..])][..], &[(0x401e, 0, &[])]] {
            let svg = svg_of(&dual(records));
            assert!(svg.contains("#dc2828") && !svg.contains("#28a028"), "{svg}");
        }
    }

    #[test]
    fn ordinary_records_that_cannot_all_be_played_do_not_replace_a_good_picture() {
        let header: Vec<u8> = [0xdbc0_1002u32, 1, 96, 96].iter().flat_map(|v| v.to_le_bytes()).collect();
        let mut green = 0xff28_a028u32.to_le_bytes().to_vec();
        green.extend([1u32.to_le_bytes(), 0f32.to_le_bytes(), 0f32.to_le_bytes(), 60f32.to_le_bytes(), 40f32.to_le_bytes()].concat());
        // It draws, and then says its text is in the ordinary records.
        let plus = emf_plus(&[(EMF_PLUS_HEADER, 1, &header), (0x400a, 0x8000, &green), (EMF_PLUS_GET_DC, 0, &[])]);
        let mut text = vec![0; 17];
        text[..4].copy_from_slice(&[0, 0, 59, 39]);
        text[4] = 1;
        text[5..7].copy_from_slice(&[1f32.to_bits() as i32; 2]);
        text[9..12].copy_from_slice(&[1, 76, 0]);
        text.push('A' as i32);
        let drawn = |extra: Vec<Vec<u8>>| svg_of(&[vec![plus.clone(), emf_record(84, &text)], red_and_blue(60, 40), extra].concat());
        assert!(drawn(vec![]).contains("#dc2828"), "{}", drawn(vec![]));
        // One it passes over, and one that has to be left out.
        for bad in [emf_record(118, &[0; 9]), emf_record(37, &[99])] {
            let svg = drawn(vec![bad]);
            assert!(svg.contains("#28a028") && !svg.contains("#dc2828"), "{svg}");
        }
    }

    #[test]
    fn a_short_record_never_costs_the_one_after_it() {
        // A Rectangle without its corners. What's wrong is where the next record starts.
        let mut records = red_and_blue(60, 40);
        records.insert(3, emf_record(43, &[]));
        assert!(convert_metafile_bytes(&emf(60, 40, &records)).is_err());
    }

    #[test]
    fn too_many_records_are_refused_before_they_are_gone_through() {
        let many = vec![emf_record(33, &[]); ResourceLimits::default().max_records + 1];
        assert!(convert_metafile_bytes(&emf(60, 40, &many)).unwrap_err().contains("too many records"));
    }

    #[test]
    fn damaged_metafiles_do_not_panic() {
        let whole = emf(
            60,
            40,
            &[vec![emf_record(EMR_BITBLT, &[0; 23])], clip_to_ellipse(50), vec![bitmap(3, 2)], cutout(1).to_vec(), red_and_blue(60, 40)]
                .concat(),
        );
        for i in 0..whole.len() {
            let mut damaged = whole.clone();
            damaged[i] ^= 0xff;
            let _ = convert_metafile_bytes(&damaged);
            let _ = convert_metafile_bytes(&whole[..i]);
        }
    }
}
