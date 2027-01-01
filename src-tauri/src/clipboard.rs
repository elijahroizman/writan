//! What's on the clipboard, on Linux. WebKitGTK's paste event leaves pictures out, and it doesn't
//! let the page read text for Paste in a menu, so the page asks for them here
//! (`src/lib/pastePicture.ts`, `src/engine/sheets/clipboard.ts`). macOS and Windows give it both.

use tauri::ipc::Response;
use tauri::{AppHandle, Runtime};

/// The clipboard's picture as PNG bytes; none when it holds no picture.
#[tauri::command]
pub async fn clipboard_picture<R: Runtime>(app: AppHandle<R>) -> Result<Response, String> {
    #[cfg(target_os = "linux")]
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.run_on_main_thread(move || linux::read(tx))
            .map_err(|e| e.to_string())?;
        // The app that copied the picture sends it, and it may have stopped answering.
        let png = tokio::time::timeout(std::time::Duration::from_secs(15), rx)
            .await
            .map_err(|_| "The app the picture was copied from didn't send it.".to_string())?
            .unwrap_or_default();
        Ok(Response::new(png))
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = app;
        Ok(Response::new(Vec::new()))
    }
}

/// The clipboard's text; none when it holds no text.
#[tauri::command]
pub async fn clipboard_text<R: Runtime>(app: AppHandle<R>) -> Result<Option<String>, String> {
    #[cfg(target_os = "linux")]
    {
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.run_on_main_thread(move || linux::read_text(tx))
            .map_err(|e| e.to_string())?;
        Ok(tokio::time::timeout(std::time::Duration::from_secs(15), rx)
            .await
            .map_err(|_| "The app the text was copied from didn't send it.".to_string())?
            .unwrap_or_default())
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = app;
        Err("The page reads it itself here.".into())
    }
}

#[cfg(target_os = "linux")]
mod linux {
    use gtk::gdk;
    use tokio::sync::oneshot::Sender;

    pub fn read_text(tx: Sender<Option<String>>) {
        gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD).request_text(move |_, text| {
            let _ = tx.send(text.map(str::to_owned));
        });
    }

    /// Sends the PNG as the other app wrote it, or any other picture turned into one.
    pub fn read(tx: Sender<Vec<u8>>) {
        let clipboard = gtk::Clipboard::get(&gdk::SELECTION_CLIPBOARD);
        clipboard.request_contents(&gdk::Atom::intern("image/png"), move |clipboard, png| {
            let png = png.data();
            if !png.is_empty() {
                let _ = tx.send(png);
                return;
            }
            clipboard.request_image(move |_, picture| {
                let png = picture.and_then(|p| p.save_to_bufferv("png", &[]).ok());
                let _ = tx.send(png.unwrap_or_default());
            });
        });
    }
}
