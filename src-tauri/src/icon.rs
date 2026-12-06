//! The running app's icon. The installed bundle and launcher keep the default artwork.
//!
//! The app sends its own PNG when the color theme tints the logo (src/lib/app-icon.ts draws it);
//! otherwise one of the three bundled looks is used.

/// A theme's icon is a 512 px PNG of a few dozen KB; anything far bigger isn't one.
const MAX_PNG: usize = 4 * 1024 * 1024;

fn png(variant: &str) -> Result<&'static [u8], String> {
    match variant {
        "dark" => Ok(include_bytes!("../icons/variants/dark.png")),
        "blue" => Ok(include_bytes!("../icons/variants/blue.png")),
        "light" => Ok(include_bytes!("../icons/variants/light.png")),
        _ => Err(format!("Unknown app icon: {variant}")),
    }
}

/// A PNG the app drew, sent as base64.
fn decode_png(text: &str) -> Result<Vec<u8>, String> {
    use base64::Engine;
    if text.len() > MAX_PNG / 3 * 4 + 4 {
        return Err("The app icon is too large".into());
    }
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(text)
        .map_err(|e| e.to_string())?;
    if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
        return Err("The app icon isn't a PNG".into());
    }
    Ok(bytes)
}

#[tauri::command]
pub async fn set_app_icon<R: tauri::Runtime>(
    app: tauri::AppHandle<R>,
    variant: String,
    png_base64: Option<String>,
) -> Result<(), String> {
    let builtin = png(&variant)?;
    let own = png_base64.map(|text| decode_png(&text)).transpose()?;
    let tinted = own.is_some();
    let bytes = own.unwrap_or_else(|| builtin.to_vec());
    #[cfg(target_os = "macos")]
    {
        let (tx, rx) = std::sync::mpsc::channel();
        app.run_on_main_thread(move || {
            let _ = tx.send(set_dock_icon(&variant, tinted, &bytes));
        })
        .map_err(|e| e.to_string())?;
        tauri::async_runtime::spawn_blocking(move || rx.recv().map_err(|e| e.to_string()))
            .await
            .map_err(|e| e.to_string())??
    }
    #[cfg(not(target_os = "macos"))]
    {
        use tauri::Manager;
        // Only macOS tells its bundled icon apart.
        let _ = tinted;
        let image = tauri::image::Image::from_bytes(&bytes).map_err(|e| e.to_string())?;
        for window in app.webview_windows().into_values() {
            window.set_icon(image.clone()).map_err(|e| e.to_string())?;
        }
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn set_dock_icon(variant: &str, tinted: bool, bytes: &[u8]) -> Result<(), String> {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage};
    use objc2_foundation::NSData;

    let mtm = MainThreadMarker::new().ok_or("App icons must be set on the main thread")?;
    let image = if variant == "dark" && !tinted {
        None
    } else {
        Some(
            NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(bytes))
                .ok_or("Could not decode the app icon")?,
        )
    };
    // NSApplication accepts nil to restore the bundle's default icon.
    unsafe { NSApplication::sharedApplication(mtm).setApplicationIconImage(image.as_deref()) };
    Ok(())
}
