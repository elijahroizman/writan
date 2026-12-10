//! The themes folder: color themes people and their agents publish for Writan, one JSON file each
//! (`<id>.json`), with an optional background image beside it (`<id>.webp`, `.png`, `.jpg`). The
//! page reads and checks the files (src/state/appearance.ts); this only reads and writes them, and
//! tells the page when the folder changes.

use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::{mpsc, Arc};
use std::time::{Duration, Instant, UNIX_EPOCH};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager, Runtime};

/// Files past this many are left out, so a folder full of junk can't slow the app.
const MAX_FILES: usize = 32;
/// The longest CSS (100,000 characters) in any JSON encoding, plus the colors.
const MAX_FILE_BYTES: u64 = 6 * 100_000 + 16 * 1024;
/// The page keeps every published theme in memory.
const MAX_TOTAL_BYTES: u64 = 2 * 1024 * 1024;
/// Earlier extensions win when a theme has more than one image.
const BACKGROUND_EXTENSIONS: [&str; 4] = ["webp", "png", "jpg", "jpeg"];
const MAX_BACKGROUND_BYTES: u64 = 16 * 1024 * 1024;

pub fn dir<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    Ok(app
        .path()
        .app_config_dir()
        .map_err(|e| e.to_string())?
        .join("themes"))
}

/// Lowercase letters, digits and hyphens, starting with a letter or digit, and not a word the
/// appearance setting uses.
pub fn valid_id(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 48
        && !matches!(id, "system" | "light" | "dark")
        && id
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        && !id.starts_with('-')
}

#[derive(Serialize, PartialEq, Clone, Debug)]
pub struct Background {
    ext: String,
    revision: String,
}

#[derive(Serialize, Clone, Debug)]
pub struct ThemeEntry {
    id: String,
    text: String,
    background: Option<Background>,
}

#[derive(Serialize)]
pub struct Themes {
    dir: String,
    themes: Vec<ThemeEntry>,
    /// The palette of Omarchy's theme in use, on Omarchy only (omarchy.rs).
    omarchy: Option<crate::omarchy::OmarchyTheme>,
}

/// A regular file's contents, if it is one (not a link, a pipe or a folder) and isn't too big.
fn read_regular(path: &Path, max: u64) -> Option<Vec<u8>> {
    let meta = fs::symlink_metadata(path).ok()?;
    if !meta.file_type().is_file() || meta.len() > max {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    fs::File::open(path)
        .ok()?
        .take(max + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    (bytes.len() as u64 <= max).then_some(bytes)
}

pub(crate) fn revision(meta: &fs::Metadata) -> String {
    let modified = meta
        .modified()
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_nanos());
    format!("{}-{modified}", meta.len())
}

fn background(folder: &Path, id: &str) -> Option<Background> {
    BACKGROUND_EXTENSIONS.iter().find_map(|ext| {
        let meta = fs::symlink_metadata(folder.join(format!("{id}.{ext}"))).ok()?;
        (meta.file_type().is_file() && meta.len() <= MAX_BACKGROUND_BYTES).then(|| Background {
            ext: (*ext).to_owned(),
            revision: revision(&meta),
        })
    })
}

pub fn read_folder(folder: &Path) -> Vec<ThemeEntry> {
    let Ok(entries) = fs::read_dir(folder) else {
        return Vec::new();
    };
    let mut names: Vec<String> = entries
        .filter_map(|e| e.ok()?.file_name().into_string().ok())
        .filter(|n| n.ends_with(".json"))
        .collect();
    names.sort();
    let mut themes = Vec::new();
    let mut total = 0;
    for name in names.into_iter().take(MAX_FILES) {
        let id = &name[..name.len() - ".json".len()];
        if !valid_id(id) {
            continue;
        }
        let Some(bytes) = read_regular(&folder.join(&name), MAX_FILE_BYTES) else {
            continue;
        };
        total += bytes.len() as u64;
        if total > MAX_TOTAL_BYTES {
            break;
        }
        // A UTF-8 byte order mark, which some editors write, isn't JSON.
        let text = String::from_utf8_lossy(&bytes)
            .trim_start_matches('\u{feff}')
            .to_owned();
        themes.push(ThemeEntry {
            id: id.to_owned(),
            text,
            background: background(folder, id),
        });
    }
    themes
}

#[tauri::command]
pub async fn themes_read<R: Runtime>(app: AppHandle<R>) -> Result<Themes, String> {
    if crate::is_perf_startup_mode() {
        return Ok(Themes {
            dir: String::new(),
            themes: Vec::new(),
            omarchy: None,
        });
    }
    let folder = dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || {
        let _ = fs::create_dir_all(&folder);
        Ok(Themes {
            dir: folder.to_string_lossy().into_owned(),
            themes: read_folder(&folder),
            omarchy: crate::omarchy::read(),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// A published theme's background image.
#[tauri::command]
pub async fn theme_background<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    ext: String,
) -> Result<tauri::ipc::Response, String> {
    if !valid_id(&id) || !BACKGROUND_EXTENSIONS.contains(&ext.as_str()) {
        return Err("No such background.".into());
    }
    let path = dir(&app)?.join(format!("{id}.{ext}"));
    tauri::async_runtime::spawn_blocking(move || {
        read_regular(&path, MAX_BACKGROUND_BYTES)
            .map(tauri::ipc::Response::new)
            .ok_or_else(|| "The background image can't be read.".into())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Writes `<id>.json`, replacing the file at once so the folder never holds half a theme.
pub fn publish(folder: &Path, id: &str, text: &str) -> Result<PathBuf, String> {
    if !valid_id(id) {
        return Err(format!("“{id}” can't name a theme. Use lowercase letters, digits and hyphens, and not system, light or dark."));
    }
    if text.len() as u64 > MAX_FILE_BYTES {
        return Err("The theme is too big.".into());
    }
    fs::create_dir_all(folder).map_err(|e| e.to_string())?;
    let target = folder.join(format!("{id}.json"));
    if fs::symlink_metadata(&target).is_ok_and(|m| !m.file_type().is_file()) {
        return Err(format!(
            "{} isn't a file, so the theme can't replace it.",
            target.display()
        ));
    }
    // Unique dot-prefixed temp file in the same folder: hidden from `.json` scans and safe under concurrent publishes.
    let mut tmp = tempfile::Builder::new()
        .prefix(&format!(".{id}.json."))
        .suffix(".tmp")
        .tempfile_in(folder)
        .map_err(|e| e.to_string())?;
    tmp.write_all(text.as_bytes()).map_err(|e| e.to_string())?;
    tmp.persist(&target).map_err(|e| e.error.to_string())?;
    Ok(target)
}

#[tauri::command]
pub async fn theme_publish<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    text: String,
) -> Result<String, String> {
    let folder = dir(&app)?;
    let path = tauri::async_runtime::spawn_blocking(move || publish(&folder, &id, &text))
        .await
        .map_err(|e| e.to_string())??;
    // Tell the page now rather than at the next look at the folder.
    let _ = app.emit("themes-changed", ());
    Ok(path.to_string_lossy().into_owned())
}

/// Deletes `<id>.json` and its background images. The JSON goes last, so if an image can't be
/// deleted the theme is still listed and can be deleted again.
pub fn remove(folder: &Path, id: &str) -> Result<(), String> {
    if !valid_id(id) {
        return Err(format!("“{id}” can't name a theme."));
    }
    for ext in BACKGROUND_EXTENSIONS
        .into_iter()
        .chain(std::iter::once("json"))
    {
        let path = folder.join(format!("{id}.{ext}"));
        // Only files; a folder or link with the name is left alone.
        if fs::symlink_metadata(&path).is_ok_and(|m| m.file_type().is_file()) {
            fs::remove_file(&path).map_err(|e| e.to_string())?;
        }
    }
    Ok(())
}

#[tauri::command]
pub async fn theme_delete<R: Runtime>(app: AppHandle<R>, id: String) -> Result<(), String> {
    let folder = dir(&app)?;
    tauri::async_runtime::spawn_blocking(move || remove(&folder, &id))
        .await
        .map_err(|e| e.to_string())??;
    let _ = app.emit("themes-changed", ());
    Ok(())
}

type Signature = Option<Vec<(String, String)>>;

/// What the folder holds, cheaply: each name with its size and time.
fn signature(folder: &Path) -> Signature {
    let Ok(entries) = fs::read_dir(folder) else {
        return Some(Vec::new());
    };
    let mut out: Vec<(String, String)> = entries
        .filter_map(|e| {
            let e = e.ok()?;
            let name = e.file_name().into_string().ok()?;
            if name.starts_with('.') {
                return None;
            }
            Some((name, revision(&e.metadata().ok()?)))
        })
        .collect();
    out.sort();
    Some(out)
}

const WATCH_DEBOUNCE: Duration = Duration::from_millis(120);
const FALLBACK_POLL_INTERVAL: Duration = Duration::from_secs(2);

#[cfg_attr(not(test), allow(dead_code))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum WatchMode {
    Native,
    Polling,
}

enum WatchMsg {
    Event,
    #[cfg(test)]
    Stop,
}

fn is_relevant_event(event: &notify::Event) -> bool {
    !matches!(event.kind, EventKind::Access(_))
}

#[cfg(test)]
struct WatchHandle {
    mode: WatchMode,
    stop_tx: mpsc::Sender<WatchMsg>,
    thread: Option<std::thread::JoinHandle<()>>,
}

#[cfg(test)]
impl Drop for WatchHandle {
    fn drop(&mut self) {
        let _ = self.stop_tx.send(WatchMsg::Stop);
        if let Some(handle) = self.thread.take() {
            let _ = handle.join();
        }
    }
}

/// Watches `folder`, made first when `create`, and calls `on_change` when `look()` gives something
/// new. A `look()` of None is a change still under way: it's looked at again on the next event.
fn spawn_watcher(
    folder: PathBuf,
    create: bool,
    look: Arc<dyn Fn() -> Signature + Send + Sync>,
    on_change: Arc<dyn Fn() + Send + Sync>,
    ready_tx: Option<mpsc::Sender<WatchMode>>,
    channel: (mpsc::Sender<WatchMsg>, mpsc::Receiver<WatchMsg>),
) -> Option<std::thread::JoinHandle<()>> {
    let (tx, rx) = channel;
    std::thread::Builder::new()
        .name("themes-watch".into())
        .spawn(move || {
            if create {
                let _ = fs::create_dir_all(&folder);
            }
            let event_tx = tx.clone();
            let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                if let Ok(event) = res {
                    if is_relevant_event(&event) {
                        let _ = event_tx.send(WatchMsg::Event);
                    }
                }
            })
            .and_then(|mut w: RecommendedWatcher| {
                w.watch(&folder, RecursiveMode::NonRecursive)?;
                Ok(w)
            });

            match watcher {
                Ok(watcher) => {
                    let _watcher = watcher;
                    let mut last = look();
                    if let Some(ready) = ready_tx {
                        let _ = ready.send(WatchMode::Native);
                    }
                    while let Ok(msg) = rx.recv() {
                        match msg {
                            WatchMsg::Event => {}
                            #[cfg(test)]
                            WatchMsg::Stop => break,
                        }
                        // Coalesce bursty editor writes within a bounded WATCH_DEBOUNCE window.
                        let deadline = Instant::now() + WATCH_DEBOUNCE;
                        while let Some(remaining) = deadline.checked_duration_since(Instant::now())
                        {
                            if remaining.is_zero() {
                                break;
                            }
                            match rx.recv_timeout(remaining) {
                                Ok(WatchMsg::Event) => {}
                                #[cfg(test)]
                                Ok(WatchMsg::Stop) => return,
                                Err(_) => break,
                            }
                        }
                        let now = look();
                        if now.is_some() && now != last {
                            last = now;
                            on_change();
                        }
                    }
                }
                Err(_) => {
                    let mut last = look();
                    if let Some(ready) = ready_tx {
                        let _ = ready.send(WatchMode::Polling);
                    }
                    loop {
                        match rx.recv_timeout(FALLBACK_POLL_INTERVAL) {
                            #[cfg(test)]
                            Ok(WatchMsg::Stop) => break,
                            Err(mpsc::RecvTimeoutError::Disconnected) => break,
                            _ => {}
                        }
                        let now = look();
                        if now.is_some() && now != last {
                            last = now;
                            on_change();
                        }
                    }
                }
            }
        })
        .ok()
}

/// Watches the themes folder with an OS-native filesystem watcher (0 idle wakeups/sec),
/// registering off the UI thread and falling back to polling only if watcher creation fails.
/// On Omarchy it also watches Omarchy's current-theme folder, so switching theme there retints
/// Writan.
pub fn watch<R: Runtime>(app: AppHandle<R>) {
    let Ok(folder) = dir(&app) else { return };
    let emit = Arc::new(move || {
        let _ = app.emit("themes-changed", ());
    });
    let look = folder.clone();
    let _ = spawn_watcher(
        folder,
        true,
        Arc::new(move || signature(&look)),
        emit.clone(),
        None,
        mpsc::channel(),
    );
    // Omarchy replaces the whole theme folder on a switch, so the folder above it is watched.
    if let Some(current) = crate::omarchy::current_dir() {
        let look = current.clone();
        let _ = spawn_watcher(
            current,
            false,
            Arc::new(move || crate::omarchy::signature(&look)),
            emit,
            None,
            mpsc::channel(),
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp() -> PathBuf {
        let d = std::env::temp_dir().join(format!(
            "writan-themes-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn ids() {
        assert!(valid_id("nightfall"));
        assert!(valid_id("solarized-2"));
        for bad in [
            "",
            "dark",
            "light",
            "system",
            "-x",
            "Night",
            "a/b",
            "../x",
            "a.b",
            &"a".repeat(49),
        ] {
            assert!(!valid_id(bad), "{bad}");
        }
    }

    #[test]
    fn publishes_and_reads_back() {
        let d = temp();
        publish(&d, "dusk", r#"{"name":"Dusk"}"#).unwrap();
        publish(&d, "dusk", r#"{"name":"Dusk 2"}"#).unwrap();
        fs::write(d.join("Bad Name.json"), "{}").unwrap();
        fs::write(d.join("dusk.png"), [1, 2, 3]).unwrap();
        fs::write(d.join("notes.txt"), "x").unwrap();
        let read = read_folder(&d);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].id, "dusk");
        assert_eq!(read[0].text, r#"{"name":"Dusk 2"}"#);
        assert_eq!(read[0].background.as_ref().unwrap().ext, "png");
        // Nothing left over from staging.
        assert!(fs::read_dir(&d).unwrap().all(|e| !e
            .unwrap()
            .file_name()
            .to_string_lossy()
            .ends_with(".tmp")));
        assert!(publish(&d, "../escape", "{}").is_err());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn removes_a_theme_and_its_background() {
        let d = temp();
        publish(&d, "dusk", r#"{"name":"Dusk"}"#).unwrap();
        publish(&d, "dawn", r#"{"name":"Dawn"}"#).unwrap();
        fs::write(d.join("dusk.jpg"), [1, 2, 3]).unwrap();
        remove(&d, "dusk").unwrap();
        let read = read_folder(&d);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].id, "dawn");
        assert!(!d.join("dusk.jpg").exists());
        // Already gone is fine; a bad id isn't.
        remove(&d, "dusk").unwrap();
        assert!(remove(&d, "../dawn").is_err());
        assert!(d.join("dawn.json").exists());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn skips_oversized_files() {
        let d = temp();
        fs::write(
            d.join("huge.json"),
            vec![b' '; (MAX_FILE_BYTES + 1) as usize],
        )
        .unwrap();
        assert!(read_folder(&d).is_empty());
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn concurrent_publishes_to_same_theme_succeed() {
        let d = temp();
        let handles: Vec<_> = (0..16)
            .map(|i| {
                let d = d.clone();
                std::thread::spawn(move || {
                    for j in 0..8 {
                        publish(&d, "dusk", &format!(r#"{{"name":"Dusk {i}-{j}"}}"#)).unwrap();
                    }
                })
            })
            .collect();
        for h in handles {
            h.join().unwrap();
        }
        let read = read_folder(&d);
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].id, "dusk");
        let _ = fs::remove_dir_all(&d);
    }

    #[test]
    fn native_watcher_notifies_on_change() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let d = temp();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_clone = Arc::clone(&hits);
        let (ready_tx, ready_rx) = mpsc::channel();
        let (tx, rx) = mpsc::channel();
        let stop_tx = tx.clone();
        let look = d.clone();
        let thread = spawn_watcher(
            d.clone(),
            true,
            Arc::new(move || signature(&look)),
            Arc::new(move || {
                hits_clone.fetch_add(1, Ordering::SeqCst);
            }),
            Some(ready_tx),
            (tx, rx),
        );
        let mode = ready_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let handle = WatchHandle {
            mode,
            stop_tx,
            thread,
        };
        assert_eq!(handle.mode, WatchMode::Native);

        publish(&d, "dusk", r#"{"name":"Dusk"}"#).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while hits.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            hits.load(Ordering::SeqCst) >= 1,
            "watcher did not emit on publish"
        );

        drop(handle);
        let _ = fs::remove_dir_all(&d);
    }

    /// Omarchy switches theme by deleting its current-theme folder and moving the next one in.
    #[test]
    fn notices_an_omarchy_theme_switch() {
        use std::sync::atomic::{AtomicUsize, Ordering};

        let d = temp();
        let theme = d.join("theme");
        fs::create_dir_all(&theme).unwrap();
        fs::write(theme.join("colors.toml"), "background = \"#1a1b26\"\n").unwrap();
        let hits = Arc::new(AtomicUsize::new(0));
        let hits_clone = Arc::clone(&hits);
        let (ready_tx, ready_rx) = mpsc::channel();
        let (tx, rx) = mpsc::channel();
        let stop_tx = tx.clone();
        let look = d.clone();
        let thread = spawn_watcher(
            d.clone(),
            false,
            Arc::new(move || crate::omarchy::signature(&look)),
            Arc::new(move || {
                hits_clone.fetch_add(1, Ordering::SeqCst);
            }),
            Some(ready_tx),
            (tx, rx),
        );
        let mode = ready_rx.recv_timeout(Duration::from_secs(3)).unwrap();
        let handle = WatchHandle {
            mode,
            stop_tx,
            thread,
        };

        // A background change in the same folder isn't a theme switch.
        fs::write(d.join("background"), "x").unwrap();
        std::thread::sleep(WATCH_DEBOUNCE * 3);
        assert_eq!(hits.load(Ordering::SeqCst), 0);

        let next = d.join("next-theme");
        fs::create_dir_all(&next).unwrap();
        fs::write(next.join("colors.toml"), "background = \"#282828\"\n").unwrap();
        fs::remove_dir_all(&theme).unwrap();
        fs::rename(&next, &theme).unwrap();
        let deadline = Instant::now() + Duration::from_secs(3);
        while hits.load(Ordering::SeqCst) == 0 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(20));
        }
        assert!(
            hits.load(Ordering::SeqCst) >= 1,
            "the switch wasn't noticed"
        );

        drop(handle);
        let _ = fs::remove_dir_all(&d);
    }
}
