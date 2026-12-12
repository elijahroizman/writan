//! HEIC through WIC, whose HEIF decoder comes with the HEIF Image Extensions and needs the HEVC
//! Video Extensions for an iPhone's photos. It hands over the picture as stored, so the
//! container's turn is read from `/heifProps/Orientation` and done in `upright`. Its color
//! profile (Display P3 on an iPhone) is converted to sRGB.

use super::{pixels, upright, upright_size, Picture, DAMAGED, UNAVAILABLE};
use windows::core::{w, Interface, HRESULT};
use windows::Win32::Foundation::{
    RPC_E_CHANGED_MODE, WINCODEC_ERR_COMPONENTINITIALIZEFAILURE, WINCODEC_ERR_COMPONENTNOTFOUND,
};
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppBGRA, IWICBitmapFrameDecode, IWICBitmapSource,
    IWICColorContext, IWICFormatConverter, IWICImagingFactory, WICBitmapDitherTypeNone,
    WICBitmapPaletteTypeCustom, WICColorContextProfile, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::StructuredStorage::{PropVariantClear, PROPVARIANT};
use windows::Win32::System::Com::{
    CoCreateInstance, CoInitializeEx, CoUninitialize, CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED,
};
use windows::Win32::System::Variant::VT_UI2;

/// Media Foundation has no HEVC decoder: the HEVC Video Extensions aren't installed. Windows
/// without them (such as Server 2025, whose HEIF decoder is built in) may instead answer
/// WINCODEC_ERR_COMPONENTINITIALIZEFAILURE.
const MF_E_TOPO_CODEC_NOT_FOUND: HRESULT = HRESULT(0xC00D5212_u32 as i32);

pub fn decode(bytes: &[u8]) -> Result<Picture, String> {
    // SAFETY: COM is set up on this thread for the decode and released after it.
    unsafe {
        let init = CoInitializeEx(None, COINIT_MULTITHREADED);
        // A thread already in a single-threaded apartment has COM too; WIC works in either.
        if init.is_err() && init != RPC_E_CHANGED_MODE {
            return Err(init.message());
        }
        let result = decode_with_com(bytes);
        if init.is_ok() {
            CoUninitialize();
        }
        result
    }
}

fn wic_error(e: windows::core::Error) -> String {
    let missing = [
        WINCODEC_ERR_COMPONENTNOTFOUND,
        WINCODEC_ERR_COMPONENTINITIALIZEFAILURE,
        MF_E_TOPO_CODEC_NOT_FOUND,
    ];
    if missing.contains(&e.code()) {
        UNAVAILABLE.into()
    } else {
        DAMAGED.into()
    }
}

unsafe fn decode_with_com(bytes: &[u8]) -> Result<Picture, String> {
    let factory: IWICImagingFactory =
        CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)
            .map_err(wic_error)?;
    let stream = factory.CreateStream().map_err(wic_error)?;
    stream.InitializeFromMemory(bytes).map_err(wic_error)?;
    let decoder = factory
        .CreateDecoderFromStream(&stream, std::ptr::null(), WICDecodeMetadataCacheOnDemand)
        .map_err(wic_error)?;
    let frame = decoder.GetFrame(0).map_err(wic_error)?;
    let orientation = orientation(&frame);
    let bgra = factory.CreateFormatConverter().map_err(wic_error)?;
    bgra.Initialize(
        &frame,
        &GUID_WICPixelFormat32bppBGRA,
        WICBitmapDitherTypeNone,
        None,
        0.0,
        WICBitmapPaletteTypeCustom,
    )
    .map_err(wic_error)?;
    let source = match in_srgb(&factory, &frame, &bgra) {
        Some(source) => source,
        None => bgra.cast().map_err(wic_error)?,
    };
    let (mut width, mut height) = (0, 0);
    source.GetSize(&mut width, &mut height).map_err(wic_error)?;
    let mut stored = pixels(width, height)?;
    source
        .CopyPixels(std::ptr::null(), width * 4, &mut stored)
        .map_err(wic_error)?;
    for pixel in stored.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2);
    }
    let rgba = if orientation == 1 {
        stored
    } else {
        upright(&stored, width, height, orientation)?
    };
    let (width, height) = upright_size(width, height, orientation);
    Ok(Picture {
        width,
        height,
        rgba,
    })
}

/// The EXIF orientation the HEIF container gives the picture, 1 when it gives none.
unsafe fn orientation(frame: &IWICBitmapFrameDecode) -> u16 {
    let Ok(reader) = frame.GetMetadataQueryReader() else {
        return 1;
    };
    let mut value = PROPVARIANT::default();
    if reader
        .GetMetadataByName(w!("/heifProps/Orientation"), &mut value)
        .is_err()
    {
        return 1;
    }
    let inner = &value.Anonymous.Anonymous;
    let orientation = if inner.vt == VT_UI2 {
        inner.Anonymous.uiVal
    } else {
        1
    };
    let _ = PropVariantClear(&mut value);
    if (1..=8).contains(&orientation) {
        orientation
    } else {
        1
    }
}

/// The picture converted from its ICC profile to sRGB. None when it has no profile, which
/// means sRGB, or WIC can't convert it.
unsafe fn in_srgb(
    factory: &IWICImagingFactory,
    frame: &IWICBitmapFrameDecode,
    bgra: &IWICFormatConverter,
) -> Option<IWICBitmapSource> {
    let mut count = 0;
    (Interface::vtable(frame).GetColorContexts)(
        frame.as_raw(),
        0,
        std::ptr::null_mut(),
        &mut count,
    )
    .ok()
    .ok()?;
    if count == 0 {
        return None;
    }
    let mut contexts: Vec<Option<IWICColorContext>> = Vec::new();
    for _ in 0..count {
        contexts.push(Some(factory.CreateColorContext().ok()?));
    }
    frame.GetColorContexts(&mut contexts, &mut count).ok()?;
    let profile = contexts
        .into_iter()
        .flatten()
        .find(|c| c.GetType().ok() == Some(WICColorContextProfile))?;
    let srgb = factory.CreateColorContext().ok()?;
    srgb.InitializeFromExifColorSpace(1).ok()?;
    let transform = factory.CreateColorTransformer().ok()?;
    transform
        .Initialize(bgra, &profile, &srgb, &GUID_WICPixelFormat32bppBGRA)
        .ok()?;
    transform.cast().ok()
}
