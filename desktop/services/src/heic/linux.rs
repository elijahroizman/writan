//! HEIC on Linux, with the system's libheif when it is installed. Writan
//! loads it at run time, so the app starts and opens everything else
//! without it.

use super::{Picture, DAMAGED, MAX_PIXELS, UNAVAILABLE};
use libloading::{Library, Symbol};
use std::ffi::{c_char, c_int, c_void};
use std::sync::OnceLock;

#[repr(C)]
struct HeifError {
    code: c_int,
    subcode: c_int,
    message: *const c_char,
}

const COLORSPACE_RGB: c_int = 1;
const CHROMA_INTERLEAVED_RGBA: c_int = 11;
const CHANNEL_INTERLEAVED: c_int = 10;

fn library() -> Option<&'static Library> {
    static LIB: OnceLock<Option<Library>> = OnceLock::new();
    LIB.get_or_init(|| {
        ["libheif.so.1", "libheif.so"]
            .into_iter()
            // SAFETY: libheif runs no code on load beyond its own initializers.
            .find_map(|name| unsafe { Library::new(name) }.ok())
    })
    .as_ref()
}

pub fn decode(bytes: &[u8]) -> Result<Picture, String> {
    let lib = library().ok_or(UNAVAILABLE)?;
    // SAFETY: the signatures follow libheif's C API (heif.h, version 1).
    // Every object made here is released before returning.
    unsafe {
        type Alloc = unsafe extern "C" fn() -> *mut c_void;
        type Free = unsafe extern "C" fn(*mut c_void);
        type Read =
            unsafe extern "C" fn(*mut c_void, *const c_void, usize, *const c_void) -> HeifError;
        type Primary = unsafe extern "C" fn(*mut c_void, *mut *mut c_void) -> HeifError;
        type Decode = unsafe extern "C" fn(
            *const c_void,
            *mut *mut c_void,
            c_int,
            c_int,
            *const c_void,
        ) -> HeifError;
        type Size = unsafe extern "C" fn(*const c_void, c_int) -> c_int;
        type Plane = unsafe extern "C" fn(*const c_void, c_int, *mut c_int) -> *const u8;
        type Release = unsafe extern "C" fn(*const c_void);
        let symbol = |name: &[u8]| -> Result<*const (), String> {
            let s: Symbol<*const ()> = lib.get(name).map_err(|_| UNAVAILABLE.to_string())?;
            Ok(*s)
        };
        if let Ok(init) =
            lib.get::<unsafe extern "C" fn(*const c_void) -> HeifError>(b"heif_init\0")
        {
            init(std::ptr::null());
        }
        let alloc: Alloc = std::mem::transmute(symbol(b"heif_context_alloc\0")?);
        let free: Free = std::mem::transmute(symbol(b"heif_context_free\0")?);
        let read: Read =
            std::mem::transmute(symbol(b"heif_context_read_from_memory_without_copy\0")?);
        let primary: Primary =
            std::mem::transmute(symbol(b"heif_context_get_primary_image_handle\0")?);
        let release_handle: Release = std::mem::transmute(symbol(b"heif_image_handle_release\0")?);
        let decode: Decode = std::mem::transmute(symbol(b"heif_decode_image\0")?);
        let width: Size = std::mem::transmute(symbol(b"heif_image_get_width\0")?);
        let height: Size = std::mem::transmute(symbol(b"heif_image_get_height\0")?);
        let plane: Plane = std::mem::transmute(symbol(b"heif_image_get_plane_readonly\0")?);
        let release_image: Release = std::mem::transmute(symbol(b"heif_image_release\0")?);

        let ctx = alloc();
        if ctx.is_null() {
            return Err(DAMAGED.into());
        }
        let result = (|| {
            if read(ctx, bytes.as_ptr().cast(), bytes.len(), std::ptr::null()).code != 0 {
                return Err(DAMAGED.to_string());
            }
            let mut handle = std::ptr::null_mut();
            if primary(ctx, &mut handle).code != 0 || handle.is_null() {
                return Err(DAMAGED.to_string());
            }
            // libheif turns and mirrors the photo as its file says.
            let mut image = std::ptr::null_mut();
            let decoded = decode(
                handle,
                &mut image,
                COLORSPACE_RGB,
                CHROMA_INTERLEAVED_RGBA,
                std::ptr::null(),
            );
            release_handle(handle);
            // An unsupported feature, a decoder plugin error, or no decoder
            // plugin: libheif is there, but not its HEVC decoder, which
            // Ubuntu ships apart.
            if matches!(decoded.code, 4 | 7 | 11) {
                return Err(UNAVAILABLE.to_string());
            }
            if decoded.code != 0 || image.is_null() {
                return Err(DAMAGED.to_string());
            }
            let (w, h) = (
                width(image, CHANNEL_INTERLEAVED),
                height(image, CHANNEL_INTERLEAVED),
            );
            let mut stride = 0;
            let data = plane(image, CHANNEL_INTERLEAVED, &mut stride);
            let picture = (|| {
                if w <= 0 || h <= 0 || data.is_null() || (stride as i64) < w as i64 * 4 {
                    return Err(DAMAGED.to_string());
                }
                if w as u64 * h as u64 > MAX_PIXELS {
                    return Err("This photo is too big to open.".to_string());
                }
                let (w, h) = (w as usize, h as usize);
                let mut rgba = Vec::with_capacity(w * h * 4);
                for row in 0..h {
                    let line = std::slice::from_raw_parts(data.add(row * stride as usize), w * 4);
                    rgba.extend_from_slice(line);
                }
                Ok(Picture {
                    width: w as u32,
                    height: h as u32,
                    rgba,
                })
            })();
            release_image(image);
            picture
        })();
        free(ctx);
        result
    }
}
