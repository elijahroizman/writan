//! Omarchy (omarchy.org), a Hyprland setup for Arch Linux, keeps the palette of the theme in use in
//! `colors.toml`, in its current-theme folder. Writan reads that palette, with Hyprland's corner
//! radius, and offers it as the Omarchy theme (src/lib/omarchy.ts). Anywhere else the folder isn't
//! there, so there is nothing to read and no Omarchy theme.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};

use serde::Serialize;

/// A real palette has about 40 keys.
const MAX_KEYS: usize = 256;
const MAX_FILE_BYTES: u64 = 64 * 1024;

#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct OmarchyTheme {
    /// The top-level string values in `colors.toml`, as written.
    colors: BTreeMap<String, String>,
    /// A `light.mode` file beside it, which older themes use to say they're light.
    light_mode_file: bool,
    /// Hyprland's `decoration:rounding`, in pixels, when Hyprland answers.
    radius: Option<u32>,
}

/// The folders Omarchy may keep its current theme in: Omarchy 4's state folder, then Omarchy 3's,
/// where `theme` is a link to the theme's own folder.
fn current_dirs() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let state = std::env::var_os("XDG_STATE_HOME")
        .map(PathBuf::from)
        .filter(|p| p.is_absolute())
        .or_else(|| home.as_ref().map(|h| h.join(".local/state")));
    let mut dirs: Vec<PathBuf> = state
        .map(|s| s.join("omarchy/current"))
        .into_iter()
        .collect();
    if let Some(home) = home {
        for dir in [
            home.join(".local/state/omarchy/current"),
            home.join(".config/omarchy/current"),
        ] {
            if !dirs.contains(&dir) {
                dirs.push(dir);
            }
        }
    }
    dirs
}

/// The current-theme folder that holds a `theme/colors.toml`, on Linux.
pub fn current_dir() -> Option<PathBuf> {
    if !cfg!(target_os = "linux") {
        return None;
    }
    current_dirs()
        .into_iter()
        .find(|d| d.join("theme/colors.toml").is_file())
}

/// The smallest window Writan asks for on Omarchy, in logical pixels. Hyprland tiles windows at
/// any size, a quarter of a laptop screen included, and a window that asks for more than its
/// tile gets cut off. Writan's own minimum, 480 by 360 (tauri.conf.json), stays everywhere else.
#[cfg(target_os = "linux")]
pub const TILED_MIN_SIZE: (f64, f64) = (360.0, 240.0);

/// Tells the page it runs in Hyprland's tiles before any of its scripts run, so the tab strip
/// never draws window buttons or a drag area, not even for a frame (`isOmarchy` in
/// src/lib/platform.ts).
#[cfg(target_os = "linux")]
pub fn tiling_plugin<R: tauri::Runtime>() -> tauri::plugin::TauriPlugin<R> {
    tauri::plugin::Builder::new("omarchy-tiling")
        .js_init_script("window.__writanOmarchy = true;")
        .build()
}

/// Top-level string values; tables, arrays and numbers are left out.
pub fn parse_colors(text: &str) -> Option<BTreeMap<String, String>> {
    let doc = text.parse::<toml_edit::DocumentMut>().ok()?;
    let colors: BTreeMap<String, String> = doc
        .iter()
        .filter_map(|(key, item)| Some((key.to_owned(), item.as_str()?.trim().to_owned())))
        .filter(|(key, value)| key.len() <= 64 && value.len() <= 128)
        .take(MAX_KEYS)
        .collect();
    (!colors.is_empty()).then_some(colors)
}

fn read_in(current: &Path) -> Option<OmarchyTheme> {
    let theme = current.join("theme");
    let file = theme.join("colors.toml");
    // Following the link Omarchy 3 keeps, but only to a file of a sane size.
    if !std::fs::metadata(&file).is_ok_and(|m| m.is_file() && m.len() <= MAX_FILE_BYTES) {
        return None;
    }
    let text = std::fs::read_to_string(&file).ok()?;
    Some(OmarchyTheme {
        colors: parse_colors(&text)?,
        light_mode_file: theme.join("light.mode").is_file(),
        radius: None,
    })
}

/// The current Omarchy theme, or None when this isn't Omarchy.
pub fn read() -> Option<OmarchyTheme> {
    let mut theme = read_in(&current_dir()?)?;
    theme.radius = corner_radius();
    Some(theme)
}

/// What changes when Omarchy switches theme: the palette file's size and time. None while it's
/// missing, which it is for a moment mid-switch, so the switch isn't reported until it's done.
pub fn signature(current: &Path) -> Option<Vec<(String, String)>> {
    let meta = std::fs::metadata(current.join("theme/colors.toml")).ok()?;
    meta.is_file()
        .then(|| vec![("colors.toml".to_owned(), crate::themes::revision(&meta))])
}

/// Hyprland's window corner radius, as Omarchy's own T3 Code theme reads it. Outside the session
/// (no instance signature) it asks the first running Hyprland. Gives up after half a second.
#[cfg(target_os = "linux")]
fn corner_radius() -> Option<u32> {
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    let mut cmd = Command::new("hyprctl");
    if std::env::var_os("HYPRLAND_INSTANCE_SIGNATURE").is_none() {
        cmd.args(["--instance", "0"]);
    }
    let mut child = cmd
        .args(["-j", "getoption", "decoration:rounding"])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    let deadline = Instant::now() + Duration::from_millis(500);
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let out = child.wait_with_output().ok()?;
    parse_radius(&String::from_utf8_lossy(&out.stdout))
}

#[cfg(not(target_os = "linux"))]
fn corner_radius() -> Option<u32> {
    None
}

/// `{"option": "decoration:rounding", "int": 8, ...}` from `hyprctl -j getoption`.
#[cfg(any(target_os = "linux", test))]
fn parse_radius(json: &str) -> Option<u32> {
    let value: serde_json::Value = serde_json::from_str(json).ok()?;
    value
        .get("int")?
        .as_u64()
        .and_then(|r| u32::try_from(r).ok())
        .filter(|r| *r <= 64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_top_level_strings() {
        let colors = parse_colors(
            "mode = \"dark\"\n# a comment\naccent = \"#7aa2f7\" # inline\nbackground = '#1a1b26'\nopacity = 0.9\n[extra]\nred = \"#ff0000\"\n",
        )
        .unwrap();
        assert_eq!(colors.get("mode").unwrap(), "dark");
        assert_eq!(colors.get("accent").unwrap(), "#7aa2f7");
        assert_eq!(colors.get("background").unwrap(), "#1a1b26");
        assert!(!colors.contains_key("opacity"));
        assert!(!colors.contains_key("red"));
        assert!(parse_colors("not toml = = =").is_none());
        assert!(parse_colors("").is_none());
    }

    #[test]
    fn reads_the_radius() {
        assert_eq!(
            parse_radius(r#"{"option":"decoration:rounding","int":8,"set":true}"#),
            Some(8)
        );
        assert_eq!(parse_radius(r#"{"int":0}"#), Some(0));
        assert_eq!(parse_radius(r#"{"int":-1}"#), None);
        assert_eq!(parse_radius("error"), None);
    }

    #[test]
    fn reads_a_current_theme_folder() {
        let d = std::env::temp_dir().join(format!("writan-omarchy-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        assert!(read_in(&d).is_none());
        assert!(signature(&d).is_none());
        std::fs::create_dir_all(d.join("theme")).unwrap();
        std::fs::write(d.join("theme/colors.toml"), "background = \"#fafafa\"\n").unwrap();
        std::fs::write(d.join("theme/light.mode"), "").unwrap();
        let theme = read_in(&d).unwrap();
        assert_eq!(theme.colors.get("background").unwrap(), "#fafafa");
        assert!(theme.light_mode_file);
        assert!(signature(&d).is_some());
        let _ = std::fs::remove_dir_all(&d);
    }
}
