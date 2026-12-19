//! Setting up AI agents to work with Writan (Settings › AI): adding Writan's MCP server
//! (`collab/mcp.rs`) to the agent someone picks.
//!
//! Each agent keeps it in its own place. Claude Code is told through its CLI, which keeps its
//! large state file itself. The others' config files are edited here, changing only Writan's own
//! entry and leaving everything else as it was:
//!
//! | Agent | MCP server |
//! | --- | --- |
//! | Claude Code | `claude mcp add --transport http --scope user` |
//! | Codex | `~/.codex/config.toml`, `[mcp_servers.writan] url` |
//! | Antigravity | `~/.gemini/config/mcp_config.json`, `mcpServers.writan.serverUrl` |
//! | Grok Build | `~/.grok/config.toml`, `[mcp_servers.writan] url` |
//! | Hermes Agent | `~/.hermes/config.yaml`, `mcp_servers.writan.url` |
//! | Pi | `~/.pi/agent/mcp.json`, `mcpServers.writan.url` |
//!
//! Writan 1.1 and earlier also installed a skill, `writan/SKILL.md`, in each agent's skills
//! folder. The MCP server's instructions now carry what agents need from it, so `agents_sync`
//! takes those copies back out (`remove_old_skill`).

use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Mutex;

use serde::Serialize;

/// Serializes agent config mutations across blocking worker threads so `agents_sync`
/// cannot race with `agents_remove` or concurrent installs.
static AGENT_MUTATION_LOCK: Mutex<()> = Mutex::new(());

/// The name Writan's server goes by in every agent.
pub(crate) const NAME: &str = "writan";

struct AgentSpec {
    id: &'static str,
    /// Relative path under HOME for MCP config, or None when managed via CLI (Claude Code).
    config: Option<&'static str>,
    /// Relative path under HOME where Writan 1.1 and earlier put its skill.
    old_skills: &'static str,
    /// The agent's command. It's installed when `agent_launch::locate` finds it.
    command: &'static str,
}

/// Every agent Writan sets up, by the ids Settings › AI names them with.
const SPECS: &[AgentSpec] = &[
    AgentSpec {
        id: "claude",
        config: None,
        old_skills: ".claude/skills",
        command: "claude",
    },
    AgentSpec {
        id: "codex",
        config: Some(".codex/config.toml"),
        old_skills: ".agents/skills",
        command: "codex",
    },
    AgentSpec {
        id: "antigravity",
        config: Some(".gemini/config/mcp_config.json"),
        old_skills: ".gemini/config/skills",
        command: "agy",
    },
    AgentSpec {
        id: "grok",
        config: Some(".grok/config.toml"),
        old_skills: ".grok/skills",
        command: "grok",
    },
    AgentSpec {
        id: "hermes",
        config: Some(".hermes/config.yaml"),
        old_skills: ".hermes/skills",
        command: "hermes",
    },
    AgentSpec {
        id: "pi",
        config: Some(".pi/agent/mcp.json"),
        old_skills: ".agents/skills",
        command: "pi",
    },
];

fn spec(agent: &str) -> Result<&'static AgentSpec, String> {
    SPECS
        .iter()
        .find(|s| s.id == agent)
        .ok_or_else(|| "Writan doesn't know that agent.".to_owned())
}

pub(crate) fn home() -> Result<PathBuf, String> {
    std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
        .map(PathBuf::from)
        .ok_or_else(|| "Couldn't find your home folder.".to_owned())
}

#[derive(Serialize)]
pub struct Installed {
    pub mcp: bool,
    /// The agent's command is on this computer, found the way Connect and Ask at the caret find it.
    pub present: bool,
}

/// Whether Writan's MCP server is set up in `agent`, and whether the agent is there.
#[tauri::command]
pub async fn agents_installed(agent: String) -> Result<Installed, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let s = spec(&agent)?;
        let home = home()?;
        Ok(Installed {
            mcp: has_mcp(&home, s.config),
            present: crate::agent_launch::locate(s.command).is_some(),
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Whether the agent whose MCP config is `config` has Writan's server.
fn has_mcp(home: &Path, config: Option<&str>) -> bool {
    match config {
        Some(file) => std::fs::read_to_string(home.join(file)).is_ok_and(|t| has_server(file, &t)),
        None => std::fs::read_to_string(home.join(".claude.json")).is_ok_and(|t| {
            serde_json::from_str::<serde_json::Value>(&t)
                .is_ok_and(|v| v["mcpServers"].get(NAME).is_some())
        }),
    }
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
    install_mcp_in(&home()?, agent, url)
}

/// `install_mcp_sync` for an agent set up under `home`.
fn install_mcp_in(home: &Path, agent: &str, url: &str) -> Result<String, String> {
    if !valid_mcp_url(url) {
        return Err("That isn't a Writan MCP address.".into());
    }
    let s = spec(agent)?;
    let Some(file) = s.config else {
        return claude_add(url);
    };
    let path = home.join(file);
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

/// Takes Writan's MCP server back out of `agent`. Everything else stays.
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
    let removed = match s.config {
        Some(file) => {
            let path = home.join(file);
            let before = std::fs::read_to_string(&path).unwrap_or_default();
            if !has_server(file, &before) {
                false
            } else {
                let after = if file.ends_with(".toml") {
                    remove_toml_server(&before)
                } else if file.ends_with(".json") {
                    remove_json_server(file, &before)?
                } else {
                    remove_yaml_server(&before)
                };
                write(&path, &after)?;
                true
            }
        }
        None => claude_remove()?,
    };
    Ok(if removed {
        "Removed its MCP server.".into()
    } else {
        "Nothing was set up.".into()
    })
}

/// How every skill Writan installed began: its front matter's name and the start of its
/// description, the same in each version.
const OLD_SKILL_START: &str = "---\nname: writan\ndescription: Edit Word documents, PowerPoint presentations and Excel workbooks together with people in Writan,";

/// Takes the skill Writan 1.1 and earlier installed out of the skills folder `skills`, if it's
/// there and is Writan's: a `writan` folder holding only `SKILL.md`, which starts the way
/// Writan's skill did. A skill someone else made, or one with other files beside it, stays.
/// Returns whether it removed it.
fn remove_old_skill(skills: &Path) -> bool {
    let dir = skills.join(NAME);
    let file = dir.join("SKILL.md");
    let real = |p: &Path, dir: bool| {
        std::fs::symlink_metadata(p).is_ok_and(|m| if dir { m.is_dir() } else { m.is_file() })
    };
    if !real(&dir, true) || !real(&file, false) {
        return false;
    }
    let only_skill = std::fs::read_dir(&dir).is_ok_and(|entries| {
        entries
            .map(|e| e.map(|e| e.file_name()))
            .collect::<Result<Vec<_>, _>>()
            .is_ok_and(|names| names == ["SKILL.md"])
    });
    let ours = std::fs::read_to_string(&file)
        .is_ok_and(|t| t.replace("\r\n", "\n").starts_with(OLD_SKILL_START));
    only_skill && ours && std::fs::remove_file(&file).is_ok() && std::fs::remove_dir(&dir).is_ok()
}

/// A new version's MCP address isn't what an agent has: bring the ones that have it up to date,
/// and take out the skill older versions installed. Runs at startup, so after the app updates,
/// every agent set up before follows.
#[tauri::command]
pub async fn agents_sync(url: String) -> Result<Vec<String>, String> {
    tauri::async_runtime::spawn_blocking(move || {
        let _guard = AGENT_MUTATION_LOCK
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if !valid_mcp_url(&url) {
            return Err("That isn't a Writan MCP address.".into());
        }
        Ok(sync(&home()?, &url))
    })
    .await
    .map_err(|e| e.to_string())?
}

/// `agents_sync` for the agents set up under `home`. Every agent has the same address, `want`;
/// older setups had a secret in it (`/mcp/<token>`), and older still `?agent=<id>` on it.
fn sync(home: &Path, want: &str) -> Vec<String> {
    let mut updated = Vec::new();
    for s in SPECS {
        let saved = match s.config {
            Some(file) => std::fs::read_to_string(home.join(file))
                .ok()
                .and_then(|t| server_url(file, &t)),
            None => std::fs::read_to_string(home.join(".claude.json"))
                .ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .and_then(|v| v["mcpServers"][NAME]["url"].as_str().map(String::from)),
        };
        if let Some(old) = saved.filter(|u| u != want) {
            if install_mcp_in(home, s.id, want).is_ok() {
                updated.push(format!("{}:mcp", s.id));
            } else if s.config.is_none() && valid_mcp_url(&old) {
                // Claude Code's CLI takes the old entry out before it adds the new one: put the
                // old one back, which the server still takes.
                let _ = claude_add(&old);
            }
        }
        if remove_old_skill(&home.join(s.old_skills)) {
            updated.push(format!("{}:skill removed", s.id));
        }
    }
    updated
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

/// Runs Claude Code's CLI with `args`, found the way Ask at the caret finds it: apps opened from
/// the Dock or Start menu don't get the terminal's PATH. `manual` is the command to give the
/// person when it doesn't work.
fn run_claude(args: &[&str], manual: &str) -> Result<(), String> {
    let Some((path, claude)) = crate::agent_launch::locate("claude") else {
        return Err("Couldn't find the claude command. Is Claude Code installed?".into());
    };
    let mut cmd = Command::new(claude);
    cmd.args(args)
        .env("PATH", path)
        .stdin(std::process::Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    match cmd.output() {
        Ok(o) if o.status.success() => Ok(()),
        Ok(o) => Err(format!(
            "Claude Code's command didn't work ({}). Run this in a terminal instead: {manual}",
            String::from_utf8_lossy(&o.stderr).trim()
        )),
        Err(e) => Err(format!(
            "Couldn't run Claude Code's command ({e}). Run this in a terminal instead: {manual}"
        )),
    }
}

/// Claude Code keeps its servers in a big state file it writes itself, so its CLI adds and
/// removes this one.
fn claude_add(url: &str) -> Result<String, String> {
    let add = [
        "mcp",
        "add",
        "--transport",
        "http",
        "--scope",
        "user",
        NAME,
        url,
    ];
    let manual = format!("claude mcp add --transport http --scope user {NAME} '{url}'");
    // An older address is taken out first. There's nothing to take out the first time.
    let _ = run_claude(&["mcp", "remove", "--scope", "user", NAME], &manual);
    run_claude(&add, &manual)?;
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

/// A TOML key without its one pair of quotes, if it has them.
fn unquote(key: &str) -> &str {
    for q in ['"', '\''] {
        if let Some(inner) = key.strip_prefix(q).and_then(|k| k.strip_suffix(q)) {
            return inner;
        }
    }
    key
}

pub(crate) fn has_toml_server(text: &str) -> bool {
    let Ok(doc) = text.parse::<toml_edit::DocumentMut>() else {
        return false;
    };
    doc.get("mcp_servers")
        .and_then(|s| s.as_table_like())
        .is_some_and(|t| t.contains_key(NAME))
}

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
pub(crate) fn server_url(file: &str, text: &str) -> Option<String> {
    if file.ends_with(".toml") {
        toml_server_url(text)
    } else if file.ends_with(".json") {
        serde_json::from_str::<serde_json::Value>(text.trim_start_matches('\u{feff}')).ok()?
            ["mcpServers"][NAME][url_key(file)]
        .as_str()
        .map(String::from)
    } else {
        let e = yaml_entry(text)?;
        let (start, stop) = e.found?;
        let lines: Vec<&str> = text.lines().collect();
        lines[start + 1..stop].iter().find_map(|l| {
            l.trim()
                .strip_prefix("url:")
                .map(|v| unquote(v.trim()).to_owned())
        })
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

/// Our entry out of the YAML config, leaving the rest — and the `mcp_servers:` line itself if
/// nothing is left under it.
fn remove_yaml_server(text: &str) -> String {
    let Some(e) = yaml_entry(text) else {
        return text.to_string();
    };
    let Some((start, stop)) = e.found else {
        return text.to_string();
    };
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    out.splice(start..stop, []);
    // Anything non-blank is left under `mcp_servers:`? Then its line stays.
    let end = out[e.servers + 1..]
        .iter()
        .position(|l| !blank(l) && indent_of(l) == 0)
        .map_or(out.len(), |i| e.servers + 1 + i);
    if !out[e.servers + 1..end].iter().any(|l| !blank(l)) {
        out.remove(e.servers);
    }
    let mut s = out.join("\n");
    if !s.is_empty() && !s.ends_with('\n') {
        s.push('\n');
    }
    s
}

/// Takes Writan's server out of Claude Code the way it went in. Returns whether it was there.
fn claude_remove() -> Result<bool, String> {
    let had = std::fs::read_to_string(home()?.join(".claude.json"))
        .ok()
        .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
        .is_some_and(|v| v["mcpServers"].get(NAME).is_some());
    if !had {
        return Ok(false);
    }
    run_claude(
        &["mcp", "remove", "--scope", "user", NAME],
        &format!("claude mcp remove --scope user {NAME}"),
    )?;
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

/// Where `mcp_servers:` and Writan's entry under it are in a YAML file.
struct YamlEntry {
    /// The line with `mcp_servers:`.
    servers: usize,
    /// How far its entries are indented.
    indent: usize,
    /// Writan's entry: its first line and the line after its last.
    found: Option<(usize, usize)>,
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
    let found = (servers + 1..end)
        .find(|&i| indent_of(lines[i]) == indent && lines[i].trim() == format!("{NAME}:"))
        .map(|start| {
            let stop = (start + 1..end)
                .find(|&i| !blank(lines[i]) && indent_of(lines[i]) <= indent)
                .unwrap_or(end);
            (start, stop)
        });
    Some(YamlEntry {
        servers,
        indent,
        found,
    })
}

/// Hermes Agent's YAML config with `mcp_servers.writan.url`. Only Writan's entry changes.
fn set_yaml_server(text: &str, url: &str) -> Result<String, String> {
    let lines: Vec<&str> = text.lines().collect();
    let Some(e) = yaml_entry(text) else {
        let sep = if text.is_empty() || text.ends_with('\n') {
            ""
        } else {
            "\n"
        };
        return Ok(format!(
            "{text}{sep}mcp_servers:\n  {NAME}:\n    url: \"{url}\"\n"
        ));
    };
    let rest = lines[e.servers]
        .trim_end()
        .trim_start_matches("mcp_servers:")
        .trim();
    if !rest.is_empty() && !rest.starts_with('#') && rest != "{}" {
        return Err("Hermes's mcp_servers is written on one line, so Writan left config.yaml alone. Add it there yourself.".into());
    }
    let pad = " ".repeat(e.indent);
    let entry = [format!("{pad}{NAME}:"), format!("{pad}{pad}url: \"{url}\"")];
    let mut out: Vec<String> = lines.iter().map(|l| l.to_string()).collect();
    match e.found {
        Some((start, stop)) => {
            out.splice(start..stop, entry);
        }
        None => {
            out[e.servers] = "mcp_servers:".into();
            out.splice(e.servers + 1..e.servers + 1, entry);
        }
    }
    let mut s = out.join("\n");
    s.push('\n');
    Ok(s)
}

#[cfg(test)]
mod tests {
    use super::*;

    const URL: &str = "http://127.0.0.1:47815/mcp?agent=codex";
    const AG: &str = ".gemini/config/mcp_config.json";
    const PI: &str = ".pi/agent/mcp.json";

    #[test]
    fn sync_rewrites_an_address_that_had_a_token() {
        let home = tempfile::tempdir().unwrap();
        let codex = home.path().join(".codex/config.toml");
        std::fs::create_dir_all(codex.parent().unwrap()).unwrap();
        let old = "model = \"x\"\n\n[mcp_servers.writan]\nurl = \"http://127.0.0.1:47815/mcp/an-old-token\"\n";
        std::fs::write(&codex, old).unwrap();
        let want = "http://127.0.0.1:47815/mcp";
        assert_eq!(sync(home.path(), want), ["codex:mcp"]);
        let text = std::fs::read_to_string(&codex).unwrap();
        assert_eq!(server_url("config.toml", &text).as_deref(), Some(want));
        assert!(text.starts_with("model = \"x\"\n"), "{text}");
        assert!(sync(home.path(), want).is_empty());
    }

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
    fn removing_takes_out_only_the_server() {
        let home = tempfile::tempdir().unwrap();
        let home = home.path();
        write(
            &home.join(".codex/config.toml"),
            &set_toml_server("model = \"x\"\n", URL),
        )
        .unwrap();
        assert_eq!(remove(home, "codex").unwrap(), "Removed its MCP server.");
        assert_eq!(
            std::fs::read_to_string(home.join(".codex/config.toml")).unwrap(),
            "model = \"x\"\n"
        );
        assert_eq!(remove(home, "codex").unwrap(), "Nothing was set up.");
    }

    #[test]
    fn only_writans_old_skill_is_removed() {
        let skills = tempfile::tempdir().unwrap();
        let skills = skills.path();
        let skill = skills.join("writan/SKILL.md");
        // Both descriptions Writan's skill had, one with Windows line ends.
        let old = format!("{OLD_SKILL_START} live, through Writan's MCP server. Use when...\n---\n\n# Working in Writan\n");
        let older = old.replace('\n', "\r\n");
        for text in [&old, &older] {
            write(&skill, text).unwrap();
            assert!(remove_old_skill(skills));
            assert!(!skills.join("writan").exists());
        }
        // Nothing there.
        assert!(!remove_old_skill(skills));
        // Someone else's skill named writan stays.
        write(
            &skill,
            "---\nname: writan\ndescription: My own notes on writing.\n---\n",
        )
        .unwrap();
        assert!(!remove_old_skill(skills));
        assert!(skill.is_file());
        // Writan's, with a file someone added beside it, stays.
        write(&skill, &old).unwrap();
        write(&skills.join("writan/notes.md"), "mine").unwrap();
        assert!(!remove_old_skill(skills));
        assert!(skill.is_file());
        // A skill folder that links elsewhere stays.
        #[cfg(unix)]
        {
            let elsewhere = tempfile::tempdir().unwrap();
            write(&elsewhere.path().join("SKILL.md"), &old).unwrap();
            std::fs::remove_dir_all(skills.join("writan")).unwrap();
            std::os::unix::fs::symlink(elsewhere.path(), skills.join("writan")).unwrap();
            assert!(!remove_old_skill(skills));
            assert!(elsewhere.path().join("SKILL.md").is_file());
        }
    }

    #[test]
    fn the_shipped_skills_all_start_the_same() {
        // The two descriptions Writan's skill had, from git history.
        for description in [
            "Edit Word documents, PowerPoint presentations and Excel workbooks together with people in Writan, live, through Writan's MCP server. Use when someone asks you to work in a document they have open or shared in Writan.",
            "Edit Word documents, PowerPoint presentations and Excel workbooks together with people in Writan, live, through Writan's MCP server, and restyle Writan itself. Use when someone asks you to work in a document they have open or shared in Writan, or to change how Writan looks.",
        ] {
            assert!(format!("---\nname: writan\ndescription: {description}\n---\n").starts_with(OLD_SKILL_START));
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
        let removed = remove_yaml_server(&added);
        assert_eq!(
            removed,
            "model: x\nmcp_servers:\n    other:\n        url: \"a\"\n# end\ntools: []\n"
        );
        assert!(!has_server("c.yaml", &removed));
        // The only entry: the mcp_servers line goes too.
        let removed = remove_yaml_server(&set_yaml_server("model: x\n", URL).unwrap());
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
}
