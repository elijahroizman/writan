//! Setting up AI agents to work with Writan (Settings › AI): adding Writan's MCP server
//! (`collab/mcp.rs`) and its skill to the agent someone picks.
//!
//! Each agent keeps these in its own place. Claude Code is told through its CLI, which keeps
//! its large state file itself. The others' config files are edited here, changing only
//! Writan's own entry and leaving everything else as it was:
//!
//! | Agent | MCP server | Skills |
//! | --- | --- | --- |
//! | Claude Code | `claude mcp add --transport http --scope user` | `~/.claude/skills` |
//! | Codex | `~/.codex/config.toml`, `[mcp_servers.writan] url` | `~/.agents/skills` |
//! | Antigravity | `~/.gemini/config/mcp_config.json`, `mcpServers.writan.serverUrl` | `~/.gemini/config/skills` |
//! | Grok Build | `~/.grok/config.toml`, `[mcp_servers.writan] url` | `~/.grok/skills` |
//! | Hermes Agent | `~/.hermes/config.yaml`, `mcp_servers.writan.url` | `~/.hermes/skills` |
//! | Pi | `~/.pi/agent/mcp.json`, `mcpServers.writan.url` | `~/.agents/skills` |
//!
//! Pi reads skills from `~/.agents/skills` as well as its own folder, and warns at every start
//! when the two have a skill with the same name. So it shares Codex's copy, and taking Writan
//! out of one of them leaves that copy while the other still has Writan's server.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use serde::Serialize;

/// Serializes agent config mutations across blocking worker threads so `agents_sync`
/// cannot race with `agents_remove` or concurrent installs.
static AGENT_MUTATION_LOCK: Mutex<()> = Mutex::new(());

/// The name Writan's server and skill go by in every agent.
pub(crate) const NAME: &str = "writan";

struct AgentSpec {
    id: &'static str,
    product: &'static str,
    /// Relative path under HOME for MCP config, or None when managed via CLI (Claude Code).
    config: Option<&'static str>,
    skills: &'static str,
    own_folder: &'static str,
}

/// Every agent Writan sets up, as Settings › AI and the `?agent=` in its address name them.
const SPECS: &[AgentSpec] = &[
    AgentSpec {
        id: "claude",
        product: "Claude Code",
        config: None,
        skills: ".claude/skills",
        own_folder: ".claude",
    },
    AgentSpec {
        id: "codex",
        product: "Codex",
        config: Some(".codex/config.toml"),
        skills: ".agents/skills",
        own_folder: ".codex",
    },
    AgentSpec {
        id: "antigravity",
        product: "Antigravity",
        config: Some(".gemini/config/mcp_config.json"),
        skills: ".gemini/config/skills",
        own_folder: ".gemini",
    },
    AgentSpec {
        id: "grok",
        product: "Grok Build",
        config: Some(".grok/config.toml"),
        skills: ".grok/skills",
        own_folder: ".grok",
    },
    AgentSpec {
        id: "hermes",
        product: "Hermes Agent",
        config: Some(".hermes/config.yaml"),
        skills: ".hermes/skills",
        own_folder: ".hermes",
    },
    AgentSpec {
        id: "pi",
        product: "Pi",
        config: Some(".pi/agent/mcp.json"),
        skills: ".agents/skills",
        own_folder: ".pi",
    },
];

fn spec(agent: &str) -> Result<&'static AgentSpec, String> {
    SPECS
        .iter()
        .find(|s| s.id == agent)
        .ok_or_else(|| "Writan doesn't know that agent.".to_owned())
}

fn home() -> Result<PathBuf, String> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .ok_or_else(|| "Couldn't find your home folder.".to_owned())
}

#[derive(Serialize, Debug)]
pub struct Installed {
    pub mcp: bool,
    pub skill: bool,
    /// The agent has run on this computer: its own folder is in the home folder.
    pub present: bool,
    /// Writan's server is there but points at another address than the one asked about, so the
    /// agent can't reach Writan until it's set up again.
    pub stale: bool,
    /// A `writan` server is there that Writan didn't write, such as a command set up by hand.
    /// Writan leaves it alone, so it can't say whether it reaches Writan.
    pub custom: bool,
}

/// Whether Writan's MCP server and skill are set up in `agent`, and whether the agent is there.
/// With `url`, the address agents reach Writan at now (with `?agent=`), it also says whether the
/// server it has points somewhere else.
#[tauri::command]
pub async fn agents_installed(agent: String, url: Option<String>) -> Result<Installed, String> {
    tauri::async_runtime::spawn_blocking(move || installed(&home()?, &agent, url.as_deref()))
        .await
        .map_err(|e| e.to_string())?
}

fn installed(home: &Path, agent: &str, url: Option<&str>) -> Result<Installed, String> {
    let s = spec(agent)?;
    let server = server(home, s);
    Ok(Installed {
        mcp: server != Server::Missing,
        skill: home.join(s.skills).join(NAME).join("SKILL.md").is_file(),
        present: home.join(s.own_folder).is_dir(),
        stale: matches!((&server, url), (Server::Ours(have), Some(want)) if have != want),
        custom: server == Server::Custom,
    })
}

/// The `writan` server in an agent's MCP config, as far as Writan can tell.
#[derive(PartialEq, Debug)]
enum Server {
    Missing,
    /// The shape Writan writes: a server at this address of Writan's bridge on this computer
    /// (`writans_url`), with nothing Writan doesn't write beside it.
    Ours(String),
    /// One Writan didn't write: a command (a stdio server or a wrapper), another address, or one
    /// with settings Writan's rewrite would lose. Writan doesn't rewrite it.
    Custom,
}

/// The `writan` server in agent `s`'s MCP config. Claude Code keeps it in `~/.claude.json`,
/// where `claude mcp add --transport http` puts it.
fn server(home: &Path, s: &AgentSpec) -> Server {
    match s.config {
        Some(file) => match std::fs::read_to_string(home.join(file)) {
            Ok(t) if has_server(file, &t) => config_server(s.id, file, &t),
            _ => Server::Missing,
        },
        None => {
            let Some(v) = claude_json(home) else {
                return Server::Missing;
            };
            let entry = &v["mcpServers"][NAME];
            // `claude mcp add --transport http` writes `type` and `url`. Its re-add drops anything else.
            let only_ours = entry.as_object().is_some_and(|o| {
                o.iter()
                    .all(|(k, v)| k == "url" || (k == "type" && v == "http"))
            });
            match entry["url"].as_str() {
                _ if entry.is_null() => Server::Missing,
                url if only_ours => ours(s.id, url),
                _ => Server::Custom,
            }
        }
    }
}

/// Whether agent `s` has a `writan` server, Writan's or not.
fn has_mcp(home: &Path, s: &AgentSpec) -> bool {
    server(home, s) != Server::Missing
}

fn claude_json(home: &Path) -> Option<serde_json::Value> {
    let text = std::fs::read_to_string(home.join(".claude.json")).ok()?;
    serde_json::from_str(text.trim_start_matches('\u{feff}')).ok()
}

/// Writan's server at `url`, if `url` is the address Writan writes into `agent`, or one set up
/// by hand.
fn ours(agent: &str, url: Option<&str>) -> Server {
    match url {
        Some(url) if writans_url(agent, url) => Server::Ours(url.into()),
        _ => Server::Custom,
    }
}

/// Whether `url` is exactly the address Writan writes into `agent`, as every release has written
/// it: `http://127.0.0.1:<port>/mcp/<token>?agent=<agent>`, where the token is the secret Settings
/// › AI makes (`src/state/ai.ts`, base64url, 16 characters or more). Anything else, such as
/// another host, a path of its own, another query or a fragment, was set up by hand.
pub(crate) fn writans_url(agent: &str, url: &str) -> bool {
    let Some(rest) = url.strip_prefix("http://127.0.0.1:") else {
        return false;
    };
    let Some((port, rest)) = rest.split_once("/mcp/") else {
        return false;
    };
    let Some((token, query)) = rest.split_once('?') else {
        return false;
    };
    let port_ok = !port.is_empty()
        && port.len() <= 5
        && !port.starts_with('0')
        && port.bytes().all(|b| b.is_ascii_digit())
        && port.parse::<u32>().is_ok_and(|p| p <= 65535);
    let token_ok = token.len() >= 16
        && token
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'_' || b == b'-');
    port_ok && token_ok && query.strip_prefix("agent=") == Some(agent)
}

/// Whether `url` is a safe local HTTP MCP endpoint with no quotes, escapes, whitespace, or control chars.
pub(crate) fn valid_mcp_url(url: &str) -> bool {
    url.starts_with("http://")
        && url.len() > "http://".len()
        && !url
            .chars()
            .any(|c| c.is_control() || c.is_whitespace() || matches!(c, '"' | '\'' | '\\'))
}

fn install_mcp_sync(agent: &str, url: &str) -> Result<String, String> {
    if !valid_mcp_url(url) {
        return Err("That isn't a Writan MCP address.".into());
    }
    let s = spec(agent)?;
    let Some(file) = s.config else {
        return claude_add(url);
    };
    let path = home()?.join(file);
    let before = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("Couldn't read {}: {e}", path.display())),
    };
    let after = if file.ends_with(".toml") {
        try_set_toml_server(file, &before, url)?
    } else if file.ends_with(".json") {
        set_json_server(file, &before, url)?
    } else {
        set_yaml_server(&before, url)?
    };
    write(&path, &after)?;
    Ok(format!("Added to {}.", tilde(file)))
}

/// Adds Writan's MCP server at `url` to `agent`, replacing an older one. Returns what it did.
#[tauri::command]
pub async fn agents_install_mcp(agent: String, url: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = AGENT_MUTATION_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        install_mcp_sync(&agent, &url)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Puts Writan's skill (`SKILL.md`, from the page) where `agent` finds skills.
#[tauri::command]
pub async fn agents_install_skill(agent: String, skill: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = AGENT_MUTATION_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        let s = spec(&agent)?;
        let dir = home()?.join(s.skills).join(NAME);
        write(&dir.join("SKILL.md"), &skill)?;
        Ok(format!(
            "Added to {}.",
            tilde(&format!("{}/{NAME}", s.skills))
        ))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Takes Writan's MCP server and skill back out of `agent`. Everything else stays.
#[tauri::command]
pub async fn agents_remove(agent: String) -> Result<String, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = AGENT_MUTATION_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        remove(&home()?, &agent)
    })
    .await
    .map_err(|e| e.to_string())?
}

fn remove(home: &Path, agent: &str) -> Result<String, String> {
    let s = spec(agent)?;
    let mut gone: Vec<&str> = Vec::new();
    let dir = home.join(s.skills).join(NAME);
    // Another agent that reads skills from the same folder and still has Writan keeps the skill.
    let sharing = SPECS
        .iter()
        .find(|other| other.id != agent && other.skills == s.skills && has_mcp(home, other));
    let mut kept = None;
    let mut by_hand = false;
    if dir.exists() {
        match sharing {
            Some(other) => kept = Some(other.product),
            None => {
                std::fs::remove_dir_all(&dir)
                    .map_err(|e| format!("Couldn't remove {}: {e}", dir.display()))?;
                gone.push("skill");
            }
        }
    }
    let mcp = match s.config {
        Some(file) => {
            let path = home.join(file);
            let before = std::fs::read_to_string(&path).unwrap_or_default();
            let after = if !has_server(file, &before) {
                None
            } else if file.ends_with(".toml") {
                Some(remove_toml_server(&before))
            } else if file.ends_with(".json") {
                Some(remove_json_server(file, &before)?)
            } else {
                // Only the shape Writan writes comes out: line edits might not keep another one
                // whole, such as a flow mapping across lines or an anchor another server uses.
                let after = remove_yaml_server(&before);
                by_hand = after.is_none();
                after
            };
            match after {
                Some(after) => {
                    if file.ends_with(".toml") && after.parse::<toml_edit::DocumentMut>().is_err() {
                        return Err(format!(
                            "Couldn't take Writan out of {} cleanly, so Writan left it alone.",
                            tilde(file)
                        ));
                    }
                    write(&path, &after)?;
                    true
                }
                None => false,
            }
        }
        None => claude_remove()?,
    };
    if mcp {
        gone.insert(0, "MCP server");
    }
    let mut done = match gone.len() {
        0 if kept.is_none() && !by_hand => "Nothing was set up.".into(),
        0 => String::new(),
        _ => format!("Removed its {}.", gone.join(" and ")),
    };
    if let Some(other) = kept {
        done = format!("{done} Kept the skill, which {other} uses too.");
    }
    if by_hand {
        done = format!("{done} Left its MCP server, which was set up by hand.");
    }
    Ok(done.trim_start().to_owned())
}

/// What `agents_sync` did: the agents it brought up to date, and the ones it couldn't.
#[derive(Serialize, Default, Debug)]
pub struct Synced {
    /// `agent:mcp` or `agent:skill`, for each one brought up to date.
    pub updated: Vec<String>,
    pub failed: Vec<SyncFailure>,
}

#[derive(Serialize, Debug)]
pub struct SyncFailure {
    pub agent: &'static str,
    pub message: String,
}

/// A new version's MCP address or skill isn't what an agent has: bring the ones that have it up
/// to date. Runs at startup, so after the app updates, every agent set up before follows. An
/// agent it couldn't update is in `failed`, so Settings › AI doesn't call it connected.
#[tauri::command]
pub async fn agents_sync(url: String, skill: String) -> Result<Synced, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = AGENT_MUTATION_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        sync(&home()?, &url, &skill, install_mcp_sync)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// `agents_sync` in `home`, with `install` adding a server (`install_mcp_sync` in the app).
fn sync(
    home: &Path,
    url: &str,
    skill: &str,
    install: impl Fn(&str, &str) -> Result<String, String>,
) -> Result<Synced, String> {
    if !valid_mcp_url(url) {
        return Err("That isn't a Writan MCP address.".into());
    }
    let mut out = Synced::default();
    for s in SPECS {
        let want = format!("{url}?agent={}", s.id);
        // Only a server Writan wrote: one set up by hand, such as a command, stays as it is.
        if matches!(server(home, s), Server::Ours(have) if have != want) {
            match install(s.id, &want) {
                Ok(_) => out.updated.push(format!("{}:mcp", s.id)),
                Err(message) => out.failed.push(SyncFailure {
                    agent: s.id,
                    message,
                }),
            }
        }
        let file = home.join(s.skills).join(NAME).join("SKILL.md");
        if file.is_file() && std::fs::read_to_string(&file).is_ok_and(|t| t != skill) {
            match write(&file, skill) {
                Ok(()) => out.updated.push(format!("{}:skill", s.id)),
                Err(message) => out.failed.push(SyncFailure {
                    agent: s.id,
                    message,
                }),
            }
        }
    }
    Ok(out)
}

fn tilde(rel: &str) -> String {
    if cfg!(windows) {
        format!("%USERPROFILE%\\{}", rel.replace('/', "\\"))
    } else {
        format!("~/{rel}")
    }
}

/// Writes a file whole or not at all: a config an agent reads is never left half written. A
/// config that's a link to a file elsewhere (dotfiles kept in a repository) is written there.
fn write(path: &Path, text: &str) -> Result<(), String> {
    let linked = std::fs::symlink_metadata(path).is_ok_and(|m| m.file_type().is_symlink());
    let path = &match std::fs::canonicalize(path) {
        Ok(target) => target,
        Err(_) if linked => {
            return Err(format!(
                "{} is a link to a file that isn't there, so Writan left it alone.",
                path.display()
            ))
        }
        Err(_) => path.to_path_buf(),
    };
    let dir = path.parent().ok_or("No folder to write in.")?;
    std::fs::create_dir_all(dir).map_err(|e| format!("Couldn't make {}: {e}", dir.display()))?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir)
        .map_err(|e| format!("Couldn't write in {}: {e}", dir.display()))?;
    std::io::Write::write_all(&mut tmp, text.as_bytes())
        .map_err(|e| format!("Couldn't write {}: {e}", path.display()))?;
    tmp.persist(path)
        .map_err(|e| format!("Couldn't write {}: {e}", path.display()))?;
    Ok(())
}

fn run_claude_cmd(unix_script: &str, win_cmd: &str, manual_hint: &str) -> Result<(), String> {
    let output = if cfg!(windows) {
        Command::new("cmd").args(["/C", win_cmd]).output()
    } else {
        let shell = std::env::var("SHELL").unwrap_or_else(|_| "/bin/sh".into());
        Command::new(shell).args(["-l", "-c", unix_script]).output()
    };
    match output {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(format!(
            "Claude Code's command didn't work ({}). Run this in a terminal instead: {manual_hint}",
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(e) => Err(format!(
            "Couldn't run Claude Code's command ({e}). Run this in a terminal instead: {manual_hint}"
        )),
    }
}

/// Claude Code keeps its servers in a big state file it writes itself, so its CLI adds and
/// removes this one. Apps opened from the Dock or Start menu don't get the terminal's PATH, so
/// on macOS and Linux it runs in a login shell.
fn claude_add(url: &str) -> Result<String, String> {
    let add = format!("claude mcp add --transport http --scope user {NAME} '{url}'");
    let script = format!("claude mcp remove --scope user {NAME} >/dev/null 2>&1; {add}");
    if cfg!(windows) {
        let _ = Command::new("cmd")
            .args(["/C", &format!("claude mcp remove --scope user {NAME}")])
            .output();
    }
    run_claude_cmd(&script, &add.replace('\'', "\""), &add)?;
    Ok("Added to Claude Code.".into())
}

/// Whether a config file's text has Writan's server in it.
pub(crate) fn has_server(file: &str, text: &str) -> bool {
    if file.ends_with(".toml") {
        has_toml_server(text)
    } else if file.ends_with(".json") {
        serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}'))
            .is_ok_and(|v| v["mcpServers"].get(NAME).is_some())
    } else {
        yaml_entry(text).is_some_and(|e| e.found.is_some())
    }
}

pub(crate) fn has_toml_server(text: &str) -> bool {
    let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else {
        return false;
    };
    doc.get("mcp_servers")
        .and_then(|s| s.as_table_like())
        .is_some_and(|t| t.contains_key(NAME))
}

#[cfg(test)]
fn toml_server_url(text: &str) -> Option<String> {
    let doc = text.parse::<toml_edit::DocumentMut>().ok()?;
    doc.get("mcp_servers")?
        .as_table_like()?
        .get(NAME)?
        .as_table_like()?
        .get("url")?
        .as_str()
        .map(String::from)
}

/// The address our server entry points at, if the config has one.
#[cfg(test)]
pub(crate) fn server_url(file: &str, text: &str) -> Option<String> {
    if file.ends_with(".toml") {
        toml_server_url(text)
    } else if file.ends_with(".json") {
        serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')).ok()?
            ["mcpServers"][NAME][url_key(file)]
        .as_str()
        .map(String::from)
    } else {
        match hermes_entry(text) {
            Hermes::Ours { url, .. } => Some(url),
            _ => None,
        }
    }
}

/// Whether the `writan` server in a config file is the shape Writan writes. Writan writes only
/// the address, so a TOML entry with any other key was set up by hand: rewriting it would lose
/// that key. A YAML entry must be exactly the two lines Writan writes (`hermes_entry`). A JSON
/// rewrite changes only the address, so other settings, such as Pi's `exposure`, can sit beside
/// it, but a `command` means a stdio server or a wrapper.
fn config_server(agent: &str, file: &str, text: &str) -> Server {
    if file.ends_with(".toml") {
        let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else {
            return Server::Custom;
        };
        let entry = doc
            .get("mcp_servers")
            .and_then(|s| s.as_table_like())
            .and_then(|t| t.get(NAME))
            .and_then(|w| w.as_table_like());
        match entry {
            Some(w) if w.iter().all(|(k, _)| k == "url") => {
                ours(agent, w.get("url").and_then(|u| u.as_str()))
            }
            _ => Server::Custom,
        }
    } else if file.ends_with(".json") {
        let Ok(v) = serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}'))
        else {
            return Server::Custom;
        };
        let entry = &v["mcpServers"][NAME];
        if !entry.is_object() || entry.get("command").is_some() {
            return Server::Custom;
        }
        ours(agent, entry[url_key(file)].as_str())
    } else {
        match hermes_entry(text) {
            Hermes::Ours { url, .. } => ours(agent, Some(&url)),
            _ => Server::Custom,
        }
    }
}

/// Our TOML table, subtables, and any inline `writan` entry out of a config, preserving
/// formatting, comments, multiline strings, and all sibling servers.
pub(crate) fn remove_toml_server(text: &str) -> String {
    let Ok(mut doc) = text.parse::<toml_edit::DocumentMut>() else {
        return text.to_string();
    };
    let Some(servers_item) = doc.get_mut("mcp_servers") else {
        return text.to_string();
    };
    let removed = if let Some(table) = servers_item.as_table_mut() {
        let had = table.remove(NAME).is_some();
        if had && table.is_empty() && table.is_implicit() {
            doc.remove("mcp_servers");
        }
        had
    } else if let Some(inline) = servers_item.as_inline_table_mut() {
        inline.remove(NAME).is_some()
    } else {
        false
    };
    if !removed {
        return text.to_string();
    }
    let mut out = doc.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out
}

/// The key that holds a server's address in a JSON config: Antigravity's `serverUrl`, or the
/// `url` Pi and most others use.
fn url_key(file: &str) -> &'static str {
    if file.ends_with("mcp_config.json") {
        "serverUrl"
    } else {
        "url"
    }
}

/// Our server out of the JSON config, leaving the rest.
fn remove_json_server(file: &str, text: &str) -> Result<String, String> {
    let mut v: serde_json::Value = serde_json::from_str(text.trim_start_matches('\u{feff}'))
        .map_err(|e| {
            format!(
                "{} isn't valid JSON ({e}), so Writan left it alone.",
                tilde(file)
            )
        })?;
    if let Some(servers) = v.get_mut("mcpServers").and_then(|s| s.as_object_mut()) {
        servers.remove(NAME);
        if servers.is_empty() {
            if let Some(root) = v.as_object_mut() {
                root.remove("mcpServers");
            }
        }
    }
    let mut s = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    s.push('\n');
    Ok(s)
}

/// Writan's entry out of Hermes's YAML config, leaving the rest, and the `mcp_servers:` line
/// itself if nothing is left under it. None when the entry isn't the shape Writan writes.
fn remove_yaml_server(text: &str) -> Option<String> {
    let (Hermes::Ours { start, .. }, Some(e)) = (hermes_entry(text), yaml_entry(text)) else {
        return None;
    };
    let mut out: Vec<String> = text.lines().map(String::from).collect();
    out.splice(start..start + 2, []);
    // Anything non-blank is left under `mcp_servers:`? Then its line stays.
    if !out[e.servers + 1..e.end - 2].iter().any(|l| !blank(l)) {
        out.remove(e.servers);
    }
    Some(yaml_join(out, text))
}

/// Takes Writan's server out of Claude Code the way it went in. Returns whether it was there.
fn claude_remove() -> Result<bool, String> {
    if !has_mcp(&home()?, spec("claude")?) {
        return Ok(false);
    }
    let remove = format!("claude mcp remove --scope user {NAME}");
    run_claude_cmd(&remove, &remove, &remove)?;
    Ok(true)
}

/// A TOML config (Codex, Grok Build) with `mcp_servers.writan` holding just `url`, edited
/// through a format-preserving TOML parser so multiline strings, comments, escaped keys, and
/// sibling servers (including inline `mcp_servers = { ... }` tables) stay intact.
pub(crate) fn try_set_toml_server(file: &str, text: &str, url: &str) -> Result<String, String> {
    let mut doc = text.parse::<toml_edit::DocumentMut>().map_err(|e| {
        format!(
            "{} isn't valid TOML ({e}), so Writan left it alone.",
            tilde(file)
        )
    })?;
    let servers_item = doc.entry("mcp_servers").or_insert_with(|| {
        let mut t = toml_edit::Table::new();
        t.set_implicit(true);
        toml_edit::Item::Table(t)
    });
    if let Some(inline) = servers_item.as_inline_table_mut() {
        if let Some(existing) = inline.get_mut(NAME).and_then(|v| v.as_inline_table_mut()) {
            existing.clear();
            existing.insert("url", toml_edit::Value::from(url));
        } else {
            let mut writan = toml_edit::InlineTable::new();
            writan.insert("url", toml_edit::Value::from(url));
            inline.insert(NAME, toml_edit::Value::InlineTable(writan));
        }
    } else if let Some(table) = servers_item.as_table_mut() {
        if let Some(existing) = table.get_mut(NAME).and_then(|i| i.as_table_mut()) {
            existing.clear();
            existing.set_implicit(false);
            existing.decor_mut().set_suffix("");
            existing.insert("url", toml_edit::value(url));
        } else {
            let mut writan = toml_edit::Table::new();
            writan.insert("url", toml_edit::value(url));
            table.insert(NAME, toml_edit::Item::Table(writan));
        }
    } else {
        return Err(format!(
            "{} isn't what Writan expects, so it left it alone.",
            tilde(file)
        ));
    }
    let mut out = doc.to_string();
    if !out.is_empty() && !out.ends_with('\n') {
        out.push('\n');
    }
    out.parse::<toml_edit::DocumentMut>()
        .map_err(|e| format!("Couldn't build valid TOML for {}: {e}", tilde(file)))?;
    Ok(out)
}

#[cfg(test)]
pub(crate) fn set_toml_server(text: &str, url: &str) -> String {
    try_set_toml_server("config.toml", text, url).unwrap_or_else(|_| text.to_string())
}

/// A JSON config with Writan's server at `mcpServers.writan`: Antigravity's
/// `{ serverUrl }`, or Pi's `{ url }`. A server already there keeps its other settings, such as
/// how Pi shows its tools; a new one in Pi starts with `"exposure": "deferred"`, so Writan's
/// tools are found when needed instead of filling every conversation.
fn set_json_server(file: &str, text: &str, url: &str) -> Result<String, String> {
    let text = text.trim_start_matches('\u{feff}');
    let mut v: serde_json::Value = if text.trim().is_empty() {
        serde_json::json!({})
    } else {
        serde_json::from_str(text).map_err(|e| {
            format!(
                "{} isn't valid JSON ({e}), so Writan left it alone.",
                tilde(file)
            )
        })?
    };
    let odd = || {
        format!(
            "{} isn't what Writan expects, so it left it alone.",
            tilde(file)
        )
    };
    let Some(root) = v.as_object_mut() else {
        return Err(odd());
    };
    let servers = root
        .entry("mcpServers")
        .or_insert_with(|| serde_json::json!({}));
    let Some(servers) = servers.as_object_mut() else {
        return Err(odd());
    };
    let key = url_key(file);
    match servers.get_mut(NAME).and_then(|s| s.as_object_mut()) {
        Some(ours) => {
            ours.insert(key.into(), url.into());
        }
        None if key == "url" => {
            servers.insert(
                NAME.into(),
                serde_json::json!({ "url": url, "exposure": "deferred" }),
            );
        }
        None => {
            servers.insert(NAME.into(), serde_json::json!({ key: url }));
        }
    }
    let mut s = serde_json::to_string_pretty(&v).map_err(|e| e.to_string())?;
    s.push('\n');
    Ok(s)
}

/// Where `mcp_servers:` and a `writan` key under it are in a YAML file.
struct YamlEntry {
    /// The line with `mcp_servers:`.
    servers: usize,
    /// The line after the last one under `mcp_servers:`.
    end: usize,
    /// How far its entries are indented.
    indent: usize,
    /// The line with the `writan` key, quoted or not.
    found: Option<usize>,
}

fn indent_of(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

fn blank(line: &str) -> bool {
    let t = line.trim();
    t.is_empty() || t.starts_with('#')
}

fn yaml_entry(text: &str) -> Option<YamlEntry> {
    let lines: Vec<&str> = text.lines().collect();
    let servers = lines
        .iter()
        .position(|l| indent_of(l) == 0 && l.trim_end().starts_with("mcp_servers:"))?;
    let end = lines[servers + 1..]
        .iter()
        .position(|l| !blank(l) && indent_of(l) == 0)
        .map_or(lines.len(), |i| servers + 1 + i);
    let indent = lines[servers + 1..end]
        .iter()
        .find(|l| !blank(l))
        .map_or(2, |l| indent_of(l));
    let found = (servers + 1..end).find(|&i| {
        indent_of(lines[i]) == indent && yaml_key(lines[i]).is_some_and(|(k, _)| k == NAME)
    });
    Some(YamlEntry {
        servers,
        end,
        indent,
        found,
    })
}

/// Hermes's `writan` entry, as far as Writan can tell.
#[derive(PartialEq, Debug)]
enum Hermes {
    Missing,
    /// Exactly the two lines Writan writes, `writan:` and a more indented `url: <address>`, starting
    /// at this line, under a plain `mcp_servers:`.
    Ours {
        start: usize,
        url: String,
    },
    /// Any other shape, such as a flow mapping, a tag, an anchor, an alias, a merge key, another
    /// key, a comment inside the entry, or a value on the `writan:` line. Writan's line edits might
    /// not keep it whole, so Writan never changes it.
    ByHand,
}

fn hermes_entry(text: &str) -> Hermes {
    let Some(e) = yaml_entry(text) else {
        return Hermes::Missing;
    };
    let Some(start) = e.found else {
        return Hermes::Missing;
    };
    let lines: Vec<&str> = text.lines().collect();
    let ours = || {
        if !yaml_no_value(&lines[e.servers]["mcp_servers:".len()..]) {
            return None;
        }
        if lines[start].trim_end() != format!("{}{NAME}:", " ".repeat(e.indent)) {
            return None;
        }
        let url_line = lines.get(start + 1)?.trim_end();
        let child = url_line.len() - url_line.trim_start_matches(' ').len();
        if child <= e.indent {
            return None;
        }
        let url = yaml_plain_value(url_line[child..].strip_prefix("url: ")?.trim_start())?;
        // Nothing more belongs to the entry: the next line with something on it, past blank lines
        // and comments no deeper than `writan:`, is no deeper than `writan:`.
        for line in &lines[start + 2..] {
            if line.trim().is_empty() {
                continue;
            }
            if indent_of(line) > e.indent || line[..indent_of(line)].contains('\t') {
                return None;
            }
            if !line.trim_start().starts_with('#') {
                break;
            }
        }
        Some(url)
    };
    match ours() {
        Some(url) => Hermes::Ours { start, url },
        None => Hermes::ByHand,
    }
}

/// Whether the rest of a YAML key line, after its colon, gives the key no value of its own: only
/// whitespace or a comment.
fn yaml_no_value(rest: &str) -> bool {
    rest.trim().is_empty() || (rest.starts_with([' ', '\t']) && rest.trim_start().starts_with('#'))
}

/// A one-line scalar as Writan could have written it: double or single quoted with no quote or
/// escape inside, or plain with no spaces and no YAML indicator in front. None for anything else,
/// such as a comment, a tag, an anchor, an alias or a flow mapping.
fn yaml_plain_value(value: &str) -> Option<String> {
    for q in ['"', '\''] {
        if let Some(inner) = value.strip_prefix(q) {
            let inner = inner.strip_suffix(q)?;
            return (!inner.contains([q, '\\'])).then(|| inner.to_owned());
        }
    }
    let plain = !value.is_empty()
        && !value.starts_with([
            '-', '?', ':', ',', '[', ']', '{', '}', '#', '&', '*', '!', '|', '>', '%', '@', '`',
        ])
        && !value.ends_with(':')
        && !value.contains(char::is_whitespace);
    plain.then(|| value.to_owned())
}

/// Whether Writan can add its entry to Hermes's config with line edits and leave the rest meaning
/// what it did: every top-level line is a plain `key:` line, and `mcp_servers:`, if it's there,
/// has no value on its line (or `{}` with nothing under it) and holds plain `key:` lines at one
/// indent, with anything deeper belonging to them. Each line under it closes the brackets and
/// double quotes it opens, so no flow mapping or quoted value runs across lines.
fn yaml_insertable(lines: &[&str], e: Option<&YamlEntry>) -> bool {
    let key_line = |l: &str, servers: bool| {
        yaml_key(l).is_some_and(|(k, _)| k != "<<" && (servers || k != "mcp_servers"))
    };
    let top = lines.iter().enumerate().all(|(i, l)| {
        l.trim().is_empty()
            || indent_of(l) > 0
            || l.starts_with('#')
            || l.trim_end() == "---"
            || key_line(l, e.is_some_and(|e| e.servers == i))
    });
    let Some(e) = e else {
        return top;
    };
    let rest = &lines[e.servers].trim_end()["mcp_servers:".len()..];
    let body = &lines[e.servers + 1..e.end];
    let comments = body.iter().all(|l| blank(l));
    let value_ok = yaml_no_value(rest) || (rest.trim() == "{}" && comments);
    let closed = |l: &str| {
        let count = |cs: &[char]| l.chars().filter(|c| cs.contains(c)).count();
        count(&['{', '[']) == count(&['}', ']']) && count(&['"']) % 2 == 0
    };
    top && value_ok
        && body.iter().all(|l| {
            l.trim().is_empty()
                || l.trim_start().starts_with('#')
                || (!l[..indent_of(l)].contains('\t')
                    && closed(l)
                    && (indent_of(l) > e.indent || (indent_of(l) == e.indent && key_line(l, true))))
        })
}

/// A YAML block-mapping line's key, without its quotes, and the rest of the line after the colon.
/// None for a line that isn't `key: value`, such as a list item or a complex key.
fn yaml_key(line: &str) -> Option<(String, &str)> {
    let t = line.trim_start();
    let (key, rest) = match t.chars().next()? {
        q @ ('"' | '\'') => {
            let close = t[1..].find(q)? + 1;
            (
                t[1..close].to_owned(),
                t[close + 1..].trim_start().strip_prefix(':')?,
            )
        }
        '-' | '?' | '[' | '{' | '}' | ']' | ',' | '#' | '&' | '*' | '!' | '|' | '>' | '%' | '@'
        | '`' => return None,
        _ => {
            let colon = t
                .char_indices()
                .find(|&(i, c)| {
                    c == ':' && t[i + 1..].chars().next().is_none_or(char::is_whitespace)
                })?
                .0;
            (t[..colon].trim_end().to_owned(), &t[colon + 1..])
        }
    };
    if !(rest.is_empty() || rest.starts_with(char::is_whitespace)) {
        return None;
    }
    Some((key, rest.trim()))
}

/// Lines joined back with the line ending the file had.
fn yaml_join(lines: Vec<String>, text: &str) -> String {
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut s = lines.join(nl);
    if !s.is_empty() {
        s.push_str(nl);
    }
    s
}

/// Hermes Agent's YAML config with `mcp_servers.writan.url`. Only Writan's entry changes, and
/// only when it's the shape Writan writes.
fn set_yaml_server(text: &str, url: &str) -> Result<String, String> {
    let lines: Vec<&str> = text.lines().collect();
    let e = yaml_entry(text);
    let odd = || "Hermes's config.yaml isn't what Writan expects, so it left it alone.".to_owned();
    let entry = |indent: usize| {
        let pad = " ".repeat(indent);
        [format!("{pad}{NAME}:"), format!("{pad}{pad}url: \"{url}\"")]
    };
    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    match (hermes_entry(text), &e) {
        (Hermes::ByHand, _) => return Err(
            "Writan's server in Hermes's config.yaml was set up by hand, so Writan left it alone."
                .into(),
        ),
        (Hermes::Ours { start, .. }, Some(e)) => {
            out.splice(start..start + 2, entry(e.indent));
        }
        _ if !yaml_insertable(&lines, e.as_ref()) => return Err(odd()),
        (_, Some(e)) => {
            out[e.servers] = "mcp_servers:".into();
            out.splice(e.servers + 1..e.servers + 1, entry(e.indent));
        }
        (_, None) => {
            let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
            let sep = if text.is_empty() || text.ends_with('\n') {
                ""
            } else {
                nl
            };
            let [name, url] = entry(2);
            return Ok(format!("{text}{sep}mcp_servers:{nl}{name}{nl}{url}{nl}"));
        }
    }
    Ok(yaml_join(out, text))
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "http://192.168.1.20:47811/mcp/tok?agent=codex";
    const AG: &str = ".gemini/config/mcp_config.json";
    const PI: &str = ".pi/agent/mcp.json";

    #[test]
    fn toml_gets_one_table_and_keeps_the_rest() {
        let added = set_toml_server("model = \"x\"\n\n[mcp_servers.other]\nurl = \"a\"\n", URL);
        assert_eq!(
            added,
            format!("model = \"x\"\n\n[mcp_servers.other]\nurl = \"a\"\n\n[mcp_servers.writan]\nurl = \"{URL}\"\n")
        );
        assert!(has_server("c.toml", &added));
        // Again replaces it, and a table after it stays.
        let with_after = format!("{added}\n[profiles.fast]\nmodel = \"y\"\n");
        let again = set_toml_server(&with_after, "http://h:1/mcp/t");
        assert_eq!(
            again,
            "model = \"x\"\n\n[mcp_servers.other]\nurl = \"a\"\n\n[mcp_servers.writan]\nurl = \"http://h:1/mcp/t\"\n\n[profiles.fast]\nmodel = \"y\"\n"
        );
        assert_eq!(
            set_toml_server("", URL),
            format!("[mcp_servers.writan]\nurl = \"{URL}\"\n")
        );
        // A comment after the table's name, or quotes in it, is still the same table.
        let commented = "[mcp_servers.writan] # Writan\nurl = \"old\"\n";
        assert_eq!(
            set_toml_server(commented, URL),
            format!("[mcp_servers.writan]\nurl = \"{URL}\"\n")
        );
        assert!(has_server("c.toml", "[ mcp_servers.\"writan\" ]\n"));
        assert!(!has_server("c.toml", "[mcp_servers.writan2]\n"));
        assert!(has_server("c.toml", "['mcp_servers'.'writan']\n"));
        // Quotes inside a quoted key are part of the name: that's another table.
        let other = "[\"'mcp_servers'\".writan]\nurl = \"a\"\n";
        assert!(!has_server("c.toml", other));
        assert!(set_toml_server(other, URL).starts_with(other));
    }

    #[cfg(unix)]
    #[test]
    fn a_linked_config_is_written_where_it_points() {
        let dir = tempfile::tempdir().unwrap();
        let real = dir.path().join("real.toml");
        std::fs::write(&real, "model = \"x\"\n").unwrap();
        let link = dir.path().join("config.toml");
        std::os::unix::fs::symlink(&real, &link).unwrap();
        write(&link, "new\n").unwrap();
        assert!(std::fs::symlink_metadata(&link)
            .unwrap()
            .file_type()
            .is_symlink());
        assert_eq!(std::fs::read_to_string(&real).unwrap(), "new\n");
        // A link to nothing is left alone.
        let dangling = dir.path().join("gone.toml");
        std::os::unix::fs::symlink(dir.path().join("missing.toml"), &dangling).unwrap();
        assert!(write(&dangling, "x").is_err());
        assert!(std::fs::symlink_metadata(&dangling)
            .unwrap()
            .file_type()
            .is_symlink());
    }

    #[test]
    fn json_gets_one_server_and_keeps_the_rest() {
        let out = set_json_server(
            AG,
            r#"{"mcpServers":{"other":{"serverUrl":"a"}},"x":1}"#,
            URL,
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            v["mcpServers"]["writan"],
            serde_json::json!({ "serverUrl": URL })
        );
        assert_eq!(v["mcpServers"]["other"]["serverUrl"], "a");
        assert_eq!(v["x"], 1);
        assert!(set_json_server(AG, "", URL).unwrap().contains("serverUrl"));
        let err = set_json_server(AG, "not json", URL).unwrap_err();
        assert!(err.contains("mcp_config.json isn't valid JSON"), "{err}");
    }

    #[test]
    fn pi_gets_url_and_keeps_what_was_changed_in_it() {
        let out = set_json_server(
            PI,
            "\u{feff}{\"mcpServers\":{\"other\":{\"command\":\"x\"}}}",
            URL,
        )
        .unwrap();
        let v: serde_json::Value = serde_json::from_str(&out).unwrap();
        assert_eq!(
            v["mcpServers"]["writan"],
            serde_json::json!({ "url": URL, "exposure": "deferred" })
        );
        assert_eq!(v["mcpServers"]["other"]["command"], "x");
        assert!(has_server(PI, &out));
        assert_eq!(server_url(PI, &out).as_deref(), Some(URL));
        // Someone made the tools direct in /mcp: a new address keeps that.
        let direct = out.replace("deferred", "direct");
        let again = set_json_server(PI, &direct, "http://h:1/mcp/t").unwrap();
        let v: serde_json::Value = serde_json::from_str(&again).unwrap();
        assert_eq!(
            v["mcpServers"]["writan"],
            serde_json::json!({ "url": "http://h:1/mcp/t", "exposure": "direct" })
        );
        let removed = remove_json_server(PI, &again).unwrap();
        assert!(!has_server(PI, &removed));
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&removed).unwrap()["mcpServers"]["other"]
                ["command"],
            "x"
        );
    }

    #[test]
    fn a_shared_skill_goes_with_the_last_agent_that_has_writan() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let skill = home.join(".agents/skills/writan/SKILL.md");
        let setup = || {
            write(&skill, "skill").unwrap();
            write(&home.join(".codex/config.toml"), &set_toml_server("", URL)).unwrap();
            let pi = set_json_server(PI, "", URL).unwrap();
            write(&home.join(PI), &pi).unwrap();
        };
        for (first, then, other) in [("pi", "codex", "Codex"), ("codex", "pi", "Pi")] {
            setup();
            assert_eq!(
                remove(home, first).unwrap(),
                format!("Removed its MCP server. Kept the skill, which {other} uses too.")
            );
            assert!(skill.is_file());
            assert_eq!(
                remove(home, then).unwrap(),
                "Removed its MCP server and skill."
            );
            assert!(!skill.exists());
        }
    }

    #[test]
    fn server_url_reads_each_kind() {
        let toml = format!("model = \"x\"\n[mcp_servers.writan]\nurl = \"{URL}\"\n");
        assert_eq!(server_url("c.toml", &toml).as_deref(), Some(URL));
        let toml = format!("model = \"x\"\n[mcp_servers.writan] # ours\nurl = '{URL}' # the app\n");
        assert_eq!(server_url("c.toml", &toml).as_deref(), Some(URL));
        assert_eq!(server_url("c.toml", "model = \"x\"\n"), None);
        let json = format!("{{\"mcpServers\":{{\"writan\":{{\"serverUrl\":\"{URL}\"}}}}}}");
        assert_eq!(server_url(AG, &json).as_deref(), Some(URL));
        assert_eq!(server_url(PI, &json), None);
        assert_eq!(server_url(AG, "{\"mcpServers\":{}}"), None);
        let yaml =
            format!("mcp_servers:\n  writan:\n    url: \"{URL}\"\n  other:\n    url: \"a\"\n");
        assert_eq!(server_url("c.yaml", &yaml).as_deref(), Some(URL));
        assert_eq!(
            server_url("c.yaml", "mcp_servers:\n  other:\n    url: \"a\"\n"),
            None
        );
    }

    #[test]
    fn toml_loses_only_our_table() {
        let added = set_toml_server("model = \"x\"\n\n[mcp_servers.other]\nurl = \"a\"\n", URL);
        let removed = remove_toml_server(&added);
        assert_eq!(
            removed,
            "model = \"x\"\n\n[mcp_servers.other]\nurl = \"a\"\n"
        );
        assert!(!has_server("c.toml", &removed));
        // In the middle, the spacing around it stays tidy.
        let middle = "[a]\nx = 1\n\n[mcp_servers.writan]\nurl = \"u\"\n\n[b]\ny = 2\n";
        assert_eq!(remove_toml_server(middle), "[a]\nx = 1\n\n[b]\ny = 2\n");
        // At the end, the blank line before it goes with it.
        let end = "[a]\nx = 1\n\n[mcp_servers.writan]\nurl = \"u\"\n";
        assert_eq!(remove_toml_server(end), "[a]\nx = 1\n");
        // Alone, the file comes out empty.
        assert_eq!(
            remove_toml_server("[mcp_servers.writan]\nurl = \"u\"\n"),
            ""
        );
        // Remove and add round-trip.
        assert_eq!(set_toml_server(&removed, URL), added);
    }

    #[test]
    fn json_loses_only_our_server() {
        let added = set_json_server(
            AG,
            r#"{"mcpServers":{"other":{"serverUrl":"a"}},"x":1}"#,
            URL,
        )
        .unwrap();
        let removed = remove_json_server(AG, &added).unwrap();
        let v: serde_json::Value = serde_json::from_str(&removed).unwrap();
        assert_eq!(v["mcpServers"]["other"]["serverUrl"], "a");
        assert!(v["mcpServers"].get("writan").is_none());
        assert_eq!(v["x"], 1);
        // The only server: the mcpServers key goes too.
        let removed = remove_json_server(AG, &set_json_server(AG, "", URL).unwrap()).unwrap();
        assert_eq!(
            serde_json::from_str::<serde_json::Value>(&removed).unwrap(),
            serde_json::json!({})
        );
        assert!(!has_server("c.json", &removed));
        assert!(remove_json_server(AG, "not json").is_err());
    }

    #[test]
    fn yaml_loses_only_our_entry() {
        let added = set_yaml_server(
            "model: x\nmcp_servers:\n    other:\n        url: \"a\"\n# end\ntools: []\n",
            URL,
        )
        .unwrap();
        let removed = remove_yaml_server(&added).unwrap();
        assert_eq!(
            removed,
            "model: x\nmcp_servers:\n    other:\n        url: \"a\"\n# end\ntools: []\n"
        );
        assert!(!has_server("c.yaml", &removed));
        // The only entry: the mcp_servers line goes too.
        let removed = remove_yaml_server(&set_yaml_server("model: x\n", URL).unwrap()).unwrap();
        assert_eq!(removed, "model: x\n");
        // And re-adding after either works.
        assert!(has_server(
            "c.yaml",
            &set_yaml_server(&removed, URL).unwrap()
        ));
    }

    #[test]
    fn yaml_gets_one_server_and_keeps_the_rest() {
        let base = "model: x\nmcp_servers:\n    other:\n        url: \"a\"\n# end\ntools: []\n";
        let added = set_yaml_server(base, URL).unwrap();
        assert_eq!(
            added,
            format!("model: x\nmcp_servers:\n    writan:\n        url: \"{URL}\"\n    other:\n        url: \"a\"\n# end\ntools: []\n")
        );
        assert!(has_server("c.yaml", &added));
        let again = set_yaml_server(&added, "http://h:1/mcp/t").unwrap();
        assert_eq!(
            again,
            "model: x\nmcp_servers:\n    writan:\n        url: \"http://h:1/mcp/t\"\n    other:\n        url: \"a\"\n# end\ntools: []\n"
        );
        assert_eq!(
            set_yaml_server("model: x\n", URL).unwrap(),
            format!("model: x\nmcp_servers:\n  writan:\n    url: \"{URL}\"\n")
        );
        assert_eq!(
            set_yaml_server("mcp_servers: {}\n", URL).unwrap(),
            format!("mcp_servers:\n  writan:\n    url: \"{URL}\"\n")
        );
        assert!(set_yaml_server("mcp_servers: {a: {url: b}}\n", URL).is_err());
    }
    #[test]
    fn installed_says_when_the_address_is_old() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let now = "http://127.0.0.1:47811/mcp/NewSecretToken_1234-x";
        let codex = format!("{now}?agent=codex");
        write(
            &home.join(".codex/config.toml"),
            &set_toml_server("", &codex),
        )
        .unwrap();
        assert!(!installed(home, "codex", Some(&codex)).unwrap().stale);
        assert!(installed(home, "codex", Some(URL)).unwrap().stale);
        // Without an address to compare with, or without a server, nothing is stale.
        assert!(!installed(home, "codex", None).unwrap().stale);
        assert!(!installed(home, "pi", Some(URL)).unwrap().stale);
        // Claude Code keeps it in ~/.claude.json.
        let claude = format!("{now}?agent=claude");
        let state = format!(
            "\u{feff}{{\"mcpServers\":{{\"writan\":{{\"type\":\"http\",\"url\":\"{claude}\"}}}}}}"
        );
        write(&home.join(".claude.json"), &state).unwrap();
        let ok = installed(home, "claude", Some(&claude)).unwrap();
        assert!(ok.mcp && !ok.stale);
        assert!(installed(home, "claude", Some(&codex)).unwrap().stale);
    }

    #[test]
    fn sync_reports_the_agents_it_could_not_update() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let old = "http://127.0.0.1:1/mcp/OldSecretToken_1234-x";
        let now = "http://127.0.0.1:2/mcp/NewSecretToken_1234-x";
        write(
            &home.join(".codex/config.toml"),
            &set_toml_server("", &format!("{old}?agent=codex")),
        )
        .unwrap();
        let claude =
            format!("{{\"mcpServers\":{{\"writan\":{{\"url\":\"{old}?agent=claude\"}}}}}}");
        write(&home.join(".claude.json"), &claude).unwrap();
        // Up to date already: left alone.
        let pi = set_json_server(PI, "", &format!("{now}?agent=pi")).unwrap();
        write(&home.join(PI), &pi).unwrap();
        let done = sync(home, now, "skill", |agent, url| {
            if agent == "claude" {
                return Err("Claude Code's command didn't work.".into());
            }
            let file = spec(agent)?.config.unwrap();
            write(&home.join(file), &try_set_toml_server(file, "", url)?)?;
            Ok(String::new())
        })
        .unwrap();
        assert_eq!(done.updated, ["codex:mcp"]);
        assert_eq!(done.failed.len(), 1);
        assert_eq!(done.failed[0].agent, "claude");
        assert!(done.failed[0].message.contains("didn't work"));
        assert!(
            !installed(home, "codex", Some(&format!("{now}?agent=codex")))
                .unwrap()
                .stale
        );
        assert!(
            installed(home, "claude", Some(&format!("{now}?agent=claude")))
                .unwrap()
                .stale
        );
        assert!(sync(home, "not a url", "skill", |_, _| Ok(String::new())).is_err());
    }

    #[test]
    fn sync_leaves_a_server_set_up_by_hand_alone() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let codex = "[mcp_servers.writan]\ncommand = \"npx\"\nargs = [\"writan-mcp\"]\n";
        write(&home.join(".codex/config.toml"), codex).unwrap();
        let grok = "[mcp_servers.writan]\n";
        write(&home.join(".grok/config.toml"), grok).unwrap();
        let pi = "{\"mcpServers\":{\"writan\":{\"command\":\"writan-mcp\",\"url\":\"http://x\"}}}";
        write(&home.join(PI), pi).unwrap();
        let hermes = "mcp_servers:\n  writan:\n    command: writan-mcp\n";
        write(&home.join(".hermes/config.yaml"), hermes).unwrap();
        let claude = "{\"mcpServers\":{\"writan\":{\"type\":\"stdio\",\"command\":\"wrap\"}}}";
        write(&home.join(".claude.json"), claude).unwrap();
        let now = "http://127.0.0.1:2/mcp/NewSecretToken_1234-x";
        let done = sync(home, now, "skill", |agent, _| {
            panic!("{agent}'s server was set up by hand, so sync leaves it alone")
        })
        .unwrap();
        assert!(done.updated.is_empty() && done.failed.is_empty());
        for agent in ["codex", "grok", "pi", "hermes", "claude"] {
            let got = installed(home, agent, Some(&format!("{now}?agent={agent}"))).unwrap();
            assert!(got.mcp && got.custom && !got.stale, "{agent}: {got:?}");
        }
        assert_eq!(
            std::fs::read_to_string(home.join(".codex/config.toml")).unwrap(),
            codex
        );
        assert_eq!(
            std::fs::read_to_string(home.join(".claude.json")).unwrap(),
            claude
        );
        // What Writan writes is its own, including Pi's with settings changed in it.
        let pi = format!("{{\"mcpServers\":{{\"writan\":{{\"url\":\"{now}?agent=pi\",\"exposure\":\"eager\"}}}}}}");
        write(&home.join(PI), &pi).unwrap();
        assert!(!installed(home, "pi", None).unwrap().custom);
    }

    #[test]
    fn sync_leaves_a_quoted_command_or_another_address_alone() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let old = "http://127.0.0.1:1/mcp/OldSecretToken_1234-x";
        let now = "http://127.0.0.1:2/mcp/NewSecretToken_1234-x";
        // Hermes: a quoted `command` key beside an address Writan once wrote.
        let hermes = format!("mcp_servers:\n  writan:\n    \"command\": writan-wrapper\n    url: \"{old}?agent=hermes\"\n");
        write(&home.join(".hermes/config.yaml"), &hermes).unwrap();
        // Pi: a server at a file:// address, and Antigravity's at a remote one.
        let pi = "{\"mcpServers\":{\"writan\":{\"url\":\"file:///opt/writan/mcp.sock\"}}}";
        write(&home.join(PI), pi).unwrap();
        let ag =
            "{\"mcpServers\":{\"writan\":{\"serverUrl\":\"https://writan.example.com/mcp/x\"}}}";
        write(&home.join(AG), ag).unwrap();
        // Codex: Writan's address with a setting its rewrite would lose.
        let codex = format!(
            "[mcp_servers.writan]\nurl = \"{old}?agent=codex\"\nstartup_timeout_sec = 30\n"
        );
        write(&home.join(".codex/config.toml"), &codex).unwrap();
        // Claude Code: Writan's address with headers its re-add would lose.
        let claude = format!("{{\"mcpServers\":{{\"writan\":{{\"type\":\"http\",\"url\":\"{old}?agent=claude\",\"headers\":{{\"X\":\"1\"}}}}}}}}");
        write(&home.join(".claude.json"), &claude).unwrap();
        let done = sync(home, now, "skill", |agent, _| {
            panic!("{agent}'s server was set up by hand, so sync leaves it alone")
        })
        .unwrap();
        assert!(done.updated.is_empty() && done.failed.is_empty());
        for agent in ["hermes", "pi", "antigravity", "codex", "claude"] {
            let got = installed(home, agent, Some(&format!("{now}?agent={agent}"))).unwrap();
            assert!(got.mcp && got.custom && !got.stale, "{agent}: {got:?}");
        }
        let read = |file: &str| std::fs::read_to_string(home.join(file)).unwrap();
        assert_eq!(read(".hermes/config.yaml"), hermes);
        assert_eq!(read(PI), pi);
        assert_eq!(read(".codex/config.toml"), codex);

        // Writan's Hermes entry, plain, single quoted or double quoted, is brought up to date.
        for value in [
            format!("{old}?agent=hermes"),
            format!("'{old}?agent=hermes'"),
            format!("\"{old}?agent=hermes\""),
        ] {
            let hermes = format!("mcp_servers:\n  writan:\n    url: {value}\n");
            write(&home.join(".hermes/config.yaml"), &hermes).unwrap();
            let got = installed(home, "hermes", Some(&format!("{now}?agent=hermes"))).unwrap();
            assert!(got.mcp && got.stale && !got.custom, "{value}: {got:?}");
        }
        // A quoted key or a comment in the entry isn't the shape Writan writes.
        for hermes in [
            format!("mcp_servers:\n  'writan':\n    url: \"{old}?agent=hermes\"\n"),
            format!("mcp_servers:\n  writan:\n    url: {old}?agent=hermes # Writan\n"),
        ] {
            write(&home.join(".hermes/config.yaml"), &hermes).unwrap();
            let got = installed(home, "hermes", Some(&format!("{now}?agent=hermes"))).unwrap();
            assert!(got.mcp && got.custom && !got.stale, "{hermes}: {got:?}");
        }
    }

    #[test]
    fn only_the_address_writan_writes_is_writans() {
        let token = "AbCdEfGhIjKlMnOpQrStUvWx";
        assert!(writans_url(
            "codex",
            &format!("http://127.0.0.1:47811/mcp/{token}?agent=codex")
        ));
        assert!(writans_url(
            "pi",
            "http://127.0.0.1:1/mcp/a_b-c_d-e_f-g_h-?agent=pi"
        ));
        for url in [
            // A path or query of its own, as a proxy set up by hand has.
            "http://127.0.0.1:49001/mcp/local-proxy?profile=work".to_owned(),
            format!("http://127.0.0.1:49001/mcp/{token}?agent=codex&profile=work"),
            format!("http://127.0.0.1:49001/mcp/{token}/extra?agent=codex"),
            format!("http://127.0.0.1:49001/mcp/{token}?agent=codex#x"),
            format!("http://127.0.0.1:49001/proxy/mcp/{token}?agent=codex"),
            // The address of another agent, or with no agent.
            format!("http://127.0.0.1:47811/mcp/{token}?agent=pi"),
            format!("http://127.0.0.1:47811/mcp/{token}"),
            format!("http://127.0.0.1:47811/mcp/{token}?"),
            // A token Settings › AI doesn't make.
            "http://127.0.0.1:47811/mcp/tok?agent=codex".to_owned(),
            format!("http://127.0.0.1:47811/mcp/{token}.x?agent=codex"),
            // Another host, scheme or port.
            format!("http://localhost:47811/mcp/{token}?agent=codex"),
            format!("http://[::1]:47811/mcp/{token}?agent=codex"),
            format!("https://127.0.0.1:47811/mcp/{token}?agent=codex"),
            format!("http://127.0.0.1/mcp/{token}?agent=codex"),
            format!("http://127.0.0.1:port/mcp/{token}?agent=codex"),
            format!("http://127.0.0.1:99999/mcp/{token}?agent=codex"),
            format!("http://127.0.0.1:047811/mcp/{token}?agent=codex"),
            format!("http://127.0.0.1.example.com:1/mcp/{token}?agent=codex"),
            format!("http://192.168.1.20:47811/mcp/{token}?agent=codex"),
            format!("ws://127.0.0.1:47811/mcp/{token}?agent=codex"),
            "file:///opt/writan/mcp.sock".to_owned(),
        ] {
            assert!(!writans_url("codex", &url), "{url}");
        }
    }

    #[test]
    fn sync_leaves_a_loopback_proxy_with_its_own_path_or_query_alone() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        let now = "http://127.0.0.1:2/mcp/NewSecretToken_1234-x";
        let codex = set_toml_server("", "http://127.0.0.1:49001/mcp/local-proxy?profile=work");
        write(&home.join(".codex/config.toml"), &codex).unwrap();
        let pi = set_json_server(
            PI,
            "",
            "http://127.0.0.1:49001/mcp/OldSecretToken_1234-x/v2?agent=pi",
        )
        .unwrap();
        write(&home.join(PI), &pi).unwrap();
        let claude = "{\"mcpServers\":{\"writan\":{\"type\":\"http\",\"url\":\"http://localhost:49001/mcp/OldSecretToken_1234-x?agent=claude\"}}}";
        write(&home.join(".claude.json"), claude).unwrap();
        let done = sync(home, now, "skill", |agent, _| {
            panic!("{agent}'s server was set up by hand, so sync leaves it alone")
        })
        .unwrap();
        assert!(done.updated.is_empty() && done.failed.is_empty());
        for agent in ["codex", "pi", "claude"] {
            let got = installed(home, agent, Some(&format!("{now}?agent={agent}"))).unwrap();
            assert!(got.mcp && got.custom && !got.stale, "{agent}: {got:?}");
        }
        let read = |file: &str| std::fs::read_to_string(home.join(file)).unwrap();
        assert_eq!(read(".codex/config.toml"), codex);
        assert_eq!(read(PI), pi);
        assert_eq!(read(".claude.json"), claude);
    }

    #[test]
    fn hermes_anchors_and_aliases_stay_set_up_by_hand() {
        let old = "http://127.0.0.1:1/mcp/OldSecretToken_1234-x?agent=hermes";
        let now = "http://127.0.0.1:2/mcp/NewSecretToken_1234-x";
        let cases = [
            // The review's case: removing the entry would take the anchor `other` points at.
            format!("mcp_servers:\n  writan: &shared\n    url: \"{old}\"\n  other: *shared\n"),
            // An anchor on the address, used by another server.
            format!("mcp_servers:\n  writan:\n    url: &u \"{old}\"\n  other:\n    url: *u\n"),
            // An alias and a merge key inside Writan's entry.
            format!("base: &base\n  timeout: 5\nmcp_servers:\n  writan:\n    <<: *base\n    url: \"{old}\"\n"),
            format!("u: &u \"{old}\"\nmcp_servers:\n  writan:\n    url: *u\n"),
            // An anchor on `mcp_servers:`, which removing the last entry would take out too.
            format!("mcp_servers: &servers\n  writan:\n    url: \"{old}\"\nbackup: *servers\n"),
            format!("mcp_servers: !!map\n  writan:\n    url: \"{old}\"\n"),
        ];
        for hermes in &cases {
            let home = tempfile::tempdir().unwrap();
            let home = home.path();
            let config = home.join(".hermes/config.yaml");
            write(&config, hermes).unwrap();
            write(&home.join(".hermes/skills/writan/SKILL.md"), "skill").unwrap();
            let got = installed(home, "hermes", Some(&format!("{now}?agent=hermes"))).unwrap();
            assert!(got.mcp && got.custom && !got.stale, "{hermes}: {got:?}");
            let done = sync(home, now, "skill", |agent, _| {
                panic!("{agent}'s server uses YAML references, so sync leaves it alone")
            })
            .unwrap();
            assert!(done.failed.is_empty(), "{hermes}: {done:?}");
            assert!(set_yaml_server(hermes, &format!("{now}?agent=hermes")).is_err());
            assert_eq!(
                remove(home, "hermes").unwrap(),
                "Removed its skill. Left its MCP server, which was set up by hand."
            );
            assert_eq!(std::fs::read_to_string(&config).unwrap(), *hermes);
            assert_eq!(
                remove(home, "hermes").unwrap(),
                "Left its MCP server, which was set up by hand."
            );
        }
        // An anchor in another server doesn't make Writan's entry hand-made.
        let plain = format!(
            "mcp_servers:\n  writan:\n    url: \"{old}\"\n  other: &o\n    url: x\nb: *o\n"
        );
        assert!(matches!(hermes_entry(&plain), Hermes::Ours { .. }));
        assert_eq!(
            remove_yaml_server(&plain).unwrap(),
            "mcp_servers:\n  other: &o\n    url: x\nb: *o\n"
        );
    }

    #[test]
    fn hermes_lists_stay_whole() {
        // A list may sit at its key's indent. It isn't Writan's shape, so it stays.
        let text = "mcp_servers:\n  writan:\n  - a\n  - b\n  other:\n    url: x\n";
        assert_eq!(remove_yaml_server(text), None);
        assert_eq!(config_server("hermes", "c.yaml", text), Server::Custom);
        // A list under `mcp_servers:` can't take a `writan:` key.
        for text in [
            "mcp_servers:\n- a\n",
            "mcp_servers:\n  - a\n",
            "mcp_servers:\n\n  # x\n  - a\n",
        ] {
            assert!(set_yaml_server(text, URL).is_err(), "{text}");
        }
        // A document marker isn't a list.
        assert_eq!(
            set_yaml_server("mcp_servers:\n---\nx: 1\n", URL).unwrap(),
            format!("mcp_servers:\n  writan:\n    url: \"{URL}\"\n---\nx: 1\n")
        );
    }

    #[test]
    fn remove_and_rewrite_leave_toml_and_json_that_parse() {
        let tomls = [
            "",
            "[mcp_servers.writan]\nurl = \"a\"\n",
            "[mcp_servers.writan]\nurl = \"a\"\n[mcp_servers.writan.env]\nX = \"1\"\n[mcp_servers.other]\nurl = \"b\"\n",
            "mcp_servers = { writan = { url = \"a\" }, other = { url = \"b\" } }\n",
            "mcp_servers.writan.url = \"a\"\nmodel = \"x\"\n",
            "# top\n[mcp_servers]\n# servers\nwritan = { url = \"a\", command = \"c\" }\n\n[profiles.x]\nm = 1\n",
        ];
        for text in tomls {
            for out in [remove_toml_server(text), set_toml_server(text, URL)] {
                assert!(
                    out.parse::<toml_edit::DocumentMut>().is_ok(),
                    "{text} -> {out}"
                );
            }
            assert!(!has_server("c.toml", &remove_toml_server(text)), "{text}");
        }
        let jsons = [
            "{}",
            "{\"mcpServers\":{\"writan\":{\"url\":\"a\"}}}",
            "\u{feff}{\"mcpServers\":{\"writan\":{\"command\":\"c\"},\"other\":{\"url\":\"b\"}},\"x\":[1]}",
        ];
        for text in jsons {
            for file in [AG, PI] {
                for out in [
                    remove_json_server(file, text).unwrap(),
                    set_json_server(file, text, URL).unwrap(),
                ] {
                    assert!(
                        serde_json::from_str::<serde_json::Value>(&out).is_ok(),
                        "{text} -> {out}"
                    );
                }
            }
        }
    }

    const OLD_HERMES: &str = "http://127.0.0.1:1/mcp/OldSecretToken_1234-x?agent=hermes";

    /// Hermes configs whose `writan` entry Writan didn't write, or doesn't write any more.
    fn hermes_by_hand() -> Vec<String> {
        let old = OLD_HERMES;
        vec![
            // The review's cases: a flow mapping across lines, cut at its same-indent line, and a tag.
            format!("mcp_servers:\n  writan: {{url: \"{old}\",\n  headers: &headers {{X-Key: \"1\"}}}}\n  other:\n    url: \"http://b\"\n    headers: *headers\n"),
            format!("mcp_servers:\n  writan: !!map\n    url: \"{old}\"\n"),
            format!("mcp_servers:\n  writan: {{url: \"{old}\"}}\n"),
            format!("mcp_servers:\n  writan: &shared\n    url: \"{old}\"\n  other: *shared\n"),
            format!("mcp_servers:\n  writan:\n    url: &u \"{old}\"\n  other:\n    url: *u\n"),
            format!("base: &base\n  timeout: 5\nmcp_servers:\n  writan:\n    <<: *base\n    url: \"{old}\"\n"),
            format!("u: &u \"{old}\"\nmcp_servers:\n  writan:\n    url: *u\n"),
            format!("mcp_servers: &servers\n  writan:\n    url: \"{old}\"\nbackup: *servers\n"),
            format!("mcp_servers: !!map\n  writan:\n    url: \"{old}\"\n"),
            format!("mcp_servers:\n  writan:\n    url: !!str \"{old}\"\n"),
            format!("mcp_servers:\n  'writan':\n    url: \"{old}\"\n"),
            format!("mcp_servers:\n  writan: # Writan\n    url: \"{old}\"\n"),
            format!("mcp_servers:\n  writan:\n    url: {old} # Writan\n"),
            format!("mcp_servers:\n  writan:\n    url: \"{old}\"\n    # more below\n"),
            format!("mcp_servers:\n  writan:\n    url: \"{old}\"\n  # a comment between\n    timeout: 5\n"),
            format!("mcp_servers:\n  writan:\n    url: \"{old}\"\n    timeout: 5\n"),
            format!("mcp_servers:\n  writan:\n    timeout: 5\n    url: \"{old}\"\n"),
            format!("mcp_servers:\n  writan:\n    url: {old}\n      ?more=1\n"),
            format!("mcp_servers:\n  writan:\n    url: \"{old}\n      more\"\n"),
            format!("mcp_servers:\n  writan:\n    \"command\": writan-wrapper\n    url: \"{old}\"\n"),
            "mcp_servers:\n  writan:\n    command: writan-mcp\n".into(),
            "mcp_servers:\n  writan:\n  - a\n  - b\n  other:\n    url: x\n".into(),
            "mcp_servers:\n  writan:\n".into(),
            format!("mcp_servers:\n  writan:\n\turl: \"{old}\"\n"),
        ]
    }

    /// Every Hermes config the tests use, Writan's shape or not.
    fn hermes_fixtures() -> Vec<String> {
        let old = OLD_HERMES;
        let mut all: Vec<String> = [
            "",
            "model: x",
            "model: x\n",
            "model: x\nmcp_servers:\n    other:\n        url: \"a\"\n# end\ntools: []\n",
            "mcp_servers: {}\n",
            "mcp_servers: {a: {url: b}}\n",
            "mcp_servers:\n---\nx: 1\n",
            "mcp_servers:\n- a\n",
            "mcp_servers:\n  - a\n",
            "mcp_servers:\n\n  # x\n  - a\n",
            "mcp_servers: # servers\n  other:\n    url: x\n",
            "mcp_servers: &s\n  other:\n    url: x\nb: *s\n",
            "mcp_servers:\n  other: {url: a,\n  x: 1}\n",
            "mcp_servers:\n    a:\n      url: x\n  b:\n    url: y\n",
            "base: &b\n  x: {url: y}\nmcp_servers:\n  <<: *b\n",
            "base: &b\n  x: 1\n<<: *b\n",
            "\"mcp_servers\":\n  other:\n    url: x\n",
            "mcp_servers :\n  other:\n    url: x\n",
            "{model: x}\n",
            "- a\n",
            "model: x\n...\n",
            "mcp_servers:\n\tother:\n\t\turl: x\n",
            "model: x\r\nmcp_servers:\r\n  other:\r\n    url: a\r\n",
        ]
        .map(String::from)
        .to_vec();
        for value in [old.to_string(), format!("'{old}'"), format!("\"{old}\"")] {
            all.push(format!("mcp_servers:\n  writan:\n    url: {value}\n"));
        }
        all.extend([
            format!("model: x\nmcp_servers:\n    other:\n        url: \"a\"\n    writan:\n        url: \"{old}\"\n\n# end\ntools: []\n"),
            format!("mcp_servers: # ours\n  writan:\n      url: \"{old}\"   \n  # next\n  other: &o\n    url: x\nb: *o\n"),
            format!("mcp_servers:\n  writan:\n    url: \"{old}\"\n# the rest\n"),
            format!("mcp_servers:\r\n  writan:\r\n    url: \"{old}\"\r\n  other:\r\n    url: a\r\n"),
        ]);
        all.extend(hermes_by_hand());
        all
    }

    #[test]
    fn hermes_entries_set_up_by_hand_stay_as_they_are() {
        let now = "http://127.0.0.1:2/mcp/NewSecretToken_1234-x";
        for hermes in &hermes_by_hand() {
            assert_eq!(hermes_entry(hermes), Hermes::ByHand, "{hermes}");
            let home = tempfile::tempdir().unwrap();
            let home = home.path();
            let config = home.join(".hermes/config.yaml");
            write(&config, hermes).unwrap();
            write(&home.join(".hermes/skills/writan/SKILL.md"), "skill").unwrap();
            let got = installed(home, "hermes", Some(&format!("{now}?agent=hermes"))).unwrap();
            assert!(got.mcp && got.custom && !got.stale, "{hermes}: {got:?}");
            let done = sync(home, now, "skill", |agent, _| {
                panic!("{agent}'s server was set up by hand, so sync leaves it alone")
            })
            .unwrap();
            assert!(done.failed.is_empty(), "{hermes}: {done:?}");
            assert_eq!(
                set_yaml_server(hermes, &format!("{now}?agent=hermes")),
                Err("Writan's server in Hermes's config.yaml was set up by hand, so Writan left it alone.".into()),
                "{hermes}"
            );
            assert_eq!(
                remove(home, "hermes").unwrap(),
                "Removed its skill. Left its MCP server, which was set up by hand.",
                "{hermes}"
            );
            assert_eq!(std::fs::read_to_string(&config).unwrap(), *hermes);
        }
    }

    #[test]
    fn hermes_connect_and_remove_change_only_writans_two_lines() {
        let now = "http://127.0.0.1:2/mcp/NewSecretToken_1234-x?agent=hermes";
        let lines = |t: &str| t.lines().map(String::from).collect::<Vec<_>>();
        let without = |mut l: Vec<String>, start: usize| {
            l.drain(start..start + 2);
            l
        };
        // The line endings a rewrite keeps: the file's own.
        let endings_kept = |before: &str, after: &str| {
            !before.contains("\r\n") || !after.replace("\r\n", "").contains('\n')
        };
        for text in &hermes_fixtures() {
            let was = hermes_entry(text);
            let before = match &was {
                Hermes::Ours { start, .. } => without(lines(text), *start),
                _ => lines(text),
            };

            if let Ok(out) = set_yaml_server(text, now) {
                assert_ne!(
                    was,
                    Hermes::ByHand,
                    "Connect changed a hand-made entry: {text}"
                );
                let Hermes::Ours { start, url } = hermes_entry(&out) else {
                    panic!("Connect wrote another shape: {text} -> {out}");
                };
                assert_eq!(url, now);
                let pad = " ".repeat(yaml_entry(&out).unwrap().indent);
                let got = lines(&out);
                assert_eq!(got[start], format!("{pad}writan:"), "{out}");
                assert_eq!(got[start + 1], format!("{pad}{pad}url: \"{now}\""), "{out}");
                // Everything else stays, give or take the `mcp_servers:` line Connect adds, or the
                // `{}` it takes off that line.
                let rest = without(got, start);
                let mut allowed = vec![before.clone()];
                match yaml_entry(text) {
                    None => {
                        assert!(out.starts_with(text.as_str()), "{text} -> {out}");
                        allowed.push([before.clone(), vec!["mcp_servers:".into()]].concat());
                    }
                    Some(e) => {
                        let mut b = before.clone();
                        b[e.servers] = "mcp_servers:".into();
                        allowed.push(b);
                    }
                }
                assert!(allowed.contains(&rest), "{text} -> {out}");
                assert!(endings_kept(text, &out), "{text:?} -> {out:?}");
            }

            let home = tempfile::tempdir().unwrap();
            let config = home.path().join(".hermes/config.yaml");
            write(&config, text).unwrap();
            remove(home.path(), "hermes").unwrap();
            let after = std::fs::read_to_string(&config).unwrap();
            if after == *text {
                continue;
            }
            assert!(
                matches!(was, Hermes::Ours { .. }),
                "Remove changed a config without Writan's shape: {text} -> {after}"
            );
            let mut want = before.clone();
            if lines(&after) != want {
                // Nothing but blank lines and comments was left under `mcp_servers:`.
                want.remove(yaml_entry(text).unwrap().servers);
            }
            assert_eq!(lines(&after), want, "{text}");
            assert!(endings_kept(text, &after), "{text:?} -> {after:?}");
        }
    }

    #[test]
    fn hermes_connect_adds_only_to_plain_block_yaml() {
        let odd = "Hermes's config.yaml isn't what Writan expects, so it left it alone.";
        for text in [
            "mcp_servers: {a: {url: b}}\n",
            "mcp_servers:\n- a\n",
            "mcp_servers:\n  - a\n",
            "mcp_servers:\n\n  # x\n  - a\n",
            "mcp_servers: &s\n  other:\n    url: x\nb: *s\n",
            "mcp_servers: !!map\n  other:\n    url: x\n",
            // A flow mapping across lines in another server, and an indent that changes.
            "mcp_servers:\n  other: {url: a,\n  x: 1}\n",
            "mcp_servers:\n    a:\n      url: x\n  b:\n    url: y\n",
            "base: &b\n  x: {url: y}\nmcp_servers:\n  <<: *b\n",
            "mcp_servers:\n\tother:\n\t\turl: x\n",
            // No plain `mcp_servers:` line, but the file isn't a plain block mapping either.
            "base: &b\n  x: 1\n<<: *b\n",
            "\"mcp_servers\":\n  other:\n    url: x\n",
            "mcp_servers :\n  other:\n    url: x\n",
            "{model: x}\n",
            "- a\n",
            "model: x\n...\n",
        ] {
            assert_eq!(set_yaml_server(text, URL), Err(odd.into()), "{text}");
        }
        for (text, want) in [
            ("", format!("mcp_servers:\n  writan:\n    url: \"{URL}\"\n")),
            (
                "mcp_servers: # servers\n  other:\n    url: x\n",
                format!("mcp_servers:\n  writan:\n    url: \"{URL}\"\n  other:\n    url: x\n"),
            ),
            (
                "model: x\r\nmcp_servers:\r\n  other:\r\n    url: a\r\n",
                format!("model: x\r\nmcp_servers:\r\n  writan:\r\n    url: \"{URL}\"\r\n  other:\r\n    url: a\r\n"),
            ),
        ] {
            assert_eq!(set_yaml_server(text, URL).unwrap(), want, "{text}");
        }
    }
}
