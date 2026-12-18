//! Downloads and installs a new version on Windows and macOS, as the Tauri updater did, so copies
//! update from the same `latest.json` feed and files (scripts/update-feed.sh). Linux updates go
//! through apt, dnf or pacman (update.rs).
//!
//! The feed lists each platform's file and its minisign signature. The file is checked against
//! the updater key in desktop.json before anything runs it. On Windows the NSIS installer takes
//! over: it waits for this app to quit, installs in place and, asked to, opens the new version.
//! On macOS the downloaded `Writan.app` takes the running bundle's place, and the app reopens.

use std::path::{Path, PathBuf};

/// The largest update file accepted.
const MAX_UPDATE: u64 = 512 * 1024 * 1024;

/// The feed's keys for this computer, in the order the Tauri updater looked them up.
pub fn platform_keys() -> &'static [&'static str] {
    if cfg!(all(windows, target_arch = "x86_64")) {
        &["windows-x86_64-nsis", "windows-x86_64"]
    } else if cfg!(all(windows, target_arch = "aarch64")) {
        &["windows-aarch64-nsis", "windows-aarch64"]
    } else if cfg!(all(target_os = "macos", target_arch = "aarch64")) {
        &["darwin-aarch64-app", "darwin-aarch64"]
    } else if cfg!(all(target_os = "macos", target_arch = "x86_64")) {
        &["darwin-x86_64-app", "darwin-x86_64"]
    } else {
        &[]
    }
}

/// This computer's file in a feed: its address and signature.
pub fn feed_entry(feed: &serde_json::Value, keys: &[&str]) -> Option<(String, String)> {
    keys.iter().find_map(|key| {
        let entry = &feed["platforms"][*key];
        Some((
            entry["url"].as_str()?.to_owned(),
            entry["signature"].as_str()?.to_owned(),
        ))
    })
}

/// Whether `bytes` were signed with the updater key. The signature is the feed's: base64 of
/// minisign's signature file. Update files are renamed after signing, so the file name in its
/// trusted comment isn't checked.
pub fn signed(bytes: &[u8], signature: &str, pubkey: &str) -> bool {
    use base64::Engine;
    let text = |v: &str| {
        base64::engine::general_purpose::STANDARD
            .decode(v.trim())
            .ok()
            .and_then(|b| String::from_utf8(b).ok())
    };
    let (Some(key), Some(sig)) = (text(pubkey), text(signature)) else {
        return false;
    };
    let (Ok(key), Ok(sig)) = (
        minisign_verify::PublicKey::decode(&key),
        minisign_verify::Signature::decode(&sig),
    ) else {
        return false;
    };
    key.verify(bytes, &sig, true).is_ok()
}

/// A checked update, saved in its own folder, which goes when this is dropped.
pub struct Downloaded {
    _dir: tempfile::TempDir,
    pub path: PathBuf,
    pub version: String,
    /// The feed's signature and the updater key, to check the file again before it runs.
    signature: String,
    pubkey: String,
}

impl Downloaded {
    /// Reads the saved file back and checks its signature again. Between the download and
    /// Quit, anything running as this user could have replaced the file in the temp folder.
    #[cfg_attr(not(windows), allow(dead_code))]
    fn still_signed(&self) -> Result<(), String> {
        let bytes =
            std::fs::read(&self.path).map_err(|e| format!("Couldn't read the update: {e}"))?;
        if signed(&bytes, &self.signature, &self.pubkey) {
            Ok(())
        } else {
            Err("The update changed after it was downloaded. It wasn't installed.".into())
        }
    }
}

/// Downloads this computer's file from `feed` and checks its signature.
pub async fn download(feed: serde_json::Value) -> Result<Downloaded, String> {
    let pubkey = crate::signature::updater_pubkey(&crate::Services::new(|_, _| {}))?;
    tokio::task::spawn_blocking(move || {
        let version = feed["version"]
            .as_str()
            .ok_or("Missing release version")?
            .to_owned();
        let (url, signature) = feed_entry(&feed, platform_keys())
            .ok_or("There's no update for this computer in the release.")?;
        let failed = "Couldn't download the update. Check your connection and try again.";
        let mut response = crate::files::download_agent()
            .get(&url)
            .header("User-Agent", "Writan")
            .call()
            .map_err(|_| failed.to_string())?;
        let bytes = response
            .body_mut()
            .with_config()
            .limit(MAX_UPDATE)
            .read_to_vec()
            .map_err(|_| failed.to_string())?;
        if !signed(&bytes, &signature, &pubkey) {
            return Err("The update's signature doesn't match. It wasn't installed.".into());
        }
        let dir = tempfile::Builder::new()
            .prefix("writan-update-")
            .tempdir()
            .map_err(|e| format!("Couldn't save the update: {e}"))?;
        let name = url
            .rsplit('/')
            .next()
            .filter(|n| !n.is_empty() && !n.contains(['\\', ':']))
            .unwrap_or("update");
        let path = dir.path().join(name);
        std::fs::write(&path, &bytes).map_err(|e| format!("Couldn't save the update: {e}"))?;
        Ok(Downloaded {
            _dir: dir,
            path,
            version,
            signature,
            pubkey,
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The NSIS installer's arguments, as the Tauri updater passed them in passive mode: a progress
/// window only, the update's own steps, and the new version opened when `restart`.
pub fn installer_args(restart: bool) -> Vec<&'static str> {
    let mut args = vec!["/P"];
    if restart {
        args.push("/R")
    }
    args.push("/UPDATE");
    args
}

/// Starts installing. On Windows the installer waits for this app to quit, so the caller quits
/// next. On macOS the bundle is replaced now, and with `restart` the new one opens once this app
/// has quit.
pub fn install(update: Downloaded, restart: bool) -> Result<(), String> {
    #[cfg(windows)]
    {
        update.still_signed()?;
        // The installer outlives this app, so its folder must too.
        let Downloaded { _dir, path, .. } = update;
        let _ = _dir.keep();
        std::process::Command::new(&path)
            .args(installer_args(restart))
            .spawn()
            .map_err(|e| format!("Couldn't start the installer: {e}"))?;
        Ok(())
    }
    #[cfg(target_os = "macos")]
    {
        let bundle =
            crate::update::running_bundle().ok_or("Writan is not running from an app bundle.")?;
        replace_bundle(&update.path, &bundle)?;
        if restart {
            crate::update::relaunch_in_place(crate::Services::new(|_, _| {}))?;
        }
        Ok(())
    }
    #[cfg(not(any(windows, target_os = "macos")))]
    {
        let _ = (update, restart);
        Err("Updates install through the package manager here.".into())
    }
}

/// Unpacks a `.app.tar.gz` with the system's tar and puts its app in place of `bundle`, keeping
/// the old one until the new one is there. It unpacks beside the bundle, so both renames stay on
/// one volume: a rename from the temp folder fails when Writan runs from another disk.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn replace_bundle(archive: &Path, bundle: &Path) -> Result<(), String> {
    let parent = bundle.parent().ok_or("Writan's folder is missing.")?;
    let work = tempfile::Builder::new()
        .prefix(".writan-new-")
        .tempdir_in(parent)
        .map_err(|e| format!("Couldn't replace Writan: {e}"))?;
    let status = std::process::Command::new("/usr/bin/tar")
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(work.path())
        .status()
        .map_err(|e| format!("Couldn't unpack the update: {e}"))?;
    if !status.success() {
        return Err("Couldn't unpack the update.".into());
    }
    let new = std::fs::read_dir(work.path())
        .map_err(|e| e.to_string())?
        .flatten()
        .map(|e| e.path())
        .find(|p| p.extension().is_some_and(|e| e == "app"))
        .ok_or("The update has no app in it.")?;
    let backup = tempfile::Builder::new()
        .prefix(".writan-old-")
        .tempdir_in(parent)
        .map_err(|e| format!("Couldn't replace Writan: {e}"))?;
    let old = backup.path().join("Writan.app");
    std::fs::rename(bundle, &old).map_err(|e| format!("Couldn't replace Writan: {e}"))?;
    if let Err(e) = std::fs::rename(&new, bundle) {
        let _ = std::fs::rename(&old, bundle);
        return Err(format!("Couldn't replace Writan: {e}"));
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_this_computers_file_in_the_feed() {
        let feed = serde_json::json!({
            "version": "1.2.0",
            "platforms": {
                "windows-x86_64": {"url": "https://x/old.exe", "signature": "s1"},
                "windows-x86_64-nsis": {"url": "https://x/Writan_1.2.0_x64-setup.exe", "signature": "s2"},
                "darwin-aarch64": {"url": "https://x/Writan_aarch64.app.tar.gz", "signature": "s3"}
            }
        });
        assert_eq!(
            feed_entry(&feed, &["windows-x86_64-nsis", "windows-x86_64"]),
            Some(("https://x/Writan_1.2.0_x64-setup.exe".into(), "s2".into()))
        );
        assert_eq!(
            feed_entry(&feed, &["darwin-aarch64-app", "darwin-aarch64"]).map(|e| e.1),
            Some("s3".into())
        );
        assert_eq!(feed_entry(&feed, &["linux"]), None);
    }

    #[test]
    fn installer_runs_passive_and_restarts_when_asked() {
        assert_eq!(installer_args(true), ["/P", "/R", "/UPDATE"]);
        assert_eq!(installer_args(false), ["/P", "/UPDATE"]);
    }

    #[test]
    fn rejects_a_file_that_was_not_signed_with_the_key() {
        let pubkey = crate::signature::updater_pubkey(&crate::Services::new(|_, _| {})).unwrap();
        assert!(!signed(b"not the update", "bm90IGEgc2lnbmF0dXJl", &pubkey));
        assert!(!signed(b"x", "", &pubkey));
    }

    #[test]
    fn a_changed_file_is_not_installed() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("setup.exe");
        std::fs::write(&path, b"swapped").unwrap();
        let update = Downloaded {
            _dir: dir,
            path,
            version: "1.2.0".into(),
            signature: "bm90IGEgc2lnbmF0dXJl".into(),
            pubkey: crate::signature::updater_pubkey(&crate::Services::new(|_, _| {})).unwrap(),
        };
        assert!(update.still_signed().is_err());
    }

    #[cfg(unix)]
    #[test]
    fn a_new_bundle_takes_the_old_ones_place() -> Result<(), String> {
        let root = tempfile::tempdir().map_err(|e| e.to_string())?;
        let src = root.path().join("src/Writan.app/Contents");
        std::fs::create_dir_all(&src).unwrap();
        std::fs::write(src.join("new"), "2").unwrap();
        let archive = root.path().join("Writan.app.tar.gz");
        let ok = std::process::Command::new("tar")
            .arg("-czf")
            .arg(&archive)
            .arg("-C")
            .arg(root.path().join("src"))
            .arg("Writan.app")
            .status()
            .unwrap()
            .success();
        assert!(ok);
        let apps = root.path().join("Applications");
        let bundle = apps.join("Writan.app");
        std::fs::create_dir_all(bundle.join("Contents")).unwrap();
        std::fs::write(bundle.join("Contents/old"), "1").unwrap();
        // The system tar is at /usr/bin/tar on macOS and on the Linux test machines.
        replace_bundle(&archive, &bundle)?;
        assert!(bundle.join("Contents/new").exists());
        assert!(!bundle.join("Contents/old").exists());
        // Nothing unpacked is left beside the bundle.
        assert_eq!(std::fs::read_dir(&apps).unwrap().count(), 1);
        Ok(())
    }
}
