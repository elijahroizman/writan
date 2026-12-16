//! Desktop command bindings for the shared Writan version store.
use std::path::PathBuf;
use tauri::ipc::Response;
use tauri::{AppHandle, Manager, Runtime};
pub use writan_history::*;

fn root<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("history"))
}

#[tauri::command(async)]
pub fn history_list<R: Runtime>(app: AppHandle<R>, path: String) -> Result<Vec<Version>, String> {
    writan_history::list(&root(&app)?, path)
}

#[tauri::command(async)]
pub fn history_read<R: Runtime>(
    app: AppHandle<R>,
    path: String,
    id: String,
) -> Result<Response, String> {
    writan_history::read(&root(&app)?, path, id).map(Response::new)
}

#[tauri::command(async)]
pub fn history_label<R: Runtime>(
    app: AppHandle<R>,
    path: String,
    id: String,
    label: Option<String>,
) -> Result<(), String> {
    writan_history::label(&root(&app)?, path, id, label)
}

#[tauri::command(async)]
pub fn history_delete<R: Runtime>(
    app: AppHandle<R>,
    path: String,
    id: String,
) -> Result<(), String> {
    writan_history::delete(&root(&app)?, path, id)
}

#[tauri::command(async)]
pub fn history_usage<R: Runtime>(app: AppHandle<R>) -> Result<u64, String> {
    writan_history::usage(&root(&app)?)
}

#[tauri::command(async)]
pub fn history_clear_all<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    writan_history::clear_all(&root(&app)?)
}

/// Where versions live, for files.rs's save path.
pub fn history_root<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    root(app).ok()
}
