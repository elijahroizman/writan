//! HEIC through ImageIO. Its thumbnail of the primary picture, made from the picture itself at
//! full size, comes turned upright by the container's irot and imir; the bitmap it's drawn into
//! converts its color profile (Display P3 on an iPhone) to sRGB.

use super::{pixels, unpremultiply, Picture, DAMAGED};
use objc2_core_foundation::{CFBoolean, CFData, CFDictionary, CFString, CGPoint, CGRect, CGSize};
use objc2_core_graphics::{
    kCGColorSpaceSRGB, CGBitmapContextCreate, CGColorSpace, CGContext, CGImage, CGImageAlphaInfo,
    CGImageByteOrderInfo,
};
use objc2_image_io::{
    kCGImageSourceCreateThumbnailFromImageAlways, kCGImageSourceCreateThumbnailWithTransform,
    CGImageSource,
};

pub fn decode(bytes: &[u8]) -> Result<Picture, String> {
    let data = CFData::from_bytes(bytes);
    // SAFETY: the options are a dictionary of CFStrings to CFBooleans, as ImageIO expects, and
    // the bitmap's memory outlives its context.
    unsafe {
        let source = CGImageSource::with_data(&data, None).ok_or(DAMAGED)?;
        let yes = CFBoolean::new(true);
        // No kCGImageSourceThumbnailMaxPixelSize: the thumbnail is as big as the picture.
        let options = CFDictionary::<CFString, CFBoolean>::from_slices(
            &[
                kCGImageSourceCreateThumbnailFromImageAlways,
                kCGImageSourceCreateThumbnailWithTransform,
            ],
            &[yes, yes],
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
        unpremultiply(&mut rgba);
        Ok(Picture {
            width: w,
            height: h,
            rgba,
        })
    }
}
