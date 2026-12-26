//! Removing Writan Dev (identity.rs) with everything it keeps on the computer: the Remove button in
//! Settings › General, or `writan-dev remove`.
//!
//! Every path is spelled out whole and named by Writan Dev's own identifier or command, never
//! matched by a pattern: the installed Writan's identifier is the start of Writan Dev's.

#[cfg(not(target_os = "linux"))]
use std::path::Path;
use std::path::PathBuf;
use std::process::{Command, Stdio};

use crate::identity::{APP, DEV_COPY, IDENTIFIER};

/// Takes out what Writan Dev set up elsewhere, and leaves a helper that deletes the app and its
/// files once this process has quit. Returns what has to be done by hand, if anything.
///
/// What can ask for a password comes first, so calling that off leaves everything as it was.
pub fn remove() -> Result<Vec<String>, String> {
    if !DEV_COPY {
        return Err("Only Writan Dev can remove itself.".into());
    }
    #[cfg(target_os = "macos")]
    crate::cli::uninstall_script()?;
    #[cfg(target_os = "linux")]
    remove_package()?;
    crate::collab::background::remove();
    #[allow(unused_mut)]
    let mut by_hand = crate::agents::remove_all();
    #[allow(unused_mut)]
    let mut paths = data_paths();
    #[cfg(target_os = "macos")]
    if let Some(bundle) = std::env::current_exe()
        .ok()
        .and_then(|exe| crate::launch_services::bundle_app_dir(&exe))
    {
        // Not from its disk image, or in a folder only an administrator can change.
        if bundle.parent().is_some_and(writable) {
            paths.push(bundle);
        } else {
            by_hand.push(format!("Move {} to the Trash.", bundle.display()));
        }
    }
    delete_after_exit(&paths).map_err(|e| format!("Couldn't remove {}: {e}", APP))?;
    Ok(by_hand)
}

/// The button's: the page has asked about unsaved changes, and quits when this is done.
#[tauri::command]
pub async fn remove_dev_copy() -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(remove)
        .await
        .map_err(|e| e.to_string())?
}

#[cfg(target_os = "macos")]
fn writable(dir: &Path) -> bool {
    use std::os::unix::ffi::OsStrExt;
    std::ffi::CString::new(dir.as_os_str().as_bytes())
        // SAFETY: a NUL-terminated path that lives through the call.
        .is_ok_and(|dir| unsafe { libc::access(dir.as_ptr(), libc::W_OK) } == 0)
}

/// The folders and files the system and Writan Dev keep under its identifier.
#[cfg(target_os = "macos")]
fn data_paths() -> Vec<PathBuf> {
    let mut paths = Vec::new();
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        let library = home.join("Library");
        paths.extend(
            [
                format!("Application Support/{IDENTIFIER}"),
                format!("Caches/{IDENTIFIER}"),
                format!("WebKit/{IDENTIFIER}"),
                format!("HTTPStorages/{IDENTIFIER}"),
                format!("HTTPStorages/{IDENTIFIER}.binarycookies"),
                format!("Logs/{IDENTIFIER}"),
                format!("Preferences/{IDENTIFIER}.plist"),
                format!("Saved Application State/{IDENTIFIER}.savedState"),
            ]
            .map(|rel| library.join(rel)),
        );
    }
    // Each of WebKit's processes has folders of its own beside the app's.
    let own = ["GPU", "Networking", "WebContent"]
        .map(|process| format!("com.apple.WebKit.{process}+{IDENTIFIER}"));
    for dir in crate::icon::darwin_user_cache_dir()
        .into_iter()
        .chain([std::env::temp_dir()])
    {
        paths.push(dir.join(IDENTIFIER));
        paths.extend(own.iter().map(|name| dir.join(name)));
    }
    paths
}

#[cfg(target_os = "linux")]
fn data_paths() -> Vec<PathBuf> {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    let mut paths = crate::icon::dev_copy_icons();
    for (var, default) in [
        ("XDG_DATA_HOME", ".local/share"),
        ("XDG_CONFIG_HOME", ".config"),
        ("XDG_CACHE_HOME", ".cache"),
        ("XDG_STATE_HOME", ".local/state"),
    ] {
        let dir = std::env::var_os(var)
            .map(PathBuf::from)
            .filter(|dir| dir.is_absolute())
            .or_else(|| Some(home.as_ref()?.join(default)));
        paths.extend(dir.map(|dir| dir.join(IDENTIFIER)));
    }
    paths
}

#[cfg(windows)]
fn data_paths() -> Vec<PathBuf> {
    ["APPDATA", "LOCALAPPDATA"]
        .into_iter()
        .filter_map(std::env::var_os)
        .map(|dir| PathBuf::from(dir).join(IDENTIFIER))
        .collect()
}

/// Uninstalls the .deb or .rpm, asking for an administrator's password. A copy that didn't come
/// from one, such as a build in `target/`, stays.
#[cfg(target_os = "linux")]
fn remove_package() -> Result<(), String> {
    use crate::identity::COMMAND;
    let has = |bin: &str, args: &[&str]| {
        Command::new(bin)
            .args(args)
            .output()
            .is_ok_and(|out| out.status.success() && !out.stdout.ends_with(b"config-files"))
    };
    let line: &[&str] = if has("dpkg-query", &["-W", "-f=${db:Status-Status}", COMMAND]) {
        &["apt-get", "purge", "-y", COMMAND]
    } else if has("rpm", &["-q", COMMAND]) {
        &["dnf", "remove", "-y", COMMAND]
    } else {
        return Ok(());
    };
    // SAFETY: geteuid has no preconditions.
    let root = unsafe { libc::geteuid() } == 0;
    let mut cmd = Command::new(if root { line[0] } else { "pkexec" });
    let out = cmd
        .args(if root { &line[1..] } else { line })
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("Couldn't ask to uninstall {APP}: {e}"))?;
    match out.status.code() {
        Some(0) => Ok(()),
        // The password question was closed.
        Some(126) if !root => Err("cancelled".into()),
        _ => Err(format!(
            "Couldn't uninstall {APP}: {}",
            String::from_utf8_lossy(&out.stderr).trim()
        )),
    }
}

/// Deletes `paths` once this process is gone. WebKit's own processes end a moment after it, and can
/// still write until then.
#[cfg(unix)]
fn delete_after_exit(paths: &[PathBuf]) -> std::io::Result<()> {
    use std::os::unix::process::CommandExt;
    const SCRIPT: &str = r#"
pid=$1 id=$2; shift 2
while kill -0 "$pid" 2>/dev/null; do sleep 0.2; done
if [ -x /usr/bin/defaults ]; then /usr/bin/defaults delete "$id"; fi
for _ in 1 2 3; do sleep 1; rm -rf -- "$@"; done
"#;
    Command::new("/bin/sh")
        .args(["-c", SCRIPT, "sh"])
        .arg(std::process::id().to_string())
        .arg(IDENTIFIER)
        .args(paths)
        .current_dir("/")
        .process_group(0)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
}

/// Runs the uninstaller once this process is gone, then deletes `paths` and what a silent uninstall
/// leaves: the uninstaller itself and its registry key. The install folder goes only if it's empty,
/// since the person can have chosen one with other things in it.
#[cfg(windows)]
fn delete_after_exit(paths: &[PathBuf]) -> std::io::Result<()> {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    const SCRIPT: &str = r#"
$ErrorActionPreference = 'SilentlyContinue'
Wait-Process -Id $env:WRITAN_DEV_PID
$dir = $env:WRITAN_DEV_DIR
$uninstaller = Join-Path $dir 'uninstall.exe'
if (Test-Path -LiteralPath $uninstaller) {
  Start-Process -Wait -FilePath $uninstaller -ArgumentList "/S _?=$dir"
  Remove-Item -Force -LiteralPath $uninstaller
  try { [IO.Directory]::Delete($dir, $false) } catch {}
}
Remove-Item -Recurse -Force -LiteralPath $env:WRITAN_DEV_KEY
foreach ($try in 1..20) {
  $left = $env:WRITAN_DEV_PATHS -split '\|' | Where-Object { Test-Path -LiteralPath $_ }
  if (-not $left) { break }
  $left | ForEach-Object { Remove-Item -Recurse -Force -LiteralPath $_ }
  Start-Sleep -Milliseconds 500
}
"#;
    let exe = std::env::current_exe()?;
    let dir = exe.parent().unwrap_or(Path::new(""));
    let list: Vec<String> = paths
        .iter()
        .map(|p| p.to_string_lossy().into_owned())
        .collect();
    let system = std::env::var_os("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    Command::new(Path::new(&system).join(r"System32\WindowsPowerShell\v1.0\powershell.exe"))
        .args(["-NoProfile", "-NonInteractive", "-Command", SCRIPT])
        .env("WRITAN_DEV_PID", std::process::id().to_string())
        .env("WRITAN_DEV_DIR", dir)
        // The installer's, `Software\<publisher>\<product name>`.
        .env(
            "WRITAN_DEV_KEY",
            format!(r"HKCU:\Software\eliroizman\{}", APP),
        )
        .env("WRITAN_DEV_PATHS", list.join("|"))
        .current_dir(std::env::temp_dir())
        .creation_flags(CREATE_NO_WINDOW)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map(drop)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_writan_dev_removes_itself() {
        if !DEV_COPY {
            assert!(remove().is_err());
        }
    }

    /// The installed Writan's folder is `com.eliroizman.workspace`, so nothing may stop there.
    #[test]
    fn every_path_is_named_for_this_copy() {
        for path in data_paths() {
            let name = path.file_name().unwrap().to_string_lossy();
            assert!(
                name.rsplit('+').next().unwrap().starts_with(IDENTIFIER)
                    || name == format!("{}.png", crate::identity::COMMAND),
                "{name}"
            );
        }
    }
}
