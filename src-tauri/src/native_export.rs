//! Hands this app's settings and unsaved work to Writan's native app (desktop/app on the GPUI
//! branch), which replaces this one through the updater. The native app has no web view, so it
//! can't read localStorage or IndexedDB, where this app keeps them. The page writes them out here
//! at start, at quit and before an update installs. The native app reads `tauri-export` once, on
//! its first start, and renames it to `tauri-export.imported` (desktop/app/src/migrate.rs).
use serde::Deserialize;
use std::{collections::BTreeMap, fs, io, path::Path};
use tauri::Manager;

#[derive(Deserialize)]
pub struct ExportDoc {
    title: String,
    ext: String,
    bytes: Vec<u8>,
}

#[tauri::command]
pub async fn export_for_native(
    app: tauri::AppHandle,
    items: BTreeMap<String, String>,
    docs: Vec<ExportDoc>,
) -> Result<(), String> {
    let profile = app.path().app_data_dir().map_err(|e| e.to_string())?;
    tokio::task::spawn_blocking(move || write(&profile, &items, &docs))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

/// Writes the export beside, then puts it in place of the last one, so the native app never
/// reads half of one.
fn write(profile: &Path, items: &BTreeMap<String, String>, docs: &[ExportDoc]) -> io::Result<()> {
    let partial = profile.join("tauri-export.partial");
    let _ = fs::remove_dir_all(&partial);
    fs::create_dir_all(partial.join("recovery"))?;
    fs::write(
        partial.join("local-storage.json"),
        serde_json::to_vec(items)?,
    )?;
    for (i, doc) in docs.iter().enumerate() {
        let dir = partial.join("recovery").join(i.to_string());
        fs::create_dir(&dir)?;
        let meta = serde_json::json!({ "title": doc.title, "ext": doc.ext });
        fs::write(dir.join("meta.json"), meta.to_string())?;
        fs::write(dir.join("data"), &doc.bytes)?;
    }
    let done = profile.join("tauri-export");
    let _ = fs::remove_dir_all(&done);
    fs::rename(&partial, &done)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_settings_and_documents_for_the_native_app() -> io::Result<()> {
        let profile = tempfile::tempdir()?;
        let items = BTreeMap::from([("workspace.themeMode".to_owned(), "\"dark\"".to_owned())]);
        let doc = ExportDoc {
            title: "Plan".into(),
            ext: "md".into(),
            bytes: b"# Plan".to_vec(),
        };
        write(profile.path(), &items, std::slice::from_ref(&doc))?;
        // A second export replaces the first.
        write(profile.path(), &items, &[doc])?;
        let dir = profile.path().join("tauri-export");
        let read: BTreeMap<String, String> =
            serde_json::from_slice(&fs::read(dir.join("local-storage.json"))?)?;
        assert_eq!(read, items);
        assert_eq!(fs::read(dir.join("recovery/0/data"))?, b"# Plan");
        assert!(fs::read_to_string(dir.join("recovery/0/meta.json"))?.contains("\"ext\":\"md\""));
        assert!(!profile.path().join("tauri-export.partial").exists());
        Ok(())
    }
}
