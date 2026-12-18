// Settings, recent files and unsaved work from the Tauri app. That app kept
// them in its web view's storage (localStorage and IndexedDB), which nothing
// outside a web view can read. Its last release writes them out before an
// update installs, into `tauri-export` in the same profile folder:
//
// - `local-storage.json`: every localStorage item, as `{ key: value }`.
// - `recovery/<n>/meta.json` and `recovery/<n>/data`: each document with
//   unsaved changes, as recovery.ts would have reopened it.
//
// The first start of this app with no settings of its own reads them once,
// turns the recovered documents into its own recovery copies, and renames
// the folder to `tauri-export.imported` so it never runs again.
use crate::storage::Preferences;
use crate::theme::{Mode, ThemeDef};
use serde_json::Value;
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
};

pub const EXPORT: &str = "tauri-export";

/// The Tauri app's settings and recovered documents, if it left any here.
pub fn import(profile: &Path) -> Option<Preferences> {
    let dir = profile.join(EXPORT);
    let text = fs::read_to_string(dir.join("local-storage.json")).ok()?;
    let items: BTreeMap<String, String> = serde_json::from_str(&text).ok()?;
    let prefs = preferences(&items);
    recovery(&dir.join("recovery"), &profile.join("recovery"));
    let _ = fs::rename(&dir, profile.join(format!("{EXPORT}.imported")));
    Some(prefs)
}

/// A localStorage item the Tauri app left, for settings this module doesn't
/// carry over itself, such as the AI agents' address.
#[allow(dead_code)]
pub fn legacy(key: &str) -> Option<String> {
    let profile = crate::storage::profile()?;
    let text = fs::read_to_string(
        profile
            .join(format!("{EXPORT}.imported"))
            .join("local-storage.json"),
    )
    .ok()?;
    let items: BTreeMap<String, String> = serde_json::from_str(&text).ok()?;
    items.get(key).cloned()
}

fn json(items: &BTreeMap<String, String>, key: &str) -> Option<Value> {
    serde_json::from_str(items.get(key)?).ok()
}

/// Main's shortcut ids and the commands they are here.
const SHORTCUT_IDS: [(&str, &str); 52] = [
    ("new-tab", "Home"),
    ("new", "New"),
    ("open", "Open"),
    ("open-folder", "Open folder"),
    ("close-folder", "Close folder"),
    ("save", "Save"),
    ("save-as", "Save As"),
    ("revert", "Reload"),
    ("close-tab", "Close"),
    ("reopen-tab", "Reopen"),
    ("version-history", "Version history"),
    ("share", "Share"),
    ("duplicate-tab", "Duplicate tab"),
    ("settings", "Settings"),
    ("command-palette", "Command palette"),
    ("find", "Find"),
    ("replace", "Replace"),
    ("zoom-in", "Plus"),
    ("zoom-out", "Minus"),
    ("zoom-reset", "Actual size"),
    ("focus-mode", "Focus mode"),
    ("typewriter", "Typewriter"),
    ("focus-dim", "Focus dim"),
    ("toggle-fullscreen", "Full screen"),
    ("view-read", "Read"),
    ("view-split", "Edit with preview"),
    ("view-write", "Edit source"),
    ("view-cycle", "Cycle view"),
    ("toggle-explorer", "Toggle Folder"),
    ("toggle-left", "Outline"),
    ("toggle-right", "Inspector"),
    ("ocr-document", "Recognize text"),
    ("copy-markdown", "Copy as Markdown"),
    ("export-markdown", "Export Markdown"),
    ("export-pdf", "Export PDF"),
    ("bundle-pdf", "Bundle open files to PDF"),
    ("text.bold", "Bold"),
    ("text.italic", "Italic"),
    ("text.underline", "Underline"),
    ("docx.link", "Link"),
    ("docx.comment", "Comment"),
    ("docx.header", "Header"),
    ("docx.footer", "Footer"),
    ("docx.track-changes", "Track"),
    ("docx.markup", "Show markup"),
    ("pptx.new-slide", "New slide"),
    ("pptx.duplicate", "Duplicate"),
    ("pptx.group", "Group"),
    ("pptx.ungroup", "Ungroup"),
    ("pptx.front", "Front"),
    ("pptx.present", "Play from this slide"),
    ("pptx.present-start", "Play from start"),
];

/// Main's keys, written the Mac way ("⇧⌘S"), as this app writes them
/// ("Ctrl+Shift+S", Ctrl being ⌘ on macOS). None for keys with ⌃, which
/// this app's shortcuts can't hold.
fn keys(mac: &str) -> Option<String> {
    if mac.is_empty() {
        return Some(String::new());
    }
    let mut out = String::new();
    let mut rest = mac;
    let (mut ctrl, mut alt, mut shift) = (false, false, false);
    while let Some(c) = rest.chars().next() {
        match c {
            '⌘' => ctrl = true,
            '⌥' => alt = true,
            '⇧' => shift = true,
            '⌃' => return None,
            _ => break,
        }
        rest = &rest[c.len_utf8()..];
    }
    if ctrl {
        out.push_str("Ctrl+")
    }
    if alt {
        out.push_str("Alt+")
    }
    if shift {
        out.push_str("Shift+")
    }
    out.push_str(&match rest {
        "↩" | "⏎" => "Enter".to_owned(),
        "⇥" => "TAB".to_owned(),
        "" => return None,
        key => key.to_uppercase(),
    });
    Some(out)
}

pub fn preferences(items: &BTreeMap<String, String>) -> Preferences {
    let mut p = Preferences::default();
    if let Some(Value::Array(recents)) = json(items, "workspace.recents") {
        for r in recents {
            let Some(path) = r["path"].as_str().filter(|p| !p.starts_with("browser:")) else {
                continue;
            };
            let path = PathBuf::from(path);
            if p.recent.contains(&path) {
                continue;
            }
            if let Some(at) = r["openedAt"].as_i64() {
                p.recent_opened.insert(path.clone(), at);
            }
            p.recent.push(path);
        }
        p.recent.truncate(30);
    }
    let mode = json(items, "workspace.themeMode").or_else(|| json(items, "workspace.theme"));
    p.theme_mode = match mode.as_ref().and_then(Value::as_str) {
        Some("light") => Mode::Light,
        Some("dark") => Mode::Dark,
        _ => Mode::System,
    };
    if let Some(a) = json(items, "workspace.appearance") {
        p.theme_picked = true;
        let retired =
            |id: &str| a["v"].as_i64() != Some(2) && crate::theme::RETIRED_THEME_IDS.contains(&id);
        for (slot, key) in [(&mut p.theme_light, "light"), (&mut p.theme_dark, "dark")] {
            if let Some(id) = a[key].as_str().filter(|id| !retired(id)) {
                *slot = id.to_owned()
            }
        }
        p.custom_themes = a["custom"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|t| {
                let mut def: ThemeDef = serde_json::from_value(t.clone()).ok()?;
                let ok = [&def.accent, &def.light, &def.dark]
                    .iter()
                    .all(|c| crate::theme::is_hex(c));
                def.custom = true;
                def.name = def.name.chars().take(48).collect();
                ok.then_some(def)
            })
            .collect();
    }
    p.real_pages = json(items, "workspace.realPages") == Some(Value::Bool(true));
    p.pdf_real_pages = json(items, "workspace.pdfRealPages") == Some(Value::Bool(true));
    if let Some(s) = json(items, "workspace.settings") {
        let a = &s["autosave"];
        if let Some(on) = a["enabled"].as_bool() {
            p.autosave = on
        }
        if let Some(d) = a["delay"].as_u64().filter(|d| [1, 3, 10, 30].contains(d)) {
            p.autosave_delay = d
        }
        if let Some(kinds) = a["kinds"].as_object() {
            for (kind, on) in kinds {
                if let Some(on) = on.as_bool() {
                    p.autosave_kinds.insert(kind.clone(), on);
                }
            }
            // Before version 2, PDFs started with autosave off.
            if s["version"].as_i64() != Some(2) && p.autosave_kinds.get("pdf") == Some(&false) {
                p.autosave_kinds.remove("pdf");
            }
        }
        if let Some(d) = s["previewDelay"]
            .as_u64()
            .filter(|d| [1, 2, 3, 5, 10].contains(d))
        {
            p.preview_delay = d
        }
        if let Some(h) = s["history"].as_bool() {
            p.history = h
        }
        if let Some(d) = s["recentDays"]
            .as_u64()
            .filter(|d| [1, 3, 7, 30].contains(d))
        {
            p.recent_days = d as u32
        }
        if let Some(icon) = s["appIcon"]
            .as_str()
            .filter(|i| ["dark", "blue", "light"].contains(i))
        {
            p.app_icon = icon.into()
        }
        if let Some(sidebars) = s["sidebars"].as_object() {
            for (kind, config) in sidebars {
                let Ok(blocks) = serde_json::from_value(config.clone()) else {
                    continue;
                };
                if kind == "docx" {
                    p.inspector = blocks
                } else {
                    p.sidebars.insert(kind.clone(), blocks);
                }
            }
        }
    }
    if let Some(f) = json(items, "workspace.focus") {
        if let Some(t) = f["typewriter"].as_bool() {
            p.typewriter = t
        }
        if let Some(d) = f["dim"].as_bool() {
            p.focus_dim = d
        }
    }
    if let Some(Value::Object(custom)) = json(items, "workspace.shortcuts") {
        for (id, value) in custom {
            let (Some((_, cmd)), Some(value)) =
                (SHORTCUT_IDS.iter().find(|(i, _)| *i == id), value.as_str())
            else {
                continue;
            };
            if let Some(k) = keys(value) {
                p.shortcuts.insert((*cmd).into(), k);
            }
        }
    }
    if let Some(panels) = json(items, "workspace.panels") {
        for (i, side) in ["left", "right"].into_iter().enumerate() {
            if let Some(on) = panels[side]["docx"].as_bool() {
                p.panels[i] = on
            }
        }
    }
    if let Some(f) = json(items, "workspace.folder") {
        p.folder = f["root"].as_str().map(PathBuf::from);
        p.folder_visible = f["visible"].as_bool().unwrap_or(false) && p.folder.is_some();
        p.folder_show_all = f["showAll"].as_bool().unwrap_or(false);
        p.folder_expanded = f["expanded"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|e| e.as_str().map(PathBuf::from))
            .collect();
    }
    p.update_channel = match items.get("workspace.updateChannel").map(String::as_str) {
        Some("nightly") => "nightly".into(),
        _ => "stable".into(),
    };
    p.analytics = items
        .get("workspace.analytics")
        .and_then(|v| v.parse::<bool>().ok());
    // The same install ID and last version, so an update counts as one.
    p.analytics_id = items
        .get("workspace.analyticsId")
        .filter(|id| id.len() == 36)
        .cloned();
    p.analytics_version = items.get("workspace.analyticsVersion").cloned();
    // Anyone who used the Tauri app has been through its setup.
    p.setup_done = true;
    p
}

/// Each document the Tauri app would have reopened, as one of this app's
/// recovery copies (recovery.rs), which reopen at start.
fn recovery(from: &Path, to: &Path) {
    let Ok(entries) = fs::read_dir(from) else {
        return;
    };
    for entry in entries.flatten() {
        let dir = entry.path();
        let Some(meta) = fs::read_to_string(dir.join("meta.json"))
            .ok()
            .and_then(|t| serde_json::from_str::<Value>(&t).ok())
        else {
            continue;
        };
        let Ok(bytes) = fs::read(dir.join("data")) else {
            continue;
        };
        let title = meta["title"].as_str().unwrap_or("Recovered");
        let ext = meta["ext"].as_str().unwrap_or("");
        // Only a plain file name, never a path out of the folder.
        let mut name: String = title
            .chars()
            .filter(|c| !matches!(c, '/' | '\\' | ':' | '\0'))
            .collect();
        if name.trim().is_empty() || name.starts_with('.') {
            name = "Recovered".into()
        }
        if !ext.is_empty()
            && !name
                .to_lowercase()
                .ends_with(&format!(".{}", ext.to_lowercase()))
        {
            name = format!("{name}.{ext}")
        }
        let Ok(folder) = tempfile::Builder::new().prefix("pending-").tempdir_in({
            let _ = fs::create_dir_all(to);
            to
        }) else {
            continue;
        };
        let folder = folder.keep();
        if fs::File::create_new(folder.join(".lock")).is_err()
            || fs::write(folder.join(&name), bytes).is_err()
        {
            let _ = fs::remove_dir_all(&folder);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn items(pairs: &[(&str, &str)]) -> BTreeMap<String, String> {
        pairs
            .iter()
            .map(|(k, v)| ((*k).into(), (*v).into()))
            .collect()
    }

    #[test]
    fn settings_carry_over_from_the_tauri_app() {
        let p = preferences(&items(&[
            (
                "workspace.recents",
                r#"[{"path":"/home/a/notes.md","kind":"md","openedAt":1700000000000},{"path":"browser:x","kind":"md","openedAt":1}]"#,
            ),
            ("workspace.themeMode", r#""dark""#),
            (
                "workspace.appearance",
                r##"{"v":2,"light":"clay","dark":"mine","custom":[{"id":"mine","name":"Mine","accent":"#112233","light":"#eeeeee","dark":"#111111"}]}"##,
            ),
            ("workspace.realPages", "true"),
            (
                "workspace.settings",
                r#"{"version":2,"autosave":{"enabled":false,"delay":10,"kinds":{"pdf":false}},"history":false,"recentDays":7,"appIcon":"blue","previewDelay":5,"sidebars":{"docx":{"order":["page","text"],"hidden":["check"]},"pdf":{"order":[],"hidden":["sign"]}}}"#,
            ),
            ("workspace.focus", r#"{"typewriter":true,"dim":false}"#),
            (
                "workspace.shortcuts",
                r#"{"save-as":"⌥⇧⌘S","print":"⌘P","settings":"⌃⌘,","focus-dim":""}"#,
            ),
            ("workspace.updateChannel", "nightly"),
            ("workspace.analytics", "false"),
        ]));
        assert_eq!(p.recent, [PathBuf::from("/home/a/notes.md")]);
        assert_eq!(
            p.recent_opened[&PathBuf::from("/home/a/notes.md")],
            1700000000000
        );
        assert_eq!(p.theme_mode, Mode::Dark);
        assert_eq!(
            (p.theme_light.as_str(), p.theme_dark.as_str()),
            ("clay", "mine")
        );
        assert!(p.custom_themes[0].custom && p.theme_picked && p.real_pages);
        assert!(!p.autosave && !p.history);
        assert_eq!(
            (p.autosave_delay, p.recent_days, p.preview_delay),
            (10, 7, 5)
        );
        assert!(!p.autosave_kinds["pdf"]);
        assert_eq!(p.app_icon, "blue");
        assert_eq!(p.inspector.order, ["page", "text"]);
        assert_eq!(p.sidebars["pdf"].hidden, ["sign"]);
        assert!(p.typewriter && !p.focus_dim);
        assert_eq!(p.shortcuts["Save As"], "Ctrl+Alt+Shift+S");
        assert_eq!(p.shortcuts["Focus dim"], "");
        assert!(!p.shortcuts.contains_key("Settings"));
        assert_eq!(
            (p.update_channel.as_str(), p.analytics),
            ("nightly", Some(false))
        );
        assert!(p.setup_done);
    }

    #[test]
    fn unsaved_documents_become_recovery_copies_once() -> anyhow::Result<()> {
        let profile = tempfile::tempdir()?;
        let export = profile.path().join(EXPORT);
        fs::create_dir_all(export.join("recovery/1"))?;
        fs::write(export.join("local-storage.json"), "{}")?;
        fs::write(
            export.join("recovery/1/meta.json"),
            r#"{"title":"../Plan","ext":"md"}"#,
        )?;
        fs::write(export.join("recovery/1/data"), "# Plan")?;
        assert!(import(profile.path()).is_some());
        let pending: Vec<_> = fs::read_dir(profile.path().join("recovery"))?
            .flatten()
            .collect();
        assert_eq!(pending.len(), 1);
        let copy = pending[0].path().join("Recovered.md");
        assert_eq!(fs::read_to_string(copy)?, "# Plan");
        assert!(pending[0].path().join(".lock").exists());
        assert!(!export.exists());
        assert!(import(profile.path()).is_none());
        Ok(())
    }
}
