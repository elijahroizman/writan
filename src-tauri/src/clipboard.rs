//! The picture on the clipboard, on Linux: WebKitGTK's paste event leaves pictures out, so the
//! page asks for it here (`src/lib/pastePicture.ts`). On macOS and Windows the event has it.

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

#[cfg(target_os = "linux")]
mod linux {
    use gtk::gdk;
    use tokio::sync::oneshot::Sender;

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
