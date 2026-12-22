//! `writan check <file>` and `writan render <file>`: the layout check and pictures of each page
//! or slide, from a terminal, without opening a window. They need Writan's page, which has the
//! Office engines and measures text with the real fonts, so this process starts Writan with a
//! hidden window that loads `headless.html` (`src/headless.ts`) instead of the app. The page asks
//! for the job (`headless_job`), prints what it finds (`headless_print`) and says when it's done
//! (`headless_done`), and the process exits with its code. It's a process of its own: a running
//! Writan is neither used nor disturbed.

use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::OnceLock;
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Manager, Runtime, WebviewUrl, WebviewWindowBuilder};

/// What the terminal asked for.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Job {
    /// `check` or `render`.
    pub command: String,
    /// The document, as an absolute path.
    pub file: String,
    /// `render`: the folder the pictures go in.
    pub out: Option<String>,
    /// `render`: each picture's width in pixels.
    pub width: Option<u32>,
    /// `check`: print JSON instead of lines.
    pub json: bool,
}

static JOB: OnceLock<Job> = OnceLock::new();

/// The job, when this process is a headless run.
pub fn job() -> Option<&'static Job> {
    JOB.get()
}

/// A run that hasn't finished in this long has hung: it says so and exits.
const LIMIT: Duration = Duration::from_secs(300);

const KINDS: &[&str] = &[
    "pptx", "ppt", "pptm", "ppsx", "ppsm", "potx", "potm", "docx", "docm", "dotx", "dotm", "xlsx",
    "xlsm", "xltx", "xltm", "csv", "tsv",
];

pub fn usage(command: &str) -> String {
    match command {
        "check" => "usage: writan check <file> [--json]".into(),
        _ => "usage: writan render <file> [--out <folder>] [--width <pixels>]".into(),
    }
}

/// Reads `writan check|render …`. `args` are what follows the subcommand.
pub fn parse(command: &str, args: &[String], cwd: &Path) -> Result<Job, String> {
    let mut file: Option<String> = None;
    let mut out = None;
    let mut width = None;
    let mut json = false;
    let mut it = args.iter();
    let mut options = true;
    while let Some(arg) = it.next() {
        match arg.as_str() {
            "--" if options => options = false,
            "--json" if options && command == "check" => json = true,
            "--out" | "-o" if options && command == "render" => {
                out = Some(it.next().ok_or("--out needs a folder")?.clone());
            }
            "--width" | "-w" if options && command == "render" => {
                let w: u32 = it
                    .next()
                    .and_then(|v| v.parse().ok())
                    .filter(|w| (200..=8000).contains(w))
                    .ok_or("--width needs a number of pixels from 200 to 8000")?;
                width = Some(w);
            }
            a if options && a.starts_with('-') => {
                return Err(format!("unknown option {a}\n{}", usage(command)))
            }
            a => {
                if file.is_some() {
                    return Err(format!("give one file\n{}", usage(command)));
                }
                file = Some(a.to_string());
            }
        }
    }
    let file = file.ok_or_else(|| usage(command))?;
    let path = cwd.join(&file);
    if !path.is_file() {
        return Err(format!("{file}: no such file"));
    }
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase())
        .unwrap_or_default();
    if !KINDS.contains(&ext.as_str()) {
        return Err(format!(
            "{file}: writan {command} reads PowerPoint, Word and Excel files"
        ));
    }
    let abs = |p: &Path| {
        std::path::absolute(p)
            .unwrap_or_else(|_| p.to_path_buf())
            .to_string_lossy()
            .into_owned()
    };
    let out = match out {
        Some(o) => {
            let dir = cwd.join(o);
            std::fs::create_dir_all(&dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            Some(abs(&dir))
        }
        None if command == "render" => Some(abs(cwd)),
        None => None,
    };
    Ok(Job {
        command: command.into(),
        file: abs(&path),
        out,
        width,
        json,
    })
}

/// `writan check|render`: checks the arguments, then lets the app start as a headless run.
/// `Some(code)`: exit with it now.
pub fn start(command: &str, args: &[String]) -> Option<i32> {
    let cwd = std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."));
    let job = match parse(command, args, &cwd) {
        Ok(job) => job,
        Err(e) => {
            let _ = writeln!(std::io::stderr(), "writan: {e}");
            return Some(2);
        }
    };
    #[cfg(target_os = "linux")]
    if std::env::var_os("DISPLAY").is_none() && std::env::var_os("WAYLAND_DISPLAY").is_none() {
        let _ = writeln!(
            std::io::stderr(),
            "writan: {command} measures text with the fonts of a desktop session, and there's no display. Run it in one, or under xvfb-run."
        );
        return Some(2);
    }
    let _ = JOB.set(job);
    None
}

/// The hidden window with the headless page, and a limit on how long it may take.
pub fn open<R: Runtime>(app: &AppHandle<R>) -> tauri::Result<()> {
    #[cfg(target_os = "macos")]
    let _ = app.set_activation_policy(tauri::ActivationPolicy::Accessory);
    WebviewWindowBuilder::new(app, "main", WebviewUrl::App("headless.html".into()))
        .title("Writan")
        .inner_size(1320.0, 860.0)
        .visible(false)
        .focused(false)
        .skip_taskbar(true)
        .build()?;
    let app = app.clone();
    let _ = std::thread::Builder::new()
        .name("headless-limit".into())
        .spawn(move || {
            std::thread::sleep(LIMIT);
            let _ = writeln!(
                std::io::stderr(),
                "writan: it took longer than {} seconds, so it stopped.",
                LIMIT.as_secs()
            );
            app.exit(2);
        });
    Ok(())
}

#[tauri::command]
pub fn headless_job() -> Option<Job> {
    job().cloned()
}

/// A line for the terminal: standard output, or standard error with `error`.
#[tauri::command]
pub fn headless_print(text: String, error: bool) {
    if error {
        let _ = writeln!(std::io::stderr(), "{text}");
    } else {
        let mut out = std::io::stdout();
        let _ = writeln!(out, "{text}");
        let _ = out.flush();
    }
}

#[tauri::command]
pub fn headless_done<R: Runtime>(app: AppHandle<R>, code: i32) {
    if job().is_none() {
        return;
    }
    let _ = std::io::stdout().flush();
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.hide();
    }
    app.exit(code);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reads_the_arguments() {
        let dir = std::env::temp_dir().join(format!("writan-headless-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("deck.pptx"), b"").unwrap();
        std::fs::write(dir.join("notes.md"), b"").unwrap();
        let args = |a: &[&str]| a.iter().map(|s| s.to_string()).collect::<Vec<_>>();

        let job = parse("check", &args(&["deck.pptx", "--json"]), &dir).unwrap();
        assert!(job.json && job.file.ends_with("deck.pptx") && job.out.is_none());

        let job = parse(
            "render",
            &args(&["--out", "pics", "--width", "800", "deck.pptx"]),
            &dir,
        )
        .unwrap();
        assert_eq!(job.width, Some(800));
        assert!(job.out.as_deref().unwrap().ends_with("pics") && dir.join("pics").is_dir());
        assert_eq!(
            parse("render", &args(&["deck.pptx"]), &dir)
                .unwrap()
                .out
                .as_deref(),
            Some(&*dir.to_string_lossy())
        );

        assert!(parse("check", &args(&[]), &dir)
            .unwrap_err()
            .starts_with("usage"));
        assert!(parse("check", &args(&["missing.pptx"]), &dir)
            .unwrap_err()
            .contains("no such file"));
        assert!(parse("check", &args(&["notes.md"]), &dir)
            .unwrap_err()
            .contains("PowerPoint, Word and Excel"));
        assert!(parse("check", &args(&["deck.pptx", "--width", "9"]), &dir)
            .unwrap_err()
            .contains("unknown option"));
        assert!(parse("render", &args(&["deck.pptx", "--width", "9"]), &dir)
            .unwrap_err()
            .contains("200 to 8000"));
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
