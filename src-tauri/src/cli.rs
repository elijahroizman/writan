//! Putting the `writan` command (`command.rs`) on the PATH, like VS Code's `code`.
//!
//! On a Mac it's a small script (cli/writan.sh) installed as /usr/local/bin/writan. It runs the
//! executable in the app bundle it was installed from, or finds the app by its ID if it moved.
//! Writing to /usr/local/bin usually needs an administrator, so the copy falls back to asking for
//! one through `osascript`, as VS Code does.
//!
//! On Linux the .deb and .rpm put the executable itself at /usr/bin/writan. On Windows the
//! installer writes `bin\writan.cmd` next to the executable and adds that folder to the user's
//! PATH (windows/hooks.nsh). A second launch there hands its arguments to the running copy
//! (single-instance plugin).
//!
//! The file managers' right-click actions (`services.rs`) run the same command, and this file
//! reads what it asks for into `OpenRequest`s.

use serde::{Deserialize, Serialize};
use tauri::{AppHandle, Runtime};

#[cfg(target_os = "macos")]
const SCRIPT: &str = include_str!("../cli/writan.sh");
#[cfg(target_os = "macos")]
const TARGET: &str = "/usr/local/bin/writan";
/// Every script Writan installs says so, so it never removes or replaces someone else's.
#[cfg(target_os = "macos")]
const MARKER: &str = "# Installed by Writan";
#[cfg(target_os = "macos")]
const LEGACY_TARGET: &str = "/usr/local/bin/workspace";

// Old releases installed a marked script. Also recognize links to this bundle,
// including the unchanged bundle ID in an older script's open command.
#[cfg(any(target_os = "macos", test))]
fn is_legacy_command(path: &std::path::Path) -> bool {
    if let Ok(target) = std::fs::read_link(path) {
        return target
            .to_string_lossy()
            .contains("/Workspace.app/Contents/MacOS/")
            || target
                .to_string_lossy()
                .contains("/Writan.app/Contents/MacOS/");
    }
    std::fs::read_to_string(path).is_ok_and(|s| {
        s.contains("# Installed by Workspace") && s.contains("com.eliroizman.workspace")
    })
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CliStatus {
    /// This system can have the command installed from Settings.
    supported: bool,
    installed: bool,
    /// Something else called `writan` is already where the command would go.
    taken: bool,
    /// Installed by an older Writan, which only opened files. Installing it again updates it.
    outdated: bool,
    path: String,
}

#[tauri::command]
pub fn cli_status<R: Runtime>(app: AppHandle<R>) -> CliStatus {
    let _ = &app;
    #[cfg(target_os = "macos")]
    {
        let existing = std::fs::read_to_string(TARGET).ok();
        let ours = existing.as_deref().is_some_and(|s| s.contains(MARKER));
        CliStatus {
            supported: true,
            installed: ours,
            taken: std::path::Path::new(TARGET).exists() && !ours,
            outdated: ours
                && !existing
                    .as_deref()
                    .is_some_and(|s| s.contains(crate::command::CLI_ENV)),
            path: TARGET.into(),
        }
    }
    #[cfg(target_os = "linux")]
    {
        let path = "/usr/bin/writan";
        CliStatus {
            supported: false,
            installed: std::path::Path::new(path).exists(),
            taken: false,
            outdated: false,
            path: path.into(),
        }
    }
    #[cfg(windows)]
    {
        let path = std::env::current_exe()
            .ok()
            .and_then(|exe| Some(exe.parent()?.join("bin").join("writan.cmd")));
        CliStatus {
            supported: false,
            installed: path.as_ref().is_some_and(|p| p.is_file()),
            taken: false,
            outdated: false,
            path: path
                .map(|p| p.to_string_lossy().into_owned())
                .unwrap_or_default(),
        }
    }
    #[cfg(not(any(target_os = "macos", target_os = "linux", windows)))]
    {
        CliStatus {
            supported: false,
            installed: false,
            taken: false,
            outdated: false,
            path: String::new(),
        }
    }
}

/// Put the command in /usr/local/bin, asking for an administrator's password if need be.
#[tauri::command]
pub async fn cli_install<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        let status = cli_status(app.clone());
        if status.taken {
            return Err(format!("{TARGET} is another program, so Writan left it alone. Remove or rename it, then try again."));
        }
        let exe = std::env::current_exe()
            .and_then(std::fs::canonicalize)
            .map_err(|e| e.to_string())?;
        let bundle = crate::launch_services::bundle_app_dir(&exe)
            .ok_or("Writan isn't running from an app bundle.")?;
        let script = SCRIPT
            .replace("@BUNDLE_ID@", &app.config().identifier)
            .replace("@APP@", &shell_single_quoted(&bundle.to_string_lossy()));
        tauri::async_runtime::spawn_blocking(move || install_script(&script))
            .await
            .map_err(|e| e.to_string())?
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        Err("Installing the command is only needed on a Mac.".into())
    }
}

#[tauri::command]
pub async fn cli_uninstall<R: Runtime>(app: AppHandle<R>) -> Result<(), String> {
    #[cfg(target_os = "macos")]
    {
        if !cli_status(app).installed {
            return Ok(());
        }
        tauri::async_runtime::spawn_blocking(|| match std::fs::remove_file(TARGET) {
            Ok(()) => Ok(()),
            Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
                as_admin(&format!("rm -f {}", shell_quote(TARGET)))
            }
            Err(e) => Err(e.to_string()),
        })
        .await
        .map_err(|e| e.to_string())?
    }
    #[cfg(not(target_os = "macos"))]
    {
        let _ = app;
        Ok(())
    }
}

#[cfg(target_os = "macos")]
fn install_script(script: &str) -> Result<(), String> {
    use std::os::unix::fs::PermissionsExt;
    let remove_legacy = is_legacy_command(std::path::Path::new(LEGACY_TARGET));
    let direct = (|| -> std::io::Result<()> {
        std::fs::create_dir_all("/usr/local/bin")?;
        let tmp = format!("{TARGET}.writan-installing");
        std::fs::write(&tmp, script)?;
        std::fs::set_permissions(&tmp, std::fs::Permissions::from_mode(0o755))?;
        std::fs::rename(&tmp, TARGET).inspect_err(|_| {
            let _ = std::fs::remove_file(&tmp);
        })?;
        if remove_legacy {
            std::fs::remove_file(LEGACY_TARGET)?;
        }
        Ok(())
    })();
    match direct {
        Ok(()) => Ok(()),
        Err(e) if e.kind() == std::io::ErrorKind::PermissionDenied => {
            // Write it somewhere we can, then copy it into place as an administrator.
            let tmp = std::env::temp_dir().join(format!("writan-cli-{}", std::process::id()));
            std::fs::write(&tmp, script).map_err(|e| e.to_string())?;
            let cleanup = if remove_legacy {
                format!(" && rm -f {}", shell_quote(LEGACY_TARGET))
            } else {
                String::new()
            };
            let result = as_admin(&format!(
                "mkdir -p /usr/local/bin && cp {} {} && chmod 755 {}{}",
                shell_quote(&tmp.to_string_lossy()),
                shell_quote(TARGET),
                shell_quote(TARGET),
                cleanup
            ));
            let _ = std::fs::remove_file(&tmp);
            result
        }
        Err(e) => Err(e.to_string()),
    }
}

/// Run a shell command as an administrator; macOS asks for the password with its own dialog.
#[cfg(target_os = "macos")]
fn as_admin(command: &str) -> Result<(), String> {
    let applescript = format!(
        "do shell script \"{}\" with prompt \"Writan wants to install the writan command.\" with administrator privileges",
        command.replace('\\', "\\\\").replace('"', "\\\"")
    );
    let output = std::process::Command::new("/usr/bin/osascript")
        .args(["-e", &applescript])
        .output()
        .map_err(|e| e.to_string())?;
    if output.status.success() {
        return Ok(());
    }
    let message = String::from_utf8_lossy(&output.stderr);
    // -128: the password dialog was cancelled.
    if message.contains("-128") {
        return Err("cancelled".into());
    }
    Err(message.trim().to_string())
}

#[cfg(any(target_os = "macos", test))]
fn shell_quote(s: &str) -> String {
    format!("'{}'", shell_single_quoted(s))
}

/// `s` for inside single quotes in a shell script.
#[cfg(any(target_os = "macos", test))]
fn shell_single_quoted(s: &str) -> String {
    s.replace('\'', "'\\''")
}

/// A file or folder to open, and the format to open it as: `writan --as docx report.pdf`, or
/// Open as Word document in the file manager's right-click menu (`services.rs`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct OpenRequest {
    pub path: String,
    #[serde(rename = "as", default, skip_serializing_if = "Option::is_none")]
    pub as_format: Option<String>,
}

impl OpenRequest {
    pub fn plain(path: String) -> Self {
        Self {
            path,
            as_format: None,
        }
    }
}

/// What `--as` takes. A PDF opens as `docx`: the app converts it and opens the Word copy.
pub const OPEN_AS: &[&str] = &["docx"];

/// Whether `path` can open as `format`.
pub fn opens_as(path: &std::path::Path, format: &str) -> bool {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    format == "docx" && ext.as_deref() == Some("pdf")
}

/// Files and folders Writan was started with, or a second launch was given (`writan notes.md` on
/// Windows or Linux), made absolute against the directory it was started in. (A Mac hands paths
/// to the running app itself.) `--as docx` applies to the PDFs among them.
pub fn opens_from_args(args: &[String], cwd: &str) -> Vec<OpenRequest> {
    // Options come before `--`; after it, a name starting with a dash is a path.
    let mut options = true;
    let mut as_format: Option<String> = None;
    let mut paths = Vec::new();
    let mut rest = args.iter().skip(1);
    while let Some(arg) = rest.next() {
        if options {
            if arg == "--" {
                options = false;
                continue;
            }
            if arg == "--as" {
                as_format = rest.next().cloned();
                continue;
            }
            if let Some(format) = arg.strip_prefix("--as=") {
                as_format = Some(format.to_string());
                continue;
            }
            if arg.starts_with('-') {
                continue;
            }
        }
        paths.push(arg);
    }
    let as_format = as_format.filter(|f| OPEN_AS.contains(&f.as_str()));
    paths
        .into_iter()
        .filter_map(|arg| std::fs::canonicalize(std::path::Path::new(cwd).join(arg)).ok())
        .map(|p| OpenRequest {
            as_format: as_format.clone().filter(|f| opens_as(&p, f)),
            path: plain_path(&p.to_string_lossy()),
        })
        .collect()
}

/// The extension of the file the Mac command hands the app for `writan --as docx`. Launch
/// Services gives the app only paths, so the command writes the format and the paths into a file
/// in the temporary folder and opens that. The app reads it and deletes it (`read_request`).
pub const REQUEST_EXT: &str = "writan-open";

#[derive(Serialize, Deserialize)]
struct RequestFile {
    #[serde(rename = "as")]
    as_format: String,
    paths: Vec<String>,
}

/// Writes the request file for `paths`, which exist, and returns its path.
pub fn write_request(
    dir: &std::path::Path,
    paths: &[String],
    as_format: &str,
) -> Result<std::path::PathBuf, String> {
    let paths = paths
        .iter()
        .map(|p| std::fs::canonicalize(p).map(|p| p.to_string_lossy().into_owned()))
        .collect::<Result<Vec<_>, _>>()
        .map_err(|e| e.to_string())?;
    let body = serde_json::to_vec(&RequestFile {
        as_format: as_format.into(),
        paths,
    })
    .map_err(|e| e.to_string())?;
    let nanos = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or_default();
    let file = dir.join(format!(
        "writan-{}-{nanos}.{REQUEST_EXT}",
        std::process::id()
    ));
    std::fs::write(&file, body).map_err(|e| e.to_string())?;
    Ok(file)
}

/// The files a request file asks for, after deleting it. `None` for any other file.
#[cfg(any(target_os = "macos", test))]
pub fn read_request(path: &std::path::Path) -> Option<Vec<OpenRequest>> {
    if path.extension()? != REQUEST_EXT {
        return None;
    }
    let request: RequestFile = serde_json::from_slice(&std::fs::read(path).ok()?).ok()?;
    let _ = std::fs::remove_file(path);
    let format = OPEN_AS
        .iter()
        .find(|f| **f == request.as_format)
        .map(|f| f.to_string());
    Some(
        request
            .paths
            .into_iter()
            .map(|p| OpenRequest {
                as_format: format
                    .clone()
                    .filter(|f| opens_as(std::path::Path::new(&p), f)),
                path: p,
            })
            .collect(),
    )
}

/// Windows' canonical paths are verbatim (`\\?\C:\…`), but the open dialog and the rest of the app
/// use `C:\…`; tabs are matched by path, so a double-clicked file that's already open must
/// look the same or it opens twice.
pub(crate) fn plain_path(path: &str) -> String {
    if let Some(rest) = path.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}");
    }
    match path.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.to_string(),
        _ => path.to_string(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn recognizes_only_our_legacy_command() {
        let dir = std::env::temp_dir().join(format!("writan-cli-migration-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let command = dir.join("workspace");
        std::fs::write(
            &command,
            "#!/bin/sh\n# Installed by Workspace\nopen -b com.eliroizman.workspace \"$@\"\n",
        )
        .unwrap();
        assert!(is_legacy_command(&command));
        std::fs::write(&command, "#!/bin/sh\necho another workspace command\n").unwrap();
        assert!(!is_legacy_command(&command));
        std::fs::remove_file(&command).unwrap();
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(
                "/Applications/Workspace.app/Contents/MacOS/workspace",
                &command,
            )
            .unwrap();
            assert!(is_legacy_command(&command));
            std::fs::remove_file(&command).unwrap();
            std::os::unix::fs::symlink("/usr/bin/another-program", &command).unwrap();
            assert!(!is_legacy_command(&command));
        }
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn quotes_for_the_shell() {
        assert_eq!(shell_quote("/tmp/it's here"), "'/tmp/it'\\''s here'");
    }

    #[test]
    fn drops_the_verbatim_prefix() {
        assert_eq!(plain_path(r"\\?\C:\Users\e\a.docx"), r"C:\Users\e\a.docx");
        assert_eq!(
            plain_path(r"\\?\UNC\server\share\a.docx"),
            r"\\server\share\a.docx"
        );
        assert_eq!(plain_path("/home/e/a.docx"), "/home/e/a.docx");
    }

    #[test]
    fn resolves_relative_args() {
        let dir = std::env::temp_dir().join(format!("writan-cli-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.md"), "").unwrap();
        std::fs::write(dir.join("-b.md"), "").unwrap();
        let args = vec![
            "writan".to_string(),
            "a.md".into(),
            "--flag".into(),
            "missing.md".into(),
            ".".into(),
            "--".into(),
            "-b.md".into(),
        ];
        let paths = opens_from_args(&args, &dir.to_string_lossy());
        assert_eq!(paths.len(), 3, "{paths:?}");
        assert!(paths[0].path.ends_with("a.md"));
        assert!(paths[2].path.ends_with("-b.md"));
        assert!(paths.iter().all(|p| p.as_format.is_none()));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn opens_pdfs_as_docx() {
        let dir = std::env::temp_dir().join(format!("writan-cli-as-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("a.PDF"), "").unwrap();
        std::fs::write(dir.join("docx"), "").unwrap();
        std::fs::write(dir.join("b.md"), "").unwrap();
        let args: Vec<String> = ["writan", "--as", "docx", "a.PDF", "b.md"]
            .map(String::from)
            .into();
        let opens = opens_from_args(&args, &dir.to_string_lossy());
        assert_eq!(opens.len(), 2, "{opens:?}");
        assert_eq!(opens[0].as_format.as_deref(), Some("docx"));
        assert!(opens[0].path.ends_with("a.PDF"));
        assert_eq!(opens[1].as_format, None);
        let args: Vec<String> = ["writan", "--as=pptx", "--", "a.PDF"]
            .map(String::from)
            .into();
        let opens = opens_from_args(&args, &dir.to_string_lossy());
        assert_eq!(opens.len(), 1);
        assert_eq!(opens[0].as_format, None);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn hands_the_format_over_in_a_request_file() {
        let dir = std::env::temp_dir().join(format!("writan-cli-request-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let pdf = dir.join("a.pdf");
        std::fs::write(&pdf, "").unwrap();
        let file = write_request(&dir, &[pdf.to_string_lossy().into_owned()], "docx").unwrap();
        assert!(read_request(&pdf).is_none());
        let opens = read_request(&file).unwrap();
        assert_eq!(opens.len(), 1);
        assert_eq!(opens[0].as_format.as_deref(), Some("docx"));
        assert!(!file.exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
