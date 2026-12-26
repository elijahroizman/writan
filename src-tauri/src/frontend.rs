//! A changed frontend: Writan's interface rebuilt from its source by a person or their agent, and
//! loaded in place of the one built into the app. Any of the React, TypeScript and CSS can change;
//! the backend (this Rust app, its commands, the Office engines and the MCP server) stays as
//! installed, and the changed interface calls the same commands Writan's own does.
//!
//! The built folder is served through the app's own origin (`FrontendAssets`), so it keeps the
//! person's settings, recovered work and access. That access is everything Writan's interface can
//! do, so:
//!
//! - An agent's folder loads only after the person allows it in the app's own dialog. That stops an
//!   agent that only has Writan's MCP tools. An agent with a shell can already do what the person
//!   can, including writing `STATE_FILE`, so the dialog is a check that the person asked for it.
//! - A badge this file puts on every page from the folder says the interface is changed.
//! - The way back doesn't need the changed interface: View › Use Writan's Own Interface (macOS),
//!   Shift held while Writan starts, `writan --default-frontend`, and the badge.
//! - The folder has to say it was built for this version (`writan-frontend.json`). After an
//!   update Writan starts with its own interface and says why.
//! - A page from the folder that doesn't put anything in `#root` within `START_TIMEOUT` is
//!   replaced by Writan's own, and the folder is tried again when it changes.
//!
//! Agents keep each interface's source and build in its own folder in `dir`, beside Writan's other
//! data, and Writan takes theirs from nowhere else. A person can load a build from any folder.
//!
//! While the folder is in use Writan watches it and reloads when a build finishes, so an agent's
//! `vite build --watch` shows up live.

use std::borrow::Cow;
use std::fs;
use std::io::Read;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
#[cfg(target_os = "macos")]
use std::sync::OnceLock;
use std::sync::{mpsc, Arc, Mutex};
use std::time::{Duration, Instant};

use notify::{EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use serde::{Deserialize, Serialize};
use tauri::utils::assets::{AssetKey, AssetsIter, CspHash};
use tauri::{AppHandle, Assets, Emitter, Manager, Runtime};

/// The file a build of the frontend carries, naming the Writan version it was built from.
pub const MANIFEST: &str = "writan-frontend.json";
/// Starts Writan with its own interface.
pub const FLAG: &str = "--default-frontend";
/// Where the trusted folder is remembered, in the app's config folder.
const STATE_FILE: &str = "frontend.json";
/// How long a page from the folder has to show something.
const START_TIMEOUT: Duration = Duration::from_secs(20);
/// A build writes many files; Writan reloads once they have stopped changing for this long.
const SETTLE: Duration = Duration::from_millis(500);
/// The biggest file served from the folder. The Office engines are about 4 MB each.
const MAX_FILE_BYTES: u64 = 64 << 20;
/// Errors kept for agents, from the page in use.
const MAX_ERRORS: usize = 8;
const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Whether pages come from the folder. Checked on every asset, so it's an atomic.
static ON: AtomicBool = AtomicBool::new(false);
static STATE: Mutex<State> = Mutex::new(State::new());
/// Kit files always come from the app as installed, whatever interface is in use.
const KIT_PREFIX: &str = "frontend-kit/";

struct State {
    /// The folder the person trusted.
    folder: Option<PathBuf>,
    /// The folder failed to start, so Writan uses its own until the folder changes.
    retry: bool,
    /// Pages loaded since launch. The watchdog checks the one it was started for.
    load: u64,
    /// The page loaded last came from the folder.
    serving: bool,
    /// That page put something in `#root`.
    ready: bool,
    /// The last page that finished loading, by `load`.
    finished: u64,
    /// Why Writan isn't using the folder, or what went wrong, for the person and agents.
    note: Option<String>,
    errors: Vec<String>,
    /// Stops the folder's watcher when dropped.
    watching: Option<mpsc::Sender<()>>,
    /// Where `STATE_FILE` is, once known.
    file: Option<PathBuf>,
}

impl State {
    const fn new() -> State {
        State {
            folder: None,
            retry: false,
            load: 0,
            serving: false,
            ready: false,
            finished: 0,
            note: None,
            errors: Vec::new(),
            watching: None,
            file: None,
        }
    }
}

#[derive(Serialize, Deserialize, Default)]
struct Saved {
    folder: Option<String>,
    on: bool,
}

#[derive(Deserialize)]
struct Manifest {
    writan: String,
}

/// The interfaces folder: changed interfaces, each in a folder of its own.
/// Made here if it isn't there yet.
fn dir<R: Runtime>(app: &AppHandle<R>) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_data_dir()
        .map_err(|e| e.to_string())?
        .join("interfaces");
    let _ = fs::create_dir_all(&dir);
    Ok(dir)
}

/// Whether an agent's folder is inside the interfaces folder `dir`, wherever links lead.
fn check_kept_in(dir: &Path, folder: &Path) -> Result<(), String> {
    let inside = fs::canonicalize(dir)
        .and_then(|dir| Ok((fs::canonicalize(folder)?, dir)))
        .is_ok_and(|(folder, dir)| folder != dir && folder.starts_with(&dir));
    if inside {
        return Ok(());
    }
    Err(format!(
        "{} isn't in Writan's interfaces folder. Keep the interface in its own folder in {}.",
        folder.display(),
        dir.display()
    ))
}

fn state() -> std::sync::MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

fn save(s: &State) {
    let Some(file) = &s.file else { return };
    let saved = Saved {
        folder: s.folder.as_ref().map(|f| f.to_string_lossy().into_owned()),
        on: ON.load(Ordering::SeqCst),
    };
    if let Some(dir) = file.parent() {
        let _ = fs::create_dir_all(dir);
    }
    let _ = fs::write(file, serde_json::to_vec_pretty(&saved).unwrap_or_default());
}

/// The version a built folder says it's for, or why it can't be used.
pub fn check_folder(folder: &Path) -> Result<(), String> {
    if !folder.join("index.html").is_file() {
        return Err(format!(
            "{} has no index.html. Give the folder the build wrote, like dist-frontend.",
            folder.display()
        ));
    }
    let text = fs::read_to_string(folder.join(MANIFEST)).map_err(|_| {
        format!(
            "{} has no {MANIFEST}. Build it with npm run frontend.",
            folder.display()
        )
    })?;
    let manifest: Manifest =
        serde_json::from_str(&text).map_err(|_| format!("{MANIFEST} isn't valid."))?;
    if manifest.writan != VERSION {
        return Err(format!(
            "It was built for Writan {}, and this is Writan {VERSION}. Build it from the {VERSION} source.",
            manifest.writan
        ));
    }
    Ok(())
}

/// A file in the folder by its path in the page, if it's there. `folder` is the canonical path the
/// person trusted; nothing outside it is served, even if the folder is later replaced by a link.
fn read_in(folder: &Path, key: &str) -> Option<Vec<u8>> {
    let rel = Path::new(key.trim_start_matches('/'));
    if rel.components().any(|c| !matches!(c, Component::Normal(_))) {
        return None;
    }
    let path = folder.join(rel);
    let meta = fs::metadata(&path).ok()?;
    if !meta.is_file() || meta.len() > MAX_FILE_BYTES {
        return None;
    }
    // A link inside the folder that points out of it isn't served.
    let real = fs::canonicalize(&path).ok()?;
    if !real.starts_with(folder) {
        return None;
    }
    let mut bytes = Vec::with_capacity(meta.len() as usize);
    fs::File::open(&real)
        .ok()?
        .take(MAX_FILE_BYTES + 1)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
}

/// Serves the page from the trusted folder while it's in use, and from the app otherwise. A file
/// the folder doesn't have, like the open-source licenses, comes from the app.
pub struct FrontendAssets<R: Runtime> {
    embedded: Arc<dyn Assets<R>>,
}

/// The app's own files, for `frontend_source`, which has to tell a missing file from one the
/// asset resolver would answer with index.html.
struct Embedded<R: Runtime>(Arc<dyn Assets<R>>);

impl<R: Runtime> Assets<R> for FrontendAssets<R> {
    fn setup(&self, app: &tauri::App<R>) {
        app.manage(Embedded(self.embedded.clone()));
    }

    fn get(&self, key: &AssetKey) -> Option<Cow<'_, [u8]>> {
        if ON.load(Ordering::Relaxed)
            && !key.as_ref().trim_start_matches('/').starts_with(KIT_PREFIX)
        {
            let folder = state().folder.clone();
            // Every file checks the build again, so one rebuilt for another version never loads
            // between the watcher's looks, and Writan's own page never gets its scripts.
            let folder = folder.filter(|f| check_folder(f).is_ok());
            if let Some(bytes) = folder.and_then(|f| read_in(&f, key.as_ref())) {
                return Some(Cow::Owned(bytes));
            }
        }
        self.embedded.get(key)
    }

    fn iter(&self) -> Box<AssetsIter<'_>> {
        self.embedded.iter()
    }

    fn csp_hashes(&self, html_path: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> {
        self.embedded.csp_hashes(html_path)
    }
}

/// An asset provider with nothing in it, to take the app's own out of the context.
struct NoAssets;

impl<R: Runtime> Assets<R> for NoAssets {
    fn get(&self, _key: &AssetKey) -> Option<Cow<'_, [u8]>> {
        None
    }
    fn iter(&self) -> Box<AssetsIter<'_>> {
        Box::new(std::iter::empty())
    }
    fn csp_hashes(&self, _html_path: &AssetKey) -> Box<dyn Iterator<Item = CspHash<'_>> + '_> {
        Box::new(std::iter::empty())
    }
}

/// Puts `FrontendAssets` in front of the app's own files.
pub fn wrap_assets<R: Runtime>(context: &mut tauri::Context<R>) {
    let embedded = context.set_assets(Box::new(NoAssets));
    context.set_assets(Box::new(FrontendAssets {
        embedded: Arc::from(embedded),
    }));
}

/// Whether Shift is held now. Best effort: Wayland doesn't say before the window has focus.
fn shift_held() -> bool {
    #[cfg(target_os = "macos")]
    {
        use objc2_app_kit::{NSEvent, NSEventModifierFlags};
        NSEvent::modifierFlags_class().contains(NSEventModifierFlags::Shift)
    }
    #[cfg(windows)]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_SHIFT};
        // The high bit is set while the key is down.
        unsafe { GetAsyncKeyState(VK_SHIFT.0 as i32) < 0 }
    }
    #[cfg(target_os = "linux")]
    {
        gtk::gdk::Display::default()
            .and_then(|d| gtk::gdk::Keymap::for_display(&d))
            .is_some_and(|k| k.modifier_state() & gtk::gdk::ModifierType::SHIFT_MASK.bits() != 0)
    }
    #[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
    false
}

/// Reads what the person chose last time, before the window loads anything. `forced` is
/// `--default-frontend`.
pub fn start<R: Runtime>(app: &AppHandle<R>, forced: bool) {
    let Ok(dir) = app.path().app_config_dir() else {
        return;
    };
    let file = dir.join(STATE_FILE);
    let saved: Saved = fs::read(&file)
        .ok()
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    let mut s = state();
    s.file = Some(file);
    s.folder = saved.folder.map(PathBuf::from);
    let Some(folder) = s.folder.clone().filter(|_| saved.on) else {
        return;
    };
    if forced || shift_held() {
        s.note = Some(if forced {
            format!("Writan started with its own interface ({FLAG}).")
        } else {
            "Writan started with its own interface because Shift was held.".into()
        });
        save(&s);
        return;
    }
    match check_folder(&folder) {
        Ok(()) => {
            ON.store(true, Ordering::SeqCst);
            s.watching = Some(watch(app.clone(), folder));
            drop(s);
            // The menu was built before this, without the way back.
            rebuild_menu(app);
        }
        Err(why) => {
            let updated = fs::read_to_string(folder.join(MANIFEST))
                .ok()
                .and_then(|t| serde_json::from_str::<Manifest>(&t).ok())
                .is_some_and(|m| m.writan != VERSION);
            let note = if updated {
                format!("Writan updated to {VERSION}, so it's using its own interface again. Rebuild the changed one from the {VERSION} source to use it.")
            } else {
                format!("Writan is using its own interface. The changed one can't load: {why}")
            };
            s.note = Some(note.clone());
            save(&s);
            drop(s);
            tell(app, "Writan is using its own interface", &note);
        }
    }
}

/// A native message that doesn't wait.
fn tell<R: Runtime>(app: &AppHandle<R>, title: &str, text: &str) {
    use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
    app.dialog()
        .message(text)
        .title(title)
        .kind(MessageDialogKind::Info)
        .show(|_| {});
}

/// Called when the main window starts loading a page.
pub fn page_started<R: Runtime>(app: &AppHandle<R>) {
    let load = {
        let mut s = state();
        s.load += 1;
        s.serving = ON.load(Ordering::SeqCst);
        s.ready = false;
        if !s.serving {
            return;
        }
        s.errors.clear();
        s.load
    };
    let app = app.clone();
    let _ = std::thread::Builder::new()
        .name("frontend-watchdog".into())
        .spawn(move || {
            std::thread::sleep(START_TIMEOUT);
            let failed = {
                let mut s = state();
                if s.load != load || s.ready || !s.serving {
                    return;
                }
                ON.store(false, Ordering::SeqCst);
                s.retry = true;
                s.note = Some(format!("The changed interface didn't show anything within {} seconds, so Writan went back to its own. It tries the folder again when it changes.", START_TIMEOUT.as_secs()));
                save(&s);
                true
            };
            if failed {
                rebuild_menu(&app);
                reload(&app);
            }
        });
}

/// What every page from the folder gets once it has loaded: the badge, the check that it started,
/// and its errors for agents. Run by the webview, so it works whatever the folder's code is.
const PAGE_SCRIPT: &str = r#"(function () {
  if (window.__writanChangedInterface) return;
  window.__writanChangedInterface = true;
  var invoke = function (cmd, args) {
    var i = window.__TAURI_INTERNALS__ && window.__TAURI_INTERNALS__.invoke;
    return i ? i(cmd, args || {}).catch(function () {}) : Promise.resolve();
  };
  var report = function (message) { invoke('frontend_error', { message: String(message).slice(0, 500) }); };
  window.addEventListener('error', function (e) { report(e.message || e.error); });
  window.addEventListener('unhandledrejection', function (e) { report(e.reason && e.reason.message || e.reason); });
  var started = false;
  (function check() {
    var root = document.getElementById('root');
    if (root && root.childElementCount > 0) { started = true; invoke('frontend_ready'); return; }
    setTimeout(check, 250);
  })();
  var host = document.createElement('writan-changed-interface');
  host.style.cssText = 'position:fixed;left:8px;bottom:8px;z-index:2147483647;';
  var shadow = host.attachShadow({ mode: 'closed' });
  var button = document.createElement('button');
  button.type = 'button';
  button.textContent = 'Changed interface';
  button.title = 'Writan is using a changed interface. Click to go back to its own.';
  button.style.cssText = 'all:initial;font:500 11px/1 -apple-system,BlinkMacSystemFont,"Segoe UI",system-ui,sans-serif;color:#fff;background:rgba(20,20,22,.82);border:1px solid rgba(255,255,255,.18);border-radius:999px;padding:5px 9px;cursor:default;';
  button.addEventListener('click', function () { invoke('frontend_offer_default'); });
  shadow.appendChild(button);
  document.documentElement.appendChild(host);
})();"#;

/// Called when the main window has loaded a page.
pub fn page_finished<R: Runtime>(webview: &tauri::Webview<R>) {
    let mut s = state();
    s.finished = s.load;
    let serving = s.serving;
    drop(s);
    if serving {
        let _ = webview.eval(PAGE_SCRIPT);
    }
}

/// Asks the page to reload, so it can keep unsaved work first. A page that doesn't within a few
/// seconds is replaced by the app's start page, wherever it went.
fn reload<R: Runtime>(app: &AppHandle<R>) {
    let load = state().load;
    let _ = app.emit("frontend-reload", ());
    let app = app.clone();
    let _ = std::thread::Builder::new()
        .name("frontend-reload".into())
        .spawn(move || {
            std::thread::sleep(Duration::from_secs(5));
            let Some(window) = app.get_webview_window("main") else {
                return;
            };
            let Ok(home) = tauri::Url::parse(if cfg!(windows) {
                "http://tauri.localhost/"
            } else {
                "tauri://localhost/"
            }) else {
                return;
            };
            // Done only once a later page has finished loading at Writan's own start page.
            let at_home = window.url().is_ok_and(|u| {
                u.origin() == home.origin() && matches!(u.path(), "/" | "/index.html")
            });
            if state().finished > load && at_home {
                return;
            }
            let _ = window.navigate(home);
        });
}

/// Watches the folder and reloads when it changes, until the sender is dropped.
fn watch<R: Runtime>(app: AppHandle<R>, folder: PathBuf) -> mpsc::Sender<()> {
    let (stop_tx, stop_rx) = mpsc::channel::<()>();
    let _ = std::thread::Builder::new()
        .name("frontend-watch".into())
        .spawn(move || {
            let (tx, rx) = mpsc::channel();
            let watcher = notify::recommended_watcher(move |res: notify::Result<notify::Event>| {
                if let Ok(event) = res {
                    if !matches!(event.kind, EventKind::Access(_)) {
                        let _ = tx.send(());
                    }
                }
            })
            .and_then(|mut w: RecommendedWatcher| {
                w.watch(&folder, RecursiveMode::Recursive)?;
                Ok(w)
            });
            let Ok(_watcher) = watcher else { return };
            loop {
                // Stops once `stop_tx` is dropped or sends.
                match stop_rx.try_recv() {
                    Err(mpsc::TryRecvError::Empty) => {}
                    _ => return,
                }
                match rx.recv_timeout(Duration::from_millis(500)) {
                    Ok(()) => {}
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => return,
                }
                // Wait for the build to stop writing.
                let mut last = Instant::now();
                while last.elapsed() < SETTLE {
                    if rx.recv_timeout(SETTLE).is_ok() {
                        last = Instant::now();
                    }
                }
                if !matches!(stop_rx.try_recv(), Err(mpsc::TryRecvError::Empty)) {
                    return;
                }
                let ok = check_folder(&folder);
                let mut s = state();
                match ok {
                    Ok(()) => {
                        if s.retry {
                            s.retry = false;
                            ON.store(true, Ordering::SeqCst);
                            s.note = None;
                            save(&s);
                            rebuild_menu(&app);
                        }
                        if !ON.load(Ordering::SeqCst) {
                            continue;
                        }
                    }
                    Err(why) => {
                        s.note = Some(format!(
                            "The folder changed, but Writan can't load it: {why}"
                        ));
                        // Nothing loads from a build that fails the check. Writan uses its own
                        // until the folder passes again.
                        if !ON.swap(false, Ordering::SeqCst) {
                            continue;
                        }
                        s.retry = true;
                        save(&s);
                        drop(s);
                        rebuild_menu(&app);
                        reload(&app);
                        continue;
                    }
                }
                drop(s);
                reload(&app);
            }
        });
    stop_tx
}

/// Writan's own interface from now on. Returns whether a changed one was in use.
fn use_own<R: Runtime>(app: &AppHandle<R>, note: Option<String>) -> bool {
    let mut s = state();
    let was = ON.swap(false, Ordering::SeqCst) || s.retry;
    s.retry = false;
    s.watching = None;
    s.note = note;
    s.errors.clear();
    save(&s);
    drop(s);
    if was {
        rebuild_menu(app);
    }
    was
}

/// The way back from the native menu, the badge and a second `writan --default-frontend`.
pub fn back_to_own<R: Runtime>(app: &AppHandle<R>) {
    if use_own(app, None) {
        reload(app);
    }
}

/// Whether a changed interface is in use, for the native menu.
#[cfg(target_os = "macos")]
pub fn in_use() -> bool {
    ON.load(Ordering::SeqCst)
}

#[cfg(target_os = "macos")]
static MENU_SHORTCUTS: OnceLock<Mutex<std::collections::HashMap<String, String>>> = OnceLock::new();

/// The shortcuts the menu was last built with, so it can be built again with or without the item
/// that goes back to Writan's own interface.
#[cfg(target_os = "macos")]
pub fn remember_shortcuts(keys: &std::collections::HashMap<String, String>) {
    *MENU_SHORTCUTS
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner()) = keys.clone();
}

fn rebuild_menu<R: Runtime>(app: &AppHandle<R>) {
    #[cfg(target_os = "macos")]
    {
        let keys = MENU_SHORTCUTS
            .get_or_init(Default::default)
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .clone();
        let app2 = app.clone();
        let _ = app.run_on_main_thread(move || {
            let _ = crate::menu::set_menu_shortcuts(app2, keys);
        });
    }
    #[cfg(not(target_os = "macos"))]
    let _ = app;
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    version: &'static str,
    /// The commit this app was built from, when known, so agents fetch the same source.
    commit: Option<String>,
    /// The page in use came from the folder.
    in_use: bool,
    /// The trusted folder, in use or not.
    folder: Option<String>,
    /// The interfaces folder.
    interfaces_dir: String,
    /// Writan uses its own until the folder changes, because it didn't start.
    waiting: bool,
    note: Option<String>,
    errors: Vec<String>,
}

#[tauri::command]
pub fn frontend_status<R: Runtime>(app: AppHandle<R>) -> Result<Status, String> {
    let commit = kit(&app).map(|(_, k)| k.commit).filter(|c| !c.is_empty());
    let interfaces_dir = dir(&app)?.to_string_lossy().into_owned();
    let s = state();
    Ok(Status {
        version: VERSION,
        commit,
        in_use: s.serving && ON.load(Ordering::SeqCst),
        folder: s.folder.as_ref().map(|f| f.to_string_lossy().into_owned()),
        interfaces_dir,
        waiting: s.retry,
        note: s.note.clone(),
        errors: s.errors.clone(),
    })
}

/// The full path of a build Writan can use, or why it can't.
async fn usable(folder: &str) -> Result<PathBuf, String> {
    let path = PathBuf::from(folder);
    if !path.is_absolute() {
        return Err("Give the folder's full path.".into());
    }
    let path = fs::canonicalize(&path).map_err(|_| format!("There's no folder {folder}."))?;
    let check = path.clone();
    tauri::async_runtime::spawn_blocking(move || check_folder(&check))
        .await
        .map_err(|e| e.to_string())??;
    Ok(path)
}

/// Checks an agent's build before the page asks the person about it.
#[tauri::command]
pub async fn frontend_check<R: Runtime>(app: AppHandle<R>, folder: String) -> Result<(), String> {
    let path = usable(&folder).await?;
    check_kept_in(&dir(&app)?, &path)
}

/// Uses a built folder. The page asks the person first when an agent asked for it
/// (`collab/agents/frontend.ts`). The page reloads after.
#[tauri::command]
pub async fn frontend_use<R: Runtime>(app: AppHandle<R>, folder: String) -> Result<(), String> {
    let path = usable(&folder).await?;
    let mut s = state();
    s.folder = Some(path.clone());
    s.retry = false;
    s.note = None;
    s.errors.clear();
    ON.store(true, Ordering::SeqCst);
    s.watching = Some(watch(app.clone(), path));
    save(&s);
    drop(s);
    rebuild_menu(&app);
    Ok(())
}

/// Writan's own interface. The page reloads after.
#[tauri::command]
pub fn frontend_default<R: Runtime>(app: AppHandle<R>) {
    use_own(&app, None);
}

/// The badge's click: asks before going back.
#[tauri::command]
pub async fn frontend_offer_default<R: Runtime>(
    app: AppHandle<R>,
    window: tauri::WebviewWindow<R>,
) {
    let yes = {
        let app = app.clone();
        tauri::async_runtime::spawn_blocking(move || {
            use tauri_plugin_dialog::{DialogExt, MessageDialogButtons};
            app.dialog()
                .message("Writan is using a changed interface. Go back to Writan's own? You can load the changed one again in Settings › Appearance.")
                .title("Use Writan's own interface?")
                .parent(&window)
                .buttons(MessageDialogButtons::OkCancelCustom(
                    "Use Writan's Own".into(),
                    "Cancel".into(),
                ))
                .blocking_show()
        })
        .await
        .unwrap_or(false)
    };
    if yes {
        back_to_own(&app);
    }
}

#[tauri::command]
pub fn frontend_ready() {
    let mut s = state();
    if s.serving {
        s.ready = true;
    }
}

#[tauri::command]
pub fn frontend_error(message: String) {
    let mut s = state();
    if s.serving && s.errors.len() < MAX_ERRORS {
        s.errors.push(message.chars().take(500).collect());
    }
}

/// `frontend-kit/manifest.json`: the commit the app was built from, and what `frontend_source`
/// writes, each file's path in the source checkout and the app file it comes from.
#[derive(Deserialize)]
struct Kit {
    commit: String,
    files: Vec<KitFile>,
}

#[derive(Deserialize)]
struct KitFile {
    to: String,
    from: String,
}

fn kit<R: Runtime>(app: &AppHandle<R>) -> Option<(Arc<dyn Assets<R>>, Kit)> {
    let embedded = app.try_state::<Embedded<R>>()?.0.clone();
    let manifest = embedded.get(&AssetKey::from(
        format!("{KIT_PREFIX}manifest.json").as_str(),
    ))?;
    let kit = serde_json::from_slice(&manifest).ok()?;
    Some((embedded, kit))
}

/// Puts the installed app's Office engines into a checkout of Writan's source, so the frontend
/// builds without Rust. The checkout has to be this version's.
#[tauri::command]
pub async fn frontend_source<R: Runtime>(app: AppHandle<R>, folder: String) -> Result<u32, String> {
    let root = PathBuf::from(&folder);
    if !root.is_absolute() {
        return Err("Give the folder's full path.".into());
    }
    // Rebuilt from its parts, so a trailing / or /. can't make the link check look through a link.
    if root
        .components()
        .any(|c| matches!(c, Component::CurDir | Component::ParentDir))
    {
        return Err("Give the folder's full path, without . or ..".into());
    }
    let root: PathBuf = root.components().collect();
    if fs::symlink_metadata(&root).is_ok_and(|m| m.file_type().is_symlink()) {
        return Err(format!("{folder} is a link. Give the checkout's own path."));
    }
    check_kept_in(&dir(&app)?, &root)?;
    let package = fs::read_to_string(root.join("package.json"))
        .map_err(|_| format!("{folder} has no package.json. Clone Writan's source there first."))?;
    let package: serde_json::Value =
        serde_json::from_str(&package).map_err(|_| "package.json isn't valid.".to_string())?;
    if package["name"] != "writan" {
        return Err(format!("{folder} isn't Writan's source."));
    }
    let source_version = package["version"].as_str().unwrap_or("?").to_owned();
    if source_version != VERSION && !VERSION.contains("-nightly.") {
        return Err(format!(
            "That's the source of Writan {source_version}, and this is Writan {VERSION}. Check out v{VERSION}."
        ));
    }
    let (embedded, kit) = kit(&app).ok_or("This build of Writan has no engines to share.")?;
    // A nightly's package.json has the version it followed; its commit says which source it is.
    if source_version != VERSION {
        let head = std::process::Command::new("git")
            .arg("-C")
            .arg(&root)
            .args(["rev-parse", "HEAD"])
            .output()
            .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
            .unwrap_or_default();
        if kit.commit.is_empty() || head != kit.commit {
            return Err(format!(
                "{folder} isn't at commit {}, which this Writan was built from. Check it out first.",
                kit.commit
            ));
        }
    }
    // Writes go only to real folders inside the checkout, never through a link.
    let linked = |path: &Path| {
        path.ancestors()
            .take_while(|p| *p != root.as_path())
            .any(|p| fs::symlink_metadata(p).is_ok_and(|m| m.file_type().is_symlink()))
    };
    let get = |path: &str| embedded.get(&AssetKey::from(path)).map(Cow::into_owned);
    let files: Vec<&KitFile> = kit
        .files
        .iter()
        .filter(|f| {
            Path::new(&f.to)
                .components()
                .all(|c| matches!(c, Component::Normal(_)))
        })
        .collect();
    let targets = files
        .iter()
        .map(|f| root.join(&f.to))
        .chain(std::iter::once(root.join("package.json")));
    if let Some(target) = targets.into_iter().find(|t| linked(t)) {
        return Err(format!(
            "{} goes through a link. Use a plain checkout.",
            target.display()
        ));
    }
    let mut written = 0;
    for file in files {
        let asset = get(&file.from)
            .ok_or_else(|| format!("{} is missing from this build of Writan.", file.from))?;
        let target = root.join(&file.to);
        if let Some(dir) = target.parent() {
            fs::create_dir_all(dir).map_err(|e| e.to_string())?;
        }
        fs::write(&target, &asset).map_err(|e| format!("{}: {e}", target.display()))?;
        written += 1;
    }
    // A nightly's version is set when it's built, after the commit: the build has to say it too.
    if source_version != VERSION {
        let text = fs::read_to_string(root.join("package.json")).map_err(|e| e.to_string())?;
        let text = text.replacen(
            &format!("\"version\": \"{source_version}\""),
            &format!("\"version\": \"{VERSION}\""),
            1,
        );
        let stamped =
            serde_json::from_str::<serde_json::Value>(&text).is_ok_and(|p| p["version"] == VERSION);
        if !stamped {
            return Err("Couldn't set the version in package.json. Set it to the installed version by hand.".into());
        }
        fs::write(root.join("package.json"), text).map_err(|e| e.to_string())?;
    }
    Ok(written)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agents_interfaces_stay_in_the_interfaces_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let dir = tmp.path().join("interfaces");
        let build = dir.join("sidebar/dist-frontend");
        fs::create_dir_all(&build).unwrap();
        let outside = tmp.path().join("interfaces-elsewhere");
        fs::create_dir_all(&outside).unwrap();
        assert!(check_kept_in(&dir, &build).is_ok());
        assert!(check_kept_in(&dir, &dir).is_err());
        assert!(check_kept_in(&dir, &outside).is_err());
        assert!(check_kept_in(&dir, &dir.join("../interfaces-elsewhere")).is_err());
        assert!(check_kept_in(&dir, &dir.join("missing")).is_err());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&outside, dir.join("link")).unwrap();
            assert!(check_kept_in(&dir, &dir.join("link")).is_err());
        }
    }

    #[test]
    fn serves_only_files_in_the_folder() {
        let dir = tempfile::tempdir().unwrap();
        let d = dir.path();
        let folder = d.join("dist");
        fs::create_dir_all(folder.join("assets")).unwrap();
        let folder = fs::canonicalize(folder).unwrap();
        fs::write(folder.join("assets/a.js"), "a").unwrap();
        fs::write(d.join("secret.txt"), "s").unwrap();
        assert_eq!(read_in(&folder, "/assets/a.js").as_deref(), Some(&b"a"[..]));
        assert_eq!(read_in(&folder, "assets/a.js").as_deref(), Some(&b"a"[..]));
        assert!(read_in(&folder, "/../secret.txt").is_none());
        assert!(read_in(&folder, "/assets/../../secret.txt").is_none());
        assert!(read_in(&folder, "/assets").is_none());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(d.join("secret.txt"), folder.join("link.txt")).unwrap();
            assert!(read_in(&folder, "/link.txt").is_none());
        }
    }
}
