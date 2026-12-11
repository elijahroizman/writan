//! A picture of the window as its webview draws it, for rendering reports and for agents that
//! look at a document or at Writan itself (`src/lib/capture.ts`). Each system's webview takes it:
//! WKWebView's snapshot on macOS, WebView2's CapturePreview on Windows and WebKitGTK's snapshot
//! on Linux. It's the page as it shows, pixel for pixel, at the screen's scale, without the
//! system's parts of the window (title bar buttons, shadows). The page crops it.

use std::sync::{Arc, Mutex};
use std::time::Duration;

use tauri::ipc::Response;
use tauri::{Runtime, Webview};

/// What a platform's snapshot hands back: the PNG, or why there's none.
type Done = Arc<dyn Fn(Result<Vec<u8>, String>) + Send + Sync>;

/// The visible page, as PNG bytes.
#[tauri::command]
pub async fn window_snapshot<R: Runtime>(webview: Webview<R>) -> Result<Response, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    let tx = Mutex::new(Some(tx));
    let done: Done = Arc::new(move |result| {
        if let Some(tx) = tx.lock().ok().and_then(|mut t| t.take()) {
            let _ = tx.send(result);
        }
    });
    let fail = done.clone();
    webview
        .with_webview(move |view| {
            if let Err(e) = platform::snapshot(view, done) {
                fail(Err(e));
            }
        })
        .map_err(|e| e.to_string())?;
    let png = tokio::time::timeout(Duration::from_secs(15), rx)
        .await
        .map_err(|_| "The screenshot took too long.".to_string())?
        .map_err(|_| "The screenshot was cancelled.".to_string())??;
    if png.is_empty() {
        return Err("The screenshot came back empty.".into());
    }
    Ok(Response::new(png))
}

#[cfg(target_os = "macos")]
mod platform {
    use super::Done;
    use block2::RcBlock;
    use objc2_app_kit::{NSBitmapImageFileType, NSBitmapImageRep, NSImage};
    use objc2_foundation::{NSDictionary, NSError};
    use objc2_web_kit::{WKSnapshotConfiguration, WKWebView};
    use tauri::webview::PlatformWebview;

    pub fn snapshot(view: PlatformWebview, done: Done) -> Result<(), String> {
        let ptr = view.inner() as *const WKWebView;
        if ptr.is_null() {
            return Err("The window has no web view.".into());
        }
        // Runs on the main thread (`with_webview`), where WebKit wants it.
        let web: &WKWebView = unsafe { &*ptr };
        let handler = RcBlock::new(move |image: *mut NSImage, error: *mut NSError| {
            let result = if image.is_null() {
                let why = unsafe { error.as_ref() }.map(|e| e.localizedDescription().to_string());
                Err(why.unwrap_or_else(|| "The web view gave no picture.".into()))
            } else {
                png(unsafe { &*image })
            };
            done(result);
        });
        let mtm = objc2::MainThreadMarker::new()
            .ok_or("The screenshot has to start on the main thread.")?;
        unsafe {
            let config = WKSnapshotConfiguration::new(mtm);
            web.takeSnapshotWithConfiguration_completionHandler(Some(&config), &handler);
        }
        Ok(())
    }

    fn png(image: &NSImage) -> Result<Vec<u8>, String> {
        let tiff = image
            .TIFFRepresentation()
            .ok_or("The picture couldn't be read.")?;
        let rep =
            NSBitmapImageRep::imageRepWithData(&tiff).ok_or("The picture couldn't be read.")?;
        let data = unsafe {
            rep.representationUsingType_properties(NSBitmapImageFileType::PNG, &NSDictionary::new())
        }
        .ok_or("The picture couldn't be saved as PNG.")?;
        Ok(data.to_vec())
    }
}

#[cfg(windows)]
mod platform {
    use super::Done;
    use tauri::webview::PlatformWebview;
    use webview2_com::CapturePreviewCompletedHandler;
    use webview2_com::Microsoft::Web::WebView2::Win32::COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG;
    use windows::Win32::Foundation::HGLOBAL;
    use windows::Win32::System::Com::StructuredStorage::CreateStreamOnHGlobal;
    use windows::Win32::System::Com::{IStream, STREAM_SEEK_SET};

    pub fn snapshot(view: PlatformWebview, done: Done) -> Result<(), String> {
        let core = unsafe { view.controller().CoreWebView2() }.map_err(|e| e.message())?;
        let stream: IStream =
            unsafe { CreateStreamOnHGlobal(HGLOBAL::default(), true) }.map_err(|e| e.message())?;
        let read_from = stream.clone();
        let handler = CapturePreviewCompletedHandler::create(Box::new(move |result| {
            done(
                result
                    .map_err(|e| e.message())
                    .and_then(|()| read_all(&read_from)),
            );
            Ok(())
        }));
        unsafe {
            core.CapturePreview(
                COREWEBVIEW2_CAPTURE_PREVIEW_IMAGE_FORMAT_PNG,
                &stream,
                &handler,
            )
        }
        .map_err(|e| e.message())
    }

    fn read_all(stream: &IStream) -> Result<Vec<u8>, String> {
        unsafe { stream.Seek(0, STREAM_SEEK_SET, None) }.map_err(|e| e.message())?;
        let mut out = Vec::new();
        let mut buf = vec![0u8; 1 << 16];
        loop {
            let mut read = 0u32;
            unsafe { stream.Read(buf.as_mut_ptr().cast(), buf.len() as u32, Some(&mut read)) }
                .ok()
                .map_err(|e| e.message())?;
            if read == 0 {
                return Ok(out);
            }
            out.extend_from_slice(&buf[..read as usize]);
        }
    }
}

#[cfg(target_os = "linux")]
mod platform {
    use super::Done;
    use tauri::webview::PlatformWebview;
    use webkit2gtk::{SnapshotOptions, SnapshotRegion, WebViewExt};

    pub fn snapshot(view: PlatformWebview, done: Done) -> Result<(), String> {
        view.inner().snapshot(
            SnapshotRegion::Visible,
            SnapshotOptions::NONE,
            None::<&webkit2gtk::gio::Cancellable>,
            move |result| {
                done(
                    result
                        .map_err(|e| e.to_string())
                        .and_then(|surface| png(&surface)),
                )
            },
        );
        Ok(())
    }

    /// WebKitGTK hands back a Cairo surface: its pixels are premultiplied BGRA (on little-endian
    /// machines), which PNG wants as straight RGBA.
    fn png(surface: &cairo::Surface) -> Result<Vec<u8>, String> {
        let shot = cairo::ImageSurface::try_from(surface.clone())
            .map_err(|_| "The web view's picture isn't an image.".to_string())?;
        let (w, h) = (shot.width(), shot.height());
        if w <= 0 || h <= 0 {
            return Err("The web view's picture is empty.".into());
        }
        // A copy only this function holds, so its pixels can be read.
        let mut own =
            cairo::ImageSurface::create(cairo::Format::ARgb32, w, h).map_err(|e| e.to_string())?;
        {
            let cr = cairo::Context::new(&own).map_err(|e| e.to_string())?;
            cr.set_source_surface(&shot, 0.0, 0.0)
                .map_err(|e| e.to_string())?;
            cr.paint().map_err(|e| e.to_string())?;
        }
        own.flush();
        let stride = own.stride() as usize;
        let (w, h) = (w as usize, h as usize);
        let data = own.data().map_err(|e| e.to_string())?;
        let mut rgba = Vec::with_capacity(w * h * 4);
        for y in 0..h {
            for px in data[y * stride..y * stride + w * 4].as_chunks::<4>().0 {
                let pixel = u32::from_ne_bytes(*px);
                let a = (pixel >> 24) as u8;
                let straight = |c: u32| {
                    if a == 0 {
                        0
                    } else {
                        ((c & 0xff) * 255 / a as u32).min(255) as u8
                    }
                };
                rgba.extend_from_slice(&[
                    straight(pixel >> 16),
                    straight(pixel >> 8),
                    straight(pixel),
                    a,
                ]);
            }
        }
        drop(data);
        let mut out = Vec::new();
        let mut encoder = png::Encoder::new(&mut out, w as u32, h as u32);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&rgba).map_err(|e| e.to_string())?;
        writer.finish().map_err(|e| e.to_string())?;
        Ok(out)
    }
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
mod platform {
    use super::Done;

    pub fn snapshot(_view: tauri::webview::PlatformWebview, _done: Done) -> Result<(), String> {
        Err("Screenshots aren't supported on this system.".into())
    }
}
