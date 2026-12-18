//! The `writan` command, the same on macOS, Windows and Linux:
//!
//! ```text
//! writan [paths]    open files in tabs and a folder in the sidebar
//! writan --as docx report.pdf   open a PDF's Word copy (the right-click menus run this too)
//! writan mcp        run the MCP server for agents in the foreground (the login item runs this)
//! writan status     say whether the app and the server are running, and where
//! writan serve      share all folders, or some, with paired computers, without the app
//! writan pair       pair with a computer showing a code
//! writan check      list a document's layout problems, without opening a window (headless.rs)
//! writan render     write each page or slide of a document as a picture, the same way
//! ```
//!
//! `main.rs` calls `run` before anything else. A subcommand runs here and the process exits with
//! its code. Opening files checks the paths first. Then on Windows and Linux the app starts with
//! them (a second copy hands them to the running one), and on a Mac `open -a` hands them to the
//! app bundle this executable is in.
//!
//! How the command gets on the PATH is in `cli.rs`. On a Mac it's a script that runs this
//! executable with `WRITAN_CLI=1`, which tells a terminal's `writan` from Launch Services starting
//! the app.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::Serialize;

use crate::collab::{background, tailnet};

/// Set by the Mac script, so the executable knows a terminal ran it.
pub const CLI_ENV: &str = "WRITAN_CLI";

const VERSION: &str = env!("CARGO_PKG_VERSION");

fn usage() -> String {
    format!(
        "Writan {VERSION}

Usage:
  writan [file or folder]...   open files in tabs and a folder in the sidebar
  writan mcp                   run the MCP server for AI agents in the foreground
  writan status [--json]       show whether Writan and its MCP server are running, and where
  writan serve [folder]...     share your home folder with your paired computers, or only
                               these folders, in the foreground, on a computer without the
                               app (a server, say). --all shares the home folder again.
  writan pair <code>           pair with the computer showing this code in
                               Settings › Other computers › Add a computer
  writan check <file> [--json] list a PowerPoint, Word or Excel file's layout problems
  writan render <file> [--out <folder>] [--width <pixels>]
                               write each slide, page or sheet as a PNG picture

  check and render measure text with this computer's fonts and Writan's layout engine,
  without opening a window. check exits with 1 when it finds problems.

  writan .             open this folder
  writan notes.md      open a file, or create an empty Markdown, text or LaTeX file
  writan a.pdf b.docx  open several files
  writan ./mcp         open a file or folder named like a command
  writan --as docx report.pdf
                       convert a PDF to a Word document and open that

Options:
  -h, --help            show this help
  -v, --version         show the version
  --as docx             open PDFs as Word documents
"
    )
}

/// Runs a subcommand, or checks the paths to open. `Some(code)`: exit with it. `None`: start the
/// app with these arguments.
pub fn run() -> Option<i32> {
    let args: Vec<String> = std::env::args().collect();
    match args.get(1).map(String::as_str) {
        Some("mcp") if args.get(2).is_some_and(|a| a == "--desktop") => {
            Some(background::serve(background::Start::Desktop, |_| {}))
        }
        Some("mcp") if args.get(2).is_some_and(|a| a == "--login") => {
            Some(background::serve(background::Start::Managed, |_| {}))
        }
        Some("mcp") => {
            attach_console();
            Some(serve_mcp())
        }
        // Login items written before `writan mcp` existed. Remove in the release after 1.2.
        Some(background::LEGACY_FLAG) => {
            Some(background::serve(background::Start::Managed, |_| {
                background::renew_login_item()
            }))
        }
        Some(command @ ("check" | "render")) => {
            attach_console();
            crate::headless::start(command, &args[2..])
        }
        Some("status") => {
            attach_console();
            Some(status(args.iter().skip(2).any(|a| a == "--json")))
        }
        Some("serve") => {
            attach_console();
            Some(serve_files(&args[2..]))
        }
        Some("pair") => {
            attach_console();
            Some(pair(&args[2..]))
        }
        Some("-h" | "--help") => {
            attach_console();
            print!("{}", usage());
            Some(0)
        }
        Some("-v" | "--version") => {
            attach_console();
            println!("Writan {VERSION}");
            Some(0)
        }
        _ => open(&args),
    }
}

/// A Windows executable built for the GUI has no console. A subcommand run from a terminal
/// writes to the terminal's.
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
    let _ = writeln!(std::io::stderr(), "writan: {message}");
}

/// `writan [paths]`. Creates the text files that don't exist yet and reports the paths that
/// don't, like the shell script before it did.
fn open(args: &[String]) -> Option<i32> {
    let mut status = 0;
    let mut paths: Vec<String> = Vec::new();
    let mut as_format: Option<String> = None;
    let mut options = true;
    let mut rest = args.iter().skip(1);
    while let Some(arg) = rest.next() {
        if options && arg.starts_with('-') {
            match arg.as_str() {
                "--" => options = false,
                // The Tauri app could start with its own interface instead of a changed one.
                // This app has no changeable interface.
                "--default-frontend" => {
                    fail("--default-frontend: a changed interface isn't supported in this version");
                    return Some(2);
                }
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
                    fail(&format!("unknown option {arg} (see writan --help)"));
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
        return Some(match open_on_mac(&paths, as_format.as_deref()) {
            Ok(()) => status,
            Err(e) => {
                fail(&e);
                1
            }
        });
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
fn open_on_mac(paths: &[String], as_format: Option<&str>) -> Result<(), String> {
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
    cmd.env_remove(CLI_ENV);
    match cmd.status() {
        Ok(s) if s.success() => Ok(()),
        Ok(_) => Err("couldn't open Writan".into()),
        Err(e) => Err(e.to_string()),
    }
}

/// `writan mcp`: the server in the foreground, saying where it is.
fn serve_mcp() -> i32 {
    let sharing = crate::remote::Config::load().sharing();
    let Some(config) = background::Config::load().filter(|c| c.enabled || sharing) else {
        fail(
            "agents aren't let in. Turn on Settings › AI agents › Let agents into your documents.",
        );
        return 1;
    };
    if let Some(health) = background::running(&config) {
        // A file host has the port but no MCP. Serve it for the life of this command.
        if config.enabled && health.mcp == Some(false) {
            let Some(mut stream) = background::attach(&config) else {
                fail("couldn't connect to Writan's file host");
                return 1;
            };
            announce(&config);
            let _ = std::io::Read::read(&mut stream, &mut [0]);
            return 0;
        }
        fail(&format!(
            "the MCP server is already running at {}",
            config.url()
        ));
        return 1;
    }
    let code = background::serve(background::Start::Foreground, announce);
    if code != 0 {
        fail(&format!("couldn't listen on 127.0.0.1:{}", config.port));
    }
    code
}

/// What the server says once it has its port.
fn announce(config: &background::Config) {
    if config.enabled {
        println!("Writan's MCP server is at {}", config.url());
    }
    let remote = crate::remote::Config::load();
    print_shared(&remote, "Sharing with your paired computers:");
    if remote.machines.is_empty() {
        println!("No computer is paired yet. In Writan on another computer, open Settings › Other computers › Add a computer, then run `writan pair <code>` here.");
    }
    let _ = std::io::stdout().flush();
}

/// Prints the folders this computer shares under `title`, if it shares any.
fn print_shared(remote: &crate::remote::Config, title: &str) {
    let folders = remote.shared();
    if folders.is_empty() {
        return;
    }
    println!("{title}");
    for f in &folders {
        if remote.all_folders() {
            println!("  {f} (all folders)");
        } else {
            println!("  {f}");
        }
    }
}

/// `writan serve [folder]...`: shares all folders, or only the ones named, and runs the server in
/// the foreground on a computer without the app. Where a server already runs, it tells that one
/// instead.
fn serve_files(args: &[String]) -> i32 {
    let mut remote = crate::remote::Config::load();
    let all = args.iter().any(|a| a == "--all");
    let folders: Vec<PathBuf> = args
        .iter()
        .filter(|a| *a != "--all")
        .map(PathBuf::from)
        .collect();
    if all && !folders.is_empty() {
        fail("give --all or folders, not both");
        return 2;
    }
    if all {
        remote.share_all(true);
    }
    if let Err(e) = remote.share(&folders).and_then(|()| remote.save()) {
        fail(&e);
        return 1;
    }
    if remote.shared().is_empty() {
        fail("no folder is shared. Run `writan serve --all`, or name a folder, like `writan serve ~/reports`");
        return 2;
    }
    // Agents on this computer get an MCP server, unless the app turned them off here.
    let config = match background::Config::load() {
        Some(c) => c,
        None => match background::Config::for_agents() {
            Ok(c) => c,
            Err(e) => {
                fail(&e);
                return 1;
            }
        },
    };
    if background::running(&config).is_some() {
        if background::reload_if_running() {
            print_shared(&remote, "Writan's server on this computer now shares:");
            return 0;
        }
        fail("the server running here didn't answer");
        return 1;
    }
    background::set_headless();
    let code = background::serve(background::Start::Foreground, announce);
    if code != 0 {
        fail(&format!("couldn't listen on 127.0.0.1:{}", config.port));
    }
    code
}

/// `writan pair <code>`: pairs with the computer showing the code.
fn pair(args: &[String]) -> i32 {
    let Some(code) = args.first() else {
        fail("give the code the other computer shows, like `writan pair 123456`");
        return 2;
    };
    println!("Waiting for the other computer to allow it…");
    let _ = std::io::stdout().flush();
    let joined = crate::remote::client::block(crate::remote::pair::join(Some(code.clone()), None));
    match joined {
        Ok(machine) => {
            println!("Paired with {}.", machine.name);
            if !background::reload_if_running() {
                let all = if crate::remote::Config::load().shared().is_empty() {
                    " --all"
                } else {
                    ""
                };
                println!("Run `writan serve{all}` to share your folders with it, or `writan serve <folder>` to share chosen folders instead.");
            }
            0
        }
        Err(e) => {
            fail(&e);
            1
        }
    }
}

// ── writan status

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct Status {
    version: &'static str,
    app: AppStatus,
    mcp: McpStatus,
    sharing: SharingStatus,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct SharingStatus {
    /// This computer's name, as its paired computers list it.
    name: String,
    /// It shares its whole home folder, the one folder in `folders`.
    all_folders: bool,
    /// The folders it shares with them.
    folders: Vec<String>,
    /// The computers it paired with.
    computers: Vec<String>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct AppStatus {
    running: bool,
    pid: Option<u32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
struct McpStatus {
    /// Settings › AI agents lets agents in.
    enabled: bool,
    running: bool,
    /// The version of Writan the running server is.
    version: Option<String>,
    /// The address agents on this computer use.
    url: Option<String>,
    /// The address agents on the person's tailnet use, when it's shared there.
    tailnet_url: Option<String>,
    /// A tool call while Writan is closed opens it.
    opens_writan: bool,
}

fn status(json: bool) -> i32 {
    let pid = app_pid();
    let config = background::Config::load();
    let health = config
        .as_ref()
        .and_then(|c| background::running(c).filter(|h| h.mcp.unwrap_or(c.enabled)));
    let tailnet_url = match (&config, &health) {
        (Some(c), Some(_)) => tailnet::status(c.port)
            .url
            .map(|u| format!("{u}/mcp/{}", c.token)),
        _ => None,
    };
    let s = Status {
        version: VERSION,
        app: AppStatus {
            running: pid.is_some(),
            pid,
        },
        mcp: McpStatus {
            enabled: config.as_ref().is_some_and(|c| c.enabled),
            running: health.is_some(),
            version: health.map(|h| h.version),
            url: config.as_ref().filter(|c| c.enabled).map(|c| c.url()),
            tailnet_url,
            opens_writan: config.as_ref().is_some_and(|c| c.opens_writan()),
        },
        sharing: {
            let remote = crate::remote::Config::load();
            SharingStatus {
                name: remote.name.clone(),
                all_folders: remote.all_folders(),
                folders: remote.shared(),
                computers: remote.machines.iter().map(|m| m.name.clone()).collect(),
            }
        },
    };
    if json {
        println!("{}", serde_json::to_string_pretty(&s).unwrap_or_default());
    } else {
        print!("{}", describe(&s));
    }
    0
}

fn describe(s: &Status) -> String {
    let mut out = format!("Writan {}\n", s.version);
    out += &match s.app.pid {
        Some(pid) => format!("App:         running (process {pid})\n"),
        None => "App:         not running\n".into(),
    };
    let m = &s.mcp;
    out += &match (m.enabled, m.running) {
        (false, _) => "MCP server:  off (turn it on in Settings › AI agents)\n".into(),
        (true, false) => "MCP server:  not running (start it with `writan mcp`)\n".into(),
        (true, true) => match m.version.as_deref() {
            Some(v) if v != s.version => format!("MCP server:  running, Writan {v}\n"),
            _ => "MCP server:  running\n".into(),
        },
    };
    if let Some(url) = &m.url {
        out += &format!("  Address:   {url}\n");
    }
    if let Some(url) = &m.tailnet_url {
        out += &format!("  Tailscale: {url}\n");
    }
    if m.enabled {
        let opens = if m.opens_writan { "yes" } else { "no" };
        out += &format!("  Opens Writan for agents: {opens}\n");
    }
    let sh = &s.sharing;
    if sh.computers.is_empty() {
        out += "Computers:   none paired (Settings › Other computers)\n";
    } else {
        out += &format!("Computers:   {}\n", sh.computers.join(", "));
    }
    if !sh.folders.is_empty() {
        out += &format!("Shares as {}:\n", sh.name);
        for f in &sh.folders {
            let all = if sh.all_folders { " (all folders)" } else { "" };
            out += &format!("  {f}{all}\n");
        }
    }
    out
}

// ── Whether the app is running

/// The file the app keeps its process id in while it runs.
fn pid_file() -> Option<PathBuf> {
    Some(background::data_dir()?.join("app.pid"))
}

/// Called when the app starts.
pub fn app_started() {
    if let Some(file) = pid_file() {
        if let Some(dir) = file.parent() {
            let _ = std::fs::create_dir_all(dir);
        }
        let _ = std::fs::write(file, std::process::id().to_string());
    }
}

/// Called when the app quits.
pub fn app_quit() {
    if let Some(file) = pid_file() {
        if std::fs::read_to_string(&file).is_ok_and(|t| t.trim() == std::process::id().to_string())
        {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// The running app's process id. A file left by an app that crashed names a process that's gone
/// or isn't Writan.
fn app_pid() -> Option<u32> {
    let pid: u32 = std::fs::read_to_string(pid_file()?)
        .ok()?
        .trim()
        .parse()
        .ok()?;
    is_writan(pid).then_some(pid)
}

fn is_writan(pid: u32) -> bool {
    #[cfg(target_os = "linux")]
    {
        std::fs::read_link(format!("/proc/{pid}/exe")).is_ok_and(|exe| {
            exe.file_name()
                .is_some_and(|n| n.to_string_lossy().starts_with("writan"))
        })
    }
    #[cfg(target_os = "macos")]
    {
        std::process::Command::new("/bin/ps")
            .args(["-p", &pid.to_string(), "-o", "comm="])
            .output()
            .is_ok_and(|o| {
                o.status.success() && String::from_utf8_lossy(&o.stdout).contains("writan")
            })
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        std::process::Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .is_ok_and(|o| {
                String::from_utf8_lossy(&o.stdout)
                    .to_ascii_lowercase()
                    .contains("\"writan.exe\"")
            })
    }
    #[cfg(not(any(target_os = "linux", target_os = "macos", windows)))]
    {
        let _ = pid;
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_text_files_are_created() {
        assert!(creatable(Path::new("notes.md")));
        assert!(creatable(Path::new("a/b/Report.TEX")));
        assert!(creatable(Path::new("x.txt")));
        assert!(!creatable(Path::new("deck.pptx")));
        assert!(!creatable(Path::new("folder")));
    }

    #[test]
    fn a_changed_interface_is_refused() {
        let args = ["writan".to_owned(), "--default-frontend".to_owned()];
        assert_eq!(open(&args), Some(2));
        assert!(!usage().contains("--default-frontend"));
    }

    #[test]
    fn status_reads_plainly() {
        let s = Status {
            version: "1.2.0",
            app: AppStatus {
                running: true,
                pid: Some(42),
            },
            mcp: McpStatus {
                enabled: true,
                running: true,
                version: Some("1.2.0".into()),
                url: Some("http://127.0.0.1:47815/mcp/abc".into()),
                tailnet_url: None,
                opens_writan: false,
            },
            sharing: SharingStatus {
                name: "bbb".into(),
                all_folders: false,
                folders: vec!["/home/e/reports".into()],
                computers: vec!["macbook".into()],
            },
        };
        let text = describe(&s);
        assert!(text.contains("App:         running (process 42)"), "{text}");
        assert!(text.contains("MCP server:  running\n"), "{text}");
        assert!(
            text.contains("Address:   http://127.0.0.1:47815/mcp/abc"),
            "{text}"
        );
        assert!(text.contains("Opens Writan for agents: no"), "{text}");
        assert!(text.contains("Computers:   macbook"), "{text}");
        assert!(
            text.contains("Shares as bbb:\n  /home/e/reports\n"),
            "{text}"
        );
        let off = Status {
            mcp: McpStatus {
                enabled: false,
                running: false,
                version: None,
                url: None,
                tailnet_url: None,
                opens_writan: false,
            },
            ..s
        };
        assert!(describe(&off).contains("MCP server:  off"));
        let all = Status {
            sharing: SharingStatus {
                name: "bbb".into(),
                all_folders: true,
                folders: vec!["/home/e".into()],
                computers: vec![],
            },
            ..off
        };
        assert!(describe(&all).contains("Shares as bbb:\n  /home/e (all folders)\n"));
    }
}
