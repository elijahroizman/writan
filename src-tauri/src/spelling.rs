use tauri::{AppHandle, Runtime};
use writan_spelling::*;

/// The words in `words` that are misspelled.
#[tauri::command]
pub async fn spell_check<R: Runtime>(
    app: AppHandle<R>,
    words: Vec<String>,
) -> Result<Vec<String>, String> {
    if words.is_empty() {
        return Ok(Vec::new());
    }
    #[cfg(target_os = "macos")]
    {
        check_all(app, words).await
    }
    #[cfg(not(target_os = "macos"))]
    {
        run(app, move |s| s.misspelled(&words)).await
    }
}

/// Corrections for a misspelled word, best first.
#[tauri::command]
pub async fn spell_suggest<R: Runtime>(
    app: AppHandle<R>,
    word: String,
) -> Result<Vec<String>, String> {
    run(app, move |s| s.suggest(&word)).await
}

/// Adds a word to the user's dictionary.
#[tauri::command]
pub async fn spell_learn<R: Runtime>(app: AppHandle<R>, word: String) -> Result<(), String> {
    run(app, move |s| s.learn(&word)).await
}
#[cfg(target_os = "macos")]
async fn run<R: Runtime, T: Send + Default + 'static>(
    app: AppHandle<R>,
    f: impl FnOnce(&mut dyn Speller) -> T + Send + 'static,
) -> Result<T, String> {
    let (tx, rx) = tokio::sync::oneshot::channel();
    app.run_on_main_thread(move || {
        let out = objc2::rc::autoreleasepool(|_| f(&mut mac::Mac));
        let _ = tx.send(out);
    })
    .map_err(|e| e.to_string())?;
    Ok(rx.await.unwrap_or_default())
}

#[cfg(target_os = "macos")]
pub async fn check_all<R: Runtime>(
    app: AppHandle<R>,
    words: Vec<String>,
) -> Result<Vec<String>, String> {
    let mut out = Vec::new();
    for chunk in words.chunks(MAC_BATCH_WORDS) {
        let chunk_vec = chunk.to_vec();
        let (tx, rx) = tokio::sync::oneshot::channel();
        app.run_on_main_thread(move || {
            let bad = objc2::rc::autoreleasepool(|_| mac::check_chunk(&chunk_vec));
            let _ = tx.send(bad);
        })
        .map_err(|e| e.to_string())?;
        out.extend(rx.await.unwrap_or_default());
    }
    Ok(out)
}

#[cfg(windows)]
async fn run<R: Runtime, T: Send + Default + 'static>(
    _app: AppHandle<R>,
    f: impl FnOnce(&mut win::WinSession) -> T + Send + 'static,
) -> Result<T, String> {
    win::dispatch(f).await
}
#[cfg(target_os = "linux")]
async fn run<R: Runtime, T: Send + Default + 'static>(
    app: AppHandle<R>,
    f: impl FnOnce(&mut dyn Speller) -> T + Send + 'static,
) -> Result<T, String> {
    use tauri::Manager;
    let words = if linux::SPELLER.get().is_none() {
        app.path()
            .app_data_dir()
            .ok()
            .map(|d| d.join("spelling-words.txt"))
    } else {
        None
    };
    tauri::async_runtime::spawn_blocking(move || {
        let mutex =
            linux::SPELLER.get_or_init(|| std::sync::Mutex::new(linux::Hunspell::load(words)));
        let mut guard = mutex.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut *guard)
    })
    .await
    .map_err(|e| e.to_string())
}

// ---- Elsewhere: no checker.

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
async fn run<R: Runtime, T: Send + Default + 'static>(
    _app: AppHandle<R>,
    _f: impl FnOnce(&mut dyn Speller) -> T + Send + 'static,
) -> Result<T, String> {
    Ok(T::default())
}
