//! The LaTeX plugin compiles with the TeX that's installed on the system (MacTeX on a Mac,
//! MiKTeX or TeX Live on Windows). This finds it, runs it, and installs it when it's missing.
//!
//! A compile copies the editor's text to `<cache>/tex/<tab>/<job>.tex` and runs the engine
//! from the document's own folder, so `\input` and `\includegraphics` find the files beside it,
//! while the .aux, .log and .pdf go to the cache instead of next to the user's file. The .aux
//! stays between compiles, so references settle without running TeX twice every time.

// Installing is for macOS and Windows only.
#![cfg_attr(
    not(any(target_os = "macos", windows)),
    allow(dead_code, unused_imports)
)]

mod bib;
pub mod packages;
pub mod project;
pub mod sync;

use std::collections::HashMap;
use std::ffi::OsString;
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde::Serialize;
use sha2::{Digest, Sha256};
use tauri::http::header;
use tauri::ipc::Response;
use tauri::{AppHandle, Emitter, Manager, Runtime};

const ENGINES: [&str; 3] = ["pdflatex", "xelatex", "lualatex"];
/// A runaway document (an endless loop in a macro) is stopped after this long.
const COMPILE_TIMEOUT: Duration = Duration::from_secs(120);
const MAX_RUNS: usize = 4;
const TEX_CANCELLED_ERR: &str = "TEX_CANCELLED";
const MAX_PREAMBLE_FMT_BYTES: usize = 64 * 1024;
const TEX_CACHE_TTL: Duration = Duration::from_secs(14 * 24 * 60 * 60);
const TEX_CACHE_MAX_BYTES: u64 = 256 * 1024 * 1024;
const PRUNE_INTERVAL_SECS: u64 = 600;
const FMT_DIR_NAME: &str = "_fmt";

static BIN_CACHE: LazyLock<Mutex<HashMap<String, PathBuf>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

struct TabBuildState {
    generation: u64,
    active_req_id: u64,
    cancelled_up_to: u64,
    active_fmt: Option<String>,
    cancel_tx: Option<tokio::sync::watch::Sender<bool>>,
    lock: Arc<tokio::sync::Mutex<()>>,
}

static ACTIVE_BUILDS: LazyLock<Mutex<HashMap<String, TabBuildState>>> =
    LazyLock::new(|| Mutex::new(HashMap::new()));

static LAST_PRUNE_SECS: AtomicU64 = AtomicU64::new(0);

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct TexStatus {
    installed: bool,
    distribution: Option<String>,
    engines: Vec<String>,
}

#[derive(Clone, Serialize)]
#[serde(rename_all = "camelCase")]
struct Progress {
    stage: &'static str,
    received: u64,
    total: u64,
}

/// Folders TeX may be in. An app started from the Dock or Start menu doesn't get the shell's
/// PATH (and one started before TeX was installed has an old one), so the usual places are
/// checked too.
fn search_dirs() -> Vec<PathBuf> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    #[cfg(target_os = "macos")]
    {
        dirs.push("/Library/TeX/texbin".into());
        dirs.extend(texlive_bins(
            Path::new("/usr/local/texlive"),
            "universal-darwin",
        ));
        dirs.push("/opt/homebrew/bin".into());
        dirs.push("/usr/local/bin".into());
    }
    #[cfg(windows)]
    {
        if let Some(local) = std::env::var_os("LOCALAPPDATA") {
            dirs.push(PathBuf::from(local).join(r"Programs\MiKTeX\miktex\bin\x64"));
        }
        for var in ["ProgramFiles", "ProgramFiles(x86)"] {
            if let Some(programs) = std::env::var_os(var) {
                dirs.push(PathBuf::from(programs).join(r"MiKTeX\miktex\bin\x64"));
            }
        }
        dirs.extend(texlive_bins(Path::new(r"C:\texlive"), "windows"));
        dirs.extend(texlive_bins(Path::new(r"C:\texlive"), "win64"));
        dirs.extend(texlive_bins(Path::new(r"C:\texlive"), "win32"));
    }
    #[cfg(not(any(target_os = "macos", windows)))]
    {
        let platform = if cfg!(target_arch = "aarch64") {
            "aarch64-linux"
        } else {
            "x86_64-linux"
        };
        dirs.extend(texlive_bins(Path::new("/usr/local/texlive"), platform));
    }
    if let Some(path) = std::env::var_os("PATH") {
        dirs.extend(std::env::split_paths(&path));
    }
    dirs
}

/// `<root>/<year>/bin/<platform>`, newest year first.
fn texlive_bins(root: &Path, platform: &str) -> Vec<PathBuf> {
    let Ok(entries) = fs::read_dir(root) else {
        return Vec::new();
    };
    let mut years: Vec<PathBuf> = entries
        .flatten()
        .map(|e| e.path())
        .filter(|p| {
            p.file_name()
                .and_then(|n| n.to_str())
                .is_some_and(|n| n.len() == 4 && n.bytes().all(|b| b.is_ascii_digit()))
        })
        .collect();
    years.sort();
    years
        .into_iter()
        .rev()
        .map(|y| y.join("bin").join(platform))
        .collect()
}

fn exe(name: &str) -> String {
    if cfg!(windows) {
        format!("{name}.exe")
    } else {
        name.to_string()
    }
}

fn invalidate_bin_cache() {
    BIN_CACHE.lock().unwrap_or_else(|e| e.into_inner()).clear();
}

/// The folder holding a TeX program, and the program's path (cached across compiles).
fn find(name: &str) -> Option<PathBuf> {
    let cached = BIN_CACHE
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(name)
        .cloned();
    if let Some(cached) = cached {
        if cached.is_file() {
            return Some(cached);
        }
        BIN_CACHE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .remove(name);
    }
    let file = exe(name);
    let found = search_dirs()
        .into_iter()
        .map(|dir| dir.join(&file))
        .find(|p| p.is_file());
    if let Some(ref path) = found {
        BIN_CACHE
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(name.to_string(), path.clone());
    }
    found
}

/// A command that doesn't flash a console window on Windows.
fn command(program: &Path) -> Command {
    #[allow(unused_mut)]
    let mut cmd = Command::new(program);
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    // TeX's own programs (bibtex, kpsewhich) must be the ones beside the engine.
    if let Some(dir) = program.parent().filter(|d| !d.as_os_str().is_empty()) {
        let mut path = OsString::from(dir.as_os_str());
        if let Some(old) = std::env::var_os("PATH") {
            path.push(if cfg!(windows) { ";" } else { ":" });
            path.push(old);
        }
        cmd.env("PATH", path);
    }
    cmd
}

/// "TeX Live 2026" or "MiKTeX 25.12", from the first line of `pdflatex --version`.
fn distribution(engine: &Path) -> Option<String> {
    let output = command(engine)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .ok()?;
    let text = String::from_utf8_lossy(&output.stdout);
    let first = text.lines().next()?;
    let start = first.rfind('(')? + 1;
    let end = first[start..].find(')')? + start;
    Some(first[start..end].trim().to_string()).filter(|s| !s.is_empty())
}

/// Whether an engine is MiKTeX's, remembered per program so each compile doesn't ask again.
fn is_miktex(program: &Path) -> bool {
    static SEEN: std::sync::Mutex<Vec<(PathBuf, bool)>> = std::sync::Mutex::new(Vec::new());
    let mut seen = SEEN.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((_, miktex)) = seen.iter().find(|(p, _)| p == program) {
        return *miktex;
    }
    let miktex = distribution(program).is_some_and(|d| d.contains("MiKTeX"));
    seen.push((program.to_path_buf(), miktex));
    miktex
}

fn status() -> TexStatus {
    let engines: Vec<String> = ENGINES
        .iter()
        .filter(|e| find(e).is_some())
        .map(|e| e.to_string())
        .collect();
    let distribution = engines
        .first()
        .and_then(|e| find(e))
        .and_then(|p| distribution(&p));
    TexStatus {
        installed: !engines.is_empty(),
        distribution,
        engines,
    }
}

#[tauri::command]
pub async fn tex_status() -> TexStatus {
    tauri::async_runtime::spawn_blocking(status)
        .await
        .unwrap_or(TexStatus {
            installed: false,
            distribution: None,
            engines: Vec::new(),
        })
}

/// A tab id or file stem, reduced to characters that are safe in a folder name and to TeX.
pub(crate) fn safe_name(name: &str, fallback: &str) -> String {
    let cleaned: String = name
        .chars()
        .filter(|c| c.is_ascii_alphanumeric() || *c == '-' || *c == '_')
        .take(64)
        .collect();
    if cleaned.is_empty() {
        fallback.to_string()
    } else {
        cleaned
    }
}

enum RunError {
    Cancelled,
    Failed(String),
}

impl From<RunError> for String {
    fn from(err: RunError) -> Self {
        match err {
            RunError::Cancelled => TEX_CANCELLED_ERR.to_string(),
            RunError::Failed(msg) => msg,
        }
    }
}

async fn wait_cancelled(cancel_rx: &mut tokio::sync::watch::Receiver<bool>) {
    if *cancel_rx.borrow() {
        return;
    }
    while cancel_rx.changed().await.is_ok() {
        if *cancel_rx.borrow() {
            return;
        }
    }
    // Sender dropped without cancelling: never fire cancellation spuriously.
    std::future::pending::<()>().await;
}

/// Runs a program with event-driven wait, killing it immediately on cancellation or COMPILE_TIMEOUT.
async fn run_cancellable(
    cmd: Command,
    cancel_rx: &mut tokio::sync::watch::Receiver<bool>,
) -> Result<bool, RunError> {
    if *cancel_rx.borrow() {
        return Err(RunError::Cancelled);
    }
    let mut tokio_cmd = tokio::process::Command::from(cmd);
    tokio_cmd
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .kill_on_drop(true);
    let mut child = tokio_cmd.spawn().map_err(|e| {
        if e.kind() == std::io::ErrorKind::NotFound {
            invalidate_bin_cache();
        }
        RunError::Failed(format!("Couldn't start TeX: {e}"))
    })?;
    tokio::select! {
        res = child.wait() => {
            let status = res.map_err(|e| RunError::Failed(e.to_string()))?;
            Ok(status.success())
        }
        () = wait_cancelled(cancel_rx) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err(RunError::Cancelled)
        }
        () = tokio::time::sleep(COMPILE_TIMEOUT) => {
            let _ = child.kill().await;
            let _ = child.wait().await;
            Err(RunError::Failed("TeX took more than two minutes and was stopped.".into()))
        }
    }
}

fn read_lossy(path: &Path) -> String {
    fs::read(path)
        .map(|b| String::from_utf8_lossy(&b).into_owned())
        .unwrap_or_default()
}

// rerunfilecheck reports a changed file as a warning ("File `x.out' has changed.") and an
// unchanged one as info. Its other warnings (an ignored option) appear on every run. Matching its "(rerunfilecheck)" line prefix, which both use, made every
// hyperref document run LaTeX the maximum number of times.
fn needs_rerun(log: &str) -> bool {
    log.contains("Rerun to get")
        || log.contains("Label(s) may have changed")
        || log.contains("Please rerun LaTeX")
        || log.contains("Rerun LaTeX")
        || log.lines().any(|line| {
            line.starts_with("Package rerunfilecheck Warning: File ")
                && line.contains("has changed")
        })
}

/// Whether a first compile of `source` (no `.aux` yet) will likely run LaTeX more than once:
/// labels, references, citations, contents lists and hyperref's outlines all settle on a rerun.
fn likely_reruns(source: &str) -> bool {
    const NEEDLES: &[&str] = &[
        "\\label",
        "\\ref",
        "\\eqref",
        "\\pageref",
        "\\autoref",
        "\\cref",
        "\\Cref",
        "\\cite",
        "\\tableofcontents",
        "\\listoffigures",
        "\\listoftables",
        "hyperref",
    ];
    source
        .lines()
        .any(|line| NEEDLES.iter().any(|n| strip_comment(line).contains(n)))
}

fn sha256_str(input: &str) -> String {
    let digest = Sha256::digest(input.as_bytes());
    let mut hex = String::with_capacity(64);
    for b in digest {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn strip_comment(line: &str) -> &str {
    let bytes = line.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == b'%' {
            return &line[..i];
        }
        i += 1;
    }
    line
}

/// Whether `source` references external files beside the document (so source-hash skip must not bypass recompiles).
fn has_external_deps(source: &str) -> bool {
    const NEEDLES: &[&str] = &[
        "\\input",
        "\\include",
        "\\subfile",
        "\\bibliography",
        "\\addbibresource",
        "\\includegraphics",
        "\\lstinputlisting",
        "\\verbatiminput",
        "\\import",
        "\\subimport",
        "\\pgfplotstableread",
        "\\csvreader",
        "\\DTLloaddb",
        "\\CatchFileDef",
        "\\openin",
        "\\externaldocument",
    ];
    for line in source.lines() {
        let code = strip_comment(line);
        if NEEDLES.iter().any(|n| code.contains(n)) {
            return true;
        }
    }
    false
}

/// Splits a LaTeX source into `(preamble, body, body_line_offset)` when safe to precompile as a `.fmt`.
/// Returns `None` when the preamble is too small, lacks `\usepackage`, or uses directives incompatible with `.fmt`.
fn split_preamble(source: &str) -> Option<(&str, &str, usize)> {
    const UNSAFE_IN_FMT: &[&str] = &[
        "\\input",
        "\\include",
        "\\subfile",
        "\\filecontents",
        "\\dump",
        "\\endofdump",
        "\\write18",
        "\\includeonly",
        "\\import",
        "\\subimport",
        "\\externaldocument",
        "\\IfFileExists",
        "\\InputIfFileExists",
        "\\openin",
    ];
    let mut offset = 0usize;
    let mut split_at = None;
    for (line_no, chunk) in source.split_inclusive('\n').enumerate() {
        let code = strip_comment(chunk).trim_start();
        if code.starts_with("\\begin{document}") {
            split_at = Some((offset, line_no));
            break;
        }
        offset += chunk.len();
    }
    let (pos, body_line_offset) = split_at?;
    let preamble = &source[..pos];
    let body = &source[pos..];
    if preamble.is_empty() || preamble.len() > MAX_PREAMBLE_FMT_BYTES {
        return None;
    }
    let mut has_docclass = false;
    let mut has_usepackage = false;
    for line in preamble.lines() {
        let code = strip_comment(line);
        if code.contains("\\documentclass") {
            has_docclass = true;
        }
        if code.contains("\\usepackage") {
            has_usepackage = true;
        }
        if UNSAFE_IN_FMT.iter().any(|u| code.contains(u)) {
            return None;
        }
    }
    if !has_docclass || !has_usepackage {
        return None;
    }
    Some((preamble, body, body_line_offset))
}

/// Scans `root` for local TeX/style files. Returns `None` if the tree is too deep or large to
/// establish dependency freshness safely (caller then bypasses `.fmt` and source-hash shortcuts).
fn local_tex_files(root: &Path) -> Option<Vec<(String, u64, u128)>> {
    const LOCAL_EXTS: &[&str] = &[
        "sty", "cls", "def", "clo", "cfg", "ltx", "tex", "bib", "bst",
    ];
    const MAX_DEPTH: usize = 8;
    const MAX_ENTRIES: usize = 512;
    // Every entry counts, not only TeX files: a document in a big folder (a home folder, a
    // project with a build tree) gives up here instead of walking thousands of files per compile.
    const MAX_VISITED: usize = 4096;
    let mut out = Vec::new();
    let mut visited = 0usize;
    let mut stack = vec![(root.to_path_buf(), 0usize)];
    while let Some((dir, depth)) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            visited += 1;
            if visited > MAX_VISITED {
                return None;
            }
            let name = entry.file_name();
            let Some(name_str) = name.to_str() else {
                continue;
            };
            if name_str.starts_with('.')
                || matches!(name_str, "node_modules" | "target" | "__pycache__")
            {
                continue;
            }
            let Ok(mut ft) = entry.file_type() else {
                continue;
            };
            let path = entry.path();
            let linked = ft.is_symlink();
            if linked {
                // A linked package must count by its target's size and time, or editing it
                // leaves a stale `.fmt`. A linked folder could loop: freshness is then unknown.
                let Ok(target) = fs::metadata(&path) else {
                    continue;
                };
                if target.is_dir() {
                    return None;
                }
                ft = target.file_type();
            }
            if ft.is_dir() {
                if depth >= MAX_DEPTH {
                    return None;
                }
                stack.push((path, depth + 1));
                continue;
            }
            if !ft.is_file() {
                continue;
            }
            let Some(ext) = Path::new(name_str).extension().and_then(|e| e.to_str()) else {
                continue;
            };
            if !LOCAL_EXTS.iter().any(|e| ext.eq_ignore_ascii_case(e)) {
                continue;
            }
            // Follows a symlink, unlike `entry.metadata()`.
            let Ok(meta) = fs::metadata(&path) else {
                continue;
            };
            let mut rel = path
                .strip_prefix(root)
                .unwrap_or(&path)
                .to_string_lossy()
                .into_owned();
            if linked {
                // Pointing the link at another package of the same size and time changes the key.
                let Ok(target) = fs::canonicalize(&path) else {
                    return None;
                };
                rel.push_str(" -> ");
                rel.push_str(&target.to_string_lossy());
            }
            let mtime = meta
                .modified()
                .ok()
                .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                .map_or(0u128, |d| d.as_nanos());
            out.push((rel, meta.len(), mtime));
            if out.len() >= MAX_ENTRIES {
                return None;
            }
        }
    }
    out.sort();
    Some(out)
}

fn preamble_fmt_key(
    program: &Path,
    cwd: &Path,
    job: &str,
    local_files: &[(String, u64, u128)],
    preamble: &str,
) -> String {
    let mut hasher = Sha256::new();
    hasher.update(program.to_string_lossy().as_bytes());
    hasher.update(b"\0");
    if let Ok(meta) = fs::metadata(program) {
        hasher.update(meta.len().to_le_bytes());
        let mtime = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map_or(0u128, |d| d.as_nanos());
        hasher.update(mtime.to_le_bytes());
    }
    hasher.update(b"\0");
    hasher.update(job.as_bytes());
    hasher.update(b"\0");
    if !local_files.is_empty() {
        hasher.update(cwd.to_string_lossy().as_bytes());
        hasher.update(b"\0");
        for (name, len, mtime) in local_files {
            hasher.update(name.as_bytes());
            hasher.update(b"\0");
            hasher.update(len.to_le_bytes());
            hasher.update(mtime.to_le_bytes());
        }
    }
    hasher.update(b"\0");
    hasher.update(preamble.as_bytes());
    let digest = hasher.finalize();
    let mut hex = String::with_capacity(16);
    for b in &digest[..8] {
        use std::fmt::Write as _;
        let _ = write!(&mut hex, "{b:02x}");
    }
    hex
}

fn fmt_log_has_format_error(log: &str) -> bool {
    log.contains("Fatal format file error")
        || log.contains("I'm stymied")
        || log.contains("doesn't match the pool")
        || log.contains("can't find the format file")
}

/// Ensures a precompiled `.fmt` exists for `preamble` (pdflatex only). Returns the stem path for `-fmt=`.
async fn ensure_preamble_fmt(
    build_root: &Path,
    safe_tab: &str,
    ctx: &CompileCtx<'_>,
    local_files: &[(String, u64, u128)],
    preamble: &str,
    build_now: bool,
    cancel_rx: &mut tokio::sync::watch::Receiver<bool>,
) -> Result<Option<PathBuf>, RunError> {
    let fmt_dir = build_root.join(FMT_DIR_NAME);
    if fs::create_dir_all(&fmt_dir).is_err() {
        return Ok(None);
    }
    let key = format!(
        "pdflatex-{}",
        preamble_fmt_key(ctx.program, ctx.cwd, ctx.job, local_files, preamble)
    );
    let fmt_path = fmt_dir.join(format!("{key}.fmt"));
    let skip_path = fmt_dir.join(format!("{key}.skip"));
    // The preamble key of this tab's last compile: one small file per tab, removed with its build folder.
    let seen_path = ctx.build.join(".writan-preamble");
    // Register active format BEFORE checking existence so the pruner cannot delete it in the gap.
    set_tab_active_fmt(safe_tab, Some(key.clone()));
    if fmt_path.is_file() {
        return Ok(Some(fmt_dir.join(&key)));
    }
    if skip_path.is_file() {
        set_tab_active_fmt(safe_tab, None);
        return Ok(None);
    }
    // Building the `.fmt` is an extra `pdflatex -ini` run that loads the preamble once. It pays
    // off when LaTeX then runs more than once with it. A single-pass compile with a preamble not
    // seen before (a document compiled once, or each edit while typing in the preamble) would
    // only be slower, so that compile marks the preamble seen and the next one builds the `.fmt`.
    if !build_now && fs::read_to_string(&seen_path).ok().as_deref() != Some(key.as_str()) {
        let _ = fs::write(&seen_path, &key);
        set_tab_active_fmt(safe_tab, None);
        return Ok(None);
    }
    let Ok(stage) = tempfile::Builder::new()
        .prefix(".fmt-stage-")
        .tempdir_in(&fmt_dir)
    else {
        set_tab_active_fmt(safe_tab, None);
        return Ok(None);
    };
    let pre_tex = stage.path().join("preamble.tex");
    let mut content = String::with_capacity(preamble.len() + 8);
    content.push_str(preamble);
    if !content.ends_with('\n') {
        content.push('\n');
    }
    content.push_str("\\dump\n");
    if fs::write(&pre_tex, content).is_err() {
        set_tab_active_fmt(safe_tab, None);
        return Ok(None);
    }
    let mut cmd = command(ctx.program);
    // Run `-ini` with the document's real `-jobname` so `\jobname` in the preamble matches a full compile.
    cmd.current_dir(ctx.cwd)
        .arg("-ini")
        .arg("-interaction=nonstopmode")
        .arg(format!("-output-directory={}", stage.path().display()))
        .arg(format!("-jobname={}", ctx.job))
        .arg(if ctx.miktex {
            "--restrict-write18"
        } else {
            "-shell-restricted"
        });
    if ctx.miktex {
        cmd.arg("--enable-installer");
    }
    cmd.arg("&pdflatex").arg(&pre_tex);
    let ok = match run_cancellable(cmd, cancel_rx).await {
        Ok(ok) => ok,
        Err(RunError::Cancelled) => {
            set_tab_active_fmt(safe_tab, None);
            return Err(RunError::Cancelled);
        }
        Err(RunError::Failed(_)) => {
            let _ = fs::write(&skip_path, b"");
            set_tab_active_fmt(safe_tab, None);
            return Ok(None);
        }
    };
    let produced = stage.path().join(format!("{}.fmt", ctx.job));
    if ok && produced.is_file() {
        if fs::rename(&produced, &fmt_path).is_ok() || fmt_path.is_file() {
            return Ok(Some(fmt_dir.join(&key)));
        }
    } else {
        let _ = fs::write(&skip_path, b"");
    }
    set_tab_active_fmt(safe_tab, None);
    Ok(None)
}

fn dir_size(path: &Path) -> u64 {
    if let Ok(meta) = fs::symlink_metadata(path) {
        if meta.is_file() {
            return meta.len();
        }
    }
    let mut total = 0u64;
    let Ok(entries) = fs::read_dir(path) else {
        return 0;
    };
    for entry in entries.flatten() {
        let p = entry.path();
        if let Ok(ft) = entry.file_type() {
            if ft.is_dir() {
                total += dir_size(&p);
            } else if ft.is_file() {
                total += entry.metadata().map_or(0, |m| m.len());
            }
        }
    }
    total
}

fn entry_mtime(path: &Path) -> SystemTime {
    fs::metadata(path)
        .and_then(|m| m.modified())
        .unwrap_or(UNIX_EPOCH)
}

fn active_tab_keys() -> Vec<String> {
    ACTIVE_BUILDS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .iter()
        .filter(|(_, s)| s.cancel_tx.is_some())
        .map(|(k, _)| k.clone())
        .collect()
}

fn is_entry_active_locked(
    map: &HashMap<String, TabBuildState>,
    path: &Path,
    build_root: &Path,
    active_fmt_name: Option<&str>,
) -> bool {
    if path.parent() == Some(build_root.join(FMT_DIR_NAME).as_path()) {
        let Some(fname) = path.file_name().and_then(|n| n.to_str()) else {
            return false;
        };
        if fname.starts_with(".fmt-stage-") || active_fmt_name.is_some_and(|a| fname.starts_with(a))
        {
            return true;
        }
        return map.values().any(|s| {
            s.cancel_tx.is_some()
                && s.active_fmt
                    .as_deref()
                    .is_some_and(|a| fname.starts_with(a))
        });
    }
    let Some(tab_name) = path.file_name().and_then(|n| n.to_str()) else {
        return false;
    };
    map.get(tab_name).is_some_and(|s| s.cancel_tx.is_some())
}

fn is_entry_currently_active(
    path: &Path,
    build_root: &Path,
    active_fmt_name: Option<&str>,
) -> bool {
    let map = ACTIVE_BUILDS.lock().unwrap_or_else(|e| e.into_inner());
    is_entry_active_locked(&map, path, build_root, active_fmt_name)
}

/// Atomically verifies `path` is still idle under `ACTIVE_BUILDS` and removes it, preventing
/// TOCTOU races against newly-registering tab builds or `.fmt` lookups.
fn remove_if_idle(
    path: &Path,
    is_dir: bool,
    build_root: &Path,
    protected_tabs: &[String],
    active_fmt_name: Option<&str>,
) -> bool {
    let map = ACTIVE_BUILDS.lock().unwrap_or_else(|e| e.into_inner());
    if path.parent() == Some(build_root) {
        if let Some(tab_name) = path.file_name().and_then(|n| n.to_str()) {
            if protected_tabs.iter().any(|t| t == tab_name) {
                return false;
            }
        }
    }
    if is_entry_active_locked(&map, path, build_root, active_fmt_name) {
        return false;
    }
    if is_dir {
        let _ = fs::remove_dir_all(path);
    } else {
        let _ = fs::remove_file(path);
    }
    true
}

fn set_tab_active_fmt(safe_key: &str, fmt_name: Option<String>) {
    let mut map = ACTIVE_BUILDS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(state) = map.get_mut(safe_key) {
        state.active_fmt = fmt_name;
    }
}

/// Removes all auxiliary artifacts (including `\include`-generated `chapter.aux` files) in `build`
/// before falling back from a failed `.fmt` pass to a clean full compile.
fn clean_aux_files(build: &Path) {
    const AUX_EXTS: &[&str] = &[
        "pdf", "aux", "out", "toc", "lof", "lot", "bbl", "bcf", "nav", "snm", "vrb", "idx", "ilg",
        "ind",
    ];
    bib::forget(build);
    let mut stack = vec![build.to_path_buf()];
    while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else {
            continue;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if let Ok(ft) = entry.file_type() {
                if ft.is_dir() {
                    stack.push(path);
                } else if ft.is_file()
                    && path
                        .extension()
                        .and_then(|e| e.to_str())
                        .is_some_and(|e| AUX_EXTS.iter().any(|a| e.eq_ignore_ascii_case(a)))
                {
                    let _ = fs::remove_file(&path);
                }
            }
        }
    }
}

fn prune_tex_cache_now(
    build_root: &Path,
    protected_tabs: &[String],
    active_fmt_name: Option<&str>,
    ttl: Duration,
    max_bytes: u64,
) {
    let now = SystemTime::now();
    let mut protected_bytes = 0u64;
    let mut candidates: Vec<(PathBuf, bool, SystemTime, u64)> = Vec::new();
    let Ok(entries) = fs::read_dir(build_root) else {
        return;
    };
    for entry in entries.flatten() {
        let name = entry.file_name();
        let name_str = name.to_string_lossy();
        let path = entry.path();
        if name_str == FMT_DIR_NAME {
            if let Ok(fmt_entries) = fs::read_dir(&path) {
                for fe in fmt_entries.flatten() {
                    let fp = fe.path();
                    let size = dir_size(&fp);
                    if is_entry_currently_active(&fp, build_root, active_fmt_name) {
                        protected_bytes = protected_bytes.saturating_add(size);
                        continue;
                    }
                    let mtime = entry_mtime(&fp);
                    let is_dir = fe.file_type().is_ok_and(|t| t.is_dir());
                    candidates.push((fp, is_dir, mtime, size));
                }
            }
            continue;
        }
        let size = dir_size(&path);
        if protected_tabs.iter().any(|t| t == name_str.as_ref())
            || is_entry_currently_active(&path, build_root, active_fmt_name)
        {
            protected_bytes = protected_bytes.saturating_add(size);
            continue;
        }
        let mtime = entry_mtime(&path);
        let is_dir = entry.file_type().is_ok_and(|t| t.is_dir());
        candidates.push((path, is_dir, mtime, size));
    }

    // 1. Delete idle entries older than TTL atomically under ACTIVE_BUILDS.
    let mut remaining = Vec::new();
    let mut total_bytes = protected_bytes;
    for item in candidates {
        let expired = now.duration_since(item.2).is_ok_and(|age| age > ttl);
        if expired {
            if !remove_if_idle(&item.0, item.1, build_root, protected_tabs, active_fmt_name) {
                total_bytes = total_bytes.saturating_add(item.3);
            }
        } else {
            total_bytes = total_bytes.saturating_add(item.3);
            remaining.push(item);
        }
    }

    // 2. If total (including protected active entries) exceeds max_bytes, delete oldest idle entries.
    if total_bytes > max_bytes {
        remaining.sort_by_key(|item| item.2);
        for item in remaining {
            if total_bytes <= max_bytes {
                break;
            }
            if remove_if_idle(&item.0, item.1, build_root, protected_tabs, active_fmt_name) {
                total_bytes = total_bytes.saturating_sub(item.3);
            }
        }
    }
}

fn maybe_prune_tex_cache(build_root: PathBuf, active_tab: String, active_fmt_name: Option<String>) {
    let now_secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let prev = LAST_PRUNE_SECS.load(Ordering::Relaxed);
    if now_secs.saturating_sub(prev) < PRUNE_INTERVAL_SECS {
        return;
    }
    if LAST_PRUNE_SECS
        .compare_exchange(prev, now_secs, Ordering::Relaxed, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    let _ = std::thread::Builder::new()
        .name("tex-cache-prune".into())
        .spawn(move || {
            let mut protected = active_tab_keys();
            if !protected.iter().any(|t| t == &active_tab) {
                protected.push(active_tab);
            }
            prune_tex_cache_now(
                &build_root,
                &protected,
                active_fmt_name.as_deref(),
                TEX_CACHE_TTL,
                TEX_CACHE_MAX_BYTES,
            );
        });
}

fn begin_tab_compile(
    safe_key: &str,
    request_id: Option<u64>,
) -> Option<(
    u64,
    tokio::sync::watch::Receiver<bool>,
    Arc<tokio::sync::Mutex<()>>,
)> {
    let mut map = ACTIVE_BUILDS.lock().unwrap_or_else(|e| e.into_inner());
    let state = map
        .entry(safe_key.to_string())
        .or_insert_with(|| TabBuildState {
            generation: 0,
            active_req_id: 0,
            cancelled_up_to: 0,
            active_fmt: None,
            cancel_tx: None,
            lock: Arc::new(tokio::sync::Mutex::new(())),
        });
    if let Some(req_id) = request_id {
        if req_id > 0 && req_id <= state.cancelled_up_to {
            return None;
        }
        state.active_req_id = req_id;
    }
    if let Some(prev) = state.cancel_tx.take() {
        let _ = prev.send(true);
    }
    state.generation += 1;
    let generation = state.generation;
    let (tx, rx) = tokio::sync::watch::channel(false);
    state.cancel_tx = Some(tx);
    Some((generation, rx, Arc::clone(&state.lock)))
}

fn finish_tab_compile(safe_key: &str, generation: u64) {
    let mut map = ACTIVE_BUILDS.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(state) = map.get_mut(safe_key) {
        if state.generation == generation {
            state.cancel_tx = None;
            state.active_fmt = None;
        }
    }
}

fn cancel_tab_compile(safe_key: &str, request_id: Option<u64>) {
    let mut map = ACTIVE_BUILDS.lock().unwrap_or_else(|e| e.into_inner());
    let state = map
        .entry(safe_key.to_string())
        .or_insert_with(|| TabBuildState {
            generation: 0,
            active_req_id: 0,
            cancelled_up_to: 0,
            active_fmt: None,
            cancel_tx: None,
            lock: Arc::new(tokio::sync::Mutex::new(())),
        });
    if let Some(req_id) = request_id {
        if req_id > 0 {
            state.cancelled_up_to = state.cancelled_up_to.max(req_id);
            if state.active_req_id == 0 || state.active_req_id <= req_id {
                if let Some(tx) = state.cancel_tx.take() {
                    let _ = tx.send(true);
                }
            }
            return;
        }
    }
    if let Some(tx) = state.cancel_tx.take() {
        let _ = tx.send(true);
    }
}

struct CompileCtx<'a> {
    program: &'a Path,
    miktex: bool,
    cwd: &'a Path,
    build: &'a Path,
    job: &'a str,
    tex: &'a Path,
    log_path: &'a Path,
}

/// Runs LaTeX until its references settle, with BibTeX or Biber after the first run if the
/// bibliography changed. Returns whether the last run had no errors, and what's wrong with the
/// bibliography as log lines.
async fn run_compile_passes(
    ctx: &CompileCtx<'_>,
    fmt_stem: Option<&Path>,
    cancel_rx: &mut tokio::sync::watch::Receiver<bool>,
) -> Result<(bool, String), RunError> {
    let latex = || {
        let mut cmd = command(ctx.program);
        // One message per log line, so errors can be read back (TeX Live wraps at 79 otherwise).
        cmd.current_dir(ctx.cwd)
            .env("max_print_line", "10000")
            .env("error_line", "254")
            .env("half_error_line", "238")
            .arg("-interaction=nonstopmode")
            .arg("-file-line-error")
            .arg("-synctex=1")
            .arg(format!("-output-directory={}", ctx.build.display()));
        if let Some(fmt) = fmt_stem {
            cmd.arg(format!("-fmt={}", fmt.display()));
        }
        // \write18 may run only TeX's own safe list of programs, even if the TeX installation is set
        // to allow any (people do that for minted): opening a downloaded .tex mustn't run commands.
        cmd.arg(if ctx.miktex {
            "--restrict-write18"
        } else {
            "-shell-restricted"
        });
        if ctx.miktex {
            // Packages the document needs install by themselves instead of asking.
            cmd.arg("--enable-installer");
        }
        cmd.arg(ctx.tex);
        cmd
    };

    // The document may use BibTeX now: only this run's control file says it uses Biber.
    let _ = fs::remove_file(ctx.build.join(format!("{}.bcf", ctx.job)));
    let mut bib_done = false;
    let mut last_ok = false;
    let mut said = String::new();
    for _ in 0..MAX_RUNS {
        last_ok = run_cancellable(latex(), cancel_rx).await?;
        if !bib_done {
            bib_done = true;
            match bib::check(ctx) {
                bib::Bib::Settled(last) => said = last,
                bib::Bib::Dropped => continue,
                bib::Bib::Run(run) => match run.command(ctx) {
                    Ok(cmd) => {
                        let ok = run_cancellable(cmd, cancel_rx).await?;
                        said = run.finish(ctx, ok);
                        continue;
                    }
                    Err(missing) => said = missing,
                },
            }
        }
        if !needs_rerun(&read_lossy(ctx.log_path)) {
            break;
        }
    }
    Ok((last_ok, said))
}

/// `dir` is the folder to compile in, or the path of the document `source` was read from.
async fn compile(
    build_root: PathBuf,
    key: &str,
    source: &str,
    dir: Option<&str>,
    engine: &str,
    job: &str,
    cancel_rx: &mut tokio::sync::watch::Receiver<bool>,
) -> Result<(Option<Vec<u8>>, PathBuf, String), String> {
    if !ENGINES.contains(&engine) {
        return Err(format!("Unknown TeX engine “{engine}”."));
    }
    let program = find(engine).ok_or_else(|| {
        if find("pdflatex").is_some() {
            format!("{engine} isn't installed. Use pdflatex, or add {engine} to your TeX.")
        } else {
            "TeX isn't installed.".to_string()
        }
    })?;
    let safe_tab = safe_name(key, "document");
    let build = build_root.join(&safe_tab);
    fs::create_dir_all(&build).map_err(|e| e.to_string())?;
    let job = safe_name(job, "document");
    let tex = build.join(format!("{job}.tex"));
    let pdf = build.join(format!("{job}.pdf"));
    let log_path = build.join(format!("{job}.log"));
    let hash_path = build.join(".writan-hash");

    let at = dir.map(PathBuf::from);
    let root = at.as_deref().filter(|p| p.is_file());
    let cwd = root
        .and_then(Path::parent)
        .map(Path::to_path_buf)
        .or(at.clone().filter(|d| d.is_dir()))
        .unwrap_or_else(|| build.clone());
    let external_deps = has_external_deps(source);
    let preamble_split = if engine == "pdflatex" {
        split_preamble(source)
    } else {
        None
    };
    // The folder walk only feeds the identical-source shortcut and the `.fmt` key: skip it when
    // neither can apply (another engine and a document that reads other files).
    let local_files = if cwd == build {
        Some(Vec::new())
    } else if !external_deps || preamble_split.is_some() {
        local_tex_files(&cwd)
    } else {
        None
    };

    // Fast path: skip identical re-compiles only when dependency freshness is established and no local TeX files exist.
    let self_contained = !external_deps && local_files.as_ref().is_some_and(Vec::is_empty);
    let source_key = format!("{engine}\n{job}\n{}", sha256_str(source));
    if self_contained
        && pdf.is_file()
        && log_path.is_file()
        && fs::read_to_string(&hash_path).ok().as_deref() == Some(source_key.as_str())
    {
        return Ok((fs::read(&pdf).ok(), tex, read_lossy(&log_path)));
    }

    // A failed compile mustn't hand back the last good PDF as if it were new.
    let _ = fs::remove_file(&pdf);
    let _ = fs::remove_file(tex.with_extension("synctex.gz"));
    let _ = fs::remove_file(tex.with_extension("synctex"));
    let _ = fs::remove_file(&hash_path);

    let miktex = is_miktex(&program);
    let ctx = CompileCtx {
        program: &program,
        miktex,
        cwd: &cwd,
        build: &build,
        job: &job,
        tex: &tex,
        log_path: &log_path,
    };

    project::make_include_folders(source, &cwd, &build);
    // Before TeX reads them: a file saved during the compile then counts as changed.
    project::record(source, &ctx, root);

    // Precompile the preamble into a cached `.fmt` for pdflatex, with transparent fallback to full compile.
    let mut used_fmt_name: Option<String> = None;
    let mut compiled_with_fmt = false;
    let mut bib_said = String::new();
    if let (Some(local_files), Some((preamble, body, body_line_offset))) =
        (local_files.as_deref(), preamble_split)
    {
        if let Some(fmt_stem) = ensure_preamble_fmt(
            &build_root,
            &safe_tab,
            &ctx,
            local_files,
            preamble,
            // A first compile with references runs LaTeX two or three times, each loading the
            // preamble again without a `.fmt`.
            !build.join(format!("{job}.aux")).is_file() && likely_reruns(source),
            cancel_rx,
        )
        .await
        .map_err(String::from)?
        {
            let fmt_name = fmt_stem
                .file_name()
                .and_then(|n| n.to_str())
                .map(str::to_owned);
            let mut padded_body = String::with_capacity(body_line_offset * 2 + body.len());
            for _ in 0..body_line_offset {
                padded_body.push_str("%\n");
            }
            padded_body.push_str(body);
            fs::write(&tex, padded_body).map_err(|e| e.to_string())?;
            match run_compile_passes(&ctx, Some(&fmt_stem), cancel_rx).await {
                Ok((true, said)) => {
                    let log = read_lossy(&log_path);
                    if pdf.is_file() && !fmt_log_has_format_error(&log) {
                        compiled_with_fmt = true;
                        bib_said = said;
                        used_fmt_name = fmt_name;
                    } else {
                        if fmt_log_has_format_error(&log) {
                            let _ = fs::remove_file(fmt_stem.with_extension("fmt"));
                        }
                        clean_aux_files(&build);
                    }
                }
                Ok((false, _)) => {
                    let log = read_lossy(&log_path);
                    if fmt_log_has_format_error(&log) {
                        let _ = fs::remove_file(fmt_stem.with_extension("fmt"));
                    }
                    clean_aux_files(&build);
                }
                Err(RunError::Cancelled) => return Err(TEX_CANCELLED_ERR.to_string()),
                Err(RunError::Failed(_)) => {
                    clean_aux_files(&build);
                }
            }
        }
    }

    if !compiled_with_fmt {
        fs::write(&tex, source).map_err(|e| e.to_string())?;
        (_, bib_said) = run_compile_passes(&ctx, None, cancel_rx)
            .await
            .map_err(String::from)?;
    }

    let pdf_bytes = fs::read(&pdf).ok();
    if self_contained && pdf_bytes.is_some() {
        let _ = fs::write(&hash_path, &source_key);
    }
    maybe_prune_tex_cache(build_root, safe_tab, used_fmt_name);
    let mut log = read_lossy(&log_path);
    if !bib_said.is_empty() {
        log.push('\n');
        log.push_str(&bib_said);
    }
    Ok((pdf_bytes, tex, log))
}

/// Compiles and answers in one binary message: the PDF's length (u32, little-endian; 0 for
/// none), the PDF, the compiled file's path (u32 length, UTF-8; the log names it in errors),
/// then the log as UTF-8.
#[tauri::command]
pub async fn tex_compile<R: Runtime>(
    app: AppHandle<R>,
    key: String,
    source: String,
    dir: Option<String>,
    engine: String,
    job: String,
    request_id: Option<u64>,
) -> Result<Response, String> {
    let root = app
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join("tex");
    let safe_key = safe_name(&key, "document");
    let Some((generation, mut cancel_rx, tab_lock)) = begin_tab_compile(&safe_key, request_id)
    else {
        return Err(TEX_CANCELLED_ERR.to_string());
    };
    let _tab_guard = tab_lock.lock().await;
    if *cancel_rx.borrow() {
        finish_tab_compile(&safe_key, generation);
        return Err(TEX_CANCELLED_ERR.to_string());
    }
    let result = compile(
        root,
        &key,
        &source,
        dir.as_deref(),
        &engine,
        &job,
        &mut cancel_rx,
    )
    .await;
    finish_tab_compile(&safe_key, generation);
    let (pdf, file, log) = result?;
    let pdf = pdf.unwrap_or_default();
    let file = file.to_string_lossy();
    let mut out = Vec::with_capacity(8 + pdf.len() + file.len() + log.len());
    out.extend_from_slice(&(pdf.len() as u32).to_le_bytes());
    out.extend_from_slice(&pdf);
    out.extend_from_slice(&(file.len() as u32).to_le_bytes());
    out.extend_from_slice(file.as_bytes());
    out.extend_from_slice(log.as_bytes());
    Ok(Response::new(out))
}

/// Immediately cancels any in-flight TeX compile for `key` (optionally scoped to `request_id`).
#[tauri::command]
pub async fn tex_cancel(key: String, request_id: Option<u64>) {
    let safe_key = safe_name(&key, "document");
    cancel_tab_compile(&safe_key, request_id);
}

/// A closed tab's build folder.
#[tauri::command]
pub async fn tex_forget<R: Runtime>(app: AppHandle<R>, key: String) {
    let safe_key = safe_name(&key, "document");
    cancel_tab_compile(&safe_key, None);
    let Ok(root) = app.path().app_cache_dir() else {
        return;
    };
    let target = root.join("tex").join(&safe_key);
    let tab_lock = ACTIVE_BUILDS
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .get(&safe_key)
        .map(|s| Arc::clone(&s.lock));
    if let Some(lock) = tab_lock {
        let _guard = lock.lock().await;
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let _ = fs::remove_dir_all(&target);
        })
        .await;
    } else {
        let _ = tauri::async_runtime::spawn_blocking(move || {
            let _ = fs::remove_dir_all(&target);
        })
        .await;
    }
}

// ── Installing

fn download_to(url: &str, to: &Path, mut progress: impl FnMut(u64, u64)) -> Result<(), String> {
    let failed = |_| "Couldn't download TeX. Check your connection and try again.".to_string();
    let mut response = crate::files::download_agent()
        .get(url)
        .header("User-Agent", "Writan")
        .call()
        .map_err(failed)?;
    let total = response
        .headers()
        .get(header::CONTENT_LENGTH)
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(0);
    let mut reader = response.body_mut().with_config().limit(u64::MAX).reader();
    let mut file = fs::File::create(to).map_err(|e| e.to_string())?;
    let mut chunk = vec![0u8; 1024 * 1024];
    let mut received = 0u64;
    let mut last = Instant::now();
    loop {
        let n = reader
            .read(&mut chunk)
            .map_err(|_| "The TeX download was interrupted.".to_string())?;
        if n == 0 {
            break;
        }
        file.write_all(&chunk[..n])
            .map_err(|e| format!("Couldn't save the TeX installer: {e}"))?;
        received += n as u64;
        if last.elapsed() > Duration::from_millis(200) {
            last = Instant::now();
            progress(received, total);
        }
    }
    progress(received, total);
    if total > 0 && received != total {
        return Err("The TeX download was interrupted.".into());
    }
    Ok(())
}

/// The MiKTeX installer Writan offers, and its SHA-256 from miktex.org/download. MiKTeX
/// doesn't code-sign it, so the checksum is what vouches for it. CTAN keeps old versions, so
/// this keeps working until an app update moves it on.
#[cfg_attr(not(windows), allow(dead_code))]
const MIKTEX: (&str, &str) = (
    "basic-miktex-25.12-x64.exe",
    "14b42dd9f4b4a7813a8bfd69c8f99316c2888cc4ee26f631f397e163d85d6c62",
);

/// MacTeX's packages are signed by its maintainer's Developer ID (Team ID RBGCY5RJWM).
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
const MACTEX_SIGNER: &str = "Developer ID Installer: Richard Koch (RBGCY5RJWM)";

#[cfg_attr(not(windows), allow(dead_code))]
fn sha256_hex(path: &Path) -> Result<String, String> {
    crate::history::sha256_file(path).map_err(|e| e.to_string())
}

// Package managers come first (Homebrew, winget, apt): they verify what they download, and the
// system can update or remove the result later. Without one, a Mac gets MacTeX's own signed
// installer and Windows gets MiKTeX's.

/// Runs a program to completion with its output captured; the error is the tail of what it said.
/// A program still running after `limit` is stopped, so a package manager waiting on something
/// can't leave Writan waiting forever.
fn run_captured(mut cmd: Command, what: &str, limit: Duration) -> Result<String, String> {
    // A group of its own, so that stopping it stops what it started too.
    #[cfg(unix)]
    std::os::unix::process::CommandExt::process_group(&mut cmd, 0);
    let mut child = cmd
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .spawn()
        .map_err(|e| format!("Couldn't start {what}: {e}"))?;
    // Each pipe is read on its own thread. A helper the program started can keep a pipe open
    // after the program exits, so that wait is short and bounded by the same deadline.
    let (sender, received) = std::sync::mpsc::channel::<(bool, String)>();
    let drain = |pipe: Option<Box<dyn Read + Send>>, is_out: bool| {
        let sender = sender.clone();
        std::thread::spawn(move || {
            let mut bytes = Vec::new();
            if let Some(mut pipe) = pipe {
                let _ = pipe.read_to_end(&mut bytes);
            }
            let _ = sender.send((is_out, String::from_utf8_lossy(&bytes).into_owned()));
        });
    };
    drain(
        child
            .stdout
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
        true,
    );
    drain(
        child
            .stderr
            .take()
            .map(|p| Box::new(p) as Box<dyn Read + Send>),
        false,
    );
    drop(sender);
    let started = Instant::now();
    let stopped = || {
        format!(
            "{what} didn't finish in {} minutes and was stopped.",
            limit.as_secs().div_ceil(60)
        )
    };
    let status = loop {
        if let Some(status) = child.try_wait().map_err(|e| e.to_string())? {
            break status;
        }
        if started.elapsed() > limit {
            #[cfg(unix)]
            let _ = Command::new("/bin/kill")
                .args(["-KILL", "--", &format!("-{}", child.id())])
                .status();
            let _ = child.kill();
            let _ = child.wait();
            return Err(stopped());
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    let (mut out, mut err) = (String::new(), String::new());
    let exited = Instant::now();
    for _ in 0..2 {
        let left = limit
            .saturating_sub(started.elapsed())
            .min(Duration::from_secs(30).saturating_sub(exited.elapsed()));
        match received.recv_timeout(left) {
            Ok((true, text)) => out = text,
            Ok((false, text)) => err = text,
            // What it said is lost, but the exit status still tells whether it worked.
            Err(_) => break,
        }
    }
    if status.success() {
        return Ok(out);
    }
    let said = format!("{err}\n{out}");
    // winget draws progress bars with \r and spinner characters; keep the words.
    let tail: Vec<&str> = said
        .split(['\n', '\r'])
        .map(str::trim)
        .filter(|l| l.chars().any(char::is_alphanumeric))
        .collect();
    let tail = tail[tail.len().saturating_sub(4)..].join(" ");
    let code = status
        .code()
        .map(|c| format!(" (exit code {c:#x})"))
        .unwrap_or_default();
    Err(format!(
        "{what} failed{code}: {}",
        if tail.is_empty() {
            "no details"
        } else {
            tail.as_str()
        }
    ))
}

/// How long installing or removing TeX may take before Writan gives up on it.
const INSTALL_TIMEOUT: Duration = Duration::from_secs(45 * 60);

/// Whether a program answers `--version` (winget is an app alias, so it's found by running it).
#[cfg_attr(not(windows), allow(dead_code))]
fn runs(program: &str, arg: &str) -> bool {
    command(Path::new(program))
        .arg(arg)
        .stdin(Stdio::null())
        .output()
        .is_ok_and(|o| o.status.success())
}

#[cfg(target_os = "macos")]
mod mac {
    use super::*;

    pub const CASKS: [&str; 3] = ["mactex-no-gui", "mactex", "basictex"];

    pub fn brew() -> Option<PathBuf> {
        ["/opt/homebrew/bin/brew", "/usr/local/bin/brew"]
            .iter()
            .map(PathBuf::from)
            .find(|p| p.is_file())
    }

    /// Homebrew asks for the administrator password through SUDO_ASKPASS when it has no terminal.
    pub fn brew_command(brew: &Path, dir: &Path) -> Result<Command, String> {
        use std::os::unix::fs::PermissionsExt;
        let askpass = dir.join("askpass.sh");
        let script = "#!/bin/sh\nexec /usr/bin/osascript -e 'text returned of (display dialog \"Writan needs your password to change TeX.\" default answer \"\" with hidden answer with title \"Writan\")'\n";
        fs::write(&askpass, script).map_err(|e| e.to_string())?;
        fs::set_permissions(&askpass, fs::Permissions::from_mode(0o700))
            .map_err(|e| e.to_string())?;
        let mut cmd = command(brew);
        cmd.env("SUDO_ASKPASS", &askpass)
            .env("NONINTERACTIVE", "1")
            .env("HOMEBREW_NO_AUTO_UPDATE", "1")
            .env("HOMEBREW_NO_ANALYTICS", "1")
            .env("HOMEBREW_NO_INSTALL_CLEANUP", "1");
        Ok(cmd)
    }

    /// The cask Homebrew installed TeX from, if it did.
    pub fn installed_cask(brew: &Path) -> Option<&'static str> {
        let out = command(brew)
            .args(["list", "--cask", "-1"])
            .stdin(Stdio::null())
            .output()
            .ok()?;
        let list = String::from_utf8_lossy(&out.stdout);
        CASKS
            .into_iter()
            .find(|c| list.lines().any(|l| l.trim() == *c))
    }

    /// MacTeX's own installer leaves receipts named org.tug.mactex.*.
    pub fn has_mactex_receipt() -> bool {
        Command::new("/usr/sbin/pkgutil")
            .arg("--pkgs")
            .output()
            .is_ok_and(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .lines()
                    .any(|l| l.starts_with("org.tug.mactex"))
            })
    }

    /// The one `/usr/local/texlive/<year>` folder the TeX in use lives in (what /Library/TeX/texbin
    /// points into), and its year. Other years and texmf-local are someone else's to keep.
    pub fn texlive_year_dir() -> Option<(PathBuf, String)> {
        let bin = fs::canonicalize("/Library/TeX/texbin").ok()?;
        let year_dir = bin
            .ancestors()
            .find(|p| p.parent() == Some(Path::new("/usr/local/texlive")))?;
        let year = year_dir.file_name()?.to_str()?.to_string();
        (year.len() == 4 && year.bytes().all(|b| b.is_ascii_digit()))
            .then(|| (year_dir.to_path_buf(), year))
    }

    /// Runs shell commands as an administrator, after macOS asks for the password.
    pub fn admin(shell: &str) -> Result<(), String> {
        let escaped = shell.replace('\\', "\\\\").replace('"', "\\\"");
        let script = format!("do shell script \"{escaped}\" with administrator privileges");
        let output = Command::new("/usr/bin/osascript")
            .arg("-e")
            .arg(script)
            .output()
            .map_err(|e| e.to_string())?;
        if output.status.success() {
            return Ok(());
        }
        let err = String::from_utf8_lossy(&output.stderr);
        Err(if err.contains("-128") {
            "Cancelled.".into()
        } else {
            err.trim().to_string()
        })
    }
}

#[cfg(target_os = "macos")]
fn install(app: &AppHandle<impl Runtime>, variant: &str, dir: &Path) -> Result<(), String> {
    let emit = |stage, received, total| {
        let _ = app.emit(
            "tex-progress",
            Progress {
                stage,
                received,
                total,
            },
        );
    };
    if let Some(brew) = mac::brew() {
        emit("install", 0, 0);
        let cask = if variant == "basictex" {
            "basictex"
        } else {
            "mactex-no-gui"
        };
        let mut cmd = mac::brew_command(&brew, dir)?;
        cmd.args(["install", "--cask", cask]);
        return run_captured(cmd, "Homebrew", INSTALL_TIMEOUT).map(|_| ());
    }
    let name = match variant {
        "basictex" => "BasicTeX.pkg",
        _ => "MacTeX.pkg",
    };
    let pkg = dir.join(name);
    download_to(
        &format!("https://mirror.ctan.org/systems/mac/mactex/{name}"),
        &pkg,
        |r, t| emit("download", r, t),
    )?;
    emit("verify", 0, 0);
    // A signature macOS trusts, from MacTeX's own Developer ID.
    let check = Command::new("/usr/sbin/pkgutil")
        .arg("--check-signature")
        .arg(&pkg)
        .output()
        .map_err(|e| e.to_string())?;
    let text = String::from_utf8_lossy(&check.stdout);
    if !check.status.success()
        || !text.contains("signed by a developer certificate issued by Apple")
        || !text.contains(MACTEX_SIGNER)
    {
        return Err(
            "The TeX installer's signature didn't check out, so it wasn't installed.".into(),
        );
    }
    emit("install", 0, 0);
    // macOS asks for an administrator's password, then installs it without its wizard.
    let path = pkg.to_string_lossy().replace('\'', "'\\''");
    mac::admin(&format!("/usr/sbin/installer -pkg '{path}' -target /")).map_err(|e| {
        if e == "Cancelled." {
            "Installing TeX was cancelled.".into()
        } else {
            format!("Installing TeX failed: {e}")
        }
    })
}

#[cfg(windows)]
fn install(app: &AppHandle<impl Runtime>, _variant: &str, dir: &Path) -> Result<(), String> {
    let emit = |stage, received, total| {
        let _ = app.emit(
            "tex-progress",
            Progress {
                stage,
                received,
                total,
            },
        );
    };
    let configure = || {
        // Missing packages install as a document needs them, without a dialog each time.
        if let Some(initexmf) = find("initexmf") {
            let _ = command(&initexmf)
                .arg("--set-config-value=[MPM]AutoInstall=1")
                .status();
        }
    };
    // winget first. If it isn't there or fails (no network for its sources, a broken App
    // Installer, policies on a work laptop), MiKTeX's own installer is the fallback.
    let mut winget_error = None;
    if runs("winget", "--version") {
        emit("install", 0, 0);
        let mut cmd = command(Path::new("winget"));
        // Just for this user, so Windows doesn't ask for an administrator.
        cmd.args([
            "install",
            "--id",
            "MiKTeX.MiKTeX",
            "-e",
            "--scope",
            "user",
            "--silent",
            "--disable-interactivity",
            "--accept-package-agreements",
            "--accept-source-agreements",
        ]);
        match run_captured(cmd, "winget", INSTALL_TIMEOUT) {
            Ok(_) => {
                configure();
                return Ok(());
            }
            // It may have installed and still said no (already installed, a reboot pending).
            Err(_) if status().installed => {
                configure();
                return Ok(());
            }
            Err(e) => winget_error = Some(e),
        }
    }
    let with_winget = |e: String| match &winget_error {
        Some(w) => format!("{w}\n\nMiKTeX's own installer didn't work either: {e}"),
        None => e,
    };
    let (name, sha256) = MIKTEX;
    let setup = dir.join(name);
    let url = format!("https://mirror.ctan.org/systems/win32/miktex/setup/windows-x64/{name}");
    download_to(&url, &setup, |r, t| emit("download", r, t)).map_err(with_winget)?;
    emit("verify", 0, 0);
    if sha256_hex(&setup).map_err(with_winget)? != sha256 {
        return Err(with_winget(
            "The MiKTeX installer didn't match its published checksum, so it wasn't installed."
                .into(),
        ));
    }
    emit("install", 0, 0);
    // Just for this user, so Windows doesn't ask for an administrator.
    let mut cmd = command(&setup);
    cmd.args(["--unattended", "--private"]);
    run_captured(cmd, "The MiKTeX installer", INSTALL_TIMEOUT).map_err(with_winget)?;
    configure();
    Ok(())
}

/// What `apt` installs for each choice in the dialog: all of what documents commonly need, or the basics.
#[cfg(target_os = "linux")]
fn apt_packages(variant: &str) -> &'static str {
    match variant {
        "texlive-basic" => "texlive-latex-base texlive-latex-recommended texlive-fonts-recommended",
        _ => "texlive-latex-base texlive-latex-recommended texlive-latex-extra texlive-fonts-recommended texlive-xetex texlive-luatex biber",
    }
}

/// Runs a shell line as root through polkit's own password prompt.
#[cfg(target_os = "linux")]
pub(crate) fn pkexec(line: &str, what: &str) -> Result<(), String> {
    pkexec_program(&["/bin/sh", "-c", line], what)
}

/// Runs a program as root through pkexec, which asks for a password unless a polkit action for
/// that program says otherwise.
#[cfg(target_os = "linux")]
pub(crate) fn pkexec_program(args: &[&str], what: &str) -> Result<(), String> {
    let mut cmd = Command::new("pkexec");
    cmd.args(args);
    let output = cmd.stdin(Stdio::null()).output().map_err(|_| format!("Writan needs pkexec (polkit) to ask for your password. {what} needs doing in a terminal instead."))?;
    match output.status.code() {
        Some(0) => Ok(()),
        // 126 is polkit's "the password dialog was dismissed"; 127 is an error.
        Some(126) => Err(format!("{what} was cancelled.")),
        _ => {
            let err = String::from_utf8_lossy(&output.stderr);
            let tail: Vec<&str> = err
                .lines()
                .map(str::trim)
                .filter(|l| !l.is_empty())
                .collect();
            let tail = tail[tail.len().saturating_sub(3)..].join(" ");
            Err(format!(
                "{what} failed: {}",
                if tail.is_empty() {
                    "pkexec couldn't authorize or run the command"
                } else {
                    tail.as_str()
                }
            ))
        }
    }
}

#[cfg(target_os = "linux")]
fn install(app: &AppHandle<impl Runtime>, variant: &str, _dir: &Path) -> Result<(), String> {
    if !Path::new("/usr/bin/apt-get").is_file() {
        return Err("Writan installs TeX with apt, which this system doesn't have. Install TeX Live with your package manager.".into());
    }
    let _ = app.emit(
        "tex-progress",
        Progress {
            stage: "install",
            received: 0,
            total: 0,
        },
    );
    let line = format!(
        "export DEBIAN_FRONTEND=noninteractive; apt-get update && apt-get install -y {}",
        apt_packages(variant)
    );
    pkexec(&line, "Installing TeX")
}

#[cfg(not(any(target_os = "macos", windows, target_os = "linux")))]
fn install(_app: &AppHandle<impl Runtime>, _variant: &str, _dir: &Path) -> Result<(), String> {
    Err("Install TeX Live with your package manager (for example, texlive-latex-extra).".into())
}

/// Downloads and installs TeX: `mactex` or `basictex` on a Mac, MiKTeX on Windows, `texlive` or
/// `texlive-basic` on Debian and Ubuntu.
#[tauri::command]
pub async fn tex_install<R: Runtime>(
    app: AppHandle<R>,
    variant: String,
) -> Result<TexStatus, String> {
    let dir = app
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join("tex-installer");
    tauri::async_runtime::spawn_blocking(move || {
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let result = install(&app, &variant, &dir);
        let _ = fs::remove_dir_all(&dir);
        invalidate_bin_cache();
        result?;
        Ok(status())
    })
    .await
    .map_err(|e| e.to_string())?
}

// ── Uninstalling: only what Writan knows how to take away cleanly.

/// How TeX would be removed from this computer ("Homebrew", "winget", "apt", "MacTeX's installer"),
/// or none if it isn't there or wasn't put there by something Writan can undo.
fn uninstall_method() -> Option<&'static str> {
    if !status().installed {
        return None;
    }
    #[cfg(target_os = "macos")]
    {
        if mac::brew().is_some_and(|b| mac::installed_cask(&b).is_some()) {
            return Some("Homebrew");
        }
        if mac::has_mactex_receipt() && mac::texlive_year_dir().is_some() {
            return Some("MacTeX’s installer");
        }
    }
    #[cfg(windows)]
    {
        // Only a MiKTeX winget itself knows by id: one from MiKTeX's own installer may not match.
        let mut list = command(Path::new("winget"));
        list.args([
            "list",
            "--id",
            "MiKTeX.MiKTeX",
            "--exact",
            "--accept-source-agreements",
            "--disable-interactivity",
        ]);
        if run_captured(list, "winget", Duration::from_secs(60))
            .is_ok_and(|out| out.contains("MiKTeX"))
        {
            return Some("winget");
        }
    }
    #[cfg(target_os = "linux")]
    {
        let installed = Command::new("dpkg-query")
            .args(["-W", "-f=${Status}", "texlive-binaries"])
            .output();
        if installed
            .is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("install ok installed"))
            && Path::new("/usr/bin/apt-get").is_file()
        {
            return Some("apt");
        }
    }
    None
}

#[tauri::command]
pub async fn tex_uninstall_method() -> Option<&'static str> {
    tauri::async_runtime::spawn_blocking(uninstall_method)
        .await
        .ok()
        .flatten()
}

fn uninstall(app: &AppHandle<impl Runtime>, dir: &Path) -> Result<(), String> {
    let _ = app.emit(
        "tex-progress",
        Progress {
            stage: "install",
            received: 0,
            total: 0,
        },
    );
    match uninstall_method() {
        #[cfg(target_os = "macos")]
        Some("Homebrew") => {
            let brew = mac::brew().ok_or("Homebrew isn't installed.")?;
            let cask = mac::installed_cask(&brew).ok_or("Homebrew didn't install this TeX.")?;
            let mut cmd = mac::brew_command(&brew, dir)?;
            cmd.args(["uninstall", "--cask", cask]);
            run_captured(cmd, "Homebrew", INSTALL_TIMEOUT).map(|_| ())
        }
        #[cfg(target_os = "macos")]
        Some("MacTeX’s installer") => {
            let _ = dir;
            // Just the year in use (and the links and apps MacTeX adds); other years and texmf-local stay.
            let (year_dir, year) = mac::texlive_year_dir()
                .ok_or("Writan couldn't tell which TeX Live folder MacTeX installed.")?;
            let year_dir = year_dir.to_string_lossy().replace('\'', "'\\''");
            mac::admin(&format!("/bin/rm -rf '{year_dir}' /Library/TeX /Applications/TeX; for p in $(/usr/sbin/pkgutil --pkgs | /usr/bin/grep '^org.tug.mactex.*{year}'); do /usr/sbin/pkgutil --forget $p; done"))
                .map_err(|e| if e == "Cancelled." { "Removing TeX was cancelled.".into() } else { format!("Removing TeX failed: {e}") })
        }
        #[cfg(windows)]
        Some("winget") => {
            let _ = dir;
            let mut cmd = command(Path::new("winget"));
            cmd.args([
                "uninstall",
                "--id",
                "MiKTeX.MiKTeX",
                "--exact",
                "--silent",
                "--disable-interactivity",
                "--accept-source-agreements",
            ]);
            run_captured(cmd, "winget", INSTALL_TIMEOUT).map(|_| ())
        }
        #[cfg(target_os = "linux")]
        Some("apt") => {
            let _ = dir;
            // Removing the base takes every TeX Live package that needs it along.
            pkexec("export DEBIAN_FRONTEND=noninteractive; apt-get remove -y texlive-base texlive-binaries texlive-latex-base", "Removing TeX")
        }
        _ => {
            let _ = dir;
            Err("Writan can't remove this TeX. Use the program that installed it.".into())
        }
    }
}

/// Removes TeX by the same means as `uninstall_method` says.
#[tauri::command]
pub async fn tex_uninstall<R: Runtime>(app: AppHandle<R>) -> Result<TexStatus, String> {
    let dir = app
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join("tex-installer");
    tauri::async_runtime::spawn_blocking(move || {
        fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
        let result = uninstall(&app, &dir);
        let _ = fs::remove_dir_all(&dir);
        invalidate_bin_cache();
        result?;
        Ok(status())
    })
    .await
    .map_err(|e| e.to_string())?
}

#[cfg(test)]
mod tests {
    use super::*;

    #[cfg(unix)]
    #[test]
    fn reports_what_a_failed_program_said() {
        let mut ok = Command::new("sh");
        ok.args(["-c", "echo done"]);
        assert_eq!(
            run_captured(ok, "sh", Duration::from_secs(10))
                .unwrap()
                .trim(),
            "done"
        );
        let mut failing = Command::new("sh");
        failing.args(["-c", "echo progress; echo 'No package found' >&2; exit 3"]);
        let err = run_captured(failing, "winget", Duration::from_secs(10)).unwrap_err();
        assert!(
            err.starts_with("winget failed (exit code 0x3)") && err.contains("No package found"),
            "{err}"
        );
        let mut slow = Command::new("sh");
        // What it started stops with it, and can't go on changing things.
        let dir = tempfile::tempdir().unwrap();
        let went_on = dir.path().join("went-on");
        slow.args(["-c", "(sleep 1; touch \"$0\") & wait"])
            .arg(&went_on);
        assert!(run_captured(slow, "sh", Duration::from_millis(300))
            .unwrap_err()
            .contains("was stopped"));
        std::thread::sleep(Duration::from_millis(1200));
        assert!(!went_on.exists());
    }

    #[test]
    fn hashes_files() {
        let path = std::env::temp_dir().join(format!("ws-sha-{}", std::process::id()));
        fs::write(&path, b"abc").unwrap();
        assert_eq!(
            sha256_hex(&path).unwrap(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        let _ = fs::remove_file(&path);
    }

    #[test]
    fn names_are_safe() {
        assert_eq!(safe_name("../../etc", "document"), "etc");
        assert_eq!(safe_name("My Thesis (final)", "document"), "MyThesisfinal");
        assert_eq!(safe_name("…", "document"), "document");
    }

    /// Needs pdfLaTeX and synctex on the PATH.
    #[tokio::test]
    #[ignore]
    async fn synctex_round_trip() {
        use sync::Location;
        let root = tempfile::tempdir().unwrap();
        let dir = root.path().join("doc");
        fs::create_dir_all(dir.join("parts")).unwrap();
        let chapter = dir.join("parts/chapter one.tex");
        fs::write(
            dir.join("chapter one.tex"),
            "% first chapter\n\nSecond page.\n\n",
        )
        .unwrap();
        fs::write(&chapter, "% chapter\n\nThird page.\n\n").unwrap();
        let (_tx, mut rx) = tokio::sync::watch::channel(false);
        let (_, tex, _) = compile(
            root.path().join("build"), "tab",
            "\\documentclass{article}\n\\begin{document}\nFirst page.\n\n\\newpage\n\\input{chapter one}\n\\newpage\n\\input{parts/chapter one}\n\\end{document}",
            dir.to_str(), "pdflatex", "My Doc", &mut rx,
        ).await.unwrap();
        for (expected, path) in [
            (1, None),
            (2, Some(dir.join("chapter one.tex"))),
            (3, Some(chapter)),
        ] {
            let query = Location::Source {
                line: 3,
                path: path.clone(),
            };
            let spot = sync::lookup(&tex, Some(&dir), query).await.unwrap();
            assert!(matches!(spot, Location::Pdf { page, .. } if page == expected));
            let source = sync::lookup(&tex, Some(&dir), spot).await.unwrap();
            assert!(matches!(source, Location::Source { line: 3, path: p } if p == path));
        }
    }

    /// Needs TeX on the PATH: `cargo test compiles_with_tex -- --ignored`.
    #[test]
    #[ignore]
    fn compiles_with_tex() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        let (_cancel_tx, mut cancel_rx) = tokio::sync::watch::channel(false);
        let root = std::env::temp_dir().join(format!("ws-tex-test-{}", std::process::id()));
        let dir = root.join("doc");
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("chapter.tex"),
            "\\section{Included}\\label{sec:inc}\nFrom a file beside the document.\n",
        )
        .unwrap();
        fs::write(dir.join("refs.bib"), "@book{knuth, author={Donald Knuth}, title={The TeXbook}, year={1984}, publisher={Addison-Wesley}}\n").unwrap();
        let source = "\\documentclass{article}\n\\begin{document}\nSee section~\\ref{sec:inc} and \\cite{knuth}.\n\\input{chapter}\n\\bibliographystyle{plain}\\bibliography{refs}\n\\end{document}\n";
        let (pdf, file, log) = rt
            .block_on(compile(
                root.join("build"),
                "tab1",
                source,
                dir.to_str(),
                "pdflatex",
                "My Doc",
                &mut cancel_rx,
            ))
            .unwrap();
        assert!(pdf.is_some_and(|p| p.starts_with(b"%PDF")), "{log}");
        assert!(file.ends_with("MyDoc.tex"));
        // References settled (a rerun) and the citation resolved (bibtex found refs.bib).
        assert!(!log.contains("undefined"), "{log}");
        assert!(
            !dir.join("MyDoc.aux").exists(),
            "nothing is written beside the document"
        );

        let (pdf, _, log) = rt
            .block_on(compile(
                root.join("build"),
                "tab1",
                "\\documentclass{article}\n\\begin{document}\nText.\n\\nosuchcommand\n\\end{document}\n",
                dir.to_str(),
                "pdflatex",
                "My Doc",
                &mut cancel_rx,
            ))
            .unwrap();
        assert!(log.contains(":4: Undefined control sequence"), "{log}");
        assert!(pdf.is_some());

        let (pdf, _, _) = rt
            .block_on(compile(
                root.join("build"),
                "tab1",
                "\\documentclass{article}\n\\begin{document}\n\\input{missing}\n",
                dir.to_str(),
                "pdflatex",
                "My Doc",
                &mut cancel_rx,
            ))
            .unwrap();
        assert!(
            pdf.is_none(),
            "a fatal error makes no PDF, and the last one isn't handed back"
        );

        // An edited .bib file reaches the PDF on the next compile, and so does an error in it.
        let bib = |text: &str| fs::write(dir.join("refs.bib"), text).unwrap();
        let mut cite = || {
            rt.block_on(compile(
                root.join("build"),
                "tab-bib",
                "\\documentclass{article}\n\\begin{document}\nSee \\cite{knuth}.\n\\bibliographystyle{plain}\\bibliography{refs}\n\\end{document}\n",
                dir.to_str(),
                "pdflatex",
                "Cites",
                &mut cancel_rx,
            ))
            .unwrap()
            .2
        };
        let bbl = || read_lossy(&root.join("build/tab-bib/Cites.bbl"));
        cite();
        assert!(bbl().contains("TeXbook"));
        bib("@book{knuth, author={Donald Knuth}, title={Another Title}, year={1984}, publisher={Addison-Wesley}}\n");
        cite();
        assert!(
            bbl().contains("Another title") || bbl().contains("Another Title"),
            "{}",
            bbl()
        );
        bib("@book{knuth,\n author={Donald Knuth}\n title={Broken}, year={1984}}\n");
        assert!(cite().contains("refs.bib:3: "));
        assert!(
            cite().contains("refs.bib:3: "),
            "still said when nothing changed"
        );
        // A document that used Biber before goes back to BibTeX.
        fs::write(
            root.join("build/tab-bib/Cites.bcf"),
            "<bcf:datasource type=\"file\">refs.bib</bcf:datasource>",
        )
        .unwrap();
        bib("@book{knuth, author={Donald Knuth}, title={Back Again}, year={1984}, publisher={Addison-Wesley}}\n");
        cite();
        assert!(bbl().contains("Back"), "{}", bbl());

        // A bibliography inside the document: an edit reaches the PDF too, and BibTeX is left
        // alone when it's the same, though LaTeX writes the file again each time.
        let mut inside = |title: &str| {
            rt.block_on(compile(
                root.join("build"),
                "tab-inside",
                &format!("\\begin{{filecontents}}[overwrite]{{own.bib}}\n@book{{a, author={{A. B.}}, title={{{title}}}, year={{2001}}, publisher={{P}}}}\n\\end{{filecontents}}\n\\documentclass{{article}}\n\\begin{{document}}\n\\cite{{a}}\n\\bibliographystyle{{plain}}\\bibliography{{own}}\n\\end{{document}}\n"),
                dir.to_str(),
                "pdflatex",
                "Inside",
                &mut cancel_rx,
            ))
            .unwrap();
            let bbl = root.join("build/tab-inside/Inside.bbl");
            (read_lossy(&bbl), entry_mtime(&bbl))
        };
        let first = inside("One");
        assert!(first.0.contains("One") && inside("One").1 == first.1);
        assert!(inside("Two").0.contains("Two"));

        // Precompiled preamble `.fmt` path: the first compile with a preamble builds no `.fmt`
        // (so it is no slower than a plain compile), the second builds and uses it, and error
        // line numbers stay those of the source.
        let fmt_dir = root.join("build").join(FMT_DIR_NAME);
        let has_ext = |ext: &str| {
            fs::read_dir(&fmt_dir).is_ok_and(|entries| {
                entries
                    .flatten()
                    .any(|e| e.path().extension().and_then(|x| x.to_str()) == Some(ext))
            })
        };
        let fmt_doc = "\\documentclass{article}\n\\usepackage{amsmath}\n\\usepackage{amssymb}\n\\begin{document}\nHello $e^{i\\pi}+1=0$.\n\\end{document}\n";
        let (pdf1, _, log1) = rt
            .block_on(compile(
                root.join("build"),
                "tab-fmt",
                fmt_doc,
                None,
                "pdflatex",
                "FmtDoc",
                &mut cancel_rx,
            ))
            .unwrap();
        assert!(pdf1.is_some_and(|p| p.starts_with(b"%PDF")), "{log1}");
        assert!(!has_ext("fmt"), "the first compile must not build a .fmt");
        assert!(
            root.join("build/tab-fmt/.writan-preamble").is_file(),
            "the first compile marks the preamble seen"
        );
        // Same preamble, edited body with an error on line 6 -> `.fmt` built, line 6 preserved in log.
        let fmt_err = "\\documentclass{article}\n\\usepackage{amsmath}\n\\usepackage{amssymb}\n\\begin{document}\nHello.\n\\nosuchcommand\n\\end{document}\n";
        let (pdf2, _, log2) = rt
            .block_on(compile(
                root.join("build"),
                "tab-fmt",
                fmt_err,
                None,
                "pdflatex",
                "FmtDoc",
                &mut cancel_rx,
            ))
            .unwrap();
        assert!(pdf2.is_some());
        assert!(log2.contains(":6: Undefined control sequence"), "{log2}");
        assert!(has_ext("fmt"), "the second compile builds a cached .fmt");
        // Without the error, the `.fmt` compiles the document: no full compile follows, which
        // would write the preamble into the build copy.
        rt.block_on(compile(
            root.join("build"),
            "tab-fmt",
            fmt_doc,
            None,
            "pdflatex",
            "FmtDoc",
            &mut cancel_rx,
        ))
        .unwrap();
        assert!(!read_lossy(&root.join("build/tab-fmt/FmtDoc.tex")).contains("usepackage"));
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn splits_preamble_and_skips_unsafe_directives() {
        let good = "\\documentclass{article}\n\\usepackage{amsmath}\n% \\begin{document} in comment\n\\title{Hi}\n\\begin{document}\nBody.\n\\end{document}\n";
        let (pre, body, line_offset) = split_preamble(good).unwrap();
        assert!(pre.contains("\\usepackage{amsmath}"));
        assert!(body.starts_with("\\begin{document}"));
        assert_eq!(line_offset, 4);

        // No \usepackage -> skip .fmt overhead.
        let minimal = "\\documentclass{article}\n\\begin{document}\nHi\n\\end{document}\n";
        assert!(split_preamble(minimal).is_none());

        // Preamble with \input -> skip .fmt so external macros aren't frozen.
        let with_input = "\\documentclass{article}\n\\usepackage{amsmath}\n\\input{macros}\n\\begin{document}\nHi\n\\end{document}\n";
        assert!(split_preamble(with_input).is_none());
    }

    #[test]
    fn predicts_reruns_from_references() {
        assert!(!likely_reruns(
            "\\documentclass{article}\n\\usepackage{amsmath}\n\\begin{document}\nHi.\n\\end{document}\n"
        ));
        assert!(likely_reruns(
            "\\documentclass{article}\n\\usepackage{hyperref}\n\\begin{document}\nHi.\n\\end{document}\n"
        ));
        assert!(likely_reruns("See \\ref{fig:a} and \\cite{knuth}.\n"));
        assert!(!likely_reruns("% \\tableofcontents\nText.\n"));
    }

    #[test]
    fn external_deps_detection() {
        assert!(!has_external_deps(
            "\\documentclass{article}\n% \\input{commented}\n\\begin{document}\nHello\n\\end{document}"
        ));
        assert!(has_external_deps(
            "\\documentclass{article}\n\\begin{document}\n\\includegraphics{fig.png}\n\\end{document}"
        ));
        assert!(has_external_deps(
            "\\documentclass{article}\n\\begin{document}\n\\bibliography{refs}\n\\end{document}"
        ));
    }

    #[cfg(unix)]
    #[test]
    fn cancellation_kills_running_process_promptly() {
        let rt = tokio::runtime::Runtime::new().unwrap();
        rt.block_on(async {
            let (tx, mut rx) = tokio::sync::watch::channel(false);
            let mut cmd = Command::new("sh");
            cmd.args(["-c", "sleep 30"]);
            let started = Instant::now();
            let cancel_task = tokio::spawn(async move {
                tokio::time::sleep(Duration::from_millis(30)).await;
                let _ = tx.send(true);
            });
            let res = run_cancellable(cmd, &mut rx).await;
            cancel_task.await.unwrap();
            assert!(matches!(res, Err(RunError::Cancelled)));
            assert!(
                started.elapsed() < Duration::from_secs(2),
                "cancellation took {:?}",
                started.elapsed()
            );
        });
    }

    #[test]
    fn prune_cache_enforces_size_budget_and_preserves_active() {
        let dir = tempfile::tempdir().unwrap();
        let active = dir.path().join("active-tab");
        let old1 = dir.path().join("old-tab-1");
        let old2 = dir.path().join("old-tab-2");
        fs::create_dir_all(&active).unwrap();
        fs::create_dir_all(&old1).unwrap();
        fs::create_dir_all(&old2).unwrap();
        fs::write(active.join("doc.pdf"), vec![1u8; 4096]).unwrap();
        fs::write(old1.join("doc.pdf"), vec![2u8; 4096]).unwrap();
        fs::write(old2.join("doc.pdf"), vec![3u8; 4096]).unwrap();

        prune_tex_cache_now(
            dir.path(),
            &["active-tab".to_string()],
            None,
            Duration::from_secs(3600),
            5000,
        );
        assert!(active.exists(), "active tab must be preserved");
        // Protected active tab is 4096 B, so both 4096 B old tabs must be evicted to stay <= 5000 B.
        assert!(!old1.exists() && !old2.exists());
    }

    #[test]
    fn stale_cached_binary_removal_does_not_deadlock() {
        let missing = std::env::temp_dir().join("writan-nonexistent-tex-bin-check");
        let _ = fs::remove_file(&missing);
        BIN_CACHE
            .lock()
            .unwrap()
            .insert("writan_missing_bin".into(), missing);
        assert!(find("writan_missing_bin").is_none());
    }

    #[test]
    fn request_id_cancellation_handles_early_and_late_signals() {
        let key = format!("req-id-test-{}", std::process::id());
        // Early cancel for request 1 before it registers:
        cancel_tab_compile(&key, Some(1));
        assert!(begin_tab_compile(&key, Some(1)).is_none());
        // Request 2 registers and is unaffected by a late cancel for request 1:
        let (gen2, rx2, _lock) = begin_tab_compile(&key, Some(2)).unwrap();
        cancel_tab_compile(&key, Some(1));
        assert!(
            !*rx2.borrow(),
            "late cancel for req 1 must not cancel req 2"
        );
        // Cancel for request 2 cancels request 2:
        cancel_tab_compile(&key, Some(2));
        assert!(*rx2.borrow());
        finish_tab_compile(&key, gen2);
    }

    #[test]
    fn fmt_key_distinguishes_jobname_and_local_packages() {
        let d1 = tempfile::tempdir().unwrap();
        let d2 = tempfile::tempdir().unwrap();
        fs::write(d1.path().join("local.sty"), b"% v1").unwrap();
        fs::write(d2.path().join("local.sty"), b"% version two").unwrap();
        let pre = "\\documentclass{article}\n\\usepackage{local}\n";
        let f1 = local_tex_files(d1.path()).unwrap();
        let f2 = local_tex_files(d2.path()).unwrap();
        let k1 = preamble_fmt_key(Path::new("/usr/bin/pdflatex"), d1.path(), "doc", &f1, pre);
        let k2 = preamble_fmt_key(Path::new("/usr/bin/pdflatex"), d2.path(), "doc", &f2, pre);
        let k3 = preamble_fmt_key(Path::new("/usr/bin/pdflatex"), d1.path(), "other", &f1, pre);
        assert_ne!(k1, k2, "different local.sty folders must not share a .fmt");
        assert_ne!(k1, k3, "different job names must not share a .fmt");
    }

    #[cfg(unix)]
    #[test]
    fn local_files_follow_symlinked_packages() {
        let shared = tempfile::tempdir().unwrap();
        let doc = tempfile::tempdir().unwrap();
        let sty = shared.path().join("local.sty");
        fs::write(&sty, b"% v1").unwrap();
        std::os::unix::fs::symlink(&sty, doc.path().join("local.sty")).unwrap();
        let before = local_tex_files(doc.path()).unwrap();
        assert_eq!(before.len(), 1, "a linked package counts");
        fs::write(&sty, b"% version two").unwrap();
        let after = local_tex_files(doc.path()).unwrap();
        assert_ne!(
            before, after,
            "editing a linked package changes the .fmt key"
        );
        // Another package with the same size and time: retargeting the link still changes the key.
        let other = shared.path().join("other.sty");
        fs::write(&other, b"% version TWO").unwrap();
        let file = fs::File::options().write(true).open(&other).unwrap();
        file.set_modified(fs::metadata(&sty).unwrap().modified().unwrap())
            .unwrap();
        fs::remove_file(doc.path().join("local.sty")).unwrap();
        std::os::unix::fs::symlink(&other, doc.path().join("local.sty")).unwrap();
        let retargeted = local_tex_files(doc.path()).unwrap();
        assert_eq!((retargeted[0].1, retargeted[0].2), (after[0].1, after[0].2));
        assert_ne!(after, retargeted, "retargeting a link changes the .fmt key");
        // A linked folder makes freshness unknown.
        std::os::unix::fs::symlink(shared.path(), doc.path().join("pkgs")).unwrap();
        assert!(local_tex_files(doc.path()).is_none());
    }

    #[test]
    fn sees_reruns() {
        assert!(needs_rerun(
            "LaTeX Warning: Label(s) may have changed. Rerun to get cross-references right."
        ));
        assert!(!needs_rerun("Output written on main.pdf (1 page)."));
        assert!(needs_rerun(
            "Package rerunfilecheck Warning: File `doc.out' has changed.\n(rerunfilecheck)                Rerun to get outlines right\n"
        ));
        assert!(needs_rerun(
            "Package rerunfilecheck Warning: File `doc.toc' has changed.\n(rerunfilecheck)                Rerun.\n"
        ));
        assert!(!needs_rerun(
            "Package rerunfilecheck Warning: Option `index' ignored,\n(rerunfilecheck)                because \\makeindex has already been called.\n"
        ));
        assert!(!needs_rerun(
            "Package rerunfilecheck Info: File `doc.out' has not changed.\n(rerunfilecheck)             Checksum: B9837CBC;68.\n"
        ));
    }
}
