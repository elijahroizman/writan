//! Windows metafile (EMF, EMF+, WMF, and gzip-compressed EMZ/WMZ) to SVG conversion.
//!
//! EMF and EMF+ go through `metafile-emf` + `metafile-svg` (full GDI and GDI+ playback with
//! resource limits). WMF goes through `wmf-core` (MS-WMF playback with standard object-table
//! reuse when deleting selected objects).

use flate2::read::GzDecoder;
use metafile_core::{Rect, RenderOptions, ResourceLimits};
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
        ..ResourceLimits::default()
    };
    let options = RenderOptions { strict: false, limits: limits.clone() };

    let mut renderer = SvgRenderer::new(limits);
    let res = metafile_emf::playback(data, &options, &mut renderer).map_err(|e| format!("couldn't convert EMF metafile: {e}"))?;

    let (width, height) = display_size(res.physical_size, res.output_bounds.or_else(|| renderer.drawing_bounds()));
    let svg = renderer
        .finish(res.output_bounds, Some((f64::from(width), f64::from(height))))
        .map_err(|e| format!("couldn't build SVG from EMF metafile: {e}"))?;
    let svg = svg.replace(" stroke=\"none\" stroke-width=\"0\" stroke-linecap=\"butt\" stroke-linejoin=\"miter\"", " stroke=\"none\"");

    Ok(MetafileSvg { svg: svg.into_bytes(), width, height })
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
        let null_pen = 0x8000_0008_u32 as i32;
        let body = [
            emf_record(37, &[null_pen]),
            emf_record(39, &[1, 0, colorref(220, 40, 40), 0]),
            emf_record(37, &[1]),
            emf_record(43, &[0, 0, w / 2, h]),
            emf_record(39, &[2, 0, colorref(40, 120, 220), 0]),
            emf_record(37, &[2]),
            emf_record(43, &[w / 2, 0, w, h]),
            emf_record(14, &[0, 16, 20]),
        ];
        let body_len: usize = body.iter().map(Vec::len).sum();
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
        header[52..56].copy_from_slice(&((body.len() + 1) as u32).to_le_bytes());
        header[56..58].copy_from_slice(&3u16.to_le_bytes());
        header[72..76].copy_from_slice(&1024i32.to_le_bytes());
        header[76..80].copy_from_slice(&768i32.to_le_bytes());
        header[80..84].copy_from_slice(&271i32.to_le_bytes());
        header[84..88].copy_from_slice(&203i32.to_le_bytes());
        let mut out = header;
        for r in body {
            out.extend_from_slice(&r);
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
}
