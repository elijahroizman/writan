// Probes and verification runs must never write to the installed profile.
use super::{Context, File, PathBuf, Window, Workspace, document, file};
use anyhow::{Result, ensure};
use std::{collections::BTreeMap, io::Write, path::Path};
use writan_history as history;

#[derive(serde::Serialize, serde::Deserialize)]
pub struct Preferences {
    pub recent: Vec<PathBuf>,
    pub panels: [bool; 2],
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
pub fn history_dir() -> Option<PathBuf> {
    profile().map(|p| p.join("history"))
}
impl Preferences {
    pub fn read() -> Self {
        let Some(dir) = profile() else {
            return Self::default();
        };
        match std::fs::read(dir.join("workspace.json")) {
            Ok(bytes) => serde_json::from_slice(&bytes).unwrap_or_default(),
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
    pub fn write(&self) -> Result<()> {
        let dir = profile().ok_or_else(|| anyhow::anyhow!("No profile directory"))?;
        std::fs::create_dir_all(&dir)?;
        let mut f = tempfile::NamedTempFile::new_in(&dir)?;
        f.write_all(&serde_json::to_vec(self)?)?;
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

// Save failures keep the model dirty. A history error after a successful file
// write must not tell the editor its original bytes are still on disk.
pub fn save(
    path: &Path,
    original: Option<blake3::Hash>,
    bytes: &[u8],
    versions: Option<&Path>,
) -> Result<Option<String>> {
    if original.is_some() {
        if let Some(root) = versions {
            history::remember_original(root, path)
        }
        document::replace(path, original, bytes)?
    } else {
        document::write_new(path, bytes)?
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
                            match document::write_new(&p, &bytes) {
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
    save(&file, Some(blake3::hash(b"one")), b"two", Some(&root))?;
    let path = file.to_string_lossy().into_owned();
    let entries = history::list(&root, path.clone()).unwrap();
    assert_eq!(entries.len(), 2);
    for (entry, expected) in entries.iter().zip([b"two", b"one"]) {
        assert_eq!(
            history::read(&root, path.clone(), entry.id.clone()).unwrap(),
            expected
        )
    }
    assert!(save(&file, Some(blake3::hash(b"one")), b"three", Some(&root)).is_err());
    assert_eq!(std::fs::read(&file)?, b"two");
    Ok(())
}
