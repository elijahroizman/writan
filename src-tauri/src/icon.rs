//! The app's icon while running and while closed.
//!
//! The app sends its own PNG when the color theme tints the logo (src/lib/app-icon.ts draws it);
//! otherwise one of the three bundled looks is used.
//!
//! On Windows the taskbar and Alt+Tab show the window's big icon, which Tauri's `set_icon` leaves
//! alone (it sets only the small one), so `set_windows_icons` sets both. A button that shows a
//! Writan shortcut's icon gets it again once the shortcut has changed (`refresh_taskbar_buttons`).
//!
//! Beyond updating the live Dock or window icon, each desktop OS also persists the choice so it
//! stays after Writan quits:
//! - macOS sets (or clears) a custom icon on the `.app` bundle via `NSWorkspace`, without touching
//!   the bundle's signed contents.
//! - Linux writes user-level overrides into `$XDG_DATA_HOME/icons/hicolor` (`writan.png`).
//! - Windows writes a content-hashed `.ico` into Writan's config folder and points existing Writan
//!   shortcuts (Start Menu, Desktop, pinned taskbar) at it.
//!
//! On every OS, Writan tracks what it wrote in `app-icon.json` (or its own `app-icons/` folder on
//! Windows) so it never overwrites or erases a custom icon the user assigned outside Writan.

#[cfg(any(target_os = "linux", test))]
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
#[cfg(not(target_os = "macos"))]
use std::sync::Mutex;

#[cfg(any(target_os = "macos", target_os = "linux", test))]
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tauri::Manager;

/// A theme's icon is a 512 px PNG of a few dozen KB; anything far bigger isn't one.
const MAX_PNG: usize = 4 * 1024 * 1024;
/// Records what Writan wrote on disk so reverting to Default only clears Writan's own changes.
#[cfg(any(target_os = "macos", target_os = "linux"))]
const STATE_FILE: &str = "app-icon.json";

/// One disk sync at a time on Linux and Windows so rapid switches end in order.
#[cfg(not(target_os = "macos"))]
static SYNC: Mutex<()> = Mutex::new(());

/// A bundled look, on the grid of the bundled icons: Apple's inset tile with a shadow on macOS, a
/// tile filling the canvas on Windows and Linux (scripts/app-icons.mjs draws both).
#[cfg(target_os = "macos")]
fn png(variant: &str) -> Result<&'static [u8], String> {
    match variant {
        "dark" => Ok(include_bytes!("../icons/variants/dark.png")),
        "blue" => Ok(include_bytes!("../icons/variants/blue.png")),
        "light" => Ok(include_bytes!("../icons/variants/light.png")),
        _ => Err(format!("Unknown app icon: {variant}")),
    }
}

#[cfg(not(target_os = "macos"))]
fn png(variant: &str) -> Result<&'static [u8], String> {
    match variant {
        "dark" => Ok(include_bytes!("../icons/variants/full/dark.png")),
        "blue" => Ok(include_bytes!("../icons/variants/full/blue.png")),
        "light" => Ok(include_bytes!("../icons/variants/full/light.png")),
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

fn sha256_hex(bytes: &[u8]) -> String {
    let digest = Sha256::digest(bytes);
    let mut hex = String::with_capacity(digest.len() * 2);
    for byte in digest {
        use std::fmt::Write;
        let _ = write!(&mut hex, "{byte:02x}");
    }
    hex
}

fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    let parent = path
        .parent()
        .ok_or_else(|| std::io::Error::other("path has no parent directory"))?;
    std::fs::create_dir_all(parent)?;
    let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("icon");
    let tmp = parent.join(format!(".{name}.writan.{}", std::process::id()));
    if let Err(err) = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, path)) {
        let _ = std::fs::remove_file(&tmp);
        return Err(err);
    }
    Ok(())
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
    let is_default = variant == "dark" && !tinted;
    let bytes = own.unwrap_or_else(|| builtin.to_vec());
    let config_dir = app.path().app_config_dir().ok();

    #[cfg(target_os = "macos")]
    {
        let (tx, rx) = std::sync::mpsc::channel();
        app.run_on_main_thread(move || {
            let _ = tx.send(apply_macos_icon(is_default, &bytes, config_dir.as_deref()));
        })
        .map_err(|e| e.to_string())?;
        tauri::async_runtime::spawn_blocking(move || rx.recv().map_err(|e| e.to_string()))
            .await
            .map_err(|e| e.to_string())??
    }

    #[cfg(not(target_os = "macos"))]
    {
        let image = tauri::image::Image::from_bytes(&bytes).map_err(|e| e.to_string())?;
        let rgba = image.rgba().to_vec();
        let width = image.width();
        let height = image.height();
        #[cfg(target_os = "linux")]
        {
            let image = window_icon(image, &rgba);
            for window in app.webview_windows().into_values() {
                window.set_icon(image.clone()).map_err(|e| e.to_string())?;
            }
        }
        #[cfg(windows)]
        let windows = {
            let _ = image;
            set_windows_icons(&app, &rgba, width, height)?
        };
        if !tauri::is_dev() {
            if let Some(config_dir) = config_dir {
                let _ = tauri::async_runtime::spawn_blocking(move || {
                    let _guard = SYNC.lock();
                    #[cfg(target_os = "linux")]
                    persist_linux_icon(&config_dir, is_default, &bytes, &rgba, width, height);
                    #[cfg(windows)]
                    persist_windows_icon(&config_dir, is_default, &bytes, &rgba, width, height);
                })
                .await;
            }
        }
        // After the shortcuts have the new icon: the taskbar takes it from them.
        #[cfg(windows)]
        refresh_taskbar_buttons(&app, windows);
        Ok(())
    }
}

// ---------------------------------------------------------------------------
// macOS: live Dock tile + persistent custom icon on the `.app` bundle
// ---------------------------------------------------------------------------

/// The hidden custom-icon file macOS writes inside a folder or `.app` bundle.
#[cfg(any(target_os = "macos", test))]
const MAC_ICON_FILE: &str = "Icon\r";

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
struct MacBundleState {
    bundle: String,
    hash: String,
}

#[cfg(any(target_os = "macos", test))]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum MacBundleAction {
    /// Leave the bundle untouched (e.g. default icon and Writan never wrote one).
    LeaveAlone,
    /// The bundle already carries this exact icon on disk.
    Skip,
    /// Write the custom icon onto the bundle.
    Set { clear_first: bool },
    /// Clear the custom icon Writan previously wrote onto this bundle.
    Clear,
}

#[cfg(any(target_os = "macos", test))]
fn is_app_bundle(path: &Path) -> bool {
    path.extension().and_then(|s| s.to_str()) == Some("app")
        && path.join("Contents/Info.plist").is_file()
}

#[cfg(any(target_os = "macos", test))]
fn plan_mac_bundle(
    state: Option<&MacBundleState>,
    bundle_path: &Path,
    is_default: bool,
    hash: &str,
) -> MacBundleAction {
    let bundle_str = bundle_path.to_string_lossy();
    let same_bundle = state.is_some_and(|s| s.bundle == bundle_str);
    let icon_exists = bundle_path.join(MAC_ICON_FILE).exists();
    if is_default {
        if same_bundle {
            MacBundleAction::Clear
        } else {
            MacBundleAction::LeaveAlone
        }
    } else if same_bundle && state.is_some_and(|s| s.hash == hash) && icon_exists {
        MacBundleAction::Skip
    } else {
        MacBundleAction::Set {
            clear_first: icon_exists,
        }
    }
}

#[cfg(target_os = "macos")]
fn touch_path(path: &Path) {
    if let Ok(file) = std::fs::File::open(path) {
        let _ = file.set_modified(std::time::SystemTime::now());
    }
}

#[cfg(target_os = "macos")]
fn apply_macos_icon(
    is_default: bool,
    bytes: &[u8],
    config_dir: Option<&Path>,
) -> Result<(), String> {
    use objc2::{AnyThread, MainThreadMarker};
    use objc2_app_kit::{NSApplication, NSImage, NSWorkspace, NSWorkspaceIconCreationOptions};
    use objc2_foundation::{NSBundle, NSData};

    let mtm = MainThreadMarker::new().ok_or("App icons must be set on the main thread")?;
    let image = if is_default {
        None
    } else {
        Some(
            NSImage::initWithData(NSImage::alloc(), &NSData::with_bytes(bytes))
                .ok_or("Could not decode the app icon")?,
        )
    };

    // Update the `.app` bundle before changing `applicationIconImage` so restoring the default
    // (`nil`) reads the cleared bundle rather than a stale custom `Icon\r`.
    if !tauri::is_dev() {
        let bundle_ns = NSBundle::mainBundle().bundlePath();
        let bundle_path = PathBuf::from(bundle_ns.to_string());
        if is_app_bundle(&bundle_path) {
            let state_path = config_dir.map(|d| d.join(STATE_FILE));
            let state: Option<MacBundleState> = state_path
                .as_deref()
                .and_then(|p| std::fs::read_to_string(p).ok())
                .and_then(|s| serde_json::from_str(&s).ok());
            let hash = sha256_hex(bytes);
            match plan_mac_bundle(state.as_ref(), &bundle_path, is_default, &hash) {
                MacBundleAction::LeaveAlone | MacBundleAction::Skip => {}
                MacBundleAction::Set { clear_first } => {
                    let workspace = NSWorkspace::sharedWorkspace();
                    let opts = NSWorkspaceIconCreationOptions::empty();
                    if clear_first {
                        let _ = workspace.setIcon_forFile_options(None, &bundle_ns, opts);
                    }
                    if workspace.setIcon_forFile_options(image.as_deref(), &bundle_ns, opts) {
                        workspace.noteFileSystemChanged_(&bundle_ns);
                        touch_path(&bundle_path);
                        refresh_dock_soon();
                        if let Some(ref sp) = state_path {
                            let next = MacBundleState {
                                bundle: bundle_path.to_string_lossy().into_owned(),
                                hash,
                            };
                            if let Ok(json) = serde_json::to_vec(&next) {
                                let _ = write_atomic(sp, &json);
                            }
                        }
                    }
                }
                MacBundleAction::Clear => {
                    let workspace = NSWorkspace::sharedWorkspace();
                    let opts = NSWorkspaceIconCreationOptions::empty();
                    let cleared = workspace.setIcon_forFile_options(None, &bundle_ns, opts);
                    if cleared || !bundle_path.join(MAC_ICON_FILE).exists() {
                        workspace.noteFileSystemChanged_(&bundle_ns);
                        touch_path(&bundle_path);
                        refresh_dock_soon();
                        if let Some(ref sp) = state_path {
                            let _ = std::fs::remove_file(sp);
                        }
                    }
                }
            }
        }
    }

    // NSApplication accepts nil to restore the bundle's default icon.
    unsafe { NSApplication::sharedApplication(mtm).setApplicationIconImage(image.as_deref()) };
    Ok(())
}

/// Counts bundle icon changes, so only the last of a quick run of them restarts the Dock.
#[cfg(target_os = "macos")]
static DOCK_CHANGES: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
/// The change the Dock last showed. Held while the Dock refreshes, so quitting waits for one
/// that's under way.
#[cfg(target_os = "macos")]
static DOCK_SHOWN: std::sync::Mutex<u64> = std::sync::Mutex::new(0);

/// The Dock keeps its own picture of each tile's icon in `com.apple.dock.iconcache` and never
/// reads a bundle's custom icon again: not on `noteFileSystemChanged`, a re-registration with
/// Launch Services, a relaunch or a restart of the Dock. So once Writan quits, its tile shows the
/// icon it had when it was added to the Dock (WRI-49). Deleting that cache and restarting the Dock
/// is what makes it read the icon again. Waits for a quick run of changes to end, so the Dock
/// restarts once; `refresh_dock_on_exit` covers quitting before then.
#[cfg(target_os = "macos")]
fn refresh_dock_soon() {
    use std::sync::atomic::Ordering;
    let change = DOCK_CHANGES.fetch_add(1, Ordering::SeqCst) + 1;
    std::thread::spawn(move || {
        std::thread::sleep(std::time::Duration::from_millis(1500));
        if DOCK_CHANGES.load(Ordering::SeqCst) == change {
            refresh_dock(change);
        }
    });
}

/// Refreshes the Dock now when an icon change hasn't reached it yet, as Writan quits.
#[cfg(target_os = "macos")]
pub fn refresh_dock_on_exit() {
    let change = DOCK_CHANGES.load(std::sync::atomic::Ordering::SeqCst);
    refresh_dock(change);
}

#[cfg(target_os = "macos")]
fn refresh_dock(change: u64) {
    use std::process::{Command, Stdio};
    let mut shown = DOCK_SHOWN.lock().unwrap_or_else(|e| e.into_inner());
    if *shown == change {
        return;
    }
    // A Writan the Dock doesn't show (not kept in the Dock, not among recent apps) leaves it
    // alone, and the change stays pending in case it's added before Writan quits.
    let Some(id) = objc2_foundation::NSBundle::mainBundle().bundleIdentifier() else {
        return;
    };
    let prefs = Command::new("/usr/bin/defaults")
        .args(["export", "com.apple.dock", "-"])
        .stdin(Stdio::null())
        .stderr(Stdio::null())
        .output();
    if !prefs.is_ok_and(|out| dock_shows(&String::from_utf8_lossy(&out.stdout), &id.to_string())) {
        return;
    }
    // Without the cache gone, a restarted Dock would show the same old icon.
    let Some(cache) = darwin_user_cache_dir() else {
        return;
    };
    match std::fs::remove_file(cache.join("com.apple.dock.iconcache")) {
        Err(err) if err.kind() != std::io::ErrorKind::NotFound => return,
        _ => {}
    }
    let restarted = Command::new("/usr/bin/killall")
        .arg("Dock")
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
    if restarted.is_ok_and(|status| status.success()) {
        *shown = change;
    }
}

/// Whether the Dock's preferences (`defaults export com.apple.dock -`) hold a tile for this app,
/// kept in the Dock or among its recent apps.
#[cfg(any(target_os = "macos", test))]
fn dock_shows(prefs: &str, bundle_id: &str) -> bool {
    !bundle_id.is_empty() && prefs.contains(&format!("<string>{bundle_id}</string>"))
}

/// The per-user cache folder (`/var/folders/…/C/`) the Dock keeps its icon cache in.
#[cfg(target_os = "macos")]
fn darwin_user_cache_dir() -> Option<PathBuf> {
    use std::os::unix::ffi::OsStrExt;
    let mut buf = vec![0u8; 1024];
    let len = unsafe {
        libc::confstr(
            libc::_CS_DARWIN_USER_CACHE_DIR,
            buf.as_mut_ptr().cast(),
            buf.len(),
        )
    };
    if len == 0 || len > buf.len() {
        return None;
    }
    buf.truncate(len - 1);
    let dir = PathBuf::from(std::ffi::OsStr::from_bytes(&buf));
    dir.is_absolute().then_some(dir)
}

// ---------------------------------------------------------------------------
// Shared RGBA downscaling and PNG encoding (Linux hicolor + Windows .ico)
// ---------------------------------------------------------------------------

/// Premultiplied area-averaging downscale for square app icons.
#[cfg(any(not(target_os = "macos"), test))]
fn resize_rgba(src: &[u8], src_w: u32, src_h: u32, dst_w: u32, dst_h: u32) -> Vec<u8> {
    if src_w == dst_w && src_h == dst_h {
        return src.to_vec();
    }
    let mut out = vec![0u8; (dst_w * dst_h * 4) as usize];
    if src_w == 0 || src_h == 0 || dst_w == 0 || dst_h == 0 {
        return out;
    }
    let sx = src_w as f64 / dst_w as f64;
    let sy = src_h as f64 / dst_h as f64;
    for dy in 0..dst_h {
        let y0 = dy as f64 * sy;
        let y1 = (dy + 1) as f64 * sy;
        let iy0 = y0.floor() as u32;
        let iy1 = (y1.ceil() as u32).min(src_h);
        for dx in 0..dst_w {
            let x0 = dx as f64 * sx;
            let x1 = (dx + 1) as f64 * sx;
            let ix0 = x0.floor() as u32;
            let ix1 = (x1.ceil() as u32).min(src_w);

            let mut r_sum = 0.0f64;
            let mut g_sum = 0.0f64;
            let mut b_sum = 0.0f64;
            let mut a_sum = 0.0f64;
            let mut w_sum = 0.0f64;

            for iy in iy0..iy1 {
                let wy = (y1.min((iy + 1) as f64) - y0.max(iy as f64)).max(0.0);
                for ix in ix0..ix1 {
                    let wx = (x1.min((ix + 1) as f64) - x0.max(ix as f64)).max(0.0);
                    let w = wx * wy;
                    let idx = ((iy * src_w + ix) * 4) as usize;
                    let a = src[idx + 3] as f64 / 255.0;
                    let wa = w * a;
                    r_sum += src[idx] as f64 * wa;
                    g_sum += src[idx + 1] as f64 * wa;
                    b_sum += src[idx + 2] as f64 * wa;
                    a_sum += wa;
                    w_sum += w;
                }
            }

            let dst_idx = ((dy * dst_w + dx) * 4) as usize;
            if w_sum > 0.0 && a_sum > 0.0 {
                out[dst_idx] = (r_sum / a_sum).round().clamp(0.0, 255.0) as u8;
                out[dst_idx + 1] = (g_sum / a_sum).round().clamp(0.0, 255.0) as u8;
                out[dst_idx + 2] = (b_sum / a_sum).round().clamp(0.0, 255.0) as u8;
                out[dst_idx + 3] = ((a_sum / w_sum) * 255.0).round().clamp(0.0, 255.0) as u8;
            }
        }
    }
    out
}

#[cfg(any(not(target_os = "macos"), test))]
fn encode_png(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let mut out = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut out, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_compression(png::Compression::Fast);
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(rgba).map_err(|e| e.to_string())?;
    }
    Ok(out)
}

// ---------------------------------------------------------------------------
// Linux: persistent user-level XDG hicolor icon overrides
// ---------------------------------------------------------------------------

/// Every size directory Tauri packages into `/usr/share/icons/hicolor` plus standard high-DPI sizes,
/// so the user override shadows every exact-size match in the system theme.
#[cfg(any(target_os = "linux", test))]
const LINUX_HICOLOR_TARGETS: [(&str, u32); 6] = [
    ("32x32/apps/writan.png", 32),
    ("128x128/apps/writan.png", 128),
    ("128x128@2/apps/writan.png", 256),
    ("256x256/apps/writan.png", 256),
    ("256x256@2/apps/writan.png", 512),
    ("512x512/apps/writan.png", 512),
];

#[cfg(any(target_os = "linux", test))]
#[derive(Debug, Default, Serialize, Deserialize)]
struct LinuxIconState {
    source_hash: String,
    files: BTreeMap<String, String>,
}

#[cfg(any(target_os = "linux", test))]
fn file_matches_hash(path: &Path, expected_hash: &str) -> bool {
    std::fs::symlink_metadata(path).is_ok_and(|m| m.is_file())
        && std::fs::read(path).is_ok_and(|data| sha256_hex(&data) == expected_hash)
}

#[cfg(any(target_os = "linux", test))]
fn sync_linux_hicolor(
    hicolor: &Path,
    record: &Path,
    is_default: bool,
    source_png: &[u8],
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Result<bool, String> {
    let existing: Option<LinuxIconState> = std::fs::read_to_string(record)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok());

    if is_default {
        let Some(state) = existing else {
            return Ok(false);
        };
        let mut changed = false;
        for (rel, recorded_hash) in &state.files {
            let path = hicolor.join(rel);
            if file_matches_hash(&path, recorded_hash) && std::fs::remove_file(&path).is_ok() {
                changed = true;
            }
        }
        let _ = std::fs::remove_file(record);
        return Ok(changed);
    }

    let source_hash = sha256_hex(source_png);
    if let Some(ref state) = existing {
        if state.source_hash == source_hash
            && !state.files.is_empty()
            && state
                .files
                .iter()
                .all(|(rel, hash)| file_matches_hash(&hicolor.join(rel), hash))
            && LINUX_HICOLOR_TARGETS.iter().all(|(rel, _)| {
                state.files.contains_key(*rel)
                    || std::fs::symlink_metadata(hicolor.join(rel)).is_ok()
            })
        {
            return Ok(false);
        }
    }

    let mut encoded: BTreeMap<u32, (Vec<u8>, String)> = BTreeMap::new();
    for &(_, size) in &LINUX_HICOLOR_TARGETS {
        if encoded.contains_key(&size) {
            continue;
        }
        let png_bytes = if width == size && height == size {
            source_png.to_vec()
        } else {
            let scaled = resize_rgba(rgba, width, height, size, size);
            encode_png(&scaled, size, size)?
        };
        let hash = sha256_hex(&png_bytes);
        encoded.insert(size, (png_bytes, hash));
    }

    let mut next_files = BTreeMap::new();
    let mut changed = false;
    for &(rel, size) in &LINUX_HICOLOR_TARGETS {
        let path = hicolor.join(rel);
        let (png_bytes, new_hash) = &encoded[&size];
        let can_write = match std::fs::symlink_metadata(&path) {
            Err(_) => true,
            Ok(meta) if meta.is_file() => existing
                .as_ref()
                .and_then(|s| s.files.get(rel))
                .is_some_and(|recorded| {
                    std::fs::read(&path).is_ok_and(|data| sha256_hex(&data) == *recorded)
                }),
            // A symlink or directory is not Writan's.
            Ok(_) => false,
        };
        if !can_write {
            continue;
        }
        if !file_matches_hash(&path, new_hash) {
            if write_atomic(&path, png_bytes).is_ok() {
                changed = true;
            } else {
                continue;
            }
        }
        next_files.insert(rel.to_owned(), new_hash.clone());
    }

    let next_state = LinuxIconState {
        source_hash,
        files: next_files,
    };
    if let Ok(json) = serde_json::to_vec(&next_state) {
        let _ = write_atomic(record, &json);
    }
    Ok(changed)
}

/// The largest window icon GTK sends to X11. GTK 3 drops an icon list over 262144 32-bit words,
/// and a 512 px icon is 262146 with its size, so the window would get no icon and the taskbar
/// would keep the launcher's. 256 px is more than any taskbar draws.
#[cfg(target_os = "linux")]
const LINUX_WINDOW_ICON: u32 = 256;

#[cfg(target_os = "linux")]
fn window_icon(image: tauri::image::Image<'static>, rgba: &[u8]) -> tauri::image::Image<'static> {
    let (width, height) = (image.width(), image.height());
    if width <= LINUX_WINDOW_ICON && height <= LINUX_WINDOW_ICON {
        return image;
    }
    let side = LINUX_WINDOW_ICON;
    tauri::image::Image::new_owned(resize_rgba(rgba, width, height, side, side), side, side)
}

#[cfg(target_os = "linux")]
fn xdg_hicolor_dir() -> Option<PathBuf> {
    let data_home = std::env::var_os("XDG_DATA_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| {
            std::env::var_os("HOME")
                .map(PathBuf::from)
                .map(|home| home.join(".local/share"))
        })?;
    Some(data_home.join("icons/hicolor"))
}

#[cfg(target_os = "linux")]
fn persist_linux_icon(
    config_dir: &Path,
    is_default: bool,
    source_png: &[u8],
    rgba: &[u8],
    width: u32,
    height: u32,
) {
    use std::process::{Command, Stdio};

    let Some(hicolor) = xdg_hicolor_dir() else {
        return;
    };
    let record = config_dir.join(STATE_FILE);
    if matches!(
        sync_linux_hicolor(&hicolor, &record, is_default, source_png, rgba, width, height),
        Ok(true)
    ) {
        let _ = Command::new("gtk-update-icon-cache")
            .args(["-q", "-t", "-f"])
            .arg(&hicolor)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

// ---------------------------------------------------------------------------
// Windows: content-hashed `.ico` + updating existing Writan shortcuts
// ---------------------------------------------------------------------------

/// The icons Writan made and set on its windows, as raw `HICON`s, freed once replaced.
#[cfg(windows)]
static WINDOW_ICONS: Mutex<Vec<isize>> = Mutex::new(Vec::new());

/// Sets the small (caption) and big (taskbar, Alt+Tab) icons on every window, each drawn at the
/// size Windows shows it at the window's scale, so neither is a blurry shrink of 512 px. Returns
/// the windows, for `refresh_taskbar_buttons`.
#[cfg(windows)]
fn set_windows_icons<R: tauri::Runtime>(
    app: &tauri::AppHandle<R>,
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Result<Vec<isize>, String> {
    use windows::Win32::Foundation::{HWND, LPARAM, WPARAM};
    use windows::Win32::UI::HiDpi::GetDpiForWindow;
    use windows::Win32::UI::WindowsAndMessaging::{
        CreateIconFromResourceEx, DestroyIcon, SendMessageW, HICON, ICON_BIG, ICON_SMALL,
        LR_DEFAULTCOLOR, WM_SETICON,
    };

    let mut made = Vec::new();
    let mut result = Ok(());
    let mut windows = Vec::new();
    for window in app.webview_windows().into_values() {
        let Ok(hwnd) = window.hwnd() else { continue };
        let hwnd = HWND(hwnd.0 as _);
        windows.push(hwnd.0 as isize);
        let dpi = match unsafe { GetDpiForWindow(hwnd) } {
            0 => 96,
            dpi => dpi,
        };
        for (kind, logical) in [(ICON_SMALL, 16), (ICON_BIG, 32)] {
            let size = (logical * dpi).div_ceil(96);
            let dib = encode_ico_dib(&resize_rgba(rgba, width, height, size, size), size);
            let icon = unsafe {
                CreateIconFromResourceEx(
                    &dib,
                    true,
                    0x0003_0000,
                    size as i32,
                    size as i32,
                    LR_DEFAULTCOLOR,
                )
            };
            match icon {
                Ok(icon) => {
                    made.push(icon.0 as isize);
                    unsafe {
                        SendMessageW(
                            hwnd,
                            WM_SETICON,
                            Some(WPARAM(kind as usize)),
                            Some(LPARAM(icon.0 as isize)),
                        )
                    };
                }
                Err(err) => result = Err(err.to_string()),
            }
        }
    }
    let old = std::mem::replace(
        &mut *WINDOW_ICONS.lock().unwrap_or_else(|e| e.into_inner()),
        made,
    );
    for icon in old {
        let _ = unsafe { DestroyIcon(HICON(icon as _)) };
    }
    result.map(|()| windows)
}

/// The taskbar draws a Writan button with the icon of the Writan shortcut (Start menu, desktop or
/// pinned) that has its app ID, read once when the button appears, and doesn't look again when
/// `persist_windows_icon` changes the shortcut. Moving the window to another app ID and back makes
/// the taskbar build the button again. The ID it ends on is the one the installer gives Writan's
/// shortcuts, so the button stays with a pinned Writan.
#[cfg(windows)]
fn refresh_taskbar_buttons<R: tauri::Runtime>(app: &tauri::AppHandle<R>, windows: Vec<isize>) {
    let app_id = app.config().identifier.clone();
    let app = app.clone();
    let _ = std::thread::Builder::new()
        .name("taskbar-icon".into())
        .spawn(move || {
            let set = |id: String| {
                let windows = windows.clone();
                let _ = app.run_on_main_thread(move || {
                    for hwnd in windows {
                        set_window_app_id(hwnd, &id);
                    }
                });
            };
            // Explorer takes a moment to read a changed shortcut's icon: half a second after the
            // change, a button built again could still get the old one; three seconds after, it
            // got the new one (Windows 11 24H2). The taskbar has to see the window leave before
            // it comes back.
            std::thread::sleep(std::time::Duration::from_secs(3));
            set(format!("{app_id}.icon"));
            std::thread::sleep(std::time::Duration::from_millis(400));
            set(app_id);
        });
}

/// Sets a window's AppUserModelID, as Microsoft's sample does: the value in a PROPVARIANT that
/// owns a CoTaskMem string, which `PropVariantClear` frees after the store copies it.
#[cfg(windows)]
fn set_window_app_id(hwnd: isize, id: &str) {
    use windows::Win32::Foundation::{HWND, PROPERTYKEY};
    use windows::Win32::System::Com::CoTaskMemAlloc;
    use windows::Win32::System::Com::StructuredStorage::{
        PropVariantClear, PROPVARIANT, PROPVARIANT_0, PROPVARIANT_0_0, PROPVARIANT_0_0_0,
    };
    use windows::Win32::System::Variant::VT_LPWSTR;
    use windows::Win32::UI::Shell::PropertiesSystem::{
        IPropertyStore, SHGetPropertyStoreForWindow,
    };
    use windows_core::{GUID, PWSTR};

    const PKEY_APP_USER_MODEL_ID: PROPERTYKEY = PROPERTYKEY {
        fmtid: GUID::from_u128(0x9f4c2855_9f79_4b39_a8d0_e1d42de1d5f3),
        pid: 5,
    };

    let wide: Vec<u16> = id.encode_utf16().chain(std::iter::once(0)).collect();
    unsafe {
        let Ok(store) = SHGetPropertyStoreForWindow::<IPropertyStore>(HWND(hwnd as _)) else {
            return;
        };
        let text = CoTaskMemAlloc(wide.len() * 2) as *mut u16;
        if text.is_null() {
            return;
        }
        std::ptr::copy_nonoverlapping(wide.as_ptr(), text, wide.len());
        let mut value = PROPVARIANT {
            Anonymous: PROPVARIANT_0 {
                Anonymous: std::mem::ManuallyDrop::new(PROPVARIANT_0_0 {
                    vt: VT_LPWSTR,
                    Anonymous: PROPVARIANT_0_0_0 {
                        pwszVal: PWSTR(text),
                    },
                    ..Default::default()
                }),
            },
        };
        let _ = store.SetValue(&PKEY_APP_USER_MODEL_ID, &value);
        let _ = store.Commit();
        let _ = PropVariantClear(&mut value);
    }
}

#[cfg(any(windows, test))]
const WIN_ICONS_DIR: &str = "app-icons";
#[cfg(any(windows, test))]
const WIN_ICON_PREFIX: &str = "app-icon-";

/// Encodes a 32-bit BGRA DIB entry (BITMAPINFOHEADER + bottom-up pixels + 1-bit AND mask) for an
/// ICO frame of `size` x `size` pixels.
#[cfg(any(windows, test))]
fn encode_ico_dib(rgba: &[u8], size: u32) -> Vec<u8> {
    let and_stride = size.div_ceil(32) * 4;
    let image_size = size * size * 4 + and_stride * size;
    let mut out = Vec::with_capacity(40 + image_size as usize);

    // BITMAPINFOHEADER (40 bytes)
    out.extend_from_slice(&40u32.to_le_bytes()); // biSize
    out.extend_from_slice(&(size as i32).to_le_bytes()); // biWidth
    out.extend_from_slice(&((size * 2) as i32).to_le_bytes()); // biHeight (XOR + AND)
    out.extend_from_slice(&1u16.to_le_bytes()); // biPlanes
    out.extend_from_slice(&32u16.to_le_bytes()); // biBitCount
    out.extend_from_slice(&0u32.to_le_bytes()); // biCompression (BI_RGB)
    out.extend_from_slice(&image_size.to_le_bytes()); // biSizeImage
    out.extend_from_slice(&0i32.to_le_bytes()); // biXPelsPerMeter
    out.extend_from_slice(&0i32.to_le_bytes()); // biYPelsPerMeter
    out.extend_from_slice(&0u32.to_le_bytes()); // biClrUsed
    out.extend_from_slice(&0u32.to_le_bytes()); // biClrImportant

    // Bottom-up BGRA pixels.
    for y in (0..size).rev() {
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;
            out.push(rgba[idx + 2]); // B
            out.push(rgba[idx + 1]); // G
            out.push(rgba[idx]); // R
            out.push(rgba[idx + 3]); // A
        }
    }

    // Bottom-up 1-bit AND mask (1 = transparent, 0 = opaque).
    let mut row = vec![0u8; and_stride as usize];
    for y in (0..size).rev() {
        row.fill(0);
        for x in 0..size {
            let idx = ((y * size + x) * 4) as usize;
            if rgba[idx + 3] == 0 {
                row[(x / 8) as usize] |= 0x80 >> (x % 8);
            }
        }
        out.extend_from_slice(&row);
    }
    out
}

/// Encodes a multi-size Windows `.ico` (16, 32, 48 as 32-bit DIB and 256 as PNG).
#[cfg(any(windows, test))]
fn encode_ico(rgba: &[u8], width: u32, height: u32) -> Result<Vec<u8>, String> {
    let mut frames: Vec<(u32, Vec<u8>)> = Vec::with_capacity(4);
    for size in [16u32, 32, 48] {
        let scaled = resize_rgba(rgba, width, height, size, size);
        frames.push((size, encode_ico_dib(&scaled, size)));
    }
    let scaled_256 = resize_rgba(rgba, width, height, 256, 256);
    frames.push((256, encode_png(&scaled_256, 256, 256)?));

    let count = frames.len() as u16;
    let header_len = 6 + frames.len() * 16;
    let total_len = header_len + frames.iter().map(|(_, d)| d.len()).sum::<usize>();
    let mut out = Vec::with_capacity(total_len);

    // ICONDIR (6 bytes)
    out.extend_from_slice(&0u16.to_le_bytes()); // idReserved
    out.extend_from_slice(&1u16.to_le_bytes()); // idType (1 = ICO)
    out.extend_from_slice(&count.to_le_bytes()); // idCount

    let mut offset = header_len as u32;
    for (size, data) in &frames {
        let dim = if *size >= 256 { 0u8 } else { *size as u8 };
        out.push(dim); // bWidth
        out.push(dim); // bHeight
        out.push(0); // bColorCount
        out.push(0); // bReserved
        out.extend_from_slice(&1u16.to_le_bytes()); // wPlanes
        out.extend_from_slice(&32u16.to_le_bytes()); // wBitCount
        out.extend_from_slice(&(data.len() as u32).to_le_bytes()); // dwBytesInRes
        out.extend_from_slice(&offset.to_le_bytes()); // dwImageOffset
        offset += data.len() as u32;
    }

    for (_, data) in frames {
        out.extend_from_slice(&data);
    }
    Ok(out)
}

#[cfg(any(windows, test))]
fn normalize_win_path(path: &str) -> String {
    let trimmed = path.strip_prefix(r"\\?\").unwrap_or(path);
    trimmed.replace('/', "\\").to_ascii_lowercase()
}

#[cfg(any(windows, test))]
fn is_managed_windows_icon(icon_location: &str, icons_dir: &Path) -> bool {
    let norm_icon = normalize_win_path(icon_location);
    let mut norm_dir = normalize_win_path(&icons_dir.to_string_lossy());
    if !norm_dir.ends_with('\\') {
        norm_dir.push('\\');
    }
    let Some(file_name) = norm_icon.strip_prefix(&norm_dir) else {
        return false;
    };
    !file_name.contains('\\')
        && file_name.starts_with(WIN_ICON_PREFIX)
        && file_name.ends_with(".ico")
}

#[cfg(any(windows, test))]
fn should_update_shortcut_icon(
    current_icon: &str,
    exe_path: &Path,
    icons_dir: &Path,
    is_default: bool,
) -> bool {
    if is_default {
        is_managed_windows_icon(current_icon, icons_dir)
    } else {
        current_icon.is_empty()
            || normalize_win_path(current_icon) == normalize_win_path(&exe_path.to_string_lossy())
            || is_managed_windows_icon(current_icon, icons_dir)
    }
}

#[cfg(any(windows, test))]
fn write_windows_ico(
    icons_dir: &Path,
    hash: &str,
    rgba: &[u8],
    width: u32,
    height: u32,
) -> Result<PathBuf, String> {
    let short = &hash[..hash.len().min(12)];
    let path = icons_dir.join(format!("{WIN_ICON_PREFIX}{short}.ico"));
    if !path.is_file() {
        let ico = encode_ico(rgba, width, height)?;
        write_atomic(&path, &ico).map_err(|e| e.to_string())?;
    }
    Ok(path)
}

#[cfg(any(windows, test))]
fn cleanup_stale_windows_icos(icons_dir: &Path, keep: Option<&Path>) {
    let Ok(entries) = std::fs::read_dir(icons_dir) else {
        return;
    };
    for entry in entries.flatten() {
        let path = entry.path();
        if keep.is_some_and(|k| k == path) {
            continue;
        }
        let managed = path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with(WIN_ICON_PREFIX) && n.ends_with(".ico"));
        if managed {
            let _ = std::fs::remove_file(&path);
        }
    }
}

#[cfg(windows)]
fn persist_windows_icon(
    config_dir: &Path,
    is_default: bool,
    source_png: &[u8],
    rgba: &[u8],
    width: u32,
    height: u32,
) {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;
    use windows::Win32::System::Com::{
        CoCreateInstance, CoInitializeEx, CoTaskMemFree, CoUninitialize, IPersistFile,
        CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, STGM,
    };
    use windows::Win32::UI::Shell::{
        FOLDERID_Desktop, FOLDERID_Programs, FOLDERID_RoamingAppData, IShellLinkW, SHChangeNotify,
        SHGetKnownFolderPath, ShellLink, KNOWN_FOLDER_FLAG, SHCNE_UPDATEITEM, SHCNF_FLUSH,
        SHCNF_PATHW,
    };
    use windows_core::{Interface, PCWSTR};

    struct ComGuard(bool);
    impl Drop for ComGuard {
        fn drop(&mut self) {
            if self.0 {
                unsafe { CoUninitialize() };
            }
        }
    }

    fn to_wide(s: &OsStr) -> Vec<u16> {
        s.encode_wide().chain(std::iter::once(0)).collect()
    }

    fn from_wide_buf(buf: &[u16]) -> String {
        let len = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        String::from_utf16_lossy(&buf[..len])
    }

    fn known_folder(id: &windows_core::GUID) -> Option<PathBuf> {
        unsafe {
            let ptr = SHGetKnownFolderPath(id, KNOWN_FOLDER_FLAG(0), None).ok()?;
            let text = ptr.to_string().ok();
            CoTaskMemFree(Some(ptr.0 as _));
            text.map(PathBuf::from)
        }
    }

    let Ok(exe_path) = std::env::current_exe() else {
        return;
    };
    let exe_norm = normalize_win_path(&exe_path.to_string_lossy());
    let icons_dir = config_dir.join(WIN_ICONS_DIR);
    let ico_path = if is_default {
        None
    } else {
        let hash = sha256_hex(source_png);
        match write_windows_ico(&icons_dir, &hash, rgba, width, height) {
            Ok(p) => Some(p),
            Err(_) => return,
        }
    };

    let com_hr = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
    let _com = ComGuard(com_hr.is_ok());

    let mut shortcuts = Vec::new();
    if let Some(programs) = known_folder(&FOLDERID_Programs) {
        shortcuts.push(programs.join("Writan.lnk"));
        shortcuts.push(programs.join("Writan").join("Writan.lnk"));
    }
    if let Some(desktop) = known_folder(&FOLDERID_Desktop) {
        shortcuts.push(desktop.join("Writan.lnk"));
    }
    if let Some(roaming) = known_folder(&FOLDERID_RoamingAppData) {
        let taskbar = roaming.join(r"Microsoft\Internet Explorer\Quick Launch\User Pinned\TaskBar");
        if let Ok(entries) = std::fs::read_dir(&taskbar) {
            for entry in entries.flatten() {
                let path = entry.path();
                if path
                    .extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("lnk"))
                {
                    shortcuts.push(path);
                }
            }
        }
    }

    let target_icon = ico_path.as_deref().unwrap_or(&exe_path);
    let target_icon_norm = normalize_win_path(&target_icon.to_string_lossy());
    let target_icon_wide = to_wide(target_icon.as_os_str());

    for lnk_path in shortcuts {
        if !lnk_path.is_file() {
            continue;
        }
        let lnk_wide = to_wide(lnk_path.as_os_str());
        unsafe {
            let Ok(link): windows_core::Result<IShellLinkW> =
                CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)
            else {
                continue;
            };
            let Ok(persist): windows_core::Result<IPersistFile> = link.cast() else {
                continue;
            };
            // STGM_READWRITE = 0x00000002
            if persist.Load(PCWSTR(lnk_wide.as_ptr()), STGM(2)).is_err() {
                continue;
            }
            let mut target_buf = [0u16; 1024];
            if link
                .GetPath(&mut target_buf, std::ptr::null_mut(), 0)
                .is_err()
            {
                continue;
            }
            if normalize_win_path(&from_wide_buf(&target_buf)) != exe_norm {
                continue;
            }

            let mut icon_buf = [0u16; 1024];
            let mut icon_index = 0i32;
            let current_icon = if link.GetIconLocation(&mut icon_buf, &mut icon_index).is_ok() {
                from_wide_buf(&icon_buf)
            } else {
                String::new()
            };

            if !should_update_shortcut_icon(&current_icon, &exe_path, &icons_dir, is_default) {
                continue;
            }
            if normalize_win_path(&current_icon) == target_icon_norm && icon_index == 0 {
                continue;
            }

            if link
                .SetIconLocation(PCWSTR(target_icon_wide.as_ptr()), 0)
                .is_ok()
                && persist.Save(PCWSTR(lnk_wide.as_ptr()), true).is_ok()
            {
                // Flush: Explorer has read the new icon before the taskbar is asked to.
                SHChangeNotify(
                    SHCNE_UPDATEITEM,
                    SHCNF_PATHW | SHCNF_FLUSH,
                    Some(lnk_wide.as_ptr() as *const core::ffi::c_void),
                    None,
                );
            }
        }
    }

    cleanup_stale_windows_icos(&icons_dir, ico_path.as_deref());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn temp_dir(label: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!(
            "writan-icon-{label}-{}-{:?}",
            std::process::id(),
            std::thread::current().id()
        ));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn mac_bundle_detection_and_plan() {
        let root = temp_dir("mac");
        let dev_dir = root.join("debug");
        std::fs::create_dir_all(&dev_dir).unwrap();
        assert!(!is_app_bundle(&dev_dir));

        let app_dir = root.join("Writan.app");
        std::fs::create_dir_all(app_dir.join("Contents")).unwrap();
        assert!(!is_app_bundle(&app_dir));
        std::fs::write(app_dir.join("Contents/Info.plist"), "<plist/>").unwrap();
        assert!(is_app_bundle(&app_dir));

        let bundle_str = app_dir.to_string_lossy().into_owned();

        // Default with no prior state leaves any user-assigned Finder icon alone.
        assert_eq!(
            plan_mac_bundle(None, &app_dir, true, "h1"),
            MacBundleAction::LeaveAlone
        );

        // First custom icon writes to the bundle.
        assert_eq!(
            plan_mac_bundle(None, &app_dir, false, "h1"),
            MacBundleAction::Set { clear_first: false }
        );

        let state = MacBundleState {
            bundle: bundle_str.clone(),
            hash: "h1".into(),
        };

        // After an app update removes Icon\r, Writan re-applies the saved icon.
        assert_eq!(
            plan_mac_bundle(Some(&state), &app_dir, false, "h1"),
            MacBundleAction::Set { clear_first: false }
        );

        // Once Icon\r is on disk with the same hash, startup skips disk writes.
        std::fs::write(app_dir.join(MAC_ICON_FILE), b"icon").unwrap();
        assert_eq!(
            plan_mac_bundle(Some(&state), &app_dir, false, "h1"),
            MacBundleAction::Skip
        );

        // Switching to a different icon clears the previous custom icon first.
        assert_eq!(
            plan_mac_bundle(Some(&state), &app_dir, false, "h2"),
            MacBundleAction::Set { clear_first: true }
        );

        // Reverting to Default clears the icon Writan wrote on this bundle.
        assert_eq!(
            plan_mac_bundle(Some(&state), &app_dir, true, "h0"),
            MacBundleAction::Clear
        );

        // State for a different bundle path does not clear this bundle.
        let other = MacBundleState {
            bundle: "/Other/Writan.app".into(),
            hash: "h1".into(),
        };
        assert_eq!(
            plan_mac_bundle(Some(&other), &app_dir, true, "h0"),
            MacBundleAction::LeaveAlone
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn finds_the_app_in_the_dock_preferences() {
        let prefs = r#"<dict>
	<key>persistent-apps</key>
	<array><dict><key>tile-data</key><dict>
		<key>bundle-identifier</key>
		<string>com.eliroizman.workspace</string>
	</dict></dict></array>
</dict>"#;
        assert!(dock_shows(prefs, "com.eliroizman.workspace"));
        // Another app whose ID starts the same isn't Writan.
        assert!(!dock_shows(prefs, "com.eliroizman"));
        assert!(!dock_shows(prefs, "com.apple.Safari"));
        assert!(!dock_shows(prefs, ""));
    }

    #[test]
    fn downscales_and_encodes_valid_windows_ico() {
        let blue = png("blue").unwrap();
        let img = tauri::image::Image::from_bytes(blue).unwrap();
        assert_eq!((img.width(), img.height()), (512, 512));

        let ico = encode_ico(img.rgba(), img.width(), img.height()).unwrap();
        assert_eq!(&ico[0..6], &[0, 0, 1, 0, 4, 0]);

        let expected = [(16u8, false), (32u8, false), (48u8, false), (0u8, true)];
        let mut prev_end = 6 + 4 * 16;
        for (i, (dim, is_png)) in expected.into_iter().enumerate() {
            let entry = &ico[6 + i * 16..6 + (i + 1) * 16];
            assert_eq!(entry[0], dim);
            assert_eq!(entry[1], dim);
            let len = u32::from_le_bytes(entry[8..12].try_into().unwrap()) as usize;
            let off = u32::from_le_bytes(entry[12..16].try_into().unwrap()) as usize;
            assert_eq!(off, prev_end);
            prev_end = off + len;
            let frame = &ico[off..off + len];
            if is_png {
                assert!(frame.starts_with(b"\x89PNG\r\n\x1a\n"));
                let decoded = tauri::image::Image::from_bytes(frame).unwrap();
                assert_eq!((decoded.width(), decoded.height()), (256, 256));
            } else {
                let bi_size = u32::from_le_bytes(frame[0..4].try_into().unwrap());
                let bi_w = i32::from_le_bytes(frame[4..8].try_into().unwrap());
                let bi_h = i32::from_le_bytes(frame[8..12].try_into().unwrap());
                assert_eq!(bi_size, 40);
                assert_eq!(bi_w, dim as i32);
                assert_eq!(bi_h, (dim as i32) * 2);
            }
        }
        assert_eq!(prev_end, ico.len());
    }

    #[test]
    fn linux_hicolor_sync_installs_updates_restores_and_respects_user_files() {
        let root = temp_dir("linux");
        let hicolor = root.join("hicolor");
        let record = root.join("config/app-icon.json");

        let blue = png("blue").unwrap();
        let blue_img = tauri::image::Image::from_bytes(blue).unwrap();
        let light = png("light").unwrap();
        let light_img = tauri::image::Image::from_bytes(light).unwrap();
        let dark = png("dark").unwrap();
        let dark_img = tauri::image::Image::from_bytes(dark).unwrap();

        // Place a user's own icon in one size slot before Writan ever runs.
        let user_slot = hicolor.join("32x32/apps/writan.png");
        write_atomic(&user_slot, b"user-custom").unwrap();

        // First install writes the remaining slots and leaves the user's file alone.
        assert!(sync_linux_hicolor(
            &hicolor,
            &record,
            false,
            blue,
            blue_img.rgba(),
            blue_img.width(),
            blue_img.height(),
        )
        .unwrap());
        assert_eq!(std::fs::read(&user_slot).unwrap(), b"user-custom");
        for &(rel, size) in &LINUX_HICOLOR_TARGETS[1..] {
            let bytes = std::fs::read(hicolor.join(rel)).unwrap();
            let decoded = tauri::image::Image::from_bytes(&bytes).unwrap();
            assert_eq!((decoded.width(), decoded.height()), (size, size));
        }

        // Repeating the same icon is a no-op.
        assert!(!sync_linux_hicolor(
            &hicolor,
            &record,
            false,
            blue,
            blue_img.rgba(),
            blue_img.width(),
            blue_img.height(),
        )
        .unwrap());

        // Switching to Light updates Writan's files and still preserves the user's file.
        assert!(sync_linux_hicolor(
            &hicolor,
            &record,
            false,
            light,
            light_img.rgba(),
            light_img.width(),
            light_img.height(),
        )
        .unwrap());
        assert_eq!(std::fs::read(&user_slot).unwrap(), b"user-custom");
        assert_eq!(
            std::fs::read(hicolor.join("512x512/apps/writan.png")).unwrap(),
            light
        );

        // Reverting to Default removes Writan's files and keeps the user's file.
        assert!(sync_linux_hicolor(
            &hicolor,
            &record,
            true,
            dark,
            dark_img.rgba(),
            dark_img.width(),
            dark_img.height(),
        )
        .unwrap());
        assert_eq!(std::fs::read(&user_slot).unwrap(), b"user-custom");
        for &(rel, _) in &LINUX_HICOLOR_TARGETS[1..] {
            assert!(!hicolor.join(rel).exists());
        }
        assert!(!record.exists());

        // Reverting again does nothing.
        assert!(!sync_linux_hicolor(
            &hicolor,
            &record,
            true,
            dark,
            dark_img.rgba(),
            dark_img.width(),
            dark_img.height(),
        )
        .unwrap());

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn windows_shortcut_ownership_and_cleanup() {
        let root = temp_dir("win");
        let icons_dir = root.join(WIN_ICONS_DIR);
        let exe = Path::new(r"C:\Users\Eli\AppData\Local\Writan\writan.exe");
        let managed = icons_dir.join("app-icon-abcdef012345.ico");
        let managed_str = managed.to_string_lossy().into_owned();

        assert!(is_managed_windows_icon(&managed_str, &icons_dir));
        assert!(!is_managed_windows_icon(r"C:\Icons\custom.ico", &icons_dir));

        // Non-default updates empty, default exe, and Writan-managed icons, not a user's custom icon.
        assert!(should_update_shortcut_icon("", exe, &icons_dir, false));
        assert!(should_update_shortcut_icon(
            r"c:\users\eli\appdata\local\writan\writan.exe",
            exe,
            &icons_dir,
            false
        ));
        assert!(should_update_shortcut_icon(
            &managed_str,
            exe,
            &icons_dir,
            false
        ));
        assert!(!should_update_shortcut_icon(
            r"C:\Icons\custom.ico",
            exe,
            &icons_dir,
            false
        ));

        // Default only restores shortcuts that point to Writan's managed icons.
        assert!(should_update_shortcut_icon(
            &managed_str,
            exe,
            &icons_dir,
            true
        ));
        assert!(!should_update_shortcut_icon("", exe, &icons_dir, true));
        assert!(!should_update_shortcut_icon(
            r"C:\Icons\custom.ico",
            exe,
            &icons_dir,
            true
        ));

        let blue = png("blue").unwrap();
        let img = tauri::image::Image::from_bytes(blue).unwrap();
        let first =
            write_windows_ico(&icons_dir, "111111111111aaaa", img.rgba(), 512, 512).unwrap();
        let second =
            write_windows_ico(&icons_dir, "222222222222bbbb", img.rgba(), 512, 512).unwrap();
        let unrelated = icons_dir.join("other.ico");
        write_atomic(&unrelated, b"keep").unwrap();

        cleanup_stale_windows_icos(&icons_dir, Some(&second));
        assert!(!first.exists());
        assert!(second.exists());
        assert!(unrelated.exists());

        cleanup_stale_windows_icos(&icons_dir, None);
        assert!(!second.exists());
        assert!(unrelated.exists());

        let _ = std::fs::remove_dir_all(&root);
    }
}
