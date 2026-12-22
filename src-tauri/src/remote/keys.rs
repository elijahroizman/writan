//! Keys for the unsaved edits of a server's files (src/lib/serverEdits.ts). The webview's database
//! can keep deleted rows in its files for long, so what's stored there of such edits is encrypted,
//! and deleting the key is what makes them unreadable (docs/internals/servers.md).
//!
//! Each key is a file of its own in Writan's data folder. It holds nothing but the 32 bytes, and is
//! on the disk itself before the page gets it.

use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};

use tauri::ipc::Response;

const KEY: usize = 32;

fn folder() -> Result<PathBuf, String> {
    Ok(crate::collab::background::data_dir()
        .ok_or("Couldn't find Writan's data folder.")?
        .join("unsaved-keys"))
}

/// A key's file. Its id comes back from the page, so it's never more than a file name.
fn file(folder: &Path, id: &str) -> Result<PathBuf, String> {
    let plain = id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'));
    plain
        .then(|| folder.join(id))
        .ok_or_else(|| "That isn't a key's id.".into())
}

fn sync_folder(folder: &Path) -> std::io::Result<()> {
    #[cfg(unix)]
    std::fs::File::open(folder)?.sync_all()?;
    let _ = folder;
    Ok(())
}

fn create(folder: &Path) -> std::io::Result<(String, [u8; KEY])> {
    let (mut id, mut key) = ([0u8; 16], [0u8; KEY]);
    getrandom::fill(&mut id).map_err(std::io::Error::other)?;
    getrandom::fill(&mut key).map_err(std::io::Error::other)?;
    let id: String = id.iter().map(|b| format!("{b:02x}")).collect();
    if !folder.is_dir() {
        std::fs::create_dir_all(folder)?;
        if let Some(above) = folder.parent() {
            sync_folder(above)?;
        }
    }
    let path = folder.join(&id);
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut options, 0o600);
    let written = (|| {
        let mut f = options.open(&path)?;
        f.write_all(&key)?;
        f.sync_all()?;
        sync_folder(folder)
    })();
    if let Err(e) = written {
        let _ = std::fs::remove_file(&path);
        return Err(e);
    }
    Ok((id, key))
}

fn read(folder: &Path, id: &str) -> Result<Vec<u8>, String> {
    match std::fs::read(file(folder, id)?) {
        Ok(key) if key.len() == KEY => Ok(key),
        Ok(_) => Err("The key to your unsaved edits is damaged.".into()),
        Err(e) if e.kind() == ErrorKind::NotFound => {
            Err("The key to your unsaved edits is missing.".into())
        }
        Err(e) => Err(format!("Couldn't read the key to your unsaved edits: {e}")),
    }
}

fn delete(folder: &Path, id: &str) -> Result<(), String> {
    match std::fs::remove_file(file(folder, id)?) {
        Err(e) if e.kind() != ErrorKind::NotFound => Err(e.to_string()),
        _ => sync_folder(folder).or_else(|e| match e.kind() {
            ErrorKind::NotFound => Ok(()),
            _ => Err(e.to_string()),
        }),
    }
}

/// Deletes every key but those in `keep`.
fn sweep(folder: &Path, keep: &[String]) -> Result<(), String> {
    let entries = match std::fs::read_dir(folder) {
        Err(e) if e.kind() == ErrorKind::NotFound => return Ok(()),
        entries => entries.map_err(|e| e.to_string())?,
    };
    let mut result = Ok(());
    for entry in entries.flatten() {
        let id = entry.file_name().to_string_lossy().into_owned();
        if file(folder, &id).is_ok() && !keep.contains(&id) {
            result = result.and(delete(folder, &id));
        }
    }
    result
}

/// A new key, on the disk: the 32 characters of its id, then its bytes.
#[tauri::command(async)]
pub fn unsaved_key_new() -> Result<Response, String> {
    let (id, key) = create(&folder()?).map_err(|e| e.to_string())?;
    Ok(Response::new([id.as_bytes(), &key].concat()))
}

#[tauri::command(async)]
pub fn unsaved_key(id: String) -> Result<Response, String> {
    read(&folder()?, &id).map(Response::new)
}

#[tauri::command(async)]
pub fn unsaved_key_delete(id: String) -> Result<(), String> {
    delete(&folder()?, &id)
}

/// At launch: deletes the keys nothing stored needs any more.
#[tauri::command(async)]
pub fn unsaved_keys_keep(ids: Vec<String>) -> Result<(), String> {
    sweep(&folder()?, &ids)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_key_lasts_until_its_deleted_or_nothing_needs_it() {
        let home = tempfile::tempdir().unwrap();
        let folder = home.path().join("not there yet/unsaved-keys");
        assert!(sweep(&folder, &[]).is_ok() && delete(&folder, &"a".repeat(32)).is_ok());
        let (a, key) = create(&folder).unwrap();
        let (b, other) = create(&folder).unwrap();
        assert!(a != b && key != other);
        assert_eq!(read(&folder, &a).unwrap(), key);
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(folder.join(&a)).unwrap().permissions();
            assert_eq!(mode.mode() & 0o777, 0o600);
        }
        std::fs::write(folder.join("something else"), b"x").unwrap();
        sweep(&folder, std::slice::from_ref(&b)).unwrap();
        assert!(read(&folder, &a).unwrap_err().contains("missing"));
        assert_eq!(read(&folder, &b).unwrap(), other);
        assert!(folder.join("something else").exists());
        delete(&folder, &b).unwrap();
        delete(&folder, &b).unwrap();
        assert!(read(&folder, &b).is_err());
    }

    #[test]
    fn an_id_is_never_a_path_and_a_damaged_key_is_an_error() {
        let home = tempfile::tempdir().unwrap();
        for id in [
            "",
            "../servers.json",
            "..",
            &"A".repeat(32),
            &"a/".repeat(16),
        ] {
            assert!(read(home.path(), id).is_err() && delete(home.path(), id).is_err());
        }
        let id = "0".repeat(32);
        std::fs::write(home.path().join(&id), b"short").unwrap();
        assert!(read(home.path(), &id).unwrap_err().contains("damaged"));
    }
}
