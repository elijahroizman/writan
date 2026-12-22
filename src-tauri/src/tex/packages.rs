//! Finding and installing the packages a document asks for and TeX doesn't have. MiKTeX installs
//! them by itself during a compile. TeX Live (MacTeX, BasicTeX) has `tlmgr`; a Linux
//! distribution's TeX has only the system's own packages, which are the user's to add.

use super::{command, find, run_captured, FMT_DIR_NAME};
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::Duration;
use tauri::{AppHandle, Manager, Runtime};

const SEARCH_TIMEOUT: Duration = Duration::from_secs(60);
const INSTALL_TIMEOUT: Duration = Duration::from_secs(15 * 60);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct MissingFiles {
    files: Vec<String>,
    /// Whether Writan can install them.
    installable: bool,
}

/// TeX Live's `tlmgr` and the folder it manages, by their real paths: a link to it in a folder on
/// the PATH could be pointed elsewhere, and this may run as an administrator. Debian's copy can't install into the system's TeX
/// and has no package database, which is how it's told apart.
fn tlmgr() -> Option<(PathBuf, PathBuf)> {
    if cfg!(windows) {
        return None;
    }
    let program = find("tlmgr")?;
    let real = fs::canonicalize(&program).ok()?;
    let root = real
        .ancestors()
        .find(|dir| dir.join("tlpkg/texlive.tlpdb").is_file())?
        .to_path_buf();
    // It must be the TeX that compiles.
    let engine = fs::canonicalize(find("pdflatex")?).ok()?;
    let program = engine.with_file_name("tlmgr");
    (engine.starts_with(&root) && program.is_file()).then_some((program, root))
}

/// A file TeX can ask for (`siunitx.sty`) or one of its programs (`biber`), safe in a shell line.
fn is_plain_name(name: &str) -> bool {
    !name.starts_with(['-', '.'])
        && !name.is_empty()
        && name
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'+'))
}

fn missing(files: Vec<String>, dir: Option<&Path>) -> Vec<String> {
    let (programs, files): (Vec<_>, Vec<_>) = files
        .into_iter()
        .filter(|f| is_plain_name(f))
        .partition(|f| !f.contains('.'));
    let mut out: Vec<String> = programs.into_iter().filter(|p| find(p).is_none()).collect();
    if files.is_empty() {
        return out;
    }
    let Some(kpsewhich) = find("kpsewhich") else {
        return out;
    };
    let mut cmd = command(&kpsewhich);
    if let Some(dir) = dir.filter(|d| d.is_dir()) {
        cmd.current_dir(dir);
    }
    let Ok(output) = cmd.args(&files).stdin(Stdio::null()).output() else {
        return out;
    };
    let found = String::from_utf8_lossy(&output.stdout);
    out.extend(files.into_iter().filter(|name| {
        !found
            .lines()
            .any(|l| l.trim().rsplit(['/', '\\']).next() == Some(name))
    }));
    out
}

/// The files TeX doesn't have, out of the ones a document asks for.
#[tauri::command]
pub async fn tex_missing_files(files: Vec<String>, dir: Option<PathBuf>) -> MissingFiles {
    tauri::async_runtime::spawn_blocking(move || {
        let files = missing(files, dir.as_deref());
        MissingFiles {
            installable: !files.is_empty() && tlmgr().is_some(),
            files,
        }
    })
    .await
    .unwrap_or(MissingFiles {
        files: Vec::new(),
        installable: false,
    })
}

/// The package that has `file`, from `tlmgr search --file`: a `package:` line, then its files.
fn package_with(output: &str, file: &str) -> Option<String> {
    let mut package = None;
    for line in output.lines() {
        if !line.starts_with(char::is_whitespace) {
            package = line.strip_suffix(':').filter(|p| is_plain_name(p));
        } else if line.trim().rsplit('/').next() == Some(file) {
            if let Some(package) = package {
                return Some(package.to_string());
            }
        }
    }
    None
}

/// Installs, updating tlmgr first when it won't install without that.
fn install_script(tlmgr: &Path, packages: &[String]) -> String {
    let quote = |p: &Path| format!("'{}'", p.to_string_lossy().replace('\'', "'\\''"));
    let program = quote(tlmgr);
    let bin = quote(tlmgr.parent().unwrap_or(Path::new("/")));
    let packages = packages.join(" ");
    format!(
        "PATH={bin}:/usr/bin:/bin:/usr/sbin:/sbin; export PATH; \
         said=$({program} install {packages} 2>&1) && exit 0; \
         case \"$said\" in *'update --self'*) {program} update --self 2>&1 && exec {program} install {packages};; esac; \
         echo \"$said\" >&2; exit 1"
    )
}

fn writable(root: &Path) -> bool {
    tempfile::Builder::new()
        .prefix(".writan-")
        .tempfile_in(root.join("tlpkg"))
        .is_ok()
}

#[cfg(target_os = "macos")]
fn as_admin(script: &str) -> Result<(), String> {
    super::mac::admin(script).map_err(|e| {
        if e == "Cancelled." {
            "Installing the package was cancelled.".into()
        } else {
            format!("Installing the package failed: {e}")
        }
    })
}

#[cfg(target_os = "linux")]
fn as_admin(script: &str) -> Result<(), String> {
    super::pkexec(script, "Installing the package")
}

#[cfg(not(any(target_os = "macos", target_os = "linux")))]
fn as_admin(_script: &str) -> Result<(), String> {
    Err("Install the package with your TeX's package manager.".into())
}

/// Whether only an administrator can change what an install would run: TeX's programs and scripts.
#[cfg(unix)]
fn only_admin_writes(tlmgr: &Path, root: &Path) -> bool {
    use std::os::unix::fs::MetadataExt;
    // Administrators may write through their own group: root's, or `admin` (80) on a Mac.
    let safe = |path: &Path| {
        fs::metadata(path).is_ok_and(|m| {
            let group = m.gid() == 0 || (cfg!(target_os = "macos") && m.gid() == 80);
            m.uid() == 0 && m.mode() & 0o002 == 0 && (m.mode() & 0o020 == 0 || group)
        })
    };
    let script = fs::canonicalize(tlmgr).unwrap_or_default();
    let modules = root.join("tlpkg/TeXLive");
    let files = fs::read_dir(&modules).into_iter().flatten().flatten();
    [tlmgr.to_path_buf(), script, modules.clone()]
        .iter()
        .all(|path| path.ancestors().all(safe))
        && files.map(|f| f.path()).all(|f| safe(&f))
}

#[cfg(not(unix))]
fn only_admin_writes(_tlmgr: &Path, _root: &Path) -> bool {
    false
}

fn install(files: &[String]) -> Result<(), String> {
    let (tlmgr, root) =
        tlmgr().ok_or("Install the package with your system's package manager.".to_string())?;
    let mut packages: Vec<String> = Vec::new();
    let mut unknown = Vec::new();
    for file in files.iter().filter(|f| is_plain_name(f)) {
        let package = if file.contains('.') {
            let mut cmd = command(&tlmgr);
            cmd.args(["search", "--global", "--file"])
                .arg(format!("/{file}"));
            package_with(&run_captured(cmd, "tlmgr", SEARCH_TIMEOUT)?, file)
        } else {
            Some(file.clone())
        };
        match package {
            Some(p) if !packages.contains(&p) => packages.push(p),
            Some(_) => {}
            None => unknown.push(file.as_str()),
        }
    }
    if packages.is_empty() {
        return Err(format!(
            "No TeX Live package has {}. Check how it's spelled.",
            unknown.join(" or ")
        ));
    }
    let script = install_script(&tlmgr, &packages);
    if writable(&root) {
        let mut cmd = Command::new("/bin/sh");
        cmd.args(["-c", &script]);
        run_captured(cmd, "tlmgr", INSTALL_TIMEOUT).map(|_| ())
    } else if only_admin_writes(&tlmgr, &root) {
        as_admin(&script)
    } else {
        Err(format!(
            "Your account can't change {}. Run this in a terminal: tlmgr install {}",
            root.display(),
            packages.join(" ")
        ))
    }
}

/// Installs the packages that have these files, asking for a password if TeX's folder needs one.
#[tauri::command]
pub async fn tex_install_files<R: Runtime>(
    app: AppHandle<R>,
    files: Vec<String>,
) -> Result<(), String> {
    let formats = app
        .path()
        .app_cache_dir()
        .map(|dir| dir.join("tex").join(FMT_DIR_NAME));
    tauri::async_runtime::spawn_blocking(move || {
        install(&files)?;
        // A preamble that couldn't be precompiled for want of a package can be now.
        for entry in formats
            .into_iter()
            .flat_map(fs::read_dir)
            .flatten()
            .flatten()
        {
            if entry.path().extension().is_some_and(|e| e == "skip") {
                let _ = fs::remove_file(entry.path());
            }
        }
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn finds_the_package_that_has_a_file() {
        let said = "tlmgr: package repository https://example.org/tlnet (verified)\nsiunitx-extra:\n\ttexmf-dist/tex/latex/x/notsiunitx.sty\nsiunitx:\n\ttexmf-dist/tex/latex/siunitx/siunitx.sty\n";
        assert_eq!(
            package_with(said, "siunitx.sty").as_deref(),
            Some("siunitx")
        );
        assert_eq!(package_with(said, "cleveref.sty"), None);
    }

    #[test]
    fn only_plain_names_reach_a_shell() {
        assert!(is_plain_name("tikz-cd.sty") && is_plain_name("biber"));
        for name in [
            "",
            "a b.sty",
            "$(id).sty",
            "../a.sty",
            "-h",
            "a;b.sty",
            "a'b.sty",
        ] {
            assert!(!is_plain_name(name), "{name}");
        }
    }

    #[cfg(unix)]
    #[test]
    fn updates_tlmgr_first_when_it_asks() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let bin = dir.path().join("it's bin");
        fs::create_dir(&bin).unwrap();
        let tlmgr = bin.join("tlmgr");
        fs::write(&tlmgr, "#!/bin/sh\ncd \"$(dirname \"$0\")\"\necho \"$*\" >> calls\ncase \"$1\" in update) touch new;; *) [ -e new ] || { echo 'Please update the package manager first, via: tlmgr update --self'; exit 1; };; esac\n").unwrap();
        fs::set_permissions(&tlmgr, fs::Permissions::from_mode(0o755)).unwrap();
        let script = install_script(&tlmgr, &["siunitx".into(), "cleveref".into()]);
        let run = Command::new("/bin/sh")
            .args(["-c", &script])
            .status()
            .unwrap();
        assert!(run.success());
        assert_eq!(
            fs::read_to_string(bin.join("calls")).unwrap(),
            "install siunitx cleveref\nupdate --self\ninstall siunitx cleveref\n"
        );
    }
}
