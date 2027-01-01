//! The `writan` command, which opens files and folders, the same on macOS, Windows and Linux:
//!
//! ```text
//! writan [paths]    open files in tabs and a folder in the sidebar
//! writan --as docx report.pdf   open a PDF's Word copy (the right-click menus run this too)
//! ```
//!
//! `main.rs` calls `run` before anything else. It checks the paths first. Then on Windows and
//! Linux the app starts with them (a second copy hands them to the running one), and on a Mac
//! `open -a` hands them to the app bundle this executable is in.
//!
//! The app and the login item also run this executable as the server for agents and paired
//! computers, with `mcp --desktop` or `mcp --login` (`collab/background.rs`). Those aren't for
//! people: `writan mcp` is a path like any other.
//!
//! How the command gets on the PATH is in `cli.rs`. On a Mac it's a script that runs this
//! executable with `WRITAN_CLI=1`, which tells a terminal's `writan` from Launch Services starting
//! the app.

use std::io::Write;
use std::path::Path;

use crate::collab::background;
use crate::identity::{APP, COMMAND};

/// Set by the Mac script, so the executable knows a terminal ran it.
pub const CLI_ENV: &str = "WRITAN_CLI";

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() -> String {
    format!(
        "{APP} {VERSION}

Usage:
  writan [file or folder]...   open files in tabs and a folder in the sidebar

  writan .             open this folder
  writan notes.md      open a file, or create an empty Markdown, text or LaTeX file
  writan a.pdf b.docx  open several files
  writan --as docx report.pdf
                       convert a PDF to a Word document and open that

Options:
  -h, --help            show this help
  -v, --version         show the version
  --as docx             open PDFs as Word documents
  --default-frontend    start with Writan's own interface instead of a changed one
"
    )
    .replace("\n  writan ", &format!("\n  {COMMAND} "))
}

/// Runs the server, or checks the paths to open. `Some(code)`: exit with it. `None`: start the app
/// with these arguments.
pub fn run() -> Option<i32> {
    // `ssh` asking for a password.
    if let Some(code) = crate::remote::askpass::run() {
        return Some(code);
    }
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("mcp") if args.get(2).is_some_and(|a| a == "--desktop") => {
            Some(background::serve(background::Start::Desktop, || {}))
        }
        Some("mcp") if args.get(2).is_some_and(|a| a == "--login") => {
            Some(background::serve(background::Start::Managed, || {}))
        }
        // Login items written by 1.1. Remove in the release after 1.2.
        Some(background::LEGACY_FLAG) => Some(background::serve(
            background::Start::Managed,
            background::renew_login_item,
        )),
        Some("-h" | "--help") => {
            attach_console();
            print!("{}", usage());
            Some(0)
        }
        Some("-v" | "--version") => {
            attach_console();
            println!("{APP} {VERSION}");
            Some(0)
        }
        _ => open(&args),
    }
}

/// A Windows executable built for the GUI has no console. What it prints goes to the terminal's.
fn attach_console() {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::System::Console::{AttachConsole, ATTACH_PARENT_PROCESS};
        let _ = AttachConsole(ATTACH_PARENT_PROCESS);
    }
}

/// What a terminal gets for an error.
fn fail(message: &str) {
    attach_console();
    let _ = writeln!(std::io::stderr(), "{COMMAND}: {message}");
}

/// `writan [paths]`. Creates the text files that don't exist yet and reports the paths that
/// don't, like the shell script before it did.
fn open(args: &[String]) -> Option<i32> {
    let mut status = 0;
    let mut paths: Vec<String> = Vec::new();
    let mut default_frontend = false;
    let mut as_format: Option<String> = None;
    let mut options = true;
    let mut rest = args.iter().skip(1);
    while let Some(arg) = rest.next() {
        if options && arg.starts_with('-') {
            match arg.as_str() {
                "--" => options = false,
                crate::frontend::FLAG => default_frontend = true,
                a if a == "--as" || a.starts_with("--as=") => {
                    let format = match a.strip_prefix("--as=") {
                        Some(format) => format,
                        None => rest.next().map(String::as_str).unwrap_or_default(),
                    };
                    if format.is_empty() {
                        fail("--as needs a format, like --as docx");
                        return Some(2);
                    }
                    if !crate::cli::OPEN_AS.contains(&format) {
                        fail(&format!("can't open files as {format}"));
                        return Some(2);
                    }
                    as_format = Some(format.to_string());
                }
                // Old macOS adds a process serial number when Launch Services starts an app.
                a if a.starts_with("-psn_") => {}
                _ => {
                    fail(&format!("unknown option {arg} (see {COMMAND} --help)"));
                    return Some(2);
                }
            }
            continue;
        }
        let path = Path::new(arg);
        if let Some(format) = &as_format {
            if !path.exists() {
                fail(&format!("{arg}: no such file"));
                status = 1;
                continue;
            }
            if !path.is_file() || !crate::cli::opens_as(path, format) {
                fail(&format!("{arg}: only a PDF opens as {format}"));
                status = 1;
                continue;
            }
        }
        if !path.exists() {
            if creatable(path) {
                // Never truncates a file that appeared meanwhile.
                let created = std::fs::OpenOptions::new()
                    .write(true)
                    .create_new(true)
                    .open(path);
                if let Err(e) = created.map(drop).or_else(|e| match e.kind() {
                    // Not a link to a file that's missing, which the app couldn't open.
                    std::io::ErrorKind::AlreadyExists if path.exists() => Ok(()),
                    _ => Err(e),
                }) {
                    fail(&format!("{arg}: {e}"));
                    status = 1;
                    continue;
                }
            } else {
                fail(&format!("{arg}: no such file or folder"));
                status = 1;
                continue;
            }
        }
        paths.push(arg.clone());
    }
    if paths.is_empty() && status != 0 {
        return Some(status);
    }
    if cfg!(target_os = "macos") && std::env::var_os(CLI_ENV).is_some() {
        return Some(
            match open_on_mac(&paths, as_format.as_deref(), default_frontend) {
                Ok(()) => status,
                Err(e) => {
                    fail(&e);
                    1
                }
            },
        );
    }
    // Windows and Linux: this process is the app. It reads the paths that exist, and `--as`,
    // from its arguments (`cli::opens_from_args`), or hands them to the copy already running.
    None
}

/// A file Writan can start empty.
fn creatable(path: &Path) -> bool {
    let ext = path
        .extension()
        .map(|e| e.to_string_lossy().to_ascii_lowercase());
    matches!(ext.as_deref(), Some("md" | "markdown" | "txt" | "tex"))
}

/// Hands paths to the app bundle this executable is in, through Launch Services, so they reach
/// the running app or start it. With `--as`, it hands over a request file that names the format
/// and the paths (`cli::write_request`).
fn open_on_mac(
    paths: &[String],
    as_format: Option<&str>,
    default_frontend: bool,
) -> Result<(), String> {
    let exe = std::env::current_exe()
        .and_then(std::fs::canonicalize)
        .map_err(|e| e.to_string())?;
    let bundle = crate::launch_services::bundle_app_dir(&exe)
        .ok_or("this copy of Writan isn't in an app bundle")?;
    let mut cmd = std::process::Command::new("/usr/bin/open");
    cmd.arg("-a").arg(bundle);
    let request;
    let paths = match as_format {
        Some(format) => {
            request = [
                crate::cli::write_request(&std::env::temp_dir(), paths, format)?
                    .to_string_lossy()
                    .into_owned(),
            ];
            &request[..]
        }
        None => paths,
    };
    for path in paths {
        // A leading dash would read as an option to open.
        if path.starts_with('-') {
            cmd.arg(format!("./{path}"));
        } else {
            cmd.arg(path);
        }
    }
    if default_frontend {
        cmd.args(["--args", crate::frontend::FLAG]);
    }
    cmd.env_remove(CLI_ENV);
    match cmd.status() {
        Ok(s) if s.success() => Ok(()),
        Ok(_) => Err("couldn't open Writan".into()),
        Err(e) => Err(e.to_string()),
    }
}
