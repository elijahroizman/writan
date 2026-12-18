// Probes and verification runs must never write to the installed profile.
use super::{Context, File, PathBuf, Window, Workspace, document, file};
use anyhow::{Result, ensure};
use std::{collections::BTreeMap, io::Write, path::Path};
use writan_history as history;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Preferences {
    #[serde(default)]
    pub recent: Vec<PathBuf>,
    #[serde(default = "both")]
    pub panels: [bool; 2],
    #[serde(default = "on")]
    pub history: bool,
    #[serde(default)]
    pub shortcuts: std::collections::BTreeMap<String, String>,
    /// Word's typewriter scrolling, remembered as on main.
    #[serde(default)]
    pub typewriter: bool,
    /// Focus mode dims all but the caret's paragraph. On by default, as on main.
    #[serde(default = "on")]
    pub focus_dim: bool,
    /// The document inspector's block order and hidden blocks, as main's Settings.
    #[serde(default)]
    pub inspector: crate::ui::word_inspector::Blocks,
    /// Autosave after edits, as main's Settings: on, and the delay in seconds.
    #[serde(default = "on")]
    pub autosave: bool,
    #[serde(default = "three")]
    pub autosave_delay: u64,
    /// Documents show their real page colors in dark mode.
    #[serde(default)]
    pub real_pages: bool,
    /// Seconds a LaTeX document waits after typing stops before it compiles, as main's previewDelay.
    #[serde(default = "three")]
    pub preview_delay: u64,
    /// Light, dark or the system's, as main's themeMode.
    #[serde(default)]
    pub theme_mode: crate::theme::Mode,
    /// The theme used in each appearance, by id.
    #[serde(default = "writan_theme")]
    pub theme_light: String,
    #[serde(default = "writan_theme")]
    pub theme_dark: String,
    /// The user's own themes.
    #[serde(default)]
    pub custom_themes: Vec<crate::theme::ThemeDef>,
    /// Whether a theme was ever picked. Until one is, Writan on Omarchy uses Omarchy's.
    #[serde(default)]
    pub theme_picked: bool,
    /// PDFs keep their real pages in dark mode while other documents turn dark.
    #[serde(default)]
    pub pdf_real_pages: bool,
    /// When each recent file was last opened, in milliseconds since 1970.
    #[serde(default)]
    pub recent_opened: BTreeMap<PathBuf, i64>,
    /// Days a file stays in Home's Recent list after it was last opened, as main's recentDays.
    #[serde(default = "three_days")]
    pub recent_days: u32,
    /// Autosave per kind of document, by main's kind ids. A kind not listed autosaves.
    #[serde(default)]
    pub autosave_kinds: BTreeMap<String, bool>,
    /// The inspector's blocks for slides, sheets, PDFs and Markdown, by main's kind ids.
    #[serde(default)]
    pub sidebars: BTreeMap<String, crate::ui::word_inspector::Blocks>,
    /// The app icon: dark, blue or light.
    #[serde(default = "dark_icon")]
    pub app_icon: String,
    /// stable or nightly.
    #[serde(default = "stable")]
    pub update_channel: String,
    /// Whether anonymous usage data may be sent; None until asked.
    #[serde(default)]
    pub analytics: Option<bool>,
    /// The first-run setup was finished, here or in the Tauri app.
    #[serde(default)]
    pub setup_done: bool,
    /// The folder sidebar's folder, and whether it shows.
    #[serde(default)]
    pub folder: Option<PathBuf>,
    #[serde(default)]
    pub folder_visible: bool,
    /// The folder sidebar's open folders, and whether it lists every file.
    #[serde(default)]
    pub folder_expanded: Vec<PathBuf>,
    #[serde(default)]
    pub folder_show_all: bool,
    /// The languages scanned pages are read in, by Tesseract's codes. Empty: the first offered.
    #[serde(default)]
    pub ocr_languages: Vec<String>,
    /// Usage data: this install's random ID, the version that ran last, and the day app_active went.
    #[serde(default)]
    pub analytics_id: Option<String>,
    #[serde(default)]
    pub analytics_version: Option<String>,
    #[serde(default)]
    pub analytics_day: Option<String>,
    /// The name others see in shared documents, as main's collabName.
    #[serde(default)]
    pub collab_name: String,
    /// Settings › AI agents, as main's `workspace.ai`; made or carried over when first read.
    #[serde(default)]
    pub ai: Option<crate::sharing::agents::AiSettings>,
    /// The agent Ask at the caret starts, as main's askAgent.
    #[serde(default)]
    pub ask_agent: Option<String>,
    /// LaTeX is on; None until chosen here or in the Tauri app.
    #[serde(default)]
    pub latex: Option<bool>,
}
fn both() -> [bool; 2] {
    [true, true]
}
fn three_days() -> u32 {
    3
}
fn dark_icon() -> String {
    "dark".into()
}
fn stable() -> String {
    "stable".into()
}
fn writan_theme() -> String {
    crate::theme::DEFAULT_THEME_ID.into()
}
fn three() -> u64 {
    3
}
fn on() -> bool {
    true
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            recent: vec![],
            panels: [true, true],
            history: true,
            shortcuts: Default::default(),
            typewriter: false,
            focus_dim: true,
            inspector: Default::default(),
            autosave: true,
            autosave_delay: 3,
            real_pages: false,
            preview_delay: 3,
            theme_mode: Default::default(),
            theme_light: writan_theme(),
            theme_dark: writan_theme(),
            custom_themes: vec![],
            theme_picked: false,
            pdf_real_pages: false,
            recent_opened: BTreeMap::new(),
            recent_days: 3,
            autosave_kinds: BTreeMap::new(),
            sidebars: BTreeMap::new(),
            app_icon: dark_icon(),
            update_channel: stable(),
            analytics: None,
            setup_done: false,
            folder: None,
            folder_visible: false,
            folder_expanded: vec![],
            folder_show_all: false,
            ocr_languages: vec![],
            analytics_id: None,
            analytics_version: None,
            analytics_day: None,
            collab_name: String::new(),
            ai: None,
            ask_agent: None,
            latex: None,
        }
    }
}
pub fn profile() -> Option<PathBuf> {
    if let Some(dir) = std::env::var_os("WRITAN_GPUI_CHECK") {
        return Some(PathBuf::from(dir).join("profile"));
    }
    if let Some(path) = std::env::var_os("WRITAN_GPUI_PROBE") {
        return Path::new(&path).parent().map(|p| p.join("profile"));
    }
    dirs::data_dir().map(|p| p.join(writan_services::IDENTIFIER))
}
static DAMAGED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// Whether some settings couldn't be read and went back to their defaults.
pub fn settings_damaged() -> bool {
    DAMAGED.load(std::sync::atomic::Ordering::Relaxed)
}
pub fn history_dir() -> Option<PathBuf> {
    profile().map(|p| p.join("history"))
}
impl Preferences {
    pub fn read() -> Self {
        let Some(dir) = profile() else {
            return Self::default();
        };
        let path = dir.join("workspace.json");
        match std::fs::read(&path) {
            Ok(bytes) => {
                let (prefs, whole) = Self::parse(&bytes);
                if !whole {
                    // Kept for the user: the next write replaces workspace.json.
                    let _ = std::fs::copy(&path, dir.join("workspace.json.bad"));
                    DAMAGED.store(true, std::sync::atomic::Ordering::Relaxed);
                }
                prefs
            }
            // The first start after an update from the Tauri app takes its settings.
            Err(_) => match crate::migrate::import(&dir) {
                Some(prefs) => {
                    let _ = prefs.write();
                    prefs
                }
                None => Self::default(),
            },
        }
    }
    /// Reads settings. A value of the wrong type falls back to its default
    /// alone, not every setting with it. Answers whether all of it was read.
    fn parse(bytes: &[u8]) -> (Self, bool) {
        if let Ok(prefs) = serde_json::from_slice(bytes) {
            return (prefs, true);
        }
        let Ok(serde_json::Value::Object(fields)) = serde_json::from_slice(bytes) else {
            return (Self::default(), false);
        };
        let mut kept = serde_json::Map::new();
        for (key, value) in fields {
            let mut one = serde_json::Map::new();
            one.insert(key.clone(), value.clone());
            if serde_json::from_value::<Self>(serde_json::Value::Object(one)).is_ok() {
                kept.insert(key, value);
            }
        }
        let prefs = serde_json::from_value(serde_json::Value::Object(kept)).unwrap_or_default();
        (prefs, false)
    }
    pub fn write(&self) -> Result<()> {
        let dir = profile().ok_or_else(|| anyhow::anyhow!("No profile directory"))?;
        std::fs::create_dir_all(&dir)?;
        let mut f = tempfile::NamedTempFile::new_in(&dir)?;
        f.write_all(&serde_json::to_vec(self)?)?;
        // A crash after the rename must not leave an empty or partial file.
        f.as_file().sync_all()?;
        f.persist(dir.join("workspace.json"))?;
        Ok(())
    }
    pub fn remember(&mut self, path: PathBuf) {
        let now = time::OffsetDateTime::now_utc().unix_timestamp() * 1000;
        self.recent.retain(|p| p != &path);
        self.recent_opened.insert(path.clone(), now);
        self.recent.insert(0, path);
        // Main keeps 30.
        let gone: Vec<PathBuf> = self.recent.drain(30.min(self.recent.len())..).collect();
        for g in &gone {
            self.recent_opened.remove(g);
        }
        // Only a file that left the list takes its preview with it.
        if !gone.is_empty() {
            crate::previews::prune(&self.recent);
        }
    }
    /// One kind's inspector blocks: Word's are `inspector`, as before.
    pub fn blocks(&self, kind: &str) -> crate::ui::word_inspector::Blocks {
        match kind {
            "docx" => self.inspector.clone(),
            "csv" => self.sidebars.get("xlsx").cloned().unwrap_or_default(),
            k => self.sidebars.get(k).cloned().unwrap_or_default(),
        }
    }
    pub fn set_blocks(&mut self, kind: &str, blocks: crate::ui::word_inspector::Blocks) {
        match kind {
            "docx" => self.inspector = blocks,
            k => {
                let k = if k == "csv" { "xlsx" } else { k };
                if blocks == Default::default() {
                    self.sidebars.remove(k);
                } else {
                    self.sidebars.insert(k.to_owned(), blocks);
                }
            }
        }
    }
    pub fn versions(&self) -> Option<PathBuf> {
        if self.history { history_dir() } else { None }
    }
}

/// What a tab knows about its file on disk: the hash of the bytes it last
/// read or wrote there, and the size and modification time the file had then.
#[derive(Clone, Copy, Default)]
pub struct Known {
    pub hash: Option<blake3::Hash>,
    pub stamp: Option<Stamp>,
}
pub type Stamp = (u64, std::time::SystemTime);
pub fn stamp(path: &Path) -> Option<Stamp> {
    let meta = std::fs::metadata(path).ok()?;
    Some((meta.len(), meta.modified().ok()?))
}
/// A tab's `Known`, shared with its saves while they write on another
/// thread. Each save holds it from its check to its rename, so two saves of
/// one tab never race, and the second checks against the first's file.
#[derive(Clone, Default)]
pub struct Disk(std::sync::Arc<std::sync::Mutex<Known>>);
impl Disk {
    pub fn new(hash: Option<blake3::Hash>) -> Self {
        Self(std::sync::Arc::new(std::sync::Mutex::new(Known {
            hash,
            stamp: None,
        })))
    }
    fn lock(&self) -> std::sync::MutexGuard<'_, Known> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn hash(&self) -> Option<blake3::Hash> {
        self.lock().hash
    }
    pub fn set_hash(&self, hash: Option<blake3::Hash>) {
        *self.lock() = Known { hash, stamp: None }
    }
    pub fn set_stamp(&self, stamp: Option<Stamp>) {
        self.lock().stamp = stamp
    }
}
/// Where a save writes.
#[derive(Clone, Copy, PartialEq)]
pub enum Target {
    /// The tab's own file, which must be as the tab last saw it.
    Own,
    /// A file chosen in a save dialog, which may replace one.
    Chosen,
}
/// A save in place, ready to write. Run it on any thread.
pub struct PendingSave {
    pub id: crate::file::TabId,
    pub path: PathBuf,
    pub disk: Disk,
    pub bytes: Vec<u8>,
    pub versions: Option<PathBuf>,
    /// The tab's revision when the bytes were taken.
    pub revision: crate::recovery::Revision,
}
impl PendingSave {
    pub fn run(self) -> (crate::recovery::Revision, Result<Option<String>>) {
        let saved = save(
            &self.path,
            &self.disk,
            &self.bytes,
            self.versions.as_deref(),
            Target::Own,
        );
        (self.revision, saved)
    }
}

// Save failures keep the model dirty. A history error after a successful file
// write must not tell the editor its original bytes are still on disk.
pub fn save(
    path: &Path,
    disk: &Disk,
    bytes: &[u8],
    versions: Option<&Path>,
    target: Target,
) -> Result<Option<String>> {
    {
        let mut known = disk.lock();
        if target == Target::Chosen {
            document::write_chosen(path, bytes)?
        } else if known.hash.is_some() {
            if let Some(root) = versions {
                history::remember_original(root, path)
            }
            document::replace_known(path, &known, bytes)?
        } else {
            document::write_new(path, bytes)?
        }
        *known = Known {
            hash: Some(blake3::hash(bytes)),
            stamp: stamp(path),
        };
    }
    if let Some(root) = versions
        && let Err(e) = history::record(root, path, bytes, None, history::stamp(path))
    {
        return Ok(Some(format!("Saved, but version history failed · {e}")));
    }
    Ok(None)
}
impl Workspace {
    pub fn save_preferences(&mut self) {
        if let Err(e) = self.prefs.write() {
            self.status = format!("Couldn’t save settings · {e}")
        }
    }
    pub fn history(&mut self, cmd: &str, w: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        let Some(path) = self.tabs.get(self.active).and_then(File::path) else {
            anyhow::bail!("Save a file first")
        };
        let root = history_dir().ok_or_else(|| anyhow::anyhow!("No profile directory"))?;
        let key = path.to_string_lossy().into_owned();
        if cmd == "Version history" {
            self.versions = history::list(&root, key).map_err(anyhow::Error::msg)?;
            self.menu = cmd.into();
        } else if let Some(id) = cmd.strip_prefix("Restore ") {
            ensure!(self.versions.iter().any(|v| v.id == id), "Unknown version");
            let bytes = history::read(&root, key, id.into()).map_err(anyhow::Error::msg)?;
            let name = format!("Restored {}", self.tabs[self.active].name());
            let ext = file::extension(&name);
            let prompt =
                cx.prompt_for_new_path(path.parent().unwrap_or(Path::new(".")), Some(&name));
            self.busy = true;
            cx.spawn_in(w, async move |this, cx| {
                let result = prompt.await;
                let _ = this.update_in(cx, |this, w, cx| {
                    this.busy = false;
                    match result {
                        Ok(Ok(Some(p))) if file::extension(&p.to_string_lossy()) == ext => {
                            match document::write_chosen(&p, &bytes) {
                                Ok(()) => this.open(vec![p], w, cx),
                                Err(e) => this.status = e.to_string(),
                            }
                        }
                        Ok(Ok(Some(_))) => this.status = "Keep the original extension".into(),
                        Ok(Err(e)) => this.status = e.to_string(),
                        _ => {}
                    }
                    cx.notify()
                });
            })
            .detach();
        }
        Ok(())
    }
}
#[test]
fn versioned_save_and_conflict() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let file = tmp.path().join("notes.md");
    let root = tmp.path().join("history");
    std::fs::write(&file, b"one")?;
    let disk = Disk::new(Some(blake3::hash(b"one")));
    save(&file, &disk, b"two", Some(&root), Target::Own)?;
    let path = file.to_string_lossy().into_owned();
    let entries = history::list(&root, path.clone()).unwrap();
    assert_eq!(entries.len(), 2);
    for (entry, expected) in entries.iter().zip([b"two", b"one"]) {
        assert_eq!(
            history::read(&root, path.clone(), entry.id.clone()).unwrap(),
            expected
        )
    }
    let stale = Disk::new(Some(blake3::hash(b"one")));
    assert!(save(&file, &stale, b"three", Some(&root), Target::Own).is_err());
    assert_eq!(std::fs::read(&file)?, b"two");
    // The tab that saved knows the file; a change by another app is caught
    // whether or not it changes the size.
    save(&file, &disk, b"four", None, Target::Own)?;
    std::fs::write(&file, b"FOUR")?;
    let later = std::time::SystemTime::now() + std::time::Duration::from_secs(5);
    std::fs::File::options()
        .write(true)
        .open(&file)?
        .set_modified(later)?;
    assert!(save(&file, &disk, b"five", None, Target::Own).is_err());
    assert_eq!(std::fs::read(&file)?, b"FOUR");
    Ok(())
}

#[test]
fn one_bad_setting_keeps_the_rest() {
    let (good, whole) =
        Preferences::parse(br#"{"recent":["/a.docx"],"panels":[false,true],"history":false}"#);
    assert!(whole && !good.history && good.panels == [false, true]);
    // A wrong type loses that setting only.
    let (p, whole) = Preferences::parse(
        br#"{"recent":["/a.docx"],"autosave_delay":"soon","setup_done":true,"collab_name":"Eli"}"#,
    );
    assert!(!whole, "a bad value must be reported");
    assert_eq!(p.recent, [PathBuf::from("/a.docx")]);
    assert!(p.setup_done);
    assert_eq!(p.collab_name, "Eli");
    assert_eq!(p.autosave_delay, 3);
    // A file cut short reads as the defaults, and is reported.
    assert!(!Preferences::parse(br#"{"recent":["/a"#).1);
}
