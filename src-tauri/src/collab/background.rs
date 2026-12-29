//! Writan's MCP server for AI agents (`mcp.rs`) in a process of its own (`writan mcp`, see
//! `command.rs`), with a stable address for agents.
//!
//! The app starts it when agents are let in (`enable`), and keeps a control connection open.
//! When the app exits, even unexpectedly, the connection closes and the server stops serving MCP
//! unless the person turned on background access.
//! It listens on 127.0.0.1 only, on a port that stays the same (`PORT`, or one picked once if
//! something else has it), so every agent has one address: `http://127.0.0.1:<port>/mcp`.
//! Agents on the person's other devices reach it through Tailscale (`tailnet.rs`). Only this
//! computer and the tailnet reach it, so the address holds no secret. Older versions put one in
//! it, `/mcp/<token>`, and the server still takes those addresses (`mcp.rs`).
//!
//! The app and the server share `mcp.json` in the app's data folder: the port, the key to the
//! page's bridge and the server's controls, and whether an agent may open Writan. The app writes it, then asks the server to read it again at `/control/<key>/reload`.
//! The page answers agents' calls over `/bridge/<key>`. While Writan is closed, the server answers
//! `tools/list` with the list the page last sent, kept in `mcp-tools.json`, and a tool call opens
//! Writan if Settings › AI agents allows it.
//!
//! A login item starts the server for background access or folder sharing after a restart.
//! A newer app replaces an older server.
//!
//! The same process serves the folders this computer shares with its paired computers
//! (`remote/host.rs`). It runs while agents are let in or folders are shared, and serves MCP only
//! while agents are let in. `writan serve` runs it in the foreground on a computer without the
//! app (`HEADLESS`), where it keeps running either way.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener as AsyncTcpListener, TcpStream as AsyncTcpStream};

use super::mcp::{self, Mcp, Opener, SharedMcp};
use super::server::{bridge, into_blocking_std, peek_path, read_head};
use super::socket::runtime;
use super::tailnet::{self, Tailnet};
use crate::identity::{self, IDENTIFIER};

/// The subcommand that runs Writan's executable as the server: `writan mcp`.
pub const COMMAND: &str = "mcp";

/// What login items written before `writan mcp` run. Remove in the release after 1.2.
pub const LEGACY_FLAG: &str = "--mcp-server";

/// The server's port when it's free.
pub const PORT: u16 = identity::MCP_PORT;

const VERSION: &str = env!("CARGO_PKG_VERSION");

/// Changes when a server can't work with this app's `mcp.json` or address any more, so the app
/// replaces a server from an older build even when it has the same version and path. 2: no secret
/// in the MCP address. Servers from before it say none, which reads as 0.
const PROTOCOL: u32 = 2;

/// A request to the server has to arrive within this long.
const REQUEST_TIMEOUT: Duration = Duration::from_secs(10);

/// Only one change to the server at a time.
static LOCK: Mutex<()> = Mutex::new(());

/// How often agents were turned off, so that sharing on the tailnet that was asked for before that
/// doesn't count after it.
static TURNED_OFF: AtomicUsize = AtomicUsize::new(0);

/// Set by `writan serve`: no app on this computer, so a call never opens one and the server keeps
/// running with nothing to serve yet.
static HEADLESS: AtomicBool = AtomicBool::new(false);

/// What agents on a computer without the app hear while no paired Writan has its files open.
const HEADLESS_CLOSED: &str = "No Writan has this computer's files open. Ask your person to open a folder from this computer in Writan on another computer.";

pub fn set_headless() {
    HEADLESS.store(true, Ordering::Relaxed);
}

fn headless() -> bool {
    HEADLESS.load(Ordering::Relaxed)
}

/// What the app and the server share, in `mcp.json`.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    pub port: u16,
    /// The page's key to `/bridge/<key>`, and the app's to `/control/<key>/…`.
    pub key: String,
    /// Keep serving MCP when the desktop app isn't running. Off for older settings too.
    #[serde(default)]
    pub background: bool,
    /// Agents are let in.
    pub enabled: bool,
    /// The person shares the server on their tailnet (`tailnet.rs`). Turning agents off sets it to
    /// false, so letting them in again doesn't share it without asking, even if Tailscale couldn't
    /// be told to stop. `None` until then: what Tailscale does counts.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tailnet: Option<bool>,
}

/// Writan's data folder, where Tauri keeps the app's own data too.
pub(crate) fn data_dir() -> Option<PathBuf> {
    let home = || std::env::var_os("HOME").map(PathBuf::from);
    let base = if cfg!(target_os = "macos") {
        home()?.join("Library/Application Support")
    } else if cfg!(windows) {
        PathBuf::from(std::env::var_os("APPDATA")?)
    } else {
        match std::env::var_os("XDG_DATA_HOME").filter(|v| !v.is_empty()) {
            Some(dir) => PathBuf::from(dir),
            None => home()?.join(".local/share"),
        }
    };
    Some(base.join(IDENTIFIER))
}

impl Config {
    fn at_login(&self, sharing: bool) -> bool {
        sharing || self.opens_writan()
    }

    pub fn opens_writan(&self) -> bool {
        self.enabled && self.background
    }

    /// The address agents on this computer use.
    pub fn url(&self) -> String {
        format!("http://127.0.0.1:{}/mcp", self.port)
    }

    /// A new config that lets agents on this computer in, for `writan serve` on a computer
    /// without the app. Saved.
    pub fn for_agents() -> Result<Config, String> {
        let mut c = new_config()?;
        c.enabled = true;
        c.save()?;
        Ok(c)
    }

    pub fn load() -> Option<Config> {
        let bytes = std::fs::read(data_dir()?.join("mcp.json")).ok()?;
        serde_json::from_slice(&bytes).ok()
    }

    /// Writes it whole. A new temporary file is readable only by its owner, and so is the config.
    fn save(&self) -> Result<(), String> {
        let dir = data_dir().ok_or("Couldn't find Writan's data folder.")?;
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("Couldn't make {}: {e}", dir.display()))?;
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let mut tmp = tempfile::NamedTempFile::new_in(&dir)
            .map_err(|e| format!("Couldn't write in {}: {e}", dir.display()))?;
        tmp.write_all(text.as_bytes())
            .map_err(|e| format!("Couldn't write the MCP settings: {e}"))?;
        tmp.persist(dir.join("mcp.json"))
            .map_err(|e| format!("Couldn't write the MCP settings: {e}"))?;
        Ok(())
    }
}

/// The server's executable, as it was when the server started. After a Mac update swaps the
/// bundle, finding it again can follow the old copy into the folder it was moved to.
static STARTED_AS: OnceLock<PathBuf> = OnceLock::new();

/// This app's executable, as it can be started again: an AppImage's own file, not the copy it
/// mounted for this run.
fn executable() -> Result<PathBuf, String> {
    if let Some(exe) = STARTED_AS.get() {
        return Ok(exe.clone());
    }
    match std::env::var_os("APPIMAGE").filter(|v| !v.is_empty()) {
        Some(file) => Ok(PathBuf::from(file)),
        None => std::env::current_exe().map_err(|e| e.to_string()),
    }
}

/// Starts `cmd` on its own: it keeps running when this process ends, and it isn't left a zombie
/// when it ends first.
fn spawn_detached(mut cmd: Command) -> std::io::Result<()> {
    cmd.stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .env_remove("WRITAN_PERF_STARTUP_FILE")
        // A server started from the Mac's `writan mcp` mustn't pass the terminal's marker on to
        // the app it opens, which would take it for the command and quit.
        .env_remove(crate::command::CLI_ENV);
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        // Out of the terminal's process group, so Ctrl+C on `npm run app:dev` leaves it.
        cmd.process_group(0);
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const DETACHED_PROCESS: u32 = 0x0000_0008;
        const CREATE_NEW_PROCESS_GROUP: u32 = 0x0000_0200;
        cmd.creation_flags(DETACHED_PROCESS | CREATE_NEW_PROCESS_GROUP);
    }
    let mut child = cmd.spawn()?;
    std::thread::spawn(move || {
        let _ = child.wait();
    });
    Ok(())
}

// ── The app's side

/// What `/health/<nonce>` says: that this is Writan's server, which build runs it, and its proof
/// that it holds the key.
#[derive(Serialize, Deserialize, Debug)]
pub struct Health {
    app: String,
    pub version: String,
    exe: String,
    proof: String,
    #[serde(default)]
    pub mcp: Option<bool>,
    #[serde(default)]
    protocol: u32,
}

/// Proves the server holds `key` without sending it: a hash of the key and the app's nonce.
fn proof(key: &str, nonce: &str) -> String {
    use sha2::{Digest, Sha256};
    Sha256::digest(format!("writan-mcp:{key}:{nonce}"))
        .iter()
        .map(|b| format!("{b:02x}"))
        .collect()
}

fn request(port: u16, method: &str, path: &str) -> Option<TcpStream> {
    let addr = ([127, 0, 0, 1], port).into();
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(500)).ok()?;
    stream.set_read_timeout(Some(Duration::from_secs(3))).ok()?;
    stream
        .set_write_timeout(Some(Duration::from_secs(3)))
        .ok()?;
    let connection = if path.ends_with("/attach") {
        "keep-alive"
    } else {
        "close"
    };
    write!(
        stream,
        "{method} {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nContent-Length: 0\r\nConnection: {connection}\r\n\r\n"
    )
    .ok()?;
    Some(stream)
}

/// Sends a request with no body to the server on `port` and returns the body of a 200 answer.
fn ask(port: u16, method: &str, path: &str) -> Option<String> {
    let mut stream = request(port, method, path)?;
    let mut answer = String::new();
    stream.read_to_string(&mut answer).ok()?;
    let (head, body) = answer.split_once("\r\n\r\n")?;
    head.starts_with("HTTP/1.1 200").then(|| body.to_owned())
}

/// The server on `config.port`, if it's Writan's and holds `config.key`. Anything else there is
/// sent neither the key nor the page's bridge.
fn health(config: &Config) -> Option<Health> {
    let nonce = super::random_text(16).ok()?;
    serde_json::from_str::<Health>(&ask(config.port, "GET", &format!("/health/{nonce}"))?)
        .ok()
        .filter(|h| h.app == "writan-mcp" && mcp::same(&h.proof, &proof(&config.key, &nonce)))
}

/// The server on `config.port`, if it's this config's (`writan status`).
pub fn running(config: &Config) -> Option<Health> {
    health(config)
}

/// Asks the server for `action`, once it has proved it holds the key it's sent.
fn control(config: &Config, action: &str) -> bool {
    health(config).is_some()
        && ask(
            config.port,
            "POST",
            &format!("/control/{}/{action}", config.key),
        )
        .is_some()
}

/// Keep the native app's connection until process exit, across page reloads and bridge changes.
/// Attach before dropping the old socket.
fn attach_app(config: &Config) -> Option<()> {
    static APP: Mutex<Option<TcpStream>> = Mutex::new(None);
    let stream = attach(config)?;
    *APP.lock().unwrap() = Some(stream);
    Some(())
}

/// The server must have just proved it holds the key (`health`). The connection lets agents
/// in while the app or an explicit foreground `writan mcp` is running.
pub(crate) fn attach(config: &Config) -> Option<TcpStream> {
    let path = format!("/control/{}/attach", config.key);
    let mut stream = request(config.port, "POST", &path)?;
    let mut response = [0; ATTACHED.len()];
    stream.read_exact(&mut response).ok()?;
    if response != ATTACHED {
        return None;
    }
    stream.set_read_timeout(None).ok()?;
    Some(stream)
}

const ATTACHED: &[u8] = b"HTTP/1.1 200 OK\r\nContent-Length: 0\r\n\r\n";

fn port_free(port: u16) -> bool {
    TcpListener::bind(("127.0.0.1", port)).is_ok()
}

/// Starts this build's server and waits until it answers.
fn start(config: &Config, exe: &Path) -> Result<(), String> {
    let mut cmd = Command::new(exe);
    cmd.args([COMMAND, "--desktop"]);
    spawn_detached(cmd).map_err(|e| format!("Couldn't start the MCP server: {e}"))?;
    let by = Instant::now() + Duration::from_secs(10);
    while Instant::now() < by {
        if health(config).is_some() && attach_app(config).is_some() {
            return Ok(());
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    Err("The MCP server didn't start.".into())
}

/// Lets agents in: keeps `background` for the server, and makes sure this build's server runs.
/// Returns what it runs with.
pub fn enable(background: bool) -> Result<Config, String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let old = Config::load();
    let key = match old
        .as_ref()
        .map(|c| c.key.clone())
        .filter(|k| k.len() >= 32)
    {
        Some(key) => key,
        None => super::random_text(24)?,
    };
    let config = Config {
        port: old.as_ref().map_or(PORT, |c| c.port),
        key,
        background,
        enabled: true,
        tailnet: old.as_ref().and_then(|c| c.tailnet),
    };
    config.save()?;
    run_current(config)
}

/// A config for a server that only shares folders, until agents are let in.
fn new_config() -> Result<Config, String> {
    Ok(Config {
        port: PORT,
        key: super::random_text(24)?,
        background: false,
        enabled: false,
        tailnet: None,
    })
}

fn update_login(config: &Config, exe: &Path) {
    login_item(
        config
            .at_login(crate::remote::Config::load().sharing())
            .then_some(exe),
    );
}

/// Makes sure this build's server runs with `config`, which is saved.
fn run_current(mut config: Config) -> Result<Config, String> {
    let exe = executable()?;
    let running = health(&config);
    let current = running.as_ref().is_some_and(|h| {
        h.version == VERSION && h.protocol == PROTOCOL && Path::new(&h.exe) == exe
    });
    update_login(&config, &exe);
    if current && attach_app(&config).is_some() {
        return Ok(config);
    }
    if running.is_some() {
        // Another build's: it makes way for this one.
        control(&config, "stop");
        let by = Instant::now() + Duration::from_secs(3);
        while !port_free(config.port) && Instant::now() < by {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    if !port_free(config.port) {
        // Something else has the port: take another, and keep it from now on.
        let listener = TcpListener::bind(("127.0.0.1", 0)).map_err(|e| e.to_string())?;
        config.port = listener.local_addr().map_err(|e| e.to_string())?.port();
        drop(listener);
        config.save()?;
    }
    start(&config, &exe)?;
    Ok(config)
}

/// Stops letting agents in: the server quits and no longer starts at login, unless it still
/// shares folders, when it only stops serving MCP. It leaves the tailnet too. The app also calls
/// this at each start with agents off, in case something failed, such as Tailscale being away.
pub fn disable() {
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let Some(mut config) = Config::load() else {
        return;
    };
    TURNED_OFF.fetch_add(1, Ordering::Relaxed);
    let port = config.port;
    config.enabled = false;
    config.tailnet = Some(false);
    let _ = config.save();
    if crate::remote::Config::load().sharing() {
        let _ = run_current(config);
    } else {
        control(&config, "stop");
        login_item(None);
    }
    drop(guard);
    if tailnet::status(port).on {
        let _ = tailnet::set(port, false, |_| {});
    }
}

/// Whether the server takes what Tailscale passes on.
pub fn on_tailnet() -> bool {
    Config::load().is_some_and(|c| c.tailnet != Some(false))
}

/// Whether agents on the person's other devices can reach the server through Tailscale.
pub fn tailnet_status() -> Tailnet {
    let status = tailnet::status(port());
    if on_tailnet() {
        return status;
    }
    Tailnet {
        on: false,
        url: None,
        ..status
    }
}

/// Shares the server on the person's tailnet, or stops. `open_link` opens a link they have to
/// follow first.
pub fn share_on_tailnet(on: bool, open_link: impl Fn(&str)) -> Result<Tailnet, String> {
    let turned_off = TURNED_OFF.load(Ordering::Relaxed);
    let port = port();
    let status = tailnet::set(port, on, open_link)?;
    let guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut config = Config::load().ok_or("Agents aren't let in.")?;
    if on && turned_off != TURNED_OFF.load(Ordering::Relaxed) {
        // Turned off while Tailscale waited for the person. They may have shared it again since.
        drop(guard);
        if config.tailnet != Some(true) {
            let _ = tailnet::set(port, false, |_| {});
        }
        return Err("Agents were turned off meanwhile. Share it again.".into());
    }
    config.tailnet = Some(on);
    config.save()?;
    Ok(status)
}

/// Stops the server and takes out its login item and its place on the tailnet, for removing Writan
/// Dev (dev_copy.rs). Waits for it to be gone, so it can't write in the data folder again. Returns
/// what has to be done by hand.
pub fn remove() -> Option<String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    login_item(None);
    let config = Config::load()?;
    let port = config.port;
    let left = tailnet::status(port).on && tailnet::set(port, false, |_| {}).is_err();
    if control(&config, "stop") {
        let by = Instant::now() + Duration::from_secs(3);
        while !port_free(port) && Instant::now() < by {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
    left.then(|| {
        format!("Run this to stop sharing on Tailscale: tailscale serve --https={port} --set-path=/mcp off")
    })
}

/// Folders are shared with a paired computer (`sharing`), or not any more: starts the server, or
/// stops it when agents aren't let in either.
pub fn set_sharing(sharing: bool) -> Result<(), String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let config = match Config::load() {
        Some(c) => c,
        None if sharing => {
            let c = new_config()?;
            c.save()?;
            c
        }
        None => return Ok(()),
    };
    if !sharing && !config.enabled {
        control(&config, "stop");
        login_item(None);
        return Ok(());
    }
    run_current(config).map(|_| ())
}

/// Asks a server that's already running to read its settings again. False when none runs.
pub fn reload_if_running() -> bool {
    Config::load().is_some_and(|c| control(&c, "reload"))
}

/// Points the login item at `writan mcp`, for a server a 1.1 login item started with
/// `--mcp-server` while the app stays closed.
pub fn renew_login_item() {
    // A development build would take the installed app's login item out (`login_item`).
    if cfg!(debug_assertions) {
        return;
    }
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    if let (Some(config), Ok(exe)) = (Config::load(), executable()) {
        update_login(&config, &exe);
    }
}

/// Keep serving MCP after quit and at login so agents can open Writan.
pub fn set_background(on: bool) -> Result<(), String> {
    let _guard = LOCK.lock().unwrap_or_else(|e| e.into_inner());
    let mut config = Config::load().ok_or("Agents aren't let in.")?;
    config.background = on;
    config.save()?;
    update_login(&config, &executable()?);
    if config.enabled && !control(&config, "reload") {
        return Err("The MCP server didn't answer.".into());
    }
    Ok(())
}

/// The port agents reach the server on.
pub fn port() -> u16 {
    Config::load().map_or(PORT, |c| c.port)
}

// ── Starting at login

/// Makes the server start when the person logs in (`Some`, with this executable), or stops it
/// starting then (`None`). A development build never adds itself.
fn login_item(exe: Option<&Path>) {
    let exe = exe.filter(|_| !cfg!(debug_assertions));
    #[cfg(target_os = "macos")]
    {
        let Some(home) = std::env::var_os("HOME") else {
            return;
        };
        let file = PathBuf::from(home).join(format!("Library/LaunchAgents/{IDENTIFIER}.mcp.plist"));
        write_or_remove(&file, exe.map(launch_agent));
    }
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let dir = match std::env::var_os("XDG_CONFIG_HOME").filter(|v| !v.is_empty()) {
            Some(dir) => PathBuf::from(dir),
            None => match std::env::var_os("HOME") {
                Some(home) => PathBuf::from(home).join(".config"),
                None => return,
            },
        };
        let file = dir.join(format!("autostart/{IDENTIFIER}.mcp.desktop"));
        write_or_remove(&file, exe.map(autostart_entry));
    }
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        const RUN: &str = r"HKCU\Software\Microsoft\Windows\CurrentVersion\Run";
        let value = format!("{} MCP server", identity::APP);
        let mut cmd = Command::new("reg");
        match exe {
            Some(exe) => cmd.args([
                "add",
                RUN,
                "/v",
                &value,
                "/t",
                "REG_SZ",
                "/d",
                &format!("\"{}\" {COMMAND} --login", exe.display()),
                "/f",
            ]),
            None => cmd.args(["delete", RUN, "/v", &value, "/f"]),
        };
        let _ = cmd.creation_flags(CREATE_NO_WINDOW).output();
    }
}

/// Writes `text` to `file` unless it's there already, or removes `file` for `None`. Rewriting the
/// same login item would make macOS tell the person about it again.
#[cfg(unix)]
fn write_or_remove(file: &Path, text: Option<String>) {
    match text {
        Some(text) => {
            if std::fs::read_to_string(file).is_ok_and(|t| t == text) {
                return;
            }
            if let Some(dir) = file.parent() {
                let _ = std::fs::create_dir_all(dir);
            }
            let _ = std::fs::write(file, text);
        }
        None => {
            let _ = std::fs::remove_file(file);
        }
    }
}

/// A launchd agent that starts the server at login, once.
#[cfg_attr(not(target_os = "macos"), allow(dead_code))]
fn launch_agent(exe: &Path) -> String {
    let xml = |s: &str| {
        s.replace('&', "&amp;")
            .replace('<', "&lt;")
            .replace('>', "&gt;")
            .replace('"', "&quot;")
    };
    format!(
        r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
	<key>Label</key>
	<string>{IDENTIFIER}.mcp</string>
	<key>ProgramArguments</key>
	<array>
		<string>{}</string>
		<string>{COMMAND}</string>
		<string>--login</string>
	</array>
	<key>RunAtLoad</key>
	<true/>
	<key>ProcessType</key>
	<string>Background</string>
</dict>
</plist>
"#,
        xml(&exe.to_string_lossy())
    )
}

/// An XDG autostart entry that starts the server at login.
#[cfg_attr(any(target_os = "macos", windows), allow(dead_code))]
fn autostart_entry(exe: &Path) -> String {
    // The Exec key's quoting, then the escapes every string value has.
    let mut quoted = String::new();
    for c in exe.to_string_lossy().chars() {
        if matches!(c, '"' | '`' | '$' | '\\') {
            quoted.push('\\');
        }
        quoted.push(c);
    }
    let quoted = quoted.replace('\\', "\\\\").replace('%', "%%");
    format!(
        "[Desktop Entry]\nType=Application\nName={0} MCP server\nComment=Lets AI agents reach {0}\nExec=\"{quoted}\" {COMMAND} --login\nNoDisplay=true\nX-GNOME-Autostart-enabled=true\n",
        identity::APP
    )
}

// ── The server's side

/// Opens Writan for an agent's call. On a Mac it opens behind the window the person is using.
fn open_app() -> Result<(), String> {
    let exe = executable()?;
    #[cfg(target_os = "macos")]
    if let Some(bundle) = crate::launch_services::bundle_app_dir(&exe) {
        let mut cmd = Command::new("/usr/bin/open");
        cmd.arg("-g").arg(bundle);
        return spawn_detached(cmd).map_err(|e| e.to_string());
    }
    spawn_detached(Command::new(exe)).map_err(|e| e.to_string())
}

fn opener(launch: bool) -> Option<Opener> {
    launch.then(|| Arc::new(open_app) as Opener)
}

#[derive(Clone, Copy, Default, PartialEq)]
pub enum Start {
    /// Wait for the app to attach before accepting agent requests.
    Desktop,
    /// Follow the saved settings and the number of attached clients.
    #[default]
    Managed,
    /// An explicit `writan mcp` or `writan serve` from the terminal.
    Foreground,
}

/// Runs the server until the app stops it. Returns the process's exit code: 0 when agents aren't
/// let in, 1 when something else has the port. `listening` runs once it has the port.
pub fn serve(start: Start, listening: impl FnOnce(&Config)) -> i32 {
    let Some(config) = Config::load()
        .filter(|c| c.enabled || headless() || crate::remote::Config::load().sharing())
    else {
        return 0;
    };
    if let Ok(exe) = executable() {
        let _ = STARTED_AS.set(exe);
    }
    let Ok(listener) = TcpListener::bind(("127.0.0.1", config.port)) else {
        // Another server has the port, likely this one started twice.
        return 1;
    };
    listening(&config);
    let mcp: SharedMcp = Arc::new(Mutex::new(None));
    let key: Arc<str> = config.key.into();
    runtime().block_on(async move {
        if listener.set_nonblocking(true).is_err() {
            return 1;
        }
        let mut server = SERVER.lock().await;
        server.start = start;
        server.reconcile(&mcp).await;
        drop(server);
        if start == Start::Desktop {
            // The app may have quit before it could attach.
            let mcp = mcp.clone();
            tokio::spawn(async move {
                tokio::time::sleep(REQUEST_TIMEOUT).await;
                let mut server = SERVER.lock().await;
                if server.start == Start::Desktop {
                    server.start = Start::Managed;
                    server.reconcile(&mcp).await;
                }
            });
        }
        let Ok(listener) = AsyncTcpListener::from_std(listener) else {
            return 1;
        };
        loop {
            match listener.accept().await {
                Ok((stream, _)) => {
                    let _ = stream.set_nodelay(true);
                    tokio::spawn(connection(stream, mcp.clone(), key.clone()));
                }
                // Out of file handles, say: wait rather than spin.
                Err(_) => tokio::time::sleep(Duration::from_millis(100)).await,
            }
        }
    })
}

/// The MCP side, for agents on this computer.
fn new_mcp(config: &Config) -> Mcp {
    let mut state = Mcp::new(None, &config.key);
    state.set_on_tailnet(on_tailnet);
    if let Some(dir) = data_dir() {
        state.keep_tools_in(dir.join("mcp-tools.json"));
    }
    if headless() {
        state.set_closed_message(HEADLESS_CLOSED);
    } else {
        state.set_opener(opener(config.opens_writan()));
    }
    state
}

#[derive(Default)]
struct Server {
    start: Start,
    attachments: usize,
    host: Option<crate::remote::host::Host>,
}

static SERVER: LazyLock<tokio::sync::Mutex<Server>> = LazyLock::new(Default::default);

impl Server {
    fn serves_mcp(&self, config: &Config) -> bool {
        config.enabled
            && (config.background
                || self.attachments > 0
                || self.start == Start::Foreground
                || headless())
    }

    /// Brings the server in line with the settings: MCP on or off, folders served or not. Quits when
    /// there's nothing left to do.
    async fn reconcile(&mut self, mcp: &SharedMcp) {
        let config = Config::load();
        let enabled = config.as_ref().is_some_and(|c| self.serves_mcp(c));
        {
            let mut guard = mcp.lock().unwrap();
            match (&config, guard.as_mut()) {
                (Some(c), Some(m)) if enabled => {
                    if !headless() {
                        m.set_opener(opener(c.opens_writan()));
                    }
                }
                (Some(c), None) if enabled => *guard = Some(new_mcp(c)),
                // Agents' sessions and the pages' bridges end with it.
                _ => *guard = None,
            }
        }
        let sharing = crate::remote::Config::load().sharing() || headless();
        crate::remote::host::recheck();
        let host = &mut self.host;
        match (sharing, host.is_some()) {
            (true, false) => match crate::remote::host::Host::start(mcp.clone()).await {
                Ok(h) => *host = Some(h),
                Err(e) => eprintln!("writan: {e}"),
            },
            (false, true) => {
                if let Some(h) = host.take() {
                    h.stop().await;
                }
            }
            _ => {}
        }
        if !enabled && !sharing && self.start != Start::Desktop {
            std::process::exit(0);
        }
    }
}

async fn connection(stream: AsyncTcpStream, mcp: SharedMcp, key: Arc<str>) {
    let by = tokio::time::Instant::now() + REQUEST_TIMEOUT;
    let Some(path) = peek_path(&stream, by).await else {
        return;
    };
    if mcp::is_mcp_path(&path) {
        if let Some(s) = into_blocking_std(stream) {
            tokio::task::spawn_blocking(move || mcp::serve_http(s, &mcp));
        }
    } else if path.starts_with("/bridge/") {
        bridge(stream, mcp, &path, by).await;
    } else {
        controls(stream, &mcp, &key, &path, by).await;
    }
}

/// The server's health check and the app's attach, reload and stop controls. Like MCP, a request a
/// web page sends (with `Origin`) is refused.
async fn controls(
    mut stream: AsyncTcpStream,
    mcp: &SharedMcp,
    key: &str,
    path: &str,
    by: tokio::time::Instant,
) {
    let Some(head) = read_head(&mut stream, by).await else {
        return;
    };
    let from_page = String::from_utf8_lossy(&head)
        .to_ascii_lowercase()
        .contains("\norigin:");
    let action = path
        .strip_prefix("/control/")
        .and_then(|rest| rest.split_once('/'))
        .filter(|(k, _)| mcp::same(k, key))
        .map(|(_, action)| action);
    let mut stop = false;
    let body = match (path, action) {
        _ if from_page => None,
        (p, _) if p.starts_with("/health/") => Some(
            serde_json::json!({
                "app": "writan-mcp",
                "version": VERSION,
                "mcp": mcp.lock().unwrap().is_some(),
                "exe": executable().map(|p| p.to_string_lossy().into_owned()).unwrap_or_default(),
                "proof": proof(key, &p["/health/".len()..]),
                "protocol": PROTOCOL,
            })
            .to_string(),
        ),
        (_, Some("attach")) => {
            {
                let mut server = SERVER.lock().await;
                server.start = Start::Managed;
                server.attachments += 1;
                server.reconcile(mcp).await;
            }
            if stream.write_all(ATTACHED).await.is_ok() {
                // EOF also covers a crash, forced quit or update, with no polling.
                let _ = stream.read(&mut [0u8; 1024]).await;
            }
            let mut server = SERVER.lock().await;
            server.attachments -= 1;
            server.reconcile(mcp).await;
            return;
        }
        (_, Some("reload")) => {
            SERVER.lock().await.reconcile(mcp).await;
            Some(String::new())
        }
        (_, Some("stop")) => {
            stop = true;
            Some(String::new())
        }
        _ => None,
    };
    let status = if body.is_some() {
        "200 OK"
    } else {
        "404 Not Found"
    };
    let body = body.unwrap_or_default();
    let answer = format!(
        "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{body}",
        body.len()
    );
    let _ = stream.write_all(answer.as_bytes()).await;
    let _ = stream.flush().await;
    if stop {
        let _ = stream.shutdown().await;
        std::process::exit(0);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_config_from_when_the_address_had_a_token_still_loads() {
        let config: Config = serde_json::from_str(
            r#"{"port":47815,"token":"an-old-token","key":"key","background":false,"enabled":true}"#,
        )
        .unwrap();
        assert_eq!(config.url(), "http://127.0.0.1:47815/mcp");
    }

    #[test]
    fn old_launch_permission_does_not_opt_in_to_background_mcp() {
        let mut config: Config = serde_json::from_str(
            r#"{"port":47815,"token":"token","key":"key","launch":true,"enabled":true}"#,
        )
        .unwrap();
        let mut server = Server::default();
        assert!(!config.at_login(false));
        assert!(!config.opens_writan());
        assert!(!server.serves_mcp(&config));
        server.attachments = 1;
        assert!(server.serves_mcp(&config));
        server.attachments = 0;
        assert!(!server.serves_mcp(&config));

        config.background = true;
        assert!(config.at_login(false));
        assert!(config.opens_writan());
        assert!(server.serves_mcp(&config));
        config.enabled = false;
        assert!(!config.at_login(false));
        assert!(!config.opens_writan());
        assert!(!server.serves_mcp(&config));
    }

    #[test]
    fn the_proof_needs_the_key_and_the_nonce() {
        assert_eq!(proof("k", "n"), proof("k", "n"));
        assert_ne!(proof("k", "n"), proof("k2", "n"));
        assert_ne!(proof("k", "n"), proof("k", "n2"));
    }
}
