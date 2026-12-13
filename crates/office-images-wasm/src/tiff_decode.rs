//! TIFF decoding to upright straight-alpha RGBA8 pixels using the `tiff` crate.

use std::io::Cursor;
use tiff::decoder::{BufferLayoutPreference, Decoder, DecodingResult, Limits};
use tiff::tags::Tag;
use tiff::ColorType;

/// Maximum decoded pixel count (64 MP -> 256 MiB RGBA8) to protect WebAssembly memory from
/// crafted TIFF headers.
const MAX_PIXELS: u64 = 64 * 1024 * 1024;
/// Maximum number of TIFF directories inspected when looking for the first valid image page.
const MAX_DIRECTORIES: usize = 256;

/// Upright straight-alpha RGBA8 picture.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodedPicture {
    pub width: u32,
    pub height: u32,
    pub rgba: Vec<u8>,
}

/// PNG-encoded picture and its pixel dimensions.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct EncodedPng {
    pub width: u32,
    pub height: u32,
    pub png: Vec<u8>,
}

/// Decodes the first valid image page of a TIFF directly into PNG bytes.
pub fn decode_tiff_to_png_bytes(bytes: &[u8]) -> Result<EncodedPng, String> {
    let decoded = decode_tiff_bytes(bytes, None)?;
    let opaque = decoded.rgba.as_chunks::<4>().0.iter().all(|p| p[3] == 255);
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, decoded.width, decoded.height);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        encoder.set_filter(png::FilterType::Sub);
        if opaque {
            encoder.set_color(png::ColorType::Rgb);
            let mut rgb = Vec::with_capacity((decoded.rgba.len() / 4) * 3);
            for p in decoded.rgba.as_chunks::<4>().0 {
                rgb.extend_from_slice(&p[..3]);
            }
            let mut writer = encoder.write_header().map_err(|e| format!("couldn't encode PNG header: {e}"))?;
            writer.write_image_data(&rgb).map_err(|e| format!("couldn't encode PNG data: {e}"))?;
        } else {
            encoder.set_color(png::ColorType::Rgba);
            let mut writer = encoder.write_header().map_err(|e| format!("couldn't encode PNG header: {e}"))?;
            writer.write_image_data(&decoded.rgba).map_err(|e| format!("couldn't encode PNG data: {e}"))?;
        }
    }
    Ok(EncodedPng { width: decoded.width, height: decoded.height, png: out })
}

/// Decodes the first valid image page of a TIFF file into upright straight-alpha RGBA8 pixels.
pub fn decode_tiff_bytes(bytes: &[u8], max_size: Option<u32>) -> Result<DecodedPicture, String> {
    let mut limits = Limits::default();
    limits.decoding_buffer_size = 256 * 1024 * 1024;
    limits.intermediate_buffer_size = 128 * 1024 * 1024;
    limits.ifd_value_size = 1024 * 1024;

    let mut decoder = Decoder::new(Cursor::new(bytes)).map_err(|e| format!("couldn't read this TIFF file: {e}"))?.with_limits(limits);

    for _ in 0..MAX_DIRECTORIES {
        if let Ok((width, height)) = decoder.dimensions() {
            if width > 0 && height > 0 {
                return decode_current_page(&mut decoder, width, height, max_size);
            }
        }
        if !decoder.more_images() {
            break;
        }
        decoder.next_image().map_err(|e| format!("couldn't read next TIFF page: {e}"))?;
    }

    Err("This TIFF file has no picture in it.".into())
}

fn decode_current_page(
    decoder: &mut Decoder<Cursor<&[u8]>>,
    width: u32,
    height: u32,
    max_size: Option<u32>,
) -> Result<DecodedPicture, String> {
    let pixel_count = u64::from(width) * u64::from(height);
    if pixel_count == 0 || pixel_count > MAX_PIXELS {
        return Err("This TIFF picture is too large or empty.".into());
    }

    let color_type = decoder.colortype().map_err(|e| format!("unsupported TIFF color format: {e}"))?;
    let orientation = decoder.find_tag_unsigned::<u16>(Tag::Orientation).ok().flatten().unwrap_or(1);
    let associated_alpha =
        decoder.find_tag_unsigned_vec::<u16>(Tag::ExtraSamples).ok().flatten().and_then(|v| v.first().copied()) == Some(1);
    let palette = if matches!(color_type, ColorType::Palette(_)) { Some(read_palette(decoder, color_type.bit_depth())?) } else { None };

    let mut buf = DecodingResult::U8(Vec::new());
    let layout = decoder.read_image_to_buffer(&mut buf).map_err(|e| format!("couldn't decode TIFF image data: {e}"))?;
    if buf.as_buffer(0).as_bytes().len() < layout.complete_len {
        return Err("Not enough memory to decode all TIFF color planes.".into());
    }

    let mut rgba = to_rgba8(&buf, &layout, color_type, width, height, palette.as_deref())?;
    drop(buf);

    if associated_alpha && has_alpha(color_type) {
        unpremultiply(&mut rgba);
    }

    let (mut out_w, mut out_h) = (width, height);
    if (2..=8).contains(&orientation) {
        rgba = upright(&rgba, width, height, orientation)?;
        (out_w, out_h) = upright_size(width, height, orientation);
    }

    if let Some(limit) = max_size {
        if limit > 0 && out_w.max(out_h) > limit {
            let scale = f64::from(limit) / f64::from(out_w.max(out_h));
            let dst_w = ((f64::from(out_w) * scale).round() as u32).max(1);
            let dst_h = ((f64::from(out_h) * scale).round() as u32).max(1);
            rgba = downsample_rgba(&rgba, out_w, out_h, dst_w, dst_h)?;
            out_w = dst_w;
            out_h = dst_h;
        }
    }

    Ok(DecodedPicture { width: out_w, height: out_h, rgba })
}

fn has_alpha(color_type: ColorType) -> bool {
    matches!(color_type, ColorType::RGBA(_) | ColorType::GrayA(_) | ColorType::CMYKA(_))
}

fn read_palette(decoder: &mut Decoder<Cursor<&[u8]>>, bit_depth: u8) -> Result<Vec<[u8; 3]>, String> {
    let raw = decoder
        .find_tag_unsigned_vec::<u16>(Tag::ColorMap)
        .map_err(|e| format!("couldn't read TIFF palette: {e}"))?
        .ok_or_else(|| "TIFF palette image is missing ColorMap.".to_string())?;
    let expected = 1usize.checked_shl(u32::from(bit_depth)).unwrap_or(256);
    let n = (raw.len() / 3).min(expected.max(raw.len() / 3));
    if n == 0 {
        return Err("TIFF ColorMap is empty.".into());
    }
    // Standard TIFF stores 16-bit palette values (0..=65535); some legacy writers store 8-bit values.
    let legacy_8bit = raw.iter().all(|&v| v <= 255);
    let scale = |v: u16| -> u8 {
        if legacy_8bit {
            v as u8
        } else {
            ((u32::from(v) * 255 + 32768) / 65535) as u8
        }
    };
    let mut table = Vec::with_capacity(n);
    for i in 0..n {
        table.push([scale(raw[i]), scale(raw[n + i]), scale(raw[2 * n + i])]);
    }
    Ok(table)
}

fn alloc_rgba(width: u32, height: u32) -> Result<Vec<u8>, String> {
    let len = usize::try_from(u64::from(width) * u64::from(height) * 4).map_err(|_| "TIFF picture exceeds memory limit.".to_string())?;
    let mut out = Vec::new();
    out.try_reserve_exact(len).map_err(|_| "Not enough memory for this TIFF picture.".to_string())?;
    out.resize(len, 0);
    Ok(out)
}

fn to_rgba8(
    buf: &DecodingResult,
    layout: &BufferLayoutPreference,
    color_type: ColorType,
    width: u32,
    height: u32,
    palette: Option<&[[u8; 3]]>,
) -> Result<Vec<u8>, String> {
    let w = width as usize;
    let h = height as usize;
    let row_stride = layout.row_stride.map(|s| s.get()).ok_or_else(|| "Invalid TIFF row stride.".to_string())?;
    let planes = layout.planes.max(1);
    let plane_stride = layout.plane_stride.map(|s| s.get()).unwrap_or(0);

    // Fast path for chunky 8-bit images (the common case for scans and Office pictures).
    if planes == 1 && color_type.bit_depth() == 8 {
        if let DecodingResult::U8(src) = buf {
            return chunky_u8_to_rgba(src, row_stride, color_type, w, h, palette);
        }
    }

    let mut out = alloc_rgba(width, height)?;
    let bits = color_type.bit_depth();
    let total_samples = usize::from(color_type.num_samples());
    let samples_per_plane = if planes > 1 { 1 } else { total_samples };

    let sample_at = |y: usize, x: usize, ch: usize| -> u8 {
        let (plane, ch_in_plane) = if planes > 1 { (ch.min(planes - 1), 0) } else { (0, ch) };
        read_sample_u8(buf, plane * plane_stride, row_stride, y, x, ch_in_plane, samples_per_plane, bits)
    };

    let raw_index_at = |y: usize, x: usize| -> usize { read_raw_index(buf, 0, row_stride, y, x, bits) };

    match color_type {
        ColorType::Gray(_) => {
            for y in 0..h {
                let dst_row = &mut out[y * w * 4..(y + 1) * w * 4];
                for x in 0..w {
                    let g = sample_at(y, x, 0);
                    let at = x * 4;
                    dst_row[at] = g;
                    dst_row[at + 1] = g;
                    dst_row[at + 2] = g;
                    dst_row[at + 3] = 255;
                }
            }
        }
        ColorType::GrayA(_) => {
            for y in 0..h {
                let dst_row = &mut out[y * w * 4..(y + 1) * w * 4];
                for x in 0..w {
                    let g = sample_at(y, x, 0);
                    let a = sample_at(y, x, 1);
                    let at = x * 4;
                    dst_row[at] = g;
                    dst_row[at + 1] = g;
                    dst_row[at + 2] = g;
                    dst_row[at + 3] = a;
                }
            }
        }
        ColorType::RGB(_) => {
            for y in 0..h {
                let dst_row = &mut out[y * w * 4..(y + 1) * w * 4];
                for x in 0..w {
                    let at = x * 4;
                    dst_row[at] = sample_at(y, x, 0);
                    dst_row[at + 1] = sample_at(y, x, 1);
                    dst_row[at + 2] = sample_at(y, x, 2);
                    dst_row[at + 3] = 255;
                }
            }
        }
        ColorType::RGBA(_) => {
            for y in 0..h {
                let dst_row = &mut out[y * w * 4..(y + 1) * w * 4];
                for x in 0..w {
                    let at = x * 4;
                    dst_row[at] = sample_at(y, x, 0);
                    dst_row[at + 1] = sample_at(y, x, 1);
                    dst_row[at + 2] = sample_at(y, x, 2);
                    dst_row[at + 3] = sample_at(y, x, 3);
                }
            }
        }
        ColorType::Palette(_) => {
            let table = palette.ok_or_else(|| "TIFF palette is missing.".to_string())?;
            for y in 0..h {
                let dst_row = &mut out[y * w * 4..(y + 1) * w * 4];
                for x in 0..w {
                    let idx = raw_index_at(y, x);
                    let [r, g, b] = table.get(idx).copied().unwrap_or([0, 0, 0]);
                    let at = x * 4;
                    dst_row[at] = r;
                    dst_row[at + 1] = g;
                    dst_row[at + 2] = b;
                    dst_row[at + 3] = 255;
                }
            }
        }
        ColorType::CMYK(_) => {
            for y in 0..h {
                let dst_row = &mut out[y * w * 4..(y + 1) * w * 4];
                for x in 0..w {
                    let [r, g, b] = cmyk_to_rgb(sample_at(y, x, 0), sample_at(y, x, 1), sample_at(y, x, 2), sample_at(y, x, 3));
                    let at = x * 4;
                    dst_row[at] = r;
                    dst_row[at + 1] = g;
                    dst_row[at + 2] = b;
                    dst_row[at + 3] = 255;
                }
            }
        }
        ColorType::CMYKA(_) => {
            for y in 0..h {
                let dst_row = &mut out[y * w * 4..(y + 1) * w * 4];
                for x in 0..w {
                    let [r, g, b] = cmyk_to_rgb(sample_at(y, x, 0), sample_at(y, x, 1), sample_at(y, x, 2), sample_at(y, x, 3));
                    let at = x * 4;
                    dst_row[at] = r;
                    dst_row[at + 1] = g;
                    dst_row[at + 2] = b;
                    dst_row[at + 3] = sample_at(y, x, 4);
                }
            }
        }
        ColorType::YCbCr(_) => {
            for y in 0..h {
                let dst_row = &mut out[y * w * 4..(y + 1) * w * 4];
                for x in 0..w {
                    let [r, g, b] = ycbcr_to_rgb(sample_at(y, x, 0), sample_at(y, x, 1), sample_at(y, x, 2));
                    let at = x * 4;
                    dst_row[at] = r;
                    dst_row[at + 1] = g;
                    dst_row[at + 2] = b;
                    dst_row[at + 3] = 255;
                }
            }
        }
        ColorType::Lab(_) => {
            for y in 0..h {
                let dst_row = &mut out[y * w * 4..(y + 1) * w * 4];
                for x in 0..w {
                    let [r, g, b] = lab_to_rgb(sample_at(y, x, 0), sample_at(y, x, 1), sample_at(y, x, 2));
                    let at = x * 4;
                    dst_row[at] = r;
                    dst_row[at + 1] = g;
                    dst_row[at + 2] = b;
                    dst_row[at + 3] = 255;
                }
            }
        }
        ColorType::Multiband { num_samples, .. } => {
            for y in 0..h {
                let dst_row = &mut out[y * w * 4..(y + 1) * w * 4];
                for x in 0..w {
                    let at = x * 4;
                    match num_samples {
                        0 => {}
                        1 => {
                            let g = sample_at(y, x, 0);
                            dst_row[at] = g;
                            dst_row[at + 1] = g;
                            dst_row[at + 2] = g;
                            dst_row[at + 3] = 255;
                        }
                        2 => {
                            let g = sample_at(y, x, 0);
                            dst_row[at] = g;
                            dst_row[at + 1] = g;
                            dst_row[at + 2] = g;
                            dst_row[at + 3] = sample_at(y, x, 1);
                        }
                        3 => {
                            dst_row[at] = sample_at(y, x, 0);
                            dst_row[at + 1] = sample_at(y, x, 1);
                            dst_row[at + 2] = sample_at(y, x, 2);
                            dst_row[at + 3] = 255;
                        }
                        _ => {
                            dst_row[at] = sample_at(y, x, 0);
                            dst_row[at + 1] = sample_at(y, x, 1);
                            dst_row[at + 2] = sample_at(y, x, 2);
                            dst_row[at + 3] = sample_at(y, x, 3);
                        }
                    }
                }
            }
        }
        _ => return Err(format!("unsupported TIFF color type: {color_type:?}")),
    }

    Ok(out)
}

fn chunky_u8_to_rgba(
    src: &[u8],
    row_stride: usize,
    color_type: ColorType,
    w: usize,
    h: usize,
    palette: Option<&[[u8; 3]]>,
) -> Result<Vec<u8>, String> {
    let mut out = alloc_rgba(w as u32, h as u32)?;
    match color_type {
        ColorType::RGBA(8) => {
            let row_bytes = w * 4;
            for y in 0..h {
                let s = &src[y * row_stride..y * row_stride + row_bytes];
                out[y * row_bytes..(y + 1) * row_bytes].copy_from_slice(s);
            }
        }
        ColorType::RGB(8) => {
            for y in 0..h {
                let s = &src[y * row_stride..y * row_stride + w * 3];
                let d = &mut out[y * w * 4..(y + 1) * w * 4];
                for (px, dst) in s.as_chunks::<3>().0.iter().zip(d.as_chunks_mut::<4>().0.iter_mut()) {
                    dst[0] = px[0];
                    dst[1] = px[1];
                    dst[2] = px[2];
                    dst[3] = 255;
                }
            }
        }
        ColorType::Gray(8) => {
            for y in 0..h {
                let s = &src[y * row_stride..y * row_stride + w];
                let d = &mut out[y * w * 4..(y + 1) * w * 4];
                for (&g, dst) in s.iter().zip(d.as_chunks_mut::<4>().0.iter_mut()) {
                    dst[0] = g;
                    dst[1] = g;
                    dst[2] = g;
                    dst[3] = 255;
                }
            }
        }
        ColorType::GrayA(8) => {
            for y in 0..h {
                let s = &src[y * row_stride..y * row_stride + w * 2];
                let d = &mut out[y * w * 4..(y + 1) * w * 4];
                for (px, dst) in s.as_chunks::<2>().0.iter().zip(d.as_chunks_mut::<4>().0.iter_mut()) {
                    dst[0] = px[0];
                    dst[1] = px[0];
                    dst[2] = px[0];
                    dst[3] = px[1];
                }
            }
        }
        ColorType::Palette(8) => {
            let table = palette.ok_or_else(|| "TIFF palette is missing.".to_string())?;
            for y in 0..h {
                let s = &src[y * row_stride..y * row_stride + w];
                let d = &mut out[y * w * 4..(y + 1) * w * 4];
                for (&idx, dst) in s.iter().zip(d.as_chunks_mut::<4>().0.iter_mut()) {
                    let [r, g, b] = table.get(usize::from(idx)).copied().unwrap_or([0, 0, 0]);
                    dst[0] = r;
                    dst[1] = g;
                    dst[2] = b;
                    dst[3] = 255;
                }
            }
        }
        ColorType::CMYK(8) => {
            for y in 0..h {
                let s = &src[y * row_stride..y * row_stride + w * 4];
                let d = &mut out[y * w * 4..(y + 1) * w * 4];
                for (px, dst) in s.as_chunks::<4>().0.iter().zip(d.as_chunks_mut::<4>().0.iter_mut()) {
                    let [r, g, b] = cmyk_to_rgb(px[0], px[1], px[2], px[3]);
                    dst[0] = r;
                    dst[1] = g;
                    dst[2] = b;
                    dst[3] = 255;
                }
            }
        }
        ColorType::YCbCr(8) => {
            for y in 0..h {
                let s = &src[y * row_stride..y * row_stride + w * 3];
                let d = &mut out[y * w * 4..(y + 1) * w * 4];
                for (px, dst) in s.as_chunks::<3>().0.iter().zip(d.as_chunks_mut::<4>().0.iter_mut()) {
                    let [r, g, b] = ycbcr_to_rgb(px[0], px[1], px[2]);
                    dst[0] = r;
                    dst[1] = g;
                    dst[2] = b;
                    dst[3] = 255;
                }
            }
        }
        ColorType::CMYKA(8) => {
            for y in 0..h {
                let s = &src[y * row_stride..y * row_stride + w * 5];
                let d = &mut out[y * w * 4..(y + 1) * w * 4];
                for (px, dst) in s.as_chunks::<5>().0.iter().zip(d.as_chunks_mut::<4>().0.iter_mut()) {
                    let [r, g, b] = cmyk_to_rgb(px[0], px[1], px[2], px[3]);
                    dst[0] = r;
                    dst[1] = g;
                    dst[2] = b;
                    dst[3] = px[4];
                }
            }
        }
        ColorType::Lab(8) => {
            for y in 0..h {
                let s = &src[y * row_stride..y * row_stride + w * 3];
                let d = &mut out[y * w * 4..(y + 1) * w * 4];
                for (px, dst) in s.as_chunks::<3>().0.iter().zip(d.as_chunks_mut::<4>().0.iter_mut()) {
                    let [r, g, b] = lab_to_rgb(px[0], px[1], px[2]);
                    dst[0] = r;
                    dst[1] = g;
                    dst[2] = b;
                    dst[3] = 255;
                }
            }
        }
        ColorType::Multiband { num_samples, .. } => {
            let n = usize::from(num_samples);
            for y in 0..h {
                let s = &src[y * row_stride..y * row_stride + w * n];
                let d = &mut out[y * w * 4..(y + 1) * w * 4];
                for (px, dst) in s.chunks_exact(n).zip(d.as_chunks_mut::<4>().0.iter_mut()) {
                    match n {
                        1 => {
                            dst[0] = px[0];
                            dst[1] = px[0];
                            dst[2] = px[0];
                            dst[3] = 255;
                        }
                        2 => {
                            dst[0] = px[0];
                            dst[1] = px[0];
                            dst[2] = px[0];
                            dst[3] = px[1];
                        }
                        3 => {
                            dst[0] = px[0];
                            dst[1] = px[1];
                            dst[2] = px[2];
                            dst[3] = 255;
                        }
                        _ if n >= 4 => {
                            dst[0] = px[0];
                            dst[1] = px[1];
                            dst[2] = px[2];
                            dst[3] = px[3];
                        }
                        _ => {}
                    }
                }
            }
        }
        _ => return Err(format!("unsupported 8-bit TIFF color type: {color_type:?}")),
    }
    Ok(out)
}

#[allow(clippy::too_many_arguments)]
fn read_sample_u8(
    buf: &DecodingResult,
    plane_offset_bytes: usize,
    row_stride_bytes: usize,
    y: usize,
    x: usize,
    ch: usize,
    samples_per_plane: usize,
    bits: u8,
) -> u8 {
    let sample_idx = x * samples_per_plane + ch;
    match buf {
        DecodingResult::U8(data) => {
            let row = plane_offset_bytes + y * row_stride_bytes;
            match bits {
                8 => data.get(row + sample_idx).copied().unwrap_or(0),
                1 => {
                    let byte = data.get(row + (sample_idx >> 3)).copied().unwrap_or(0);
                    if ((byte >> (7 - (sample_idx & 7))) & 1) != 0 {
                        255
                    } else {
                        0
                    }
                }
                2 => {
                    let byte = data.get(row + (sample_idx >> 2)).copied().unwrap_or(0);
                    let shift = 6 - ((sample_idx & 3) * 2);
                    ((byte >> shift) & 0x03) * 85
                }
                4 => {
                    let byte = data.get(row + (sample_idx >> 1)).copied().unwrap_or(0);
                    let shift = 4 - ((sample_idx & 1) * 4);
                    ((byte >> shift) & 0x0f) * 17
                }
                _ => {
                    let raw = read_bits_msb(data, row, sample_idx, usize::from(bits));
                    let max = (1u32 << bits) - 1;
                    ((raw * 255 + max / 2) / max) as u8
                }
            }
        }
        DecodingResult::U16(data) => {
            let row = (plane_offset_bytes + y * row_stride_bytes) / 2;
            let v = data.get(row + sample_idx).copied().unwrap_or(0);
            if bits == 16 {
                ((u32::from(v) * 255 + 32768) / 65535) as u8
            } else {
                let max = (1u32 << bits.min(16)) - 1;
                ((u32::from(v).min(max) * 255 + max / 2) / max) as u8
            }
        }
        DecodingResult::U32(data) => {
            let row = (plane_offset_bytes + y * row_stride_bytes) / 4;
            let v = data.get(row + sample_idx).copied().unwrap_or(0);
            (v >> 24) as u8
        }
        DecodingResult::U64(data) => {
            let row = (plane_offset_bytes + y * row_stride_bytes) / 8;
            let v = data.get(row + sample_idx).copied().unwrap_or(0);
            (v >> 56) as u8
        }
        DecodingResult::F16(data) => {
            let row = (plane_offset_bytes + y * row_stride_bytes) / 2;
            let v = data.get(row + sample_idx).map(|f| f.to_f32()).unwrap_or(0.0);
            (v.clamp(0.0, 1.0) * 255.0).round() as u8
        }
        DecodingResult::F32(data) => {
            let row = (plane_offset_bytes + y * row_stride_bytes) / 4;
            let v = data.get(row + sample_idx).copied().unwrap_or(0.0);
            (v.clamp(0.0, 1.0) * 255.0).round() as u8
        }
        DecodingResult::F64(data) => {
            let row = (plane_offset_bytes + y * row_stride_bytes) / 8;
            let v = data.get(row + sample_idx).copied().unwrap_or(0.0);
            (v.clamp(0.0, 1.0) * 255.0).round() as u8
        }
        DecodingResult::I8(data) => {
            let row = plane_offset_bytes + y * row_stride_bytes;
            let v = data.get(row + sample_idx).copied().unwrap_or(0);
            (i16::from(v) + 128) as u8
        }
        DecodingResult::I16(data) => {
            let row = (plane_offset_bytes + y * row_stride_bytes) / 2;
            let v = data.get(row + sample_idx).copied().unwrap_or(0);
            (((i32::from(v) + 32768) as u32 * 255 + 32768) / 65535) as u8
        }
        DecodingResult::I32(data) => {
            let row = (plane_offset_bytes + y * row_stride_bytes) / 4;
            let v = data.get(row + sample_idx).copied().unwrap_or(0);
            ((v as u32).wrapping_add(0x8000_0000) >> 24) as u8
        }
        DecodingResult::I64(data) => {
            let row = (plane_offset_bytes + y * row_stride_bytes) / 8;
            let v = data.get(row + sample_idx).copied().unwrap_or(0);
            ((v as u64).wrapping_add(0x8000_0000_0000_0000) >> 56) as u8
        }
    }
}

fn read_raw_index(buf: &DecodingResult, plane_offset_bytes: usize, row_stride_bytes: usize, y: usize, x: usize, bits: u8) -> usize {
    match buf {
        DecodingResult::U8(data) => {
            let row = plane_offset_bytes + y * row_stride_bytes;
            match bits {
                8 => usize::from(data.get(row + x).copied().unwrap_or(0)),
                1 => {
                    let byte = data.get(row + (x >> 3)).copied().unwrap_or(0);
                    usize::from((byte >> (7 - (x & 7))) & 1)
                }
                2 => {
                    let byte = data.get(row + (x >> 2)).copied().unwrap_or(0);
                    usize::from((byte >> (6 - ((x & 3) * 2))) & 0x03)
                }
                4 => {
                    let byte = data.get(row + (x >> 1)).copied().unwrap_or(0);
                    usize::from((byte >> (4 - ((x & 1) * 4))) & 0x0f)
                }
                _ => read_bits_msb(data, row, x, usize::from(bits)) as usize,
            }
        }
        DecodingResult::U16(data) => {
            let row = (plane_offset_bytes + y * row_stride_bytes) / 2;
            usize::from(data.get(row + x).copied().unwrap_or(0))
        }
        _ => 0,
    }
}

fn read_bits_msb(data: &[u8], row_offset: usize, sample_idx: usize, bits: usize) -> u32 {
    let bit_pos = sample_idx * bits;
    let mut acc = 0u32;
    for i in 0..bits {
        let bp = bit_pos + i;
        let byte = data.get(row_offset + (bp >> 3)).copied().unwrap_or(0);
        let bit = (byte >> (7 - (bp & 7))) & 1;
        acc = (acc << 1) | u32::from(bit);
    }
    acc
}

#[inline]
fn cmyk_to_rgb(c: u8, m: u8, y: u8, k: u8) -> [u8; 3] {
    let inv_k = 255 - u32::from(k);
    let r = ((255 - u32::from(c)) * inv_k + 127) / 255;
    let g = ((255 - u32::from(m)) * inv_k + 127) / 255;
    let b = ((255 - u32::from(y)) * inv_k + 127) / 255;
    [r as u8, g as u8, b as u8]
}

#[inline]
fn ycbcr_to_rgb(y: u8, cb: u8, cr: u8) -> [u8; 3] {
    let yf = f32::from(y);
    let cbf = f32::from(cb) - 128.0;
    let crf = f32::from(cr) - 128.0;
    let r = (yf + 1.402 * crf).clamp(0.0, 255.0).round() as u8;
    let g = (yf - 0.344136 * cbf - 0.714136 * crf).clamp(0.0, 255.0).round() as u8;
    let b = (yf + 1.772 * cbf).clamp(0.0, 255.0).round() as u8;
    [r, g, b]
}

#[inline]
fn lab_to_rgb(l_u8: u8, a_u8: u8, b_u8: u8) -> [u8; 3] {
    // TIFF CIE L*a*b* 8-bit encoding: L in 0..=255 maps to 0..=100; a, b are signed i8.
    let l = f64::from(l_u8) * (100.0 / 255.0);
    let a = f64::from(a_u8 as i8);
    let b = f64::from(b_u8 as i8);
    let fy = (l + 16.0) / 116.0;
    let fx = a / 500.0 + fy;
    let fz = fy - b / 200.0;
    let inv = |t: f64| {
        if t > 6.0 / 29.0 {
            t * t * t
        } else {
            3.0 * (6.0 / 29.0) * (6.0 / 29.0) * (t - 4.0 / 29.0)
        }
    };
    let x = 0.95047 * inv(fx);
    let y = inv(fy);
    let z = 1.08883 * inv(fz);
    let gamma = |c: f64| -> u8 {
        let clamped = c.clamp(0.0, 1.0);
        let s = if clamped <= 0.0031308 { 12.92 * clamped } else { 1.055 * clamped.powf(1.0 / 2.4) - 0.055 };
        (s.clamp(0.0, 1.0) * 255.0).round() as u8
    };
    [gamma(3.2406 * x - 1.5372 * y - 0.4986 * z), gamma(-0.9689 * x + 1.8758 * y + 0.0415 * z), gamma(0.0557 * x - 0.2040 * y + 1.0570 * z)]
}

fn unpremultiply(rgba: &mut [u8]) {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let a = u32::from(pixel[3]);
        if a == 255 {
            continue;
        }
        if a == 0 {
            pixel[0] = 0;
            pixel[1] = 0;
            pixel[2] = 0;
            continue;
        }
        for c in &mut pixel[..3] {
            *c = ((u32::from(*c) * 255 + a / 2) / a).min(255) as u8;
        }
    }
}

fn upright_size(width: u32, height: u32, orientation: u16) -> (u32, u32) {
    if (5..=8).contains(&orientation) {
        (height, width)
    } else {
        (width, height)
    }
}

fn upright(stored: &[u8], width: u32, height: u32, orientation: u16) -> Result<Vec<u8>, String> {
    let (w, h) = (width as usize, height as usize);
    let (out_w, out_h) = upright_size(width, height, orientation);
    let mut out = alloc_rgba(out_w, out_h)?;
    let out_w = out_w as usize;
    for (y, row) in stored.chunks_exact(w * 4).enumerate() {
        for (x, pixel) in row.as_chunks::<4>().0.iter().enumerate() {
            let (ux, uy) = match orientation {
                2 => (w - 1 - x, y),
                3 => (w - 1 - x, h - 1 - y),
                4 => (x, h - 1 - y),
                5 => (y, x),
                6 => (h - 1 - y, x),
                7 => (h - 1 - y, w - 1 - x),
                8 => (y, w - 1 - x),
                _ => (x, y),
            };
            let at = (uy * out_w + ux) * 4;
            out[at..at + 4].copy_from_slice(pixel);
        }
    }
    Ok(out)
}

/// Area-averaging box filter downsample for thumbnails (`max_size`).
fn downsample_rgba(src: &[u8], src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Result<Vec<u8>, String> {
    let mut out = alloc_rgba(dst_w, dst_h)?;
    let sw = src_w as usize;
    let dw = dst_w as usize;
    let dh = dst_h as usize;
    // Products of source and destination dimensions can exceed usize on wasm32.
    let bounds = |i: usize, src: u32, dst: u32| {
        let (i, src, dst) = (i as u64, u64::from(src), u64::from(dst));
        ((i * src / dst) as usize, ((i + 1) * src).div_ceil(dst) as usize)
    };
    for dy in 0..dh {
        let (y0, y1) = bounds(dy, src_h, dst_h);
        for dx in 0..dw {
            let (x0, x1) = bounds(dx, src_w, dst_w);
            let mut r = 0u64;
            let mut g = 0u64;
            let mut b = 0u64;
            let mut a = 0u64;
            let mut count = 0u64;
            for sy in y0..y1 {
                let row = sy * sw * 4;
                for sx in x0..x1 {
                    let at = row + sx * 4;
                    // Average premultiplied colours so hidden RGB cannot bleed into edges.
                    let alpha = u64::from(src[at + 3]);
                    r += u64::from(src[at]) * alpha;
                    g += u64::from(src[at + 1]) * alpha;
                    b += u64::from(src[at + 2]) * alpha;
                    a += alpha;
                    count += 1;
                }
            }
            let at = (dy * dw + dx) * 4;
            let channel = |sum: u64| (sum + a / 2).checked_div(a).unwrap_or(0) as u8;
            out[at] = channel(r);
            out[at + 1] = channel(g);
            out[at + 2] = channel(b);
            out[at + 3] = ((a + count / 2) / count) as u8;
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use tiff::encoder::colortype::{Gray8, CMYK8, RGB16, RGB8, RGBA8};
    use tiff::encoder::{Compression, DeflateLevel, TiffEncoder};

    fn make_raw_tiff(entries: &[(u16, u16, u32, u32)], extra: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(b"II");
        out.extend_from_slice(&42u16.to_le_bytes());
        out.extend_from_slice(&8u32.to_le_bytes());
        out.extend_from_slice(&(entries.len() as u16).to_le_bytes());
        for &(tag, ty, count, val) in entries {
            out.extend_from_slice(&tag.to_le_bytes());
            out.extend_from_slice(&ty.to_le_bytes());
            out.extend_from_slice(&count.to_le_bytes());
            out.extend_from_slice(&val.to_le_bytes());
        }
        out.extend_from_slice(&0u32.to_le_bytes());
        out.extend_from_slice(extra);
        out
    }

    fn encode_rgb8(w: u32, h: u32, pixels: &[u8]) -> Vec<u8> {
        let mut out = Cursor::new(Vec::new());
        let mut enc = TiffEncoder::new(&mut out).unwrap();
        enc.write_image::<RGB8>(w, h, pixels).unwrap();
        out.into_inner()
    }

    #[test]
    fn decodes_uncompressed_rgb8_tiff() {
        let mut pixels = Vec::new();
        for _y in 0..4 {
            for x in 0..6 {
                if x < 3 {
                    pixels.extend_from_slice(&[220, 40, 40]);
                } else {
                    pixels.extend_from_slice(&[40, 120, 220]);
                }
            }
        }
        let tiff = encode_rgb8(6, 4, &pixels);
        let decoded = decode_tiff_bytes(&tiff, None).unwrap();
        assert_eq!((decoded.width, decoded.height), (6, 4));
        assert_eq!(&decoded.rgba[0..4], &[220, 40, 40, 255]);
        assert_eq!(&decoded.rgba[3 * 4..4 * 4], &[40, 120, 220, 255]);
    }

    #[test]
    fn decodes_lzw_deflate_packbits_cmyk_1bit_and_16bit() {
        let rgb = vec![10u8, 20, 30, 200, 150, 100, 1, 2, 3, 250, 240, 230];
        for compression in [Compression::Lzw, Compression::Deflate(DeflateLevel::Balanced), Compression::Packbits] {
            let mut out = Cursor::new(Vec::new());
            TiffEncoder::new(&mut out).unwrap().with_compression(compression).write_image::<RGB8>(2, 2, &rgb).unwrap();
            let decoded = decode_tiff_bytes(&out.into_inner(), None).unwrap();
            assert_eq!((decoded.width, decoded.height), (2, 2));
            assert_eq!(&decoded.rgba[0..4], &[10, 20, 30, 255]);
            assert_eq!(&decoded.rgba[4..8], &[200, 150, 100, 255]);
        }

        let mut out16 = Cursor::new(Vec::new());
        TiffEncoder::new(&mut out16).unwrap().write_image::<RGB16>(2, 1, &[65535, 0, 32768, 0, 65535, 0]).unwrap();
        let decoded16 = decode_tiff_bytes(&out16.into_inner(), None).unwrap();
        assert_eq!(&decoded16.rgba[0..4], &[255, 0, 128, 255]);
        assert_eq!(&decoded16.rgba[4..8], &[0, 255, 0, 255]);

        // 1-bit monochrome WhiteIsZero (0 -> white, 1 -> black; byte 0b1010_0000 -> black, white, black, white)
        let data_off = (8 + 2 + 8 * 12 + 4) as u32;
        let mono = make_raw_tiff(
            &[
                (256, 3, 1, 4),        // ImageWidth = 4
                (257, 3, 1, 1),        // ImageLength = 1
                (258, 3, 1, 1),        // BitsPerSample = 1
                (259, 3, 1, 1),        // Compression = None
                (262, 3, 1, 0),        // Photometric = WhiteIsZero
                (273, 4, 1, data_off), // StripOffsets
                (278, 3, 1, 1),        // RowsPerStrip = 1
                (279, 4, 1, 1),        // StripByteCounts = 1
            ],
            &[0b1010_0000],
        );
        let decoded1 = decode_tiff_bytes(&mono, None).unwrap();
        assert_eq!(decoded1.rgba, vec![0, 0, 0, 255, 255, 255, 255, 255, 0, 0, 0, 255, 255, 255, 255, 255]);

        // CMYK (pure cyan = [255,0,0,0] -> RGB [0,255,255]; pure black = [0,0,0,255] -> [0,0,0])
        let mut out_cmyk = Cursor::new(Vec::new());
        TiffEncoder::new(&mut out_cmyk).unwrap().write_image::<CMYK8>(2, 1, &[255, 0, 0, 0, 0, 0, 0, 255]).unwrap();
        let decoded_cmyk = decode_tiff_bytes(&out_cmyk.into_inner(), None).unwrap();
        assert_eq!(&decoded_cmyk.rgba[0..8], &[0, 255, 255, 255, 0, 0, 0, 255]);
    }

    #[test]
    fn decodes_grayscale_and_rgba_and_downsamples() {
        let mut gray_out = Cursor::new(Vec::new());
        TiffEncoder::new(&mut gray_out).unwrap().write_image::<Gray8>(2, 2, &[0, 128, 200, 255]).unwrap();
        let g = decode_tiff_bytes(&gray_out.into_inner(), None).unwrap();
        assert_eq!(&g.rgba[0..8], &[0, 0, 0, 255, 128, 128, 128, 255]);

        let mut rgba_out = Cursor::new(Vec::new());
        let pixels = [200u8, 100, 50, 128].repeat(16);
        TiffEncoder::new(&mut rgba_out).unwrap().write_image::<RGBA8>(4, 4, &pixels).unwrap();
        let thumb = decode_tiff_bytes(&rgba_out.into_inner(), Some(2)).unwrap();
        assert_eq!((thumb.width, thumb.height), (2, 2));
        assert_eq!(&thumb.rgba[0..4], &[200, 100, 50, 128]);
    }

    #[test]
    fn transparent_pixels_do_not_tint_tiff_thumbnails() {
        let mut tiff = Cursor::new(Vec::new());
        let pixels = [255, 0, 0, 255, 0, 0, 255, 0];
        TiffEncoder::new(&mut tiff).unwrap().write_image::<RGBA8>(2, 1, &pixels).unwrap();
        let thumb = decode_tiff_bytes(&tiff.into_inner(), Some(1)).unwrap();
        assert_eq!(thumb.rgba, [255, 0, 0, 128]);
        assert_eq!(downsample_rgba(&[255, 0, 0, 0, 0, 0, 255, 0], 2, 1, 1, 1).unwrap(), [0; 4]);
    }

    #[test]
    fn rejects_damaged_and_looping_tiffs() {
        assert!(decode_tiff_bytes(b"not a tiff", None).is_err());
        // Looping IFD chain pointing back to offset 8.
        let mut looping = vec![b'I', b'I', 42, 0, 8, 0, 0, 0, 0, 0, 8, 0, 0, 0];
        assert!(decode_tiff_bytes(&looping, None).is_err());
        looping.truncate(4);
        assert!(decode_tiff_bytes(&looping, None).is_err());
    }

    #[test]
    fn encodes_tiff_directly_to_png() {
        let mut pixels = Vec::new();
        for _y in 0..4 {
            for x in 0..6 {
                pixels.extend_from_slice(if x < 3 { &[220, 40, 40] } else { &[40, 120, 220] });
            }
        }
        let tiff = encode_rgb8(6, 4, &pixels);
        let encoded = decode_tiff_to_png_bytes(&tiff).unwrap();
        assert_eq!((encoded.width, encoded.height), (6, 4));
        assert!(encoded.png.starts_with(b"\x89PNG\r\n\x1a\n"));
    }

    #[test]
    fn respects_exif_orientation() {
        // 3x2 pixels: 0 1 2 / 3 4 5, orientation 6 (90 deg CW) -> 2x3: 3 0 / 4 1 / 5 2
        let stored: Vec<u8> = (0..6u8).flat_map(|n| [n, n, n, 255]).collect();
        let turned = upright(&stored, 3, 2, 6).unwrap();
        let vals: Vec<u8> = turned.as_chunks::<4>().0.iter().map(|p| p[0]).collect();
        assert_eq!(vals, vec![3, 0, 4, 1, 5, 2]);
    }
}
