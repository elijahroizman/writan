//! HEIC photos (iPhones save them) decoded by the system: ImageIO on macOS, and WIC on Windows
//! when the HEIF and HEVC Video Extensions are installed. src/lib/images/heic.ts asks here
//! before it loads libheif's WebAssembly, which stays for Linux and for a Windows without them.
//!
//! A photo comes back as the web view's canvas wants it: upright, in sRGB, with straight alpha.

use tauri::ipc::{InvokeBody, Request, Response};
use tokio::sync::Semaphore;

#[cfg(target_os = "macos")]
mod macos;
#[cfg(windows)]
mod windows;

/// The error when the system can't decode HEIC at all. heic.ts stops asking once it gets it.
pub const UNAVAILABLE: &str = "No system HEIC decoder.";
const DAMAGED: &str = "Couldn’t decode this HEIC photo.";

/// The biggest picture a web view's canvas holds (Chromium's limit), 268 million pixels.
const MAX_PIXELS: u64 = 1 << 28;

/// Two photos at a time: each holds its pixels (48 MB for an iPhone's 12 megapixels) until the
/// web view has them, and a document with many photos asks for them all at once.
static BUSY: Semaphore = Semaphore::const_new(2);

/// Upright sRGB pixels, RGBA with straight alpha, top row first.
pub struct Picture {
    width: u32,
    height: u32,
    rgba: Vec<u8>,
}

impl Picture {
    /// The pixels, then the width and height as little-endian u32s. `pixels` left room for them.
    fn into_bytes(mut self) -> Vec<u8> {
        self.rgba.extend_from_slice(&self.width.to_le_bytes());
        self.rgba.extend_from_slice(&self.height.to_le_bytes());
        self.rgba
    }
}

/// Zeroed room for a width × height picture, with 8 bytes to spare for `into_bytes`.
fn pixels(width: u32, height: u32) -> Result<Vec<u8>, String> {
    let count = u64::from(width) * u64::from(height);
    if count == 0 || count > MAX_PIXELS {
        return Err(DAMAGED.into());
    }
    let len = count as usize * 4;
    let mut out = Vec::new();
    out.try_reserve_exact(len + 8)
        .map_err(|_| "Not enough memory for this photo.".to_string())?;
    out.resize(len, 0);
    Ok(out)
}

/// The size of a stored width × height picture once turned upright by EXIF `orientation`.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn upright_size(width: u32, height: u32, orientation: u16) -> (u32, u32) {
    if (5..=8).contains(&orientation) {
        (height, width)
    } else {
        (width, height)
    }
}

/// The stored picture (RGBA, `width` × `height`) turned upright by EXIF `orientation`:
/// 2 mirrors it, 3 turns it half way, 4 flips it, 5 mirrors it along its diagonal, 6 turns it a
/// quarter clockwise, 7 mirrors it along the other diagonal and 8 turns it a quarter anticlockwise.
#[cfg_attr(not(any(windows, target_os = "macos")), allow(dead_code))]
fn upright(stored: &[u8], width: u32, height: u32, orientation: u16) -> Result<Vec<u8>, String> {
    let (w, h) = (width as usize, height as usize);
    let (out_w, out_h) = upright_size(width, height, orientation);
    let mut out = pixels(out_w, out_h)?;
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

/// Undoes premultiplied alpha. A photo with no transparency is left as it is.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn unpremultiply(rgba: &mut [u8]) {
    for pixel in rgba.as_chunks_mut::<4>().0 {
        let a = u32::from(pixel[3]);
        if a == 255 {
            continue;
        }
        for c in &mut pixel[..3] {
            *c = (u32::from(*c) * 255 + a / 2)
                .checked_div(a)
                .map_or(0, |v| v.min(255) as u8);
        }
    }
}

fn decode(bytes: &[u8]) -> Result<Picture, String> {
    #[cfg(target_os = "macos")]
    return macos::decode(bytes);
    #[cfg(windows)]
    return windows::decode(bytes);
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let _ = bytes;
        Err(UNAVAILABLE.into())
    }
}

/// Decodes the HEIC photo that is the request's body. Answers with its pixels, then its width
/// and height (see `Picture::into_bytes`), or `UNAVAILABLE` when the system has no decoder.
#[tauri::command]
pub async fn decode_heic(request: Request<'_>) -> Result<Response, String> {
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("Expected the photo’s bytes".into());
    };
    if cfg!(not(any(target_os = "macos", windows))) {
        return Err(UNAVAILABLE.into());
    }
    let _turn = BUSY.acquire().await.map_err(|e| e.to_string())?;
    let bytes = bytes.clone();
    let picture = tauri::async_runtime::spawn_blocking(move || decode(&bytes))
        .await
        .map_err(|e| e.to_string())??;
    Ok(Response::new(picture.into_bytes()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A 3 × 2 picture whose pixels are numbered 0 to 5, row by row.
    fn numbered() -> Vec<u8> {
        (0..6u8).flat_map(|n| [n, n, n, 255]).collect()
    }

    fn numbers(rgba: &[u8]) -> Vec<u8> {
        rgba.as_chunks::<4>().0.iter().map(|p| p[0]).collect()
    }

    #[test]
    fn heic_upright_turns_and_mirrors_like_exif() {
        // 0 1 2
        // 3 4 5
        let cases: [(u16, (u32, u32), [u8; 6]); 8] = [
            (1, (3, 2), [0, 1, 2, 3, 4, 5]),
            (2, (3, 2), [2, 1, 0, 5, 4, 3]),
            (3, (3, 2), [5, 4, 3, 2, 1, 0]),
            (4, (3, 2), [3, 4, 5, 0, 1, 2]),
            (5, (2, 3), [0, 3, 1, 4, 2, 5]),
            (6, (2, 3), [3, 0, 4, 1, 5, 2]),
            (7, (2, 3), [5, 2, 4, 1, 3, 0]),
            (8, (2, 3), [2, 5, 1, 4, 0, 3]),
        ];
        for (orientation, size, expected) in cases {
            assert_eq!(
                upright_size(3, 2, orientation),
                size,
                "orientation {orientation}"
            );
            let out = upright(&numbered(), 3, 2, orientation).unwrap();
            assert_eq!(numbers(&out), expected, "orientation {orientation}");
        }
    }

    #[test]
    fn heic_unpremultiply_restores_straight_alpha() {
        let mut rgba = vec![128, 64, 0, 128, 10, 20, 30, 255, 7, 7, 7, 0];
        unpremultiply(&mut rgba);
        assert_eq!(rgba, vec![255, 128, 0, 128, 10, 20, 30, 255, 0, 0, 0, 0]);
    }

    #[test]
    fn heic_answer_ends_with_its_size() {
        let picture = Picture {
            width: 2,
            height: 1,
            rgba: pixels(2, 1).unwrap(),
        };
        assert!(picture.rgba.capacity() >= 16);
        let bytes = picture.into_bytes();
        assert_eq!(bytes.len(), 16);
        assert_eq!(&bytes[8..], &[2, 0, 0, 0, 1, 0, 0, 0]);
    }

    #[test]
    fn heic_refuses_empty_and_huge_pictures() {
        assert!(pixels(0, 10).is_err());
        assert!(pixels(1 << 15, 1 << 15).is_err());
    }

    /// A pixel's color, as the system decoded it, is within a few levels of what libheif gives
    /// (HEVC is lossy).
    #[cfg(any(target_os = "macos", windows))]
    fn near(picture: &Picture, x: u32, y: u32, rgb: [u8; 3]) -> bool {
        let at = ((y * picture.width + x) * 4) as usize;
        let got = &picture.rgba[at..at + 3];
        got.iter().zip(rgb).all(|(&a, b)| a.abs_diff(b) <= 8)
    }

    /// Decodes a fixture with the system's decoder. None when this Windows has no HEIC decoder
    /// (GitHub's runners don't), so the test can say so instead of failing.
    #[cfg(any(target_os = "macos", windows))]
    fn system(name: &str, bytes: &[u8]) -> Option<Picture> {
        match decode(bytes) {
            Ok(picture) => Some(picture),
            Err(e) if cfg!(windows) && e == UNAVAILABLE => {
                eprintln!("{name}: this Windows has no HEIC decoder, so heic.ts uses libheif");
                None
            }
            Err(e) => panic!("{name}: {e}"),
        }
    }

    // fixtures/make.py makes these. The expected colors are libheif's.
    #[cfg(any(target_os = "macos", windows))]
    const GREEN: [u8; 3] = [0, 255, 0];
    #[cfg(any(target_os = "macos", windows))]
    const RED: [u8; 3] = [254, 0, 0];
    #[cfg(any(target_os = "macos", windows))]
    const BLUE: [u8; 3] = [0, 0, 254];

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn heic_system_decoder_turns_photos_once() {
        // Turned a quarter clockwise: red on top, blue below, green in the top-right corner.
        let Some(p) = system("turned", include_bytes!("fixtures/turned.heic")) else {
            return;
        };
        assert_eq!((p.width, p.height), (32, 48));
        assert!(near(&p, 28, 3, GREEN) && near(&p, 3, 3, RED) && near(&p, 16, 12, RED));
        assert!(near(&p, 16, 36, BLUE) && near(&p, 28, 44, BLUE));

        // Mirrored along the diagonal: the same, with green in the top-left corner.
        let p = system("mirrored", include_bytes!("fixtures/mirrored.heic")).unwrap();
        assert_eq!((p.width, p.height), (32, 48));
        assert!(near(&p, 3, 3, GREEN) && near(&p, 28, 3, RED) && near(&p, 16, 36, BLUE));
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn heic_system_decoder_converts_display_p3_to_srgb() {
        // Display P3's (230, 60, 40) is (251, 31, 13) in sRGB.
        let Some(p) = system("p3", include_bytes!("fixtures/p3.heic")) else {
            return;
        };
        assert_eq!((p.width, p.height), (16, 16));
        let at = (8 * 16 + 8) * 4;
        assert!(near(&p, 8, 8, [251, 31, 13]), "{:?}", &p.rgba[at..at + 4]);
        assert_eq!(p.rgba[at + 3], 255);
    }

    // TEMPORARY (removed before merge): decodes every HEIC in $HEIC_BENCH_DIR two at a time, as
    // decode_heic does, and prints the time.
    #[cfg(any(target_os = "macos", windows))]
    #[test]
    #[ignore]
    fn heic_bench() {
        let dir = std::env::var("HEIC_BENCH_DIR").unwrap();
        let mut files: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().path())
            .collect();
        files.sort();
        let at_once: usize = std::env::var("HEIC_BENCH_AT_ONCE").map_or(2, |n| n.parse().unwrap());
        let start = std::time::Instant::now();
        for pair in files.chunks(at_once) {
            std::thread::scope(|s| {
                for path in pair {
                    s.spawn(move || {
                        let t = std::time::Instant::now();
                        let bytes = std::fs::read(path).unwrap();
                        match decode(&bytes) {
                            Ok(p) => eprintln!(
                                "{} {}x{} {} ms",
                                path.display(),
                                p.width,
                                p.height,
                                t.elapsed().as_millis()
                            ),
                            Err(e) => eprintln!("{}: {e}", path.display()),
                        }
                    });
                }
            });
        }
        eprintln!(
            "system: {} photos, {at_once} at a time, in {} ms",
            files.len(),
            start.elapsed().as_millis()
        );
    }

    #[cfg(any(target_os = "macos", windows))]
    #[test]
    fn heic_system_decoder_refuses_damaged_photos() {
        let photo = include_bytes!("fixtures/turned.heic");
        assert!(decode(&photo[..photo.len() / 2]).is_err());
        assert!(decode(b"not a photo").is_err());
    }
}
