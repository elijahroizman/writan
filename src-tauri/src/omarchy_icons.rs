//! Writan's icon in Omarchy's icon sets. Omarchy 4 draws the launcher's and dock's app icons from
//! an icon set (Papercraft by default, Arcade or Cutout) in the colors of the theme in use, and a user's
//! set with a built-in set's name is laid over it icon by icon, from
//! `~/.config/omarchy/icons/<set>/<Icon= name>.svg.tpl`. While Writan uses its Omarchy theme, it
//! puts its own drawings there (src-tauri/linux/omarchy-icons), and Omarchy draws them on every
//! theme or set switch, as it does its own apps'. With any other Writan theme, Writan takes them
//! out again and its own icon shows. The interface says which (`omarchy_icon`, called from
//! src/state/appearance.ts). The Original set draws nothing, so the packaged icon shows under it.
//!
//! Anywhere else this does nothing: no Omarchy theme folder (omarchy.rs), or an Omarchy without
//! icon sets (Omarchy 3), means no write.
//!
//! Writan never overwrites or deletes a file it didn't write. A drawing it wrote starts with a
//! comment naming its version, and only a file with an older version is replaced. A file someone
//! deletes stays deleted: `omarchy-icons.json` in Writan's config folder records each set it has
//! written to, and a set on that list doesn't get the file back. Taking a drawing out for another
//! theme takes the set off the list, so the Omarchy theme brings it back.

#[cfg(any(target_os = "linux", test))]
use std::collections::BTreeMap;
#[cfg(any(target_os = "linux", test))]
use std::path::Path;
#[cfg(target_os = "linux")]
use std::path::PathBuf;

#[cfg(any(target_os = "linux", test))]
/// The desktop entry's `Icon=` (Tauri names it after `mainBinaryName`).
const FILE: &str = "writan.svg.tpl";
#[cfg(any(target_os = "linux", test))]
/// What every drawing Writan writes starts with, before its version.
const MARK: &str = "<!-- Drawn by Writan, version ";

#[cfg(any(target_os = "linux", test))]
/// Omarchy's built-in sets Writan draws for, with the drawing for each.
const SETS: [(&str, &str); 3] = [
    (
        "papercraft",
        include_str!("../linux/omarchy-icons/papercraft/writan.svg.tpl"),
    ),
    (
        "arcade",
        include_str!("../linux/omarchy-icons/arcade/writan.svg.tpl"),
    ),
    (
        "cutout",
        include_str!("../linux/omarchy-icons/cutout/writan.svg.tpl"),
    ),
];

#[cfg(any(target_os = "linux", test))]
/// The version in a drawing's opening comment, or None for a file Writan didn't write.
fn version(text: &str) -> Option<u32> {
    let start = text.find(MARK)? + MARK.len();
    let digits: String = text[start..]
        .chars()
        .take_while(|c| c.is_ascii_digit())
        .collect();
    digits.parse().ok()
}

#[cfg(any(target_os = "linux", test))]
/// Whether to write `ours` over what's there (`None` when there's no file), given whether Writan
/// has written to this set before.
fn should_write(existing: Option<&str>, ours: &str, written_before: bool) -> bool {
    match existing {
        None => !written_before,
        Some(text) => match (version(text), version(ours)) {
            (Some(theirs), Some(ours)) => theirs < ours,
            _ => false,
        },
    }
}

/// Where Omarchy keeps its built-in sets: `$OMARCHY_PATH`, which Omarchy's session sets, or the
/// package's folder.
#[cfg(target_os = "linux")]
fn omarchy_path() -> PathBuf {
    std::env::var_os("OMARCHY_PATH")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .unwrap_or_else(|| PathBuf::from("/usr/share/omarchy"))
}

#[cfg(any(target_os = "linux", test))]
/// Writes Writan's drawing into each set the Omarchy at `omarchy` has, under `user_sets`
/// (`~/.config/omarchy/icons`). `record` is the list of sets written to before, which this
/// updates. Returns whether anything was written.
fn install(omarchy: &Path, user_sets: &Path, record: &Path) -> bool {
    let mut written: BTreeMap<String, u32> = std::fs::read_to_string(record)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let mut changed = false;
    for (set, ours) in SETS {
        if !omarchy.join("icons").join(set).is_dir() {
            continue;
        }
        let dir = user_sets.join(set);
        // A set the user linked in, or cloned with git, is theirs: an extra file there would show
        // as uncommitted work and stop `omarchy icons update` from replacing it.
        if std::fs::symlink_metadata(&dir).is_ok_and(|m| !m.is_dir()) || dir.join(".git").exists() {
            continue;
        }
        let file = dir.join(FILE);
        let existing = match std::fs::symlink_metadata(&file) {
            Err(_) => None,
            Ok(m) if m.is_file() && m.len() <= 256 * 1024 => match std::fs::read_to_string(&file) {
                Ok(text) => Some(text),
                Err(_) => continue,
            },
            // A link, a folder or something huge: not Writan's.
            Ok(_) => continue,
        };
        if !should_write(existing.as_deref(), ours, written.contains_key(set)) {
            continue;
        }
        let tmp = dir.join(format!(".{FILE}.writan"));
        let ok = std::fs::create_dir_all(&dir).is_ok()
            && std::fs::write(&tmp, ours).is_ok()
            && std::fs::rename(&tmp, &file).is_ok();
        if !ok {
            let _ = std::fs::remove_file(&tmp);
            continue;
        }
        written.insert(set.to_owned(), version(ours).unwrap_or(0));
        changed = true;
    }
    if changed {
        if let Some(parent) = record.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        if let Ok(json) = serde_json::to_string(&written) {
            let _ = std::fs::write(record, json);
        }
    }
    changed
}

#[cfg(any(target_os = "linux", test))]
/// Takes Writan's drawings out of the sets under `user_sets`, leaving any file Writan didn't write,
/// and takes those sets off `record`. Returns whether anything was removed.
fn remove(user_sets: &Path, record: &Path) -> bool {
    let mut written: BTreeMap<String, u32> = std::fs::read_to_string(record)
        .ok()
        .and_then(|text| serde_json::from_str(&text).ok())
        .unwrap_or_default();
    let mut changed = false;
    for (set, _) in SETS {
        let file = user_sets.join(set).join(FILE);
        let ours = std::fs::symlink_metadata(&file)
            .is_ok_and(|m| m.is_file() && m.len() <= 256 * 1024)
            && std::fs::read_to_string(&file).is_ok_and(|text| version(&text).is_some());
        if ours && std::fs::remove_file(&file).is_ok() {
            changed = true;
        }
        // Only a drawing Writan took out comes back with the Omarchy theme. One the user deleted
        // stays deleted, and stays on the list.
        if ours && written.remove(set).is_some() {
            changed = true;
        }
    }
    if changed {
        if let Ok(json) = serde_json::to_string(&written) {
            let _ = std::fs::write(record, json);
        }
    }
    changed
}

/// Has Omarchy draw the set in use again, so the new icon shows without a theme switch.
#[cfg(target_os = "linux")]
fn redraw(omarchy: &Path) {
    use std::process::{Command, Stdio};
    let bin = omarchy.join("bin");
    let path = match std::env::var_os("PATH") {
        Some(path) => {
            let mut dirs: Vec<PathBuf> = std::env::split_paths(&path).collect();
            dirs.push(bin.clone());
            std::env::join_paths(dirs).unwrap_or(path)
        }
        None => bin.clone().into_os_string(),
    };
    let script = bin.join("omarchy-theme-set-icons");
    let program = if script.is_file() {
        script.into_os_string()
    } else {
        "omarchy-theme-set-icons".into()
    };
    let _ = Command::new(program)
        .env("OMARCHY_PATH", omarchy)
        .env("PATH", path)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status();
}

/// Has Omarchy's launcher and dock look for icon files again and load them again, after Writan
/// changed its own (icon.rs). They keep showing the old one otherwise. They do it when
/// `icons.revision` changes, which `omarchy-theme-set-icons` writes: when the icons were drawn and
/// when a link to one last changed. Without the second they look for files too, and running that
/// script instead wouldn't make them, so an icon's first file would go unseen. Omarchy 3 has no
/// such file.
#[cfg(target_os = "linux")]
pub fn reload() {
    let Some(file) = crate::omarchy::current_dir()
        .map(|dir| dir.join("icons.revision"))
        .filter(|file| file.is_file())
    else {
        return;
    };
    if let Ok(now) = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH) {
        let _ = std::fs::write(file, format!("{}\n", now.as_micros()));
    }
}

/// One change at a time: a quick switch back and forth ends with the last one.
#[cfg(target_os = "linux")]
static SYNC: std::sync::Mutex<()> = std::sync::Mutex::new(());

/// On Omarchy, puts Writan's drawings into Omarchy's icon sets (`on`, while Writan uses its
/// Omarchy theme) or takes them out (any other theme), and has Omarchy draw its icons again when
/// that changed anything. Does nothing anywhere else, or in a run from source, which has no
/// desktop entry to draw an icon for.
#[tauri::command]
pub async fn omarchy_icon<R: tauri::Runtime>(app: tauri::AppHandle<R>, on: bool) {
    #[cfg(target_os = "linux")]
    {
        use tauri::Manager;
        // The drawings are for the installed Writan's desktop entry, not Writan Dev's.
        if tauri::is_dev() || crate::identity::DEV_COPY || crate::omarchy::current_dir().is_none() {
            return;
        }
        let (Some(home), Ok(config)) = (
            std::env::var_os("HOME").map(PathBuf::from),
            app.path().app_config_dir(),
        ) else {
            return;
        };
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let _one = SYNC.lock();
            let omarchy = omarchy_path();
            let user_sets = home.join(".config/omarchy/icons");
            let record = config.join("omarchy-icons.json");
            let changed = if on {
                install(&omarchy, &user_sets, &record)
            } else {
                remove(&user_sets, &record)
            };
            if changed {
                redraw(&omarchy);
            }
        })
        .await;
    }
    #[cfg(not(target_os = "linux"))]
    let _ = (app, on);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_into_the_sets_omarchy_has() {
        let root =
            std::env::temp_dir().join(format!("writan-omarchy-icons-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let omarchy = root.join("omarchy");
        let sets = root.join("config/omarchy/icons");
        let record = root.join("writan/omarchy-icons.json");

        // Omarchy 3: no icon sets, nothing written.
        std::fs::create_dir_all(&omarchy).unwrap();
        assert!(!install(&omarchy, &sets, &record));
        assert!(!sets.exists());

        std::fs::create_dir_all(omarchy.join("icons/papercraft")).unwrap();
        assert!(install(&omarchy, &sets, &record));
        assert_eq!(
            std::fs::read_to_string(sets.join("papercraft").join(FILE)).unwrap(),
            SETS[0].1
        );
        assert!(!sets.join("arcade").exists());
        // Nothing changes the second time.
        assert!(!install(&omarchy, &sets, &record));

        // A file of the user's own stays.
        std::fs::create_dir_all(omarchy.join("icons/arcade")).unwrap();
        std::fs::create_dir_all(sets.join("arcade")).unwrap();
        std::fs::write(sets.join("arcade").join(FILE), "<svg/>").unwrap();
        assert!(!install(&omarchy, &sets, &record));
        assert_eq!(
            std::fs::read_to_string(sets.join("arcade").join(FILE)).unwrap(),
            "<svg/>"
        );

        // An older drawing of Writan's is replaced.
        std::fs::write(sets.join("papercraft").join(FILE), format!("{MARK}0. -->")).unwrap();
        assert!(install(&omarchy, &sets, &record));
        assert_eq!(
            std::fs::read_to_string(sets.join("papercraft").join(FILE)).unwrap(),
            SETS[0].1
        );

        // Deleted by the user: not written again.
        std::fs::remove_file(sets.join("papercraft").join(FILE)).unwrap();
        assert!(!install(&omarchy, &sets, &record));
        assert!(!sets.join("papercraft").join(FILE).exists());

        // Another theme takes Writan's drawing out, leaving a file of the user's own, and the
        // Omarchy theme brings it back.
        let _ = std::fs::remove_file(&record);
        std::fs::remove_dir_all(sets.join("papercraft")).unwrap();
        assert!(install(&omarchy, &sets, &record));
        assert!(remove(&sets, &record));
        assert!(!sets.join("papercraft").join(FILE).exists());
        assert_eq!(
            std::fs::read_to_string(sets.join("arcade").join(FILE)).unwrap(),
            "<svg/>"
        );
        assert!(!remove(&sets, &record));
        assert!(install(&omarchy, &sets, &record));
        assert!(sets.join("papercraft").join(FILE).exists());
        // Deleted by the user, then another theme and back: still deleted.
        std::fs::remove_file(sets.join("papercraft").join(FILE)).unwrap();
        assert!(!remove(&sets, &record));
        assert!(!install(&omarchy, &sets, &record));
        assert!(!sets.join("papercraft").join(FILE).exists());

        // A set cloned with git is left alone.
        let _ = std::fs::remove_dir_all(&sets);
        let _ = std::fs::remove_file(&record);
        std::fs::create_dir_all(sets.join("papercraft/.git")).unwrap();
        install(&omarchy, &sets, &record);
        assert!(!sets.join("papercraft").join(FILE).exists());

        let _ = std::fs::remove_dir_all(&root);
    }
}
