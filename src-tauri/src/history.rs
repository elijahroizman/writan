//! Version history's commands. What they do is in `writan_server::history`, which a server's
//! helper keeps its files' versions with too.

use std::path::PathBuf;

use tauri::ipc::Response;
use tauri::{AppHandle, Manager, Runtime};

pub use writan_server::history::*;

fn root<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("history"))
}

/// Where versions live, for files.rs's save path.
pub fn history_root<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    root(app).ok()
}

/// A file's versions, newest first.
#[tauri::command(async)]
pub fn history_list<R: Runtime>(app: AppHandle<R>, path: String) -> Result<Vec<Version>, String> {
    Ok(list(&root(&app)?, &path))
}

/// One version's bytes, as a raw response.
#[tauri::command(async)]
pub fn history_read<R: Runtime>(
    app: AppHandle<R>,
    path: String,
    id: String,
) -> Result<Response, String> {
    read(&root(&app)?, &path, &id).map(Response::new)
}

/// Name a version (or clear its name with null). Named versions are never thinned out.
#[tauri::command(async)]
pub fn history_label<R: Runtime>(
    app: AppHandle<R>,
    path: String,
    id: String,
    label: Option<String>,
) -> Result<(), String> {
    writan_server::history::label(&root(&app)?, &path, &id, label)
}

#[tauri::command(async)]
pub fn history_delete<R: Runtime>(
    app: AppHandle<R>,
    path: String,
    id: String,
) -> Result<(), String> {
    delete(&root(&app)?, &path, &id)
}

/// How much space every file's history takes, in bytes.
#[tauri::command(async)]
pub fn history_usage<R: Runtime>(app: AppHandle<R>) -> Result<u64, String> {
    Ok(usage(&root(&app)?))
}

/// Forget every version of every file.
#[tauri::command(async)]
pub fn history_clear_all<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    clear_history(&root(&app)?)
}
