//! HEIC through ImageIO. Its thumbnail of the primary picture, made from the picture itself at
//! full size, comes turned upright by the container's irot and imir; the bitmap it's drawn into
//! converts its color profile (Display P3 on an iPhone) to sRGB.

use super::{pixels, unpremultiply, upright, upright_size, Picture, DAMAGED};
use objc2_core_foundation::{
    CFBoolean, CFData, CFDictionary, CFNumber, CFString, CFType, CGPoint, CGRect, CGSize,
};
use objc2_core_graphics::{
    kCGColorSpaceSRGB, CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo,
};
use objc2_image_io::{
    kCGImagePropertyOrientation, kCGImageSourceCreateThumbnailFromImageAlways,
    kCGImageSourceCreateThumbnailWithTransform, kCGImageSourceShouldCache, CGImageSource,
};

pub fn decode(bytes: &[u8]) -> Result<Picture, String> {
    // A pool of its own: the blocking thread this runs on has none, so what ImageIO autoreleases
    // would stay until the thread ends.
    // TEMPORARY: the benchmark compares the two ways.
    if std::env::var("WRITAN_HEIC_WAY").as_deref() == Ok("thumbnail") {
        objc2::rc::autoreleasepool(|_| decode_in_pool(bytes))
    } else {
        objc2::rc::autoreleasepool(|_| decode_drawn(bytes))
    }
}

/// The primary picture as stored, drawn into an sRGB bitmap and turned upright by the EXIF
/// orientation ImageIO gives it (from the container's irot and imir).
fn decode_drawn(bytes: &[u8]) -> Result<Picture, String> {
    let data = CFData::from_bytes(bytes);
    // SAFETY: as in decode_in_pool.
    unsafe {
        let no = CFBoolean::new(false);
        let uncached =
            CFDictionary::<CFString, CFBoolean>::from_slices(&[kCGImageSourceShouldCache], &[no]);
        let source = CGImageSource::with_data(&data, Some(uncached.as_opaque())).ok_or(DAMAGED)?;
        let index = source.primary_image_index();
        let orientation = source
            .properties_at_index(index, None)
            .and_then(|p| {
                p.cast_unchecked::<CFString, CFType>()
                    .get(kCGImagePropertyOrientation)
            })
            .and_then(|o| o.downcast::<CFNumber>().ok())
            .and_then(|o| o.as_i32())
            .and_then(|o| u16::try_from(o).ok())
            .filter(|o| (1..=8).contains(o))
            .unwrap_or(1);
        let image = source
            .image_at_index(index, Some(uncached.as_opaque()))
            .ok_or(DAMAGED)?;
        let (width, height) = (CGImage::width(Some(&image)), CGImage::height(Some(&image)));
        let (w, h) = (
            u32::try_from(width).map_err(|_| DAMAGED)?,
            u32::try_from(height).map_err(|_| DAMAGED)?,
        );
        let mut stored = pixels(w, h)?;
        let srgb = CGColorSpace::with_name(Some(kCGColorSpaceSRGB)).ok_or(DAMAGED)?;
        let context = CGBitmapContextCreate(
            stored.as_mut_ptr().cast(),
            width,
            height,
            8,
            width * 4,
            Some(&srgb),
            CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0,
        )
        .ok_or(DAMAGED)?;
        let bounds = CGRect::new(CGPoint::ZERO, CGSize::new(width as f64, height as f64));
        CGContext::draw_image(Some(&context), bounds, Some(&image));
        drop(context);
        drop(image);
        drop(source);
        unpremultiply(&mut stored);
        let rgba = if orientation == 1 {
            stored
        } else {
            upright(&stored, w, h, orientation)?
        };
        let (width, height) = upright_size(w, h, orientation);
        Ok(Picture {
            width,
            height,
            rgba,
        })
    }
}

fn decode_in_pool(bytes: &[u8]) -> Result<Picture, String> {
    let data = CFData::from_bytes(bytes);
    // SAFETY: the options are a dictionary of CFStrings to CFBooleans, as ImageIO expects, and
    // the bitmap's memory outlives its context.
    unsafe {
        let (yes, no) = (CFBoolean::new(true), CFBoolean::new(false));
        // ImageIO keeps no decoded copy: the bitmap below is the only one that stays.
        let uncached =
            CFDictionary::<CFString, CFBoolean>::from_slices(&[kCGImageSourceShouldCache], &[no]);
        let source = CGImageSource::with_data(&data, Some(uncached.as_opaque())).ok_or(DAMAGED)?;
        // No kCGImageSourceThumbnailMaxPixelSize: the thumbnail is as big as the picture.
        let options = CFDictionary::<CFString, CFBoolean>::from_slices(
            &[
                kCGImageSourceCreateThumbnailFromImageAlways,
                kCGImageSourceCreateThumbnailWithTransform,
                kCGImageSourceShouldCache,
            ],
            &[yes, yes, no],
        );
        let image = source
            .thumbnail_at_index(source.primary_image_index(), Some(options.as_opaque()))
            .ok_or(DAMAGED)?;
        let (width, height) = (CGImage::width(Some(&image)), CGImage::height(Some(&image)));
        let (w, h) = (
            u32::try_from(width).map_err(|_| DAMAGED)?,
            u32::try_from(height).map_err(|_| DAMAGED)?,
        );
        let mut rgba = pixels(w, h)?;
        let srgb = CGColorSpace::with_name(Some(kCGColorSpaceSRGB)).ok_or(DAMAGED)?;
        let context = CGBitmapContextCreate(
            rgba.as_mut_ptr().cast(),
            width,
            height,
            8,
            width * 4,
            Some(&srgb),
            CGImageAlphaInfo::PremultipliedLast.0 | CGImageByteOrderInfo::Order32Big.0,
        )
        .ok_or(DAMAGED)?;
        let bounds = CGRect::new(CGPoint::ZERO, CGSize::new(width as f64, height as f64));
        CGContext::draw_image(Some(&context), bounds, Some(&image));
        drop(context);
        drop(image);
        unpremultiply(&mut rgba);
        Ok(Picture {
            width: w,
            height: h,
            rgba,
        })
    }
}
