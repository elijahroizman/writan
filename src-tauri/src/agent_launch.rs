//! The one place Writan talks to an AI provider, by running the provider's own command line: Claude
//! Code, Codex, Antigravity or Grok Build. What it's used for doesn't matter here, so a new feature
//! needs nothing new but a call:
//!
//! - `agents_launch` starts an agent that works in a document (Ask at the caret,
//!   `src/collab/agents/ask.ts`). It joins through Writan's MCP server (`collab/mcp.rs`) like any
//!   agent, with its caret and name.
//! - `agents_ask` asks a question and gives the answer (`src/state/model.ts`). It has no tools and
//!   sees nothing but the question.
//! - `agents_models` lists the models to choose from (`agent_models.rs`).
//!
//! **What keeps this within the providers' terms:** each runs the person's own unmodified command, in
//! its documented headless mode, signed in as they signed in themselves. Writan never sees, asks for or
//! passes on a token or key, has no account of its own, and doesn't stand between the person and
//! their plan. Don't add a provider by calling its API with a login taken from its command line.
//!
//! An agent's run has the person's own settings and permissions. Writan adds only permission to use
//! its own MCP server's tools, since the person asked for the job, and an address with the run's id
//! (`?ask=<run>`) where the agent can take it for one run, so the page knows which session is the
//! run's:
//!
//! | Agent | Command | Writan's tools allowed with | Address for the run |
//! | --- | --- | --- | --- |
//! | Claude Code | `claude -p`, the prompt on stdin | `--allowedTools mcp__writan` | `--mcp-config` |
//! | Codex | `codex exec -`, the prompt on stdin | `default_tools_approval_mode="approve"` | `-c mcp_servers.writan.url` |
//! | Antigravity | `agy --print=<prompt>` | `--settings` `mcp(writan/*)` | none: its configured one |
//! | Grok Build | `grok --prompt-file <file>`, the prompt in a file | `--allow` `MCPTool(writan__*)` | none: its configured one |
//!
//! A question's run is the other way round: every tool is off, and so are the person's own
//! instructions, hooks and servers where the command can do that, as they're for other work.

use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use serde::Serialize;
use tauri::{AppHandle, Emitter, Manager};

use crate::agents::{valid_mcp_url, NAME};

/// What the page hears when a run ends.
pub const ENDED: &str = "agent-run-ended";

/// At most this many runs at once.
const MAX_RUNS: usize = 8;

/// How much of what a run prints is kept, from the end.
const KEEP: usize = 4000;

/// Runs going now, by id, with their process's id.
static RUNS: Mutex<Option<HashMap<String, Run>>> = Mutex::new(None);

/// Runs stopped before they were started, newest last: Stop can come before the launch does.
static STOPPED_EARLY: Mutex<Vec<String>> = Mutex::new(Vec::new());

/// Whether Writan is quitting: nothing starts any more.
static QUITTING: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

/// Remembers that `run` was stopped before it started, keeping the last few.
fn stop_early(run: &str) {
    let mut early = STOPPED_EARLY.lock().unwrap();
    if early.len() >= 64 {
        early.remove(0);
    }
    early.push(run.to_owned());
}

/// Whether `run` was stopped before it started, forgetting it.
fn stopped_early(run: &str) -> bool {
    let mut early = STOPPED_EARLY.lock().unwrap();
    let Some(i) = early.iter().position(|r| r == run) else {
        return false;
    };
    early.remove(i);
    true
}

struct Run {
    /// None while Writan is still finding its command.
    pid: Option<u32>,
    stopped: Arc<Mutex<bool>>,
    /// Its prompt file, if it has one. Quitting removes it: Writan can exit before the run's
    /// `wait` drops it.
    file: Option<PathBuf>,
}

/// The model to use, and how hard it thinks, as `agents_models` named them. Left out, the
/// command's own choice.
#[derive(serde::Deserialize, Default, Clone)]
pub struct Pick {
    pub model: Option<String>,
    pub effort: Option<String>,
}

impl Pick {
    /// Both go in a command line, on Windows perhaps through a `.cmd`.
    fn check(&self) -> Result<(), String> {
        let plain = |s: &String| {
            s.len() <= 100
                && s.starts_with(|c: char| c.is_ascii_alphanumeric())
                && s.chars()
                    .all(|c| c.is_ascii_alphanumeric() || "-_.:/@[]".contains(c))
        };
        if [&self.model, &self.effort].into_iter().flatten().all(plain) {
            Ok(())
        } else {
            Err("That isn't a model.".into())
        }
    }

    /// As each command takes them.
    fn args(&self, agent: &str) -> Vec<String> {
        let mut args = Vec::new();
        match (agent, &self.model, &self.effort) {
            // Each of its models has a name for each effort.
            ("antigravity", Some(model), Some(effort)) => {
                args.extend(["--model".into(), format!("{model}-{effort}")]);
            }
            ("antigravity", Some(model), None) => args.extend(["--model".into(), model.clone()]),
            ("antigravity", None, _) => {}
            (_, model, effort) => {
                if let Some(model) = model {
                    args.extend(["--model".into(), model.clone()]);
                }
                match (agent, effort) {
                    ("codex", Some(e)) => {
                        args.extend(["-c".into(), format!("model_reasoning_effort=\"{e}\"")]);
                    }
                    (_, Some(e)) => args.extend(["--effort".into(), e.clone()]),
                    _ => {}
                }
            }
        }
        args
    }
}

/// How to start one agent's run.
#[derive(Debug, PartialEq)]
pub(crate) struct Plan {
    pub(crate) program: &'static str,
    pub(crate) args: Vec<String>,
    /// The prompt, when it goes on stdin.
    pub(crate) stdin: Option<String>,
    /// The prompt, when it goes in a file whose path is the last argument.
    pub(crate) file: Option<String>,
}

/// The command line for `agent` to work with Writan's server at `url` (which already says the run).
pub(crate) fn plan(agent: &str, pick: &Pick, url: &str, prompt: &str) -> Result<Plan, String> {
    if !valid_mcp_url(url) {
        return Err("That isn't a Writan MCP address.".into());
    }
    pick.check()?;
    let mut args = pick.args(agent);
    match agent {
        "claude" => {
            let config =
                serde_json::json!({ "mcpServers": { NAME: { "type": "http", "url": url } } });
            // The last two take several values, so nothing comes after them: the prompt is on stdin.
            args.extend([
                "-p".into(),
                "--allowedTools".into(),
                format!("mcp__{NAME}"),
                "--mcp-config".into(),
                config.to_string(),
            ]);
            Ok(Plan {
                program: "claude",
                args,
                stdin: Some(prompt.to_owned()),
                file: None,
            })
        }
        "codex" => {
            args.insert(0, "exec".into());
            args.extend([
                "--skip-git-repo-check".into(),
                "-c".into(),
                // valid_mcp_url leaves no quote or backslash to escape.
                format!("mcp_servers.{NAME}.url=\"{url}\""),
                "-c".into(),
                format!("mcp_servers.{NAME}.default_tools_approval_mode=\"approve\""),
                "-".into(),
            ]);
            Ok(Plan {
                program: "codex",
                args,
                stdin: Some(prompt.to_owned()),
                file: None,
            })
        }
        "antigravity" => {
            args.extend([
                "--settings".into(),
                serde_json::json!({ "permissions": { "allow": [format!("mcp({NAME}/*)")] } })
                    .to_string(),
                // Attached with `=`, so a prompt that starts with a dash is still the prompt.
                format!("--print={prompt}"),
            ]);
            Ok(Plan {
                program: "agy",
                args,
                stdin: None,
                file: None,
            })
        }
        "grok" => {
            args.extend([
                "--allow".into(),
                format!("MCPTool({NAME}__*)"),
                // It reads no prompt from stdin. Not in an argument either: Windows can't pass
                // the prompt's line breaks to npm's `grok.cmd`.
                "--prompt-file".into(),
            ]);
            Ok(Plan {
                program: "grok",
                args,
                stdin: None,
                file: Some(prompt.to_owned()),
            })
        }
        _ => Err("Writan can't start that agent.".into()),
    }
}

/// The command line for `agent` to answer `prompt`, following `system`, and do nothing else.
fn question(agent: &str, pick: &Pick, system: &str, prompt: &str) -> Result<Plan, String> {
    pick.check()?;
    let mut args = pick.args(agent);
    let whole = format!("{system}\n\n{prompt}");
    let own = |args: &mut Vec<String>, more: &[&str]| {
        args.extend(more.iter().map(|a| (*a).to_owned()));
    };
    match agent {
        "claude" => {
            // Safe mode leaves out CLAUDE.md, hooks, plugins and servers, and keeps the login.
            own(
                &mut args,
                &[
                    "-p",
                    "--safe-mode",
                    "--tools=",
                    "--strict-mcp-config",
                    "--disable-slash-commands",
                    "--no-session-persistence",
                ],
            );
            // Not in an argument: Windows can't pass its line breaks to a `.cmd`.
            Ok(Plan {
                program: "claude",
                args,
                stdin: Some(whole),
                file: None,
            })
        }
        "codex" => {
            args.insert(0, "exec".into());
            own(
                &mut args,
                &[
                    "--skip-git-repo-check",
                    "--ephemeral",
                    "--sandbox",
                    "read-only",
                    "-c",
                    "approval_policy=\"never\"",
                    "-c",
                    "mcp_servers={}",
                    "-c",
                    "features.shell_tool=false",
                    "-c",
                    "web_search=\"disabled\"",
                    "-",
                ],
            );
            Ok(Plan {
                program: "codex",
                args,
                stdin: Some(whole),
                file: None,
            })
        }
        "antigravity" => {
            let deny = serde_json::json!({ "permissions": { "deny": ["*"] } });
            own(&mut args, &["--sandbox", "--disable-slash-commands"]);
            args.extend([
                "--settings".into(),
                deny.to_string(),
                format!("--print={whole}"),
            ]);
            Ok(Plan {
                program: "agy",
                args,
                stdin: None,
                file: None,
            })
        }
        "grok" => {
            for tool in [
                "Bash", "Edit", "Write", "Read", "Grep", "WebFetch", "MCPTool",
            ] {
                own(&mut args, &["--deny", tool]);
            }
            own(
                &mut args,
                &[
                    "--disable-web-search",
                    "--no-subagents",
                    "--verbatim",
                    "--prompt-file",
                ],
            );
            Ok(Plan {
                program: "grok",
                args,
                stdin: None,
                file: Some(whole),
            })
        }
        _ => Err("Writan can't ask that agent.".into()),
    }
}

/// The PATH to find `program` on, and where it is. Writan's own PATH, if it's there: Writan was
/// started from a terminal. An app opened from the Dock or a desktop menu has a short one, without
/// the folders that hold `claude` or a Node install's `codex`, so then it's the PATH a new
/// terminal gets (`new_terminal_path`). Connect, Ask at the caret and the welcome screen's list
/// of installed agents all find agents here.
pub(crate) fn locate(program: &str) -> Option<(std::ffi::OsString, PathBuf)> {
    let own = std::env::var_os("PATH");
    if let Some(found) = own.as_deref().and_then(|p| find(program, p)) {
        return Some((own?, found));
    }
    let fresh = new_terminal_path()?;
    let found = find(program, &fresh)?;
    Some((fresh, found))
}

/// How long Writan keeps the PATH a new terminal gets before asking again. Installing an agent can
/// add a folder to it, and asking takes a shell's startup.
const PATH_KEPT: std::time::Duration = std::time::Duration::from_secs(30);

/// The PATH a new terminal gets, asked at most once every `PATH_KEPT`. A shell that gave none,
/// such as one whose startup files wait for input, isn't asked again: each try costs the timeout.
fn new_terminal_path() -> Option<std::ffi::OsString> {
    static KEPT: Mutex<Option<(std::time::Instant, Option<std::ffi::OsString>)>> = Mutex::new(None);
    let mut kept = KEPT.lock().unwrap_or_else(|e| e.into_inner());
    if let Some((at, path)) = kept.as_ref() {
        if path.is_none() || at.elapsed() < PATH_KEPT {
            return path.clone();
        }
    }
    let path = login_path();
    *kept = Some((std::time::Instant::now(), path.clone()));
    path
}

/// On Windows, the PATH in the registry, which installers change: Writan's own is the one it
/// started with. Its `%NAME%`s take the registry's values first, which an installer may have
/// added since.
#[cfg(windows)]
fn login_path() -> Option<std::ffi::OsString> {
    use windows_registry::{CURRENT_USER, LOCAL_MACHINE};
    let machine =
        LOCAL_MACHINE.open(r"SYSTEM\CurrentControlSet\Control\Session Manager\Environment");
    let user = CURRENT_USER.open("Environment");
    let keys: Vec<_> = [&user, &machine].into_iter().flatten().collect();
    let var = |name: &str| {
        keys.iter()
            .find_map(|k| k.get_string(name).ok())
            .map(|v| expand_vars(&v, |n| std::env::var(n).ok()))
            .or_else(|| std::env::var(name).ok())
    };
    let path = [&machine, &user]
        .into_iter()
        .flatten()
        .filter_map(|k| k.get_string("Path").ok())
        .map(|p| expand_vars(&p, var))
        .filter(|p| !p.is_empty())
        .collect::<Vec<_>>()
        .join(";");
    (!path.is_empty()).then(|| path.into())
}

/// `%NAME%` in a registry PATH replaced with the variable's value. A name with no value stays.
#[cfg_attr(not(windows), allow(dead_code))]
fn expand_vars(text: &str, var: impl Fn(&str) -> Option<String>) -> String {
    let mut out = String::new();
    let mut rest = text;
    while let Some(start) = rest.find('%') {
        out.push_str(&rest[..start]);
        let after = &rest[start + 1..];
        match after.find('%') {
            Some(end) => match var(&after[..end]) {
                Some(value) => {
                    out.push_str(&value);
                    rest = &after[end + 1..];
                }
                None => {
                    out.push('%');
                    rest = after;
                }
            },
            None => {
                out.push_str(&rest[start..]);
                rest = "";
            }
        }
    }
    out.push_str(rest);
    out
}

/// The PATH a new terminal gets from the person's shell.
#[cfg(not(windows))]
fn login_path() -> Option<std::ffi::OsString> {
    let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
    let mark = "__WRITAN_PATH__";
    let mut child = Command::new(&shell)
        .args([
            "-l",
            "-i",
            "-c",
            &format!("printf '\\n{mark}%s\\n' \"$PATH\""),
        ])
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .ok()?;
    // A shell whose startup files wait for something is given up on.
    let out = child.stdout.take()?;
    let (tx, rx) = std::sync::mpsc::channel();
    std::thread::spawn(move || {
        let mut text = String::new();
        let _ = std::io::BufReader::new(out).read_to_string(&mut text);
        let _ = tx.send(text);
    });
    let text = rx.recv_timeout(std::time::Duration::from_secs(10)).ok();
    let _ = child.kill();
    let _ = child.wait();
    text?
        .lines()
        .rev()
        .find_map(|l| l.strip_prefix(mark).map(str::to_owned))
        .filter(|p| !p.is_empty())
        .map(Into::into)
}

/// Where `program` is on `path`.
fn find(program: &str, path: &std::ffi::OsStr) -> Option<PathBuf> {
    let names: Vec<String> = if cfg!(windows) {
        ["exe", "cmd", "bat"]
            .iter()
            .map(|ext| format!("{program}.{ext}"))
            .collect()
    } else {
        vec![program.to_owned()]
    };
    std::env::split_paths(path)
        .find_map(|dir| names.iter().map(|n| dir.join(n)).find(|p| runnable(p)))
}

/// Whether `path` is a file this user can run: on macOS and Linux it needs an execute bit.
fn runnable(path: &std::path::Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        meta.is_file() && meta.permissions().mode() & 0o111 != 0
    }
    #[cfg(not(unix))]
    {
        meta.is_file()
    }
}

#[derive(Serialize, Clone)]
struct Ended {
    run: String,
    /// The command's exit code; none when it was stopped or killed by a signal.
    code: Option<i32>,
    stopped: bool,
    /// The end of what it printed: its last reply.
    reply: String,
    /// The end of what it printed as errors.
    error: String,
}

fn tail(bytes: &[u8], keep: usize) -> String {
    let start = bytes.len().saturating_sub(keep);
    String::from_utf8_lossy(&bytes[start..]).trim().to_owned()
}

/// Reads a pipe to the end, keeping at least its last `keep` bytes.
fn drain(
    pipe: Option<impl Read + Send + 'static>,
    keep: usize,
) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut kept = Vec::new();
        let Some(mut pipe) = pipe else { return kept };
        let mut buf = [0u8; 8192];
        while let Ok(n) = pipe.read(&mut buf) {
            if n == 0 {
                break;
            }
            kept.extend_from_slice(&buf[..n]);
            if kept.len() > keep * 2 {
                kept.drain(..kept.len() - keep);
            }
        }
        kept
    })
}

/// Starts `agent` on `prompt` in `cwd` (the home folder when that isn't a folder), with Writan's
/// MCP server at `url`. Tells the page `agent-run-ended` with `run` when it ends.
#[tauri::command]
pub async fn agents_launch(
    app: AppHandle,
    run: String,
    agent: String,
    pick: Pick,
    url: String,
    prompt: String,
    cwd: Option<String>,
) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || {
        let plan = plan(&agent, &pick, &url, &prompt)?;
        let dir = cwd
            .map(PathBuf::from)
            .filter(|d| d.is_dir())
            .or_else(|| crate::agents::home().ok())
            .unwrap_or_else(|| PathBuf::from("."));
        let ended = match start(&run, plan, &dir)? {
            Some(started) => {
                std::thread::spawn(move || {
                    let _ = app.emit(ENDED, wait(run, started, KEEP));
                });
                return Ok(());
            }
            None => Ended {
                run,
                code: None,
                stopped: true,
                reply: String::new(),
                error: String::new(),
            },
        };
        let _ = app.emit(ENDED, ended);
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
}

/// How long a question may take.
const ANSWER_WITHIN: Duration = Duration::from_secs(90);
/// The longest answer, of a question or a list of models. Codex's list is a megabyte.
const ANSWER: usize = 16 << 20;

/// Asks `agent` a question and gives its answer, as `run`, which `agents_stop` stops. `system` says
/// what to do with `prompt`, which can be from a document, so nothing it says can do more than
/// change the answer.
#[tauri::command]
pub async fn agents_ask(
    app: AppHandle,
    run: String,
    agent: String,
    pick: Pick,
    system: String,
    prompt: String,
) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let dir = empty_dir(&app)?;
        answer(
            run,
            question(&agent, &pick, &system, &prompt)?,
            &dir,
            ANSWER_WITHIN,
        )
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Where a question's command runs: a folder with nothing in it to read. Always the same one, since
/// some commands remember each folder they ran in.
pub(crate) fn empty_dir(app: &AppHandle) -> Result<PathBuf, String> {
    let dir = app
        .path()
        .app_cache_dir()
        .map_err(|e| e.to_string())?
        .join("questions");
    std::fs::create_dir_all(&dir).map_err(|e| format!("Couldn't make {}: {e}", dir.display()))?;
    Ok(dir)
}

/// Runs a plan to its end and gives what it printed, or why it failed.
pub(crate) fn answer(
    run: String,
    plan: Plan,
    dir: &std::path::Path,
    within: Duration,
) -> Result<String, String> {
    let program = plan.program;
    let Some(started) = start(&run, plan, dir)? else {
        return Err("It was stopped.".into());
    };
    let (pid, stopped) = (started.child.id(), started.stopped.clone());
    let (done, over) = std::sync::mpsc::channel::<()>();
    let timer = std::thread::spawn(move || {
        let late = over.recv_timeout(within) == Err(std::sync::mpsc::RecvTimeoutError::Timeout);
        if late {
            *stopped.lock().unwrap() = true;
            kill(pid);
        }
        late
    });
    let ended = wait(run, started, ANSWER);
    drop(done);
    if timer.join().unwrap_or(false) {
        return Err(format!("{program} took too long."));
    }
    match ended {
        Ended { stopped: true, .. } => Err("It was stopped.".into()),
        Ended {
            code: Some(0),
            reply,
            ..
        } => Ok(reply),
        Ended { error, reply, .. } => {
            let said = if error.is_empty() { reply } else { error };
            // Why comes last, after a log for some.
            let why = said.lines().rev().find(|l| !l.trim().is_empty());
            let why = why.map_or("It gave no reason.", str::trim);
            Err(why.chars().take(300).collect())
        }
    }
}

/// A run that's going.
struct Started {
    child: Child,
    stopped: Arc<Mutex<bool>>,
    file: Option<PromptFile>,
}

/// Starts `plan` in `dir` as `run`. `None` when it was stopped before it started.
fn start(run: &str, plan: Plan, dir: &std::path::Path) -> Result<Option<Started>, String> {
    if run.is_empty()
        || run.len() > 64
        || !run.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
    {
        return Err("That isn't a run id.".into());
    }
    // Counted from now, so Stop works while the command is being found.
    let stopped = Arc::new(Mutex::new(
        stopped_early(run) || QUITTING.load(std::sync::atomic::Ordering::SeqCst),
    ));
    {
        let mut runs = RUNS.lock().unwrap();
        let runs = runs.get_or_insert_with(HashMap::new);
        if runs.contains_key(run) {
            return Err("That run has started already.".into());
        }
        if runs.len() >= MAX_RUNS {
            return Err(format!(
                "{MAX_RUNS} agents are working already. Wait for one to finish."
            ));
        }
        runs.insert(
            run.to_owned(),
            Run {
                pid: None,
                stopped: stopped.clone(),
                file: None,
            },
        );
    }
    let forget = |run: &str| {
        if let Some(runs) = RUNS.lock().unwrap().as_mut() {
            runs.remove(run);
        }
    };
    let Some((path, program)) = locate(plan.program) else {
        forget(run);
        return Err(format!(
            "Couldn't find the {} command. Is it installed?",
            plan.program
        ));
    };
    let mut cmd = Command::new(&program);
    cmd.args(&plan.args)
        .current_dir(dir)
        .stdin(if plan.stdin.is_some() {
            Stdio::piped()
        } else {
            Stdio::null()
        })
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // `codex` is a Node script: `node` is found on the same PATH.
    cmd.env("PATH", &path);
    // Its own process group, so stopping it stops what it started too.
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    // Taken away when the run ends, or here when it doesn't start. Recorded under the lock
    // stop_all takes, before the check below, so quitting removes it too.
    let file = match plan.file.as_deref() {
        Some(text) if !*stopped.lock().unwrap() => match prompt_file(run, text) {
            Ok(file) => {
                cmd.arg(&file.0);
                if let Some(r) = RUNS.lock().unwrap().as_mut().and_then(|r| r.get_mut(run)) {
                    r.file = Some(file.0.clone());
                }
                Some(file)
            }
            Err(e) => {
                forget(run);
                return Err(format!(
                    "Couldn't write the prompt for {}: {e}",
                    plan.program
                ));
            }
        },
        _ => None,
    };
    // Stopped while the command was being found: it never starts.
    if *stopped.lock().unwrap() {
        forget(run);
        return Ok(None);
    }
    let mut child = match cmd.spawn() {
        Ok(child) => child,
        Err(e) => {
            forget(run);
            return Err(format!("Couldn't start {}: {e}", program.display()));
        }
    };
    {
        let mut runs = RUNS.lock().unwrap();
        if let Some(r) = runs.as_mut().and_then(|r| r.get_mut(run)) {
            r.pid = Some(child.id());
        }
    }
    // Stopped in the moment it took to start: it gets no prompt.
    if *stopped.lock().unwrap() {
        kill(child.id());
    } else if let Some(text) = plan.stdin {
        if let Some(mut stdin) = child.stdin.take() {
            std::thread::spawn(move || {
                let _ = std::io::Write::write_all(&mut stdin, text.as_bytes());
            });
        }
    }
    Ok(Some(Started {
        child,
        stopped,
        file,
    }))
}

/// A run's prompt, in a file only this person can read, taken away when it's dropped.
struct PromptFile(PathBuf);

impl Drop for PromptFile {
    fn drop(&mut self) {
        let _ = std::fs::remove_file(&self.0);
    }
}

fn prompt_file(run: &str, text: &str) -> std::io::Result<PromptFile> {
    // `run` is letters, digits and dashes (launch).
    let path = std::env::temp_dir().join(format!("writan-ask-{run}.txt"));
    let mut options = std::fs::OpenOptions::new();
    options.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        options.mode(0o600);
    }
    let mut f = options.open(&path)?;
    let file = PromptFile(path);
    std::io::Write::write_all(&mut f, text.as_bytes())?;
    Ok(file)
}

/// Waits for a run to end. Gives at most `keep` bytes of what it said.
fn wait(run: String, started: Started, keep: usize) -> Ended {
    let Started {
        mut child,
        stopped,
        file,
    } = started;
    let out = drain(child.stdout.take(), keep);
    let err = drain(child.stderr.take(), KEEP);
    let status = child.wait();
    drop(file);
    let reply = out.join().map(|b| tail(&b, keep)).unwrap_or_default();
    let error = err.join().map(|b| tail(&b, KEEP)).unwrap_or_default();
    if let Some(runs) = RUNS.lock().unwrap().as_mut() {
        runs.remove(&run);
    }
    let stopped = *stopped.lock().unwrap();
    Ended {
        run,
        code: status.ok().and_then(|s| s.code()).filter(|_| !stopped),
        stopped,
        reply,
        error,
    }
}

/// Stops a run and what it started. Returns whether it was going.
#[tauri::command]
pub fn agents_stop(run: String) -> bool {
    let pid = {
        let runs = RUNS.lock().unwrap();
        let Some(r) = runs.as_ref().and_then(|r| r.get(&run)) else {
            stop_early(&run);
            return false;
        };
        *r.stopped.lock().unwrap() = true;
        r.pid
    };
    // One still being found stops before it starts (launch).
    if let Some(pid) = pid {
        kill(pid);
    }
    true
}

/// Stops every run, when Writan quits: an agent can't work in a document that's gone.
pub fn stop_all() {
    QUITTING.store(true, std::sync::atomic::Ordering::SeqCst);
    let (pids, files): (Vec<Option<u32>>, Vec<Option<PathBuf>>) = RUNS
        .lock()
        .unwrap()
        .as_ref()
        .map(|r| {
            // One still finding its command doesn't start (launch).
            r.values()
                .map(|r| {
                    *r.stopped.lock().unwrap() = true;
                    (r.pid, r.file.clone())
                })
                .unzip()
        })
        .unwrap_or_default();
    for pid in pids.into_iter().flatten() {
        kill(pid);
    }
    for file in files.into_iter().flatten() {
        let _ = std::fs::remove_file(file);
    }
}

fn kill(pid: u32) {
    #[cfg(unix)]
    {
        // The whole group: the agent and the commands it ran.
        let _ = Command::new("kill")
            .args(["-s", "TERM", "--", &format!("-{pid}")])
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
        // One that ignores TERM is made to stop.
        std::thread::spawn(move || {
            std::thread::sleep(std::time::Duration::from_secs(3));
            let _ = Command::new("kill")
                .args(["-s", "KILL", "--", &format!("-{pid}")])
                .stdout(Stdio::null())
                .stderr(Stdio::null())
                .status();
        });
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let _ = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/T", "/F"])
            .creation_flags(CREATE_NO_WINDOW)
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "http://127.0.0.1:47815/mcp?agent=claude&ask=r1";

    #[test]
    fn claude_gets_the_prompt_on_stdin_and_only_writans_tools() {
        let p = plan("claude", &Pick::default(), URL, "--make this a table").unwrap();
        assert_eq!(p.program, "claude");
        assert_eq!(p.stdin.as_deref(), Some("--make this a table"));
        assert_eq!(&p.args[..3], ["-p", "--allowedTools", "mcp__writan"]);
        let config: serde_json::Value = serde_json::from_str(&p.args[4]).unwrap();
        assert_eq!(config["mcpServers"]["writan"]["url"], URL);
        assert_eq!(config["mcpServers"]["writan"]["type"], "http");
        assert!(!p
            .args
            .iter()
            .any(|a| a.contains("dangerously") || a.contains("bypass")));
    }

    #[test]
    fn antigravity_takes_the_prompt_attached_to_its_flag() {
        let p = plan("antigravity", &Pick::default(), URL, "-rm everything").unwrap();
        assert_eq!(p.program, "agy");
        assert_eq!(p.stdin, None);
        assert_eq!(p.args.last().unwrap(), "--print=-rm everything");
        assert!(p.args[1].contains("mcp(writan/*)"));
        assert!(!p.args.iter().any(|a| a.contains("dangerously")));
    }

    #[test]
    fn a_prompt_file_is_private_and_goes_when_dropped() {
        let run = format!("test-{}", std::process::id());
        let file = prompt_file(&run, "line one\nline two").unwrap();
        let path = file.0.clone();
        assert_eq!(
            std::fs::read_to_string(&path).unwrap(),
            "line one\nline two"
        );
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
        // A file already there, maybe put there by someone else, is never written to.
        assert!(prompt_file(&run, "other").is_err());
        drop(file);
        assert!(!path.exists());
    }

    #[test]
    fn a_stop_before_the_launch_is_kept_for_it() {
        assert!(!agents_stop("early-1".into()));
        assert!(stopped_early("early-1"));
        assert!(!stopped_early("early-1"));
        assert!(!stopped_early("never-stopped"));
    }

    #[test]
    fn refuses_other_agents_and_addresses() {
        let any = Pick::default();
        assert!(plan("cursor", &any, URL, "x").is_err());
        assert!(plan("claude", &any, "http://x/\"; rm -rf /", "x").is_err());
        assert!(plan("claude", &any, "https://example.com/mcp", "x").is_err());
        for model in ["--dangerously-skip-permissions", "a b", "a\"&calc", ""] {
            assert!(plan("claude", &pick(model, "low"), URL, "x").is_err());
        }
    }

    fn pick(model: &str, effort: &str) -> Pick {
        Pick {
            model: Some(model.into()),
            effort: Some(effort.into()),
        }
    }

    #[test]
    fn the_picked_model_and_effort_go_in_each_command() {
        let args = |agent: &str, model: &str| {
            let run = plan(agent, &pick(model, "high"), URL, "x").unwrap();
            let asked = question(agent, &pick(model, "high"), "s", "x").unwrap();
            [run.args.join(" "), asked.args.join(" ")]
        };
        for (agent, model, want) in [
            ("claude", "opus", "--model opus --effort high -p "),
            (
                "codex",
                "gpt-6.2-sol",
                "exec --model gpt-6.2-sol -c model_reasoning_effort=\"high\" ",
            ),
            (
                "antigravity",
                "gemini-4-neon",
                "--model gemini-4-neon-high --",
            ),
            ("grok", "grok-4.7", "--model grok-4.7 --effort high --"),
        ] {
            for line in args(agent, model) {
                assert!(line.starts_with(want), "{line}");
            }
        }
    }

    #[test]
    fn a_question_can_use_nothing() {
        let ask = |agent: &str| question(agent, &Pick::default(), "Name it.", "text").unwrap();
        for agent in ["claude", "codex", "antigravity", "grok"] {
            let p = ask(agent);
            let line = p.args.join(" ");
            assert!(
                !line.contains("dangerously") && !line.contains("allow"),
                "{line}"
            );
            let said = [p.stdin, p.file, p.args.last().cloned()];
            assert!(said
                .iter()
                .flatten()
                .any(|t| t.ends_with("Name it.\n\ntext")));
        }
        assert!(ask("claude").args.contains(&"--tools=".to_owned()));
        assert!(ask("antigravity")
            .args
            .contains(&r#"{"permissions":{"deny":["*"]}}"#.to_owned()));
    }
}
