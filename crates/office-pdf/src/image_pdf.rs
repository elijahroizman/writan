use std::borrow::Borrow;
use std::collections::HashMap;
use std::io::Cursor;

use flate2::{Crc, Decompress, FlushDecompress, Status};
use jpeg_decoder::{Decoder, PixelFormat};
use pdf_writer::types::Predictor;
use pdf_writer::{Filter, Name, Pdf, Ref};
use png::{ColorType, Transformations};

use crate::flate_with;
use crate::fonts::FontStore;
use crate::model::{ImagePdfPageInput, PdfMetadata};
use crate::ocr_layer::write_words;
use crate::svg_path::Matrix;
use crate::writer::{Engine, PageDrawing};

pub fn images_to_pdf(
    pages: &[ImagePdfPageInput],
    media: &HashMap<String, Vec<u8>>,
    fonts: &HashMap<String, Vec<u8>>,
) -> Result<Vec<u8>, String> {
    images_to_pdf_with(pages, media, fonts)
}

pub fn images_to_pdf_slices(
    pages: &[ImagePdfPageInput],
    media: &HashMap<&str, &[u8]>,
    fonts: &HashMap<&str, &[u8]>,
) -> Result<Vec<u8>, String> {
    images_to_pdf_with(pages, media, fonts)
}

fn images_to_pdf_with<KM: Borrow<str> + Eq + std::hash::Hash, VM: AsRef<[u8]>, KF: Borrow<str> + Ord, VF: AsRef<[u8]>>(
    pages: &[ImagePdfPageInput],
    media: &HashMap<KM, VM>,
    fonts: &HashMap<KF, VF>,
) -> Result<Vec<u8>, String> {
    let font_store = FontStore::new(fonts);
    let mut engine = Engine::new(media, &font_store);
    for page in pages {
        let mut drawing = PageDrawing::new(page.width_pt, page.height_pt)?;
        let bytes = media.get(page.media_key.as_str()).map(AsRef::as_ref).ok_or_else(|| format!("Missing image: {}", page.media_key))?;
        let mime = page.mime.split(';').next().unwrap_or("").trim().to_ascii_lowercase();
        let valid_mime = match mime.as_str() {
            "image/jpeg" | "image/jpg" => bytes.starts_with(&[0xff, 0xd8]),
            "image/png" => is_png(bytes),
            "image/x-writan-deflate" => bytes.starts_with(b"WDF1"),
            _ => false,
        };
        if !valid_mime {
            return Err(format!("Unsupported or mismatched image MIME type: {mime}"));
        }
        Matrix([1., 0., 0., -1., 0., page.height_pt]).apply(&mut drawing.content);
        engine.draw_image(&mut drawing, &page.media_key, [0., 0., page.width_pt, page.height_pt], None)?;
        if let Some(layer) = &page.ocr_layer {
            let transform = crate::ocr_layer::layer_scale(layer, page.width_pt, page.height_pt)?;
            transform.apply(&mut drawing.content);
            write_words(&mut drawing.content, layer, &mut engine.fonts, &engine.font_names)?;
        }
        engine.add_page(drawing)?;
    }
    engine.finish(&PdfMetadata::default())
}

fn is_png(bytes: &[u8]) -> bool {
    bytes.starts_with(b"\x89PNG\r\n\x1a\n")
}

pub(crate) fn embed(pdf: &mut Pdf, next: &mut Ref, bytes: &[u8]) -> Result<(Ref, u8), String> {
    if is_png(bytes) {
        Ok((embed_png(pdf, next, bytes)?, 1))
    } else if let Some(strip) = bytes.strip_prefix(b"WDF1") {
        Ok((embed_strip(pdf, next, strip)?, 1))
    } else if let Some(mask) = bytes.strip_prefix(b"WAM1") {
        Ok((embed_text_mask(pdf, next, mask)?, 1))
    } else if bytes.starts_with(&[0xff, 0xd8]) {
        Ok((embed_jpeg(pdf, next, bytes)?, jpeg_exif_orientation(bytes)))
    } else {
        Err("PDF image must be PNG or JPEG".into())
    }
}

fn jpeg_exif_orientation(mut bytes: &[u8]) -> u8 {
    if !bytes.starts_with(&[0xff, 0xd8]) {
        return 1;
    }
    bytes = &bytes[2..];
    while let Some(rest) = bytes.strip_prefix(&[0xff]) {
        bytes = rest;
        while let Some(rest) = bytes.strip_prefix(&[0xff]) {
            bytes = rest;
        }
        let Some((&marker, tail)) = bytes.split_first() else {
            break;
        };
        if marker == 0xda || marker == 0xd9 {
            break;
        }
        let Some((len_bytes, _)) = tail.split_at_checked(2) else {
            break;
        };
        let len = u16::from_be_bytes([len_bytes[0], len_bytes[1]]) as usize;
        let Some((segment, remaining)) = tail.split_at_checked(len) else {
            break;
        };
        if marker == 0xe1 && segment.get(2..8) == Some(b"Exif\0\0") {
            let tiff = &segment[8..];
            if tiff.len() >= 8 {
                let le = match &tiff[0..2] {
                    b"II" => true,
                    b"MM" => false,
                    _ => return 1,
                };
                let r16 = |off: usize| -> Option<u16> {
                    let end = off.checked_add(2)?;
                    let b = tiff.get(off..end)?;
                    Some(if le { u16::from_le_bytes([b[0], b[1]]) } else { u16::from_be_bytes([b[0], b[1]]) })
                };
                let r32 = |off: usize| -> Option<u32> {
                    let end = off.checked_add(4)?;
                    let b = tiff.get(off..end)?;
                    Some(if le { u32::from_le_bytes([b[0], b[1], b[2], b[3]]) } else { u32::from_be_bytes([b[0], b[1], b[2], b[3]]) })
                };
                if r16(2) == Some(42) {
                    if let Some(ifd) = r32(4).and_then(|v| usize::try_from(v).ok()) {
                        if let Some(count) = r16(ifd).map(|c| c.min(128) as usize) {
                            let entries_start = ifd.checked_add(2);
                            if let Some(base) = entries_start {
                                for i in 0..count {
                                    let Some(entry) = i.checked_mul(12).and_then(|delta| base.checked_add(delta)) else {
                                        break;
                                    };
                                    let (Some(tag), Some(ty), Some(cnt)) =
                                        (r16(entry), entry.checked_add(2).and_then(r16), entry.checked_add(4).and_then(r32))
                                    else {
                                        break;
                                    };
                                    if tag == 0x0112 && ty == 3 && cnt == 1 {
                                        if let Some(val) = entry.checked_add(8).and_then(r16) {
                                            if (1..=8).contains(&val) {
                                                return val as u8;
                                            }
                                        }
                                    }
                                }
                            }
                        }
                    }
                }
            }
        }
        if len < 2 {
            break;
        }
        bytes = remaining;
    }
    1
}

fn embed_jpeg(pdf: &mut Pdf, next: &mut Ref, bytes: &[u8]) -> Result<Ref, String> {
    let mut decoder = Decoder::new(Cursor::new(bytes));
    decoder.read_info().map_err(|e| format!("Invalid JPEG: {e}"))?;
    let info = decoder.info().ok_or("Missing JPEG dimensions")?;
    let color_space = match info.pixel_format {
        PixelFormat::L8 => Name(b"DeviceGray"),
        PixelFormat::RGB24 => Name(b"DeviceRGB"),
        PixelFormat::CMYK32 => Name(b"DeviceCMYK"),
        PixelFormat::L16 => return Err("PDF JPEG requires 8-bit components".into()),
    };
    let profile = match decoder.icc_profile().filter(|profile| changes_colors(profile, info.pixel_format)) {
        Some(profile) => {
            let id = next.bump();
            let components = if matches!(info.pixel_format, PixelFormat::L8) { 1 } else { 3 };
            pdf.icc_profile(id, &compress_pixels(&profile)?).n(components).filter(Filter::FlateDecode);
            Some(id)
        }
        None => None,
    };
    let id = next.bump();
    let mut image = pdf.image_xobject(id, bytes);
    image.filter(Filter::DctDecode);
    image.width(info.width.into()).height(info.height.into()).bits_per_component(8);
    match profile {
        Some(profile) => image.color_space().icc_based(profile),
        None => {
            image.color_space_name(color_space);
        }
    }
    if matches!(info.pixel_format, PixelFormat::CMYK32) && adobe_jpeg(bytes) {
        image.decode([1., 0., 1., 0., 1., 0., 1., 0.]);
    }
    Ok(id)
}

/// Whether a photo's color profile has to go into the PDF for its colors to come out right: a valid
/// RGB or grey one, other than sRGB, which is how a photo without one is shown.
fn changes_colors(profile: &[u8], format: PixelFormat) -> bool {
    let space: &[u8] = match format {
        PixelFormat::RGB24 => b"RGB ",
        PixelFormat::L8 => b"GRAY",
        _ => return false,
    };
    let named = |name: &[u8]| profile.windows(name.len()).any(|w| w == name);
    profile.len() > 128
        && profile.get(16..20) == Some(space)
        && profile.get(36..40) == Some(b"acsp")
        // The profile's name is ASCII or UTF-16, depending on its version.
        && !named(b"sRGB")
        && !named(b"s\0R\0G\0B")
}

fn adobe_jpeg(mut bytes: &[u8]) -> bool {
    bytes = &bytes[2..];
    while let Some(rest) = bytes.strip_prefix(&[0xff]) {
        bytes = rest;
        while let Some(rest) = bytes.strip_prefix(&[0xff]) {
            bytes = rest;
        }
        let Some((&marker, tail)) = bytes.split_first() else {
            break;
        };
        if marker == 0xda || marker == 0xd9 {
            break;
        }
        let Some((len, _)) = tail.split_at_checked(2) else {
            break;
        };
        let len = u16::from_be_bytes([len[0], len[1]]) as usize;
        let Some((segment, remaining)) = tail.split_at_checked(len) else {
            break;
        };
        if marker == 0xee && segment.get(2..7) == Some(b"Adobe") {
            return true;
        }
        if len < 2 {
            break;
        }
        bytes = remaining;
    }
    false
}

/// The most bytes a PNG may take once decoded (and its palette expanded) for PDF export.
const MAX_PNG_PIXEL_BYTES: u64 = 128 * 1024 * 1024;

fn embed_png(pdf: &mut Pdf, next: &mut Ref, bytes: &[u8]) -> Result<Ref, String> {
    if let Some(png) = OpaquePng::read(bytes)? {
        return Ok(png.embed(pdf, next));
    }
    embed_png_decoded(pdf, next, bytes)
}

/// An opaque, non-interlaced 8-bit PNG or 1-bit grey scan. A PDF's FlateDecode with PNG
/// predictors reads its compressed rows exactly as a PNG decoder does, so they're copied into the
/// PDF as they are instead of being decoded and compressed again.
struct OpaquePng<'a> {
    width: u32,
    height: u32,
    depth: u8,
    /// Components per pixel: 1 for grey and palette indices, 3 for colour.
    colors: u8,
    /// The palette's RGB entries, for a palette image.
    palette: Option<&'a [u8]>,
    /// The zlib stream of the image's rows, its IDAT chunks joined.
    data: Vec<u8>,
}

impl<'a> OpaquePng<'a> {
    /// The PNG when its rows can go into the PDF as they are, None when it has to be decoded
    /// (transparency, 16 bits, interlacing, an animation, or anything malformed). Errs only when
    /// it's too large to export, as decoding it would.
    fn read(bytes: &'a [u8]) -> Result<Option<Self>, String> {
        let Some(mut rest) = bytes.strip_prefix(b"\x89PNG\r\n\x1a\n") else {
            return Ok(None);
        };
        let mut chunk = || -> Option<([u8; 4], &'a [u8])> {
            let (len, tail) = rest.split_at_checked(4)?;
            let len = u32::from_be_bytes(len.try_into().ok()?);
            if len > i32::MAX as u32 {
                return None;
            }
            let (kind_and_data, tail) = tail.split_at_checked(4 + len as usize)?;
            let (crc, tail) = tail.split_at_checked(4)?;
            let mut check = Crc::new();
            check.update(kind_and_data);
            if check.sum() != u32::from_be_bytes(crc.try_into().ok()?) {
                return None;
            }
            rest = tail;
            let (kind, data) = kind_and_data.split_at(4);
            Some((kind.try_into().ok()?, data))
        };
        let Some((kind, header)) = chunk() else {
            return Ok(None);
        };
        if &kind != b"IHDR" {
            return Ok(None);
        }
        let [w0, w1, w2, w3, h0, h1, h2, h3, depth, color_type, compression, filter, interlace] = *header else {
            return Ok(None);
        };
        let (width, height) = (u32::from_be_bytes([w0, w1, w2, w3]), u32::from_be_bytes([h0, h1, h2, h3]));
        if width == 0 || height == 0 || width > i32::MAX as u32 || height > i32::MAX as u32 {
            return Ok(None);
        }
        // Colour type 0 is grey, 2 colour and 3 a palette; the others carry alpha.
        let (colors, expanded) = match color_type {
            0 => (1u8, 1u64),
            2 => (3, 3),
            3 => (1, 3),
            _ => return Ok(None),
        };
        if (depth != 8 && !(color_type == 0 && depth == 1)) || compression != 0 || filter != 0 || interlace != 0 {
            return Ok(None);
        }
        // The same limit as decoding: a palette image decodes to colour.
        if u64::from(width) * u64::from(height) * expanded > MAX_PNG_PIXEL_BYTES {
            return Err("PNG is too large for PDF export".into());
        }
        let mut palette = None;
        let mut data = Vec::new();
        loop {
            let Some((kind, body)) = chunk() else {
                return Ok(None);
            };
            match &kind {
                b"IDAT" => data.extend_from_slice(body),
                // The image's rows end with its last IDAT chunk.
                _ if !data.is_empty() => break,
                b"PLTE" => {
                    if palette.is_some() || body.is_empty() || body.len() % 3 != 0 || body.len() > 256 * 3 {
                        return Ok(None);
                    }
                    palette = Some(body);
                }
                // Transparency, an animation, or the image ending without rows.
                b"tRNS" | b"acTL" | b"fcTL" | b"IEND" => return Ok(None),
                // A critical chunk this doesn't know changes how the image is read.
                [first, ..] if first.is_ascii_uppercase() => return Ok(None),
                _ => {}
            }
        }
        if color_type == 3 && palette.is_none() {
            return Ok(None);
        }
        let row = (u64::from(width) * u64::from(colors) * u64::from(depth)).div_ceil(8) + 1;
        if !rows_inflate(&data, row, u64::from(height)) {
            return Ok(None);
        }
        Ok(Some(Self { width, height, depth, colors, palette: palette.filter(|_| color_type == 3), data }))
    }

    fn embed(self, pdf: &mut Pdf, next: &mut Ref) -> Ref {
        let id = next.bump();
        let mut image = pdf.image_xobject(id, &self.data);
        image.filter(Filter::FlateDecode);
        image
            .decode_parms()
            .predictor(Predictor::PngOptimum)
            .colors(i32::from(self.colors))
            .bits_per_component(i32::from(self.depth))
            .columns(self.width as i32);
        image.width(self.width as i32).height(self.height as i32).bits_per_component(i32::from(self.depth));
        match self.palette {
            Some(palette) => {
                // Indices past the palette's end are black, as the PNG decoder draws them.
                let mut lookup = palette.to_vec();
                lookup.resize(256 * 3, 0);
                image.color_space().indexed(Name(b"DeviceRGB"), 255, &lookup);
            }
            None => {
                image.color_space_name(Name(if self.colors == 1 { b"DeviceGray" } else { b"DeviceRGB" }));
            }
        }
        id
    }
}

/// Whether the zlib stream `data` holds exactly `rows` rows of `row` bytes, each starting with a
/// PNG filter type, and nothing after them. It inflates into a small buffer, so a stream that
/// claims to hold more stops early.
fn rows_inflate(data: &[u8], row: u64, rows: u64) -> bool {
    let Some(expected) = row.checked_mul(rows) else {
        return false;
    };
    valid_stream(data, expected, Some(row))
}

fn valid_stream(data: &[u8], expected: u64, png_stride: Option<u64>) -> bool {
    let mut inflate = Decompress::new(true);
    let mut out = vec![0u8; expected.min(64 * 1024) as usize];
    loop {
        let (read, written) = (inflate.total_in(), inflate.total_out());
        let Some(input) = usize::try_from(read).ok().and_then(|at| data.get(at..)) else {
            return false;
        };
        let Ok(status) = inflate.decompress(input, &mut out, FlushDecompress::None) else {
            return false;
        };
        let made = inflate.total_out() - written;
        if inflate.total_out() > expected {
            return false;
        }
        // The filter type starting each row in this piece: None, Sub, Up, Average or Paeth.
        if let Some(row) = png_stride {
            let mut at = (row - written % row) % row;
            while at < made {
                if out[at as usize] > 4 {
                    return false;
                }
                at += row;
            }
        }
        match status {
            Status::StreamEnd => return inflate.total_out() == expected && inflate.total_in() == data.len() as u64,
            _ if made == 0 && inflate.total_in() == read => return false,
            _ => {}
        }
    }
}

fn compress_pixels(bytes: &[u8]) -> Result<Vec<u8>, String> {
    flate_with(bytes, flate2::Compression::fast())
}

/// An unpredicted, chunky 8-bit TIFF strip. Verify its exact expanded size
/// before copying the compressed stream into the PDF.
fn embed_strip(pdf: &mut Pdf, next: &mut Ref, bytes: &[u8]) -> Result<Ref, String> {
    let (header, data) = bytes.split_at_checked(9).ok_or("Truncated image strip")?;
    let width = u32::from_le_bytes(header[..4].try_into().unwrap());
    let height = u32::from_le_bytes(header[4..8].try_into().unwrap());
    let channels = header[8];
    let space = match channels {
        1 => Name(b"DeviceGray"),
        3 => Name(b"DeviceRGB"),
        _ => return Err("Invalid image strip channels".into()),
    };
    let pixels = u64::from(width) * u64::from(height);
    // Respect both the TIFF decoder's 64 MP limit and the PDF image byte limit.
    let max_pixels = (64 * 1024 * 1024).min(MAX_PNG_PIXEL_BYTES / u64::from(channels));
    if pixels == 0 || pixels > max_pixels || !valid_stream(data, pixels * u64::from(channels), None) {
        return Err("Invalid image strip data".into());
    }
    let id = next.bump();
    let mut image = pdf.image_xobject(id, data);
    image.filter(Filter::FlateDecode);
    image.width(width as i32).height(height as i32).bits_per_component(8).color_space_name(space);
    Ok(id)
}

/// The canvas supplies RGB ink and 8-bit coverage (see textMask in exporter.ts).
/// The color and its soft mask both cover the unit square, independent of resolution.
fn embed_text_mask(pdf: &mut Pdf, next: &mut Ref, bytes: &[u8]) -> Result<Ref, String> {
    let (header, alpha) = bytes.split_at_checked(11).ok_or("Truncated text mask")?;
    let width = u32::from_le_bytes(header[..4].try_into().unwrap());
    let height = u32::from_le_bytes(header[4..8].try_into().unwrap());
    let count = u64::from(width) * u64::from(height);
    if count == 0 || count > MAX_PNG_PIXEL_BYTES / 4 || !valid_stream(alpha, count, None) {
        return Err("Invalid text mask dimensions".into());
    }
    let mask = next.bump();
    let mut coverage = pdf.image_xobject(mask, alpha);
    coverage.filter(Filter::FlateDecode);
    coverage.width(width as i32).height(height as i32).bits_per_component(8).color_space().device_gray();
    drop(coverage);

    let id = next.bump();
    let mut ink = pdf.image_xobject(id, &header[8..11]);
    ink.width(1).height(1).bits_per_component(8).color_space().device_rgb();
    ink.s_mask(mask);
    Ok(id)
}

fn embed_png_decoded(pdf: &mut Pdf, next: &mut Ref, bytes: &[u8]) -> Result<Ref, String> {
    let mut decoder = png::Decoder::new(Cursor::new(bytes));
    decoder.set_transformations(Transformations::EXPAND);
    let mut reader = decoder.read_info().map_err(|e| format!("Invalid PNG: {e}"))?;
    let len = reader.output_buffer_size().filter(|n| *n as u64 <= MAX_PNG_PIXEL_BYTES).ok_or("PNG is too large for PDF export")?;
    let mut pixels = vec![0; len];
    let info = reader.next_frame(&mut pixels).map_err(|e| format!("Invalid PNG: {e}"))?;
    let (width, height) = (info.width as i32, info.height as i32);
    let (bits, sample_size) = if info.bit_depth == png::BitDepth::Sixteen { (16, 2) } else { (8, 1) };
    let (color_space, channels, alpha) = match info.color_type {
        ColorType::Rgb => (Name(b"DeviceRGB"), 3, false),
        ColorType::Rgba => (Name(b"DeviceRGB"), 3, true),
        ColorType::Grayscale => (Name(b"DeviceGray"), 1, false),
        ColorType::GrayscaleAlpha => (Name(b"DeviceGray"), 1, true),
        ColorType::Indexed => return Err("Could not expand PNG palette".into()),
    };
    let pixels = &pixels[..info.buffer_size()];
    let mut mask = None;
    let color_data = if alpha {
        let pixel_size = (channels + 1) * sample_size;
        let mut colors = Vec::with_capacity(pixels.len() / pixel_size * channels * sample_size);
        let mut alphas = Vec::with_capacity(pixels.len() / pixel_size * sample_size);
        for pixel in pixels.chunks_exact(pixel_size) {
            let (color, alpha) = pixel.split_at(channels * sample_size);
            colors.extend_from_slice(color);
            alphas.extend_from_slice(alpha);
        }
        if alphas.iter().any(|&byte| byte != 255) {
            let compressed = compress_pixels(&alphas)?;
            let id = next.bump();
            let mut image = pdf.image_xobject(id, &compressed);
            image.filter(Filter::FlateDecode);
            image.width(width).height(height).bits_per_component(bits).color_space().device_gray();
            mask = Some(id);
        }
        compress_pixels(&colors)?
    } else {
        compress_pixels(pixels)?
    };
    let id = next.bump();
    let mut image = pdf.image_xobject(id, &color_data);
    image.filter(Filter::FlateDecode);
    image.width(width).height(height).bits_per_component(bits).color_space_name(color_space);
    if let Some(mask) = mask {
        image.s_mask(mask);
    }
    Ok(id)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::flate;

    fn encode(
        width: u32,
        height: u32,
        color: ColorType,
        depth: png::BitDepth,
        pixels: &[u8],
        setup: impl FnOnce(&mut png::Encoder<&mut Vec<u8>>),
    ) -> Vec<u8> {
        let mut bytes = Vec::new();
        let mut encoder = png::Encoder::new(&mut bytes, width, height);
        encoder.set_color(color);
        encoder.set_depth(depth);
        setup(&mut encoder);
        let mut writer = encoder.write_header().unwrap();
        writer.write_image_data(pixels).unwrap();
        writer.finish().unwrap();
        bytes
    }

    fn gradient(width: u32, height: u32, channels: u32) -> Vec<u8> {
        (0..height).flat_map(|y| (0..width * channels).map(move |x| ((x * 3 + y * 5) % 251) as u8)).collect()
    }

    /// The PDF with one image, and the image's stream in it.
    fn embedded(bytes: &[u8], decoded: bool) -> (Vec<u8>, lopdf::Stream) {
        let mut pdf = Pdf::new();
        let mut next = Ref::new(1);
        let id =
            if decoded { embed_png_decoded(&mut pdf, &mut next, bytes).unwrap() } else { embed_png(&mut pdf, &mut next, bytes).unwrap() };
        let catalog = next.bump();
        let pages = next.bump();
        pdf.catalog(catalog).pages(pages);
        pdf.pages(pages).count(0);
        let out = pdf.finish();
        let doc = lopdf::Document::load_mem(&out).unwrap();
        let stream = doc.get_object((id.get() as u32, 0)).unwrap().as_stream().unwrap().clone();
        (out, stream)
    }

    /// The pixels of a stream with PNG predictors, unfiltered here: lopdf's Average filter is wrong.
    fn unfiltered(stream: &lopdf::Stream, bpp: usize) -> Vec<u8> {
        let parms = decode_parms(stream).unwrap();
        let columns = parms.get(b"Columns").unwrap().as_i64().unwrap() as usize;
        let bits = parms.get(b"BitsPerComponent").unwrap().as_i64().unwrap() as usize;
        let row = (columns * bpp * bits).div_ceil(8);
        let mut raw = Vec::new();
        std::io::Read::read_to_end(&mut flate2::read::ZlibDecoder::new(&stream.content[..]), &mut raw).unwrap();
        let mut out: Vec<u8> = Vec::new();
        for line in raw.chunks(row + 1) {
            let (filter, line) = (line[0], &line[1..]);
            let start = out.len();
            for (i, &byte) in line.iter().enumerate() {
                let left = if i >= bpp { out[start + i - bpp] } else { 0 };
                let up = if start >= row { out[start - row + i] } else { 0 };
                let corner = if i >= bpp && start >= row { out[start - row + i - bpp] } else { 0 };
                let predicted = match filter {
                    0 => 0,
                    1 => left,
                    2 => up,
                    3 => ((u16::from(left) + u16::from(up)) / 2) as u8,
                    4 => {
                        let p = i16::from(left) + i16::from(up) - i16::from(corner);
                        let (pa, pb, pc) = ((p - i16::from(left)).abs(), (p - i16::from(up)).abs(), (p - i16::from(corner)).abs());
                        if pa <= pb && pa <= pc {
                            left
                        } else if pb <= pc {
                            up
                        } else {
                            corner
                        }
                    }
                    _ => panic!("filter type {filter}"),
                };
                out.push(byte.wrapping_add(predicted));
            }
        }
        out
    }

    fn decode_parms(stream: &lopdf::Stream) -> Option<&lopdf::Dictionary> {
        stream.dict.get(b"DecodeParms").ok().and_then(|o| o.as_dict().ok())
    }

    #[test]
    fn opaque_pngs_keep_their_compressed_rows() {
        for (color, channels, name) in [(ColorType::Rgb, 3, &b"DeviceRGB"[..]), (ColorType::Grayscale, 1, b"DeviceGray")] {
            let pixels = gradient(64, 48, channels);
            let bytes = encode(64, 48, color, png::BitDepth::Eight, &pixels, |e| e.set_compression(png::Compression::High));
            let (out, stream) = embedded(&bytes, false);
            let parms = decode_parms(&stream).expect("rows go in as they are");
            assert_eq!(parms.get(b"Predictor").unwrap().as_i64().unwrap(), 15);
            assert_eq!(parms.get(b"Colors").unwrap().as_i64().unwrap(), i64::from(channels));
            assert_eq!(parms.get(b"Columns").unwrap().as_i64().unwrap(), 64);
            assert_eq!(stream.dict.get(b"ColorSpace").unwrap().as_name().unwrap(), name);
            assert_eq!(unfiltered(&stream, channels as usize), pixels);
            // Decoding and compressing again gives the same pixels in a bigger file.
            let (again, decoded) = embedded(&bytes, true);
            assert!(decode_parms(&decoded).is_none());
            assert_eq!(decoded.decompressed_content().unwrap(), pixels);
            assert!(out.len() < again.len(), "{} bytes as they are, {} decoded", out.len(), again.len());
        }
    }

    #[test]
    fn bilevel_scans_keep_packed_rows_and_padding() {
        let pixels = [0xaa, 0x80, 0x55, 0x00];
        let bytes = encode(9, 2, ColorType::Grayscale, png::BitDepth::One, &pixels, |_| {});
        let (_, stream) = embedded(&bytes, false);
        assert_eq!(stream.dict.get(b"BitsPerComponent").unwrap().as_i64().unwrap(), 1);
        assert_eq!(unfiltered(&stream, 1), pixels);
    }

    #[test]
    fn palette_pngs_keep_their_indices() {
        let palette = [10, 20, 30, 200, 100, 50, 0, 255, 0];
        let indices: Vec<u8> = (0..32 * 8).map(|i| (i % 3) as u8).collect();
        let bytes = encode(32, 8, ColorType::Indexed, png::BitDepth::Eight, &indices, |e| e.set_palette(palette.to_vec()));
        let (_, stream) = embedded(&bytes, false);
        assert_eq!(unfiltered(&stream, 1), indices);
        let space = stream.dict.get(b"ColorSpace").unwrap().as_array().unwrap();
        assert_eq!(space[0].as_name().unwrap(), b"Indexed");
        assert_eq!(space[2].as_i64().unwrap(), 255);
        let lookup = space[3].as_str().unwrap();
        assert_eq!(lookup.len(), 256 * 3);
        assert_eq!(&lookup[..9], &palette);
        assert!(lookup[9..].iter().all(|&b| b == 0));
    }

    #[test]
    fn other_pngs_are_decoded() {
        let rgba = encode(4, 2, ColorType::Rgba, png::BitDepth::Eight, &[128; 32], |_| {});
        let sixteen = encode(4, 2, ColorType::Rgb, png::BitDepth::Sixteen, &[7; 48], |_| {});
        let transparent = encode(4, 2, ColorType::Rgb, png::BitDepth::Eight, &[9; 24], |e| e.set_trns(vec![0, 9, 0, 9, 0, 9]));
        let low_bits = encode(8, 2, ColorType::Grayscale, png::BitDepth::Four, &[0x12; 8], |_| {});
        for bytes in [rgba, sixteen, transparent, low_bits] {
            assert!(OpaquePng::read(&bytes).unwrap().is_none());
            let (_, stream) = embedded(&bytes, false);
            assert!(decode_parms(&stream).is_none());
        }
        let mut interlaced = encode(16, 16, ColorType::Rgb, png::BitDepth::Eight, &gradient(16, 16, 3), |_| {});
        // The interlace method is IHDR's last byte; fix its CRC after.
        interlaced[28] = 1;
        let mut crc = Crc::new();
        crc.update(&interlaced[12..29]);
        interlaced[29..33].copy_from_slice(&crc.sum().to_be_bytes());
        assert!(OpaquePng::read(&interlaced).unwrap().is_none());
    }

    #[test]
    fn malformed_pngs_are_not_passed_through() {
        let pixels = gradient(16, 16, 3);
        let good = encode(16, 16, ColorType::Rgb, png::BitDepth::Eight, &pixels, |_| {});
        assert!(OpaquePng::read(&good).unwrap().is_some());
        // A bad CRC anywhere it reads.
        for at in [20, good.len() - 20] {
            let mut bad = good.clone();
            bad[at] ^= 0x55;
            assert!(OpaquePng::read(&bad).unwrap().is_none(), "flipped byte {at}");
        }
        // Rows that are cut short, or claim to be more than the header says.
        let short = encode(16, 15, ColorType::Rgb, png::BitDepth::Eight, &pixels[..16 * 15 * 3], |_| {});
        let mut taller = short.clone();
        taller[20..24].copy_from_slice(&16u32.to_be_bytes());
        let mut crc = Crc::new();
        crc.update(&taller[12..29]);
        taller[29..33].copy_from_slice(&crc.sum().to_be_bytes());
        assert!(OpaquePng::read(&taller).unwrap().is_none());
        assert!(!rows_inflate(&flate(&[0, 1, 2, 3]).unwrap(), 4, 2));
        assert!(!rows_inflate(&flate(&[0, 1, 2, 3, 0, 1, 2, 3, 0]).unwrap(), 4, 2));
        // A filter type past Paeth.
        assert!(!rows_inflate(&flate(&[0, 1, 2, 3, 5, 1, 2, 3]).unwrap(), 4, 2));
        assert!(rows_inflate(&flate(&[0, 1, 2, 3, 4, 1, 2, 3]).unwrap(), 4, 2));
        // Trailing bytes after the stream.
        let mut trailing = flate(&[0, 1, 2, 3, 4, 1, 2, 3]).unwrap();
        trailing.push(0);
        assert!(!rows_inflate(&trailing, 4, 2));
        assert!(!rows_inflate(b"not zlib", 4, 2));
        assert!(!rows_inflate(&[], 4, 2));
    }

    #[test]
    fn huge_pngs_still_err() {
        // 8193 × 8193 colour pixels is over the limit, whether passed through or decoded.
        let mut header = b"\x89PNG\r\n\x1a\n\0\0\0\x0dIHDR".to_vec();
        header.extend_from_slice(&8193u32.to_be_bytes());
        header.extend_from_slice(&8193u32.to_be_bytes());
        header.extend_from_slice(&[8, 2, 0, 0, 0]);
        let mut crc = Crc::new();
        crc.update(&header[12..]);
        header.extend_from_slice(&crc.sum().to_be_bytes());
        assert_eq!(OpaquePng::read(&header).err().as_deref(), Some("PNG is too large for PDF export"));
    }

    /// The test photo with `profile` in it.
    fn photo_with(profile: &[u8]) -> Vec<u8> {
        let photo = include_bytes!("../tests/fixtures/pixels.jpg");
        let mut bytes = photo[..2].to_vec();
        bytes.extend([0xff, 0xe2]);
        bytes.extend((16 + profile.len() as u16).to_be_bytes());
        bytes.extend(b"ICC_PROFILE\0\x01\x01");
        bytes.extend(profile);
        bytes.extend(&photo[2..]);
        bytes
    }

    #[test]
    fn a_photo_keeps_a_color_profile_that_changes_its_colors() {
        let profile = |space: &[u8], name: &[u8]| {
            let mut profile = vec![0; 128];
            profile[16..20].copy_from_slice(space);
            profile[36..40].copy_from_slice(b"acsp");
            profile.extend(name);
            profile
        };
        let written = |profile: &[u8]| {
            let mut pdf = Pdf::new();
            let photo = photo_with(profile);
            embed_jpeg(&mut pdf, &mut Ref::new(1), &photo).unwrap();
            let bytes = pdf.finish();
            assert!(bytes.windows(photo.len()).any(|w| w == photo), "the photo itself is copied as it is");
            String::from_utf8_lossy(&bytes).into_owned()
        };
        let wide = written(&profile(b"RGB ", b"ProPhoto RGB"));
        assert!(wide.contains("/ICCBased 1 0 R") && wide.contains("/N 3"), "{wide}");
        for plain in [
            profile(b"RGB ", b"sRGB IEC61966-2.1"),
            profile(b"RGB ", b"\0s\0R\0G\0B"),
            profile(b"CMYK", b"Press"),
            b"not a profile".to_vec(),
        ] {
            let pdf = written(&plain);
            assert!(pdf.contains("/DeviceRGB") && !pdf.contains("/ICCBased"), "{pdf}");
        }
    }
}
