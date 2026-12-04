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

use serde::Serialize;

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

#[derive(Serialize)]
pub struct Installed {
    pub mcp: bool,
    pub skill: bool,
    /// The agent has run on this computer: its own folder is in the home folder.
    pub present: bool,
}

/// Whether Writan's MCP server and skill are set up in `agent`, and whether the agent is there.
#[tauri::command]
pub fn agents_installed(agent: String) -> Result<Installed, String> {
    let s = spec(&agent)?;
    let home = home()?;
    let skill = home.join(s.skills).join(NAME).join("SKILL.md").is_file();
    let present = home.join(s.own_folder).is_dir();
    Ok(Installed {
        mcp: has_mcp(&home, s.config),
        skill,
        present,
    })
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

/// Adds Writan's MCP server at `url` to `agent`, replacing an older one. Returns what it did.
#[tauri::command]
pub fn agents_install_mcp(agent: String, url: String) -> Result<String, String> {
    if !valid_mcp_url(&url) {
        return Err("That isn't a Writan MCP address.".into());
    }
    let s = spec(&agent)?;
    let Some(file) = s.config else {
        return claude_add(&url);
    };
    let path = home()?.join(file);
    let before = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(format!("Couldn't read {}: {e}", path.display())),
    };
    let after = if file.ends_with(".toml") {
        set_toml_server(&before, &url)
    } else if file.ends_with(".json") {
        set_json_server(file, &before, &url)?
    } else {
        set_yaml_server(&before, &url)?
    };
    write(&path, &after)?;
    Ok(format!("Added to {}.", tilde(file)))
}

/// Puts Writan's skill (`SKILL.md`, from the page) where `agent` finds skills.
#[tauri::command]
pub fn agents_install_skill(agent: String, skill: String) -> Result<String, String> {
    let s = spec(&agent)?;
    let dir = home()?.join(s.skills).join(NAME);
    write(&dir.join("SKILL.md"), &skill)?;
    Ok(format!(
        "Added to {}.",
        tilde(&format!("{}/{NAME}", s.skills))
    ))
}

/// Takes Writan's MCP server and skill back out of `agent`. Everything else stays.
#[tauri::command]
pub fn agents_remove(agent: String) -> Result<String, String> {
    remove(&home()?, &agent)
}

fn remove(home: &Path, agent: &str) -> Result<String, String> {
    let s = spec(agent)?;
    let mut gone: Vec<&str> = Vec::new();
    let dir = home.join(s.skills).join(NAME);
    // Another agent that reads skills from the same folder and still has Writan keeps the skill.
    let sharing = SPECS
        .iter()
        .find(|other| other.id != agent && other.skills == s.skills && has_mcp(home, other.config));
    let mut kept = None;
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
    if mcp {
        gone.insert(0, "MCP server");
    }
    let done = match gone.len() {
        0 if kept.is_none() => "Nothing was set up.".into(),
        0 => String::new(),
        _ => format!("Removed its {}.", gone.join(" and ")),
    };
    Ok(match kept {
        Some(other) => format!("{done} Kept the skill, which {other} uses too.")
            .trim_start()
            .to_owned(),
        None => done,
    })
}

/// A new version's MCP address or skill isn't what an agent has: bring the ones that have it up
/// to date. Runs at startup, so after the app updates, every agent set up before follows.
#[tauri::command]
pub fn agents_sync(url: String, skill: String) -> Result<Vec<String>, String> {
    if !valid_mcp_url(&url) {
        return Err("That isn't a Writan MCP address.".into());
    }
    let home = home()?;
    let mut updated = Vec::new();
    for s in SPECS {
        let want = format!("{url}?agent={}", s.id);
        let stale = match s.config {
            Some(file) => std::fs::read_to_string(home.join(file))
                .ok()
                .is_some_and(|t| server_url(file, &t).is_some_and(|u| u != want)),
            None => std::fs::read_to_string(home.join(".claude.json"))
                .ok()
                .and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok())
                .and_then(|v| v["mcpServers"][NAME]["url"].as_str().map(String::from))
                .is_some_and(|u| u != want),
        };
        if stale && agents_install_mcp(s.id.into(), want).is_ok() {
            updated.push(format!("{}:mcp", s.id));
        }
        let file = home.join(s.skills).join(NAME).join("SKILL.md");
        if file.is_file()
            && std::fs::read_to_string(&file).is_ok_and(|t| t != skill)
            && write(&file, &skill).is_ok()
        {
            updated.push(format!("{}:skill", s.id));
        }
    }
    Ok(updated)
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

/// A TOML key without its one pair of quotes, if it has them.
fn unquote(key: &str) -> &str {
    for q in ['"', '\''] {
        if let Some(inner) = key.strip_prefix(q).and_then(|k| k.strip_suffix(q)) {
            return inner;
        }
    }
    key
}

/// Strips a trailing `# ...` comment outside single/double quotes.
fn strip_toml_comment(line: &str) -> &str {
    let mut in_quote: Option<u8> = None;
    let mut escape = false;
    for (i, b) in line.bytes().enumerate() {
        if let Some(q) = in_quote {
            if escape {
                escape = false;
            } else if q == b'"' && b == b'\\' {
                escape = true;
            } else if b == q {
                in_quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            in_quote = Some(b);
        } else if b == b'#' {
            return &line[..i];
        }
    }
    line
}

/// Splits a TOML dotted key (`a."b.c".d`) into unquoted segments, respecting quotes.
fn split_toml_key(key: &str) -> Vec<&str> {
    let mut parts = Vec::new();
    let mut start = 0;
    let mut in_quote: Option<u8> = None;
    let mut escape = false;
    for (i, b) in key.bytes().enumerate() {
        if let Some(q) = in_quote {
            if escape {
                escape = false;
            } else if q == b'"' && b == b'\\' {
                escape = true;
            } else if b == q {
                in_quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            in_quote = Some(b);
        } else if b == b'.' {
            parts.push(unquote(key[start..i].trim()));
            start = i + 1;
        }
    }
    parts.push(unquote(key[start..].trim()));
    parts
}

/// Parses a TOML table header (`[a.b]` or `[[a.b]]`) into its unquoted key segments.
fn toml_table_parts(line: &str) -> Option<Vec<&str>> {
    let code = strip_toml_comment(line).trim();
    let inner = code.strip_prefix('[')?.strip_suffix(']')?;
    let inner = inner
        .strip_prefix('[')
        .and_then(|s| s.strip_suffix(']'))
        .unwrap_or(inner);
    Some(split_toml_key(inner))
}

fn is_our_path(parts: &[&str]) -> bool {
    parts.len() >= 2 && parts[0] == "mcp_servers" && parts[1] == NAME
}

/// Whether a TOML line opens Writan's table (`[mcp_servers.writan]`) or any subtable under it
/// (`[mcp_servers.writan.env]`), with or without a comment after it. The app goes by
/// `has_toml_server`, which also sees inline and dotted entries; the tests check with this.
#[cfg(test)]
pub(crate) fn is_our_table(line: &str) -> bool {
    toml_table_parts(line).is_some_and(|parts| is_our_path(&parts))
}

pub(crate) fn is_exact_our_table(line: &str) -> bool {
    toml_table_parts(line).is_some_and(|parts| parts == ["mcp_servers", NAME])
}

/// Splits a non-header TOML assignment line into its full key path (table + LHS) and RHS value.
fn toml_assignment<'a>(
    current_table: &[&'a str],
    line: &'a str,
) -> Option<(Vec<&'a str>, &'a str)> {
    let code = strip_toml_comment(line).trim();
    if code.is_empty() || code.starts_with('[') {
        return None;
    }
    let (lhs, rhs) = code.split_once('=')?;
    let mut full = current_table.to_vec();
    full.extend(split_toml_key(lhs.trim()));
    Some((full, rhs.trim()))
}

fn brace_delta(line: &str) -> i32 {
    let code = strip_toml_comment(line);
    let mut in_quote: Option<u8> = None;
    let mut escape = false;
    let mut delta = 0i32;
    for b in code.bytes() {
        if let Some(q) = in_quote {
            if escape {
                escape = false;
            } else if q == b'"' && b == b'\\' {
                escape = true;
            } else if b == q {
                in_quote = None;
            }
        } else if b == b'"' || b == b'\'' {
            in_quote = Some(b);
        } else if b == b'{' {
            delta += 1;
        } else if b == b'}' {
            delta -= 1;
        }
    }
    delta
}

/// Extracts `url = "..."` from a TOML inline table `{ ... }`.
fn inline_table_url(rhs: &str) -> Option<String> {
    let inner = rhs.strip_prefix('{')?.strip_suffix('}')?;
    for entry in inner.split(',') {
        let Some((k, v)) = entry.split_once('=') else {
            continue;
        };
        if unquote(k.trim()) == "url" {
            return Some(unquote(v.trim()).to_owned());
        }
    }
    None
}

pub(crate) fn has_toml_server(text: &str) -> bool {
    let mut current_table: Vec<&str> = Vec::new();
    for line in text.lines() {
        if let Some(parts) = toml_table_parts(line) {
            if is_our_path(&parts) {
                return true;
            }
            current_table = parts;
        } else if toml_assignment(&current_table, line).is_some_and(|(full, _)| is_our_path(&full))
        {
            return true;
        }
    }
    false
}

fn toml_server_url(text: &str) -> Option<String> {
    let mut current_table: Vec<&str> = Vec::new();
    for line in text.lines() {
        if let Some(parts) = toml_table_parts(line) {
            current_table = parts;
        } else if let Some((full, rhs)) = toml_assignment(&current_table, line) {
            if full == ["mcp_servers", NAME, "url"] {
                return Some(unquote(rhs).to_owned());
            }
            if full == ["mcp_servers", NAME] {
                if let Some(url) = inline_table_url(rhs) {
                    return Some(url);
                }
            }
        }
    }
    None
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

/// Our TOML table, subtables, and any inline `writan` entry out of a config, leaving the rest —
/// and a blank line where our table sat, so tables that were apart stay apart.
pub(crate) fn remove_toml_server(text: &str) -> String {
    if !has_toml_server(text) {
        return text.to_string();
    }
    let lines: Vec<&str> = text.lines().collect();
    let mut out: Vec<&str> = Vec::with_capacity(lines.len());
    let mut current_table: Vec<&str> = Vec::new();
    let mut skipping_table = false;
    let mut inline_depth = 0i32;

    for line in &lines {
        if inline_depth > 0 {
            inline_depth += brace_delta(line);
            continue;
        }
        if let Some(parts) = toml_table_parts(line) {
            skipping_table = is_our_path(&parts);
            current_table = parts;
            if !skipping_table {
                out.push(line);
            }
            continue;
        }
        if skipping_table {
            continue;
        }
        if let Some((full, rhs)) = toml_assignment(&current_table, line) {
            if is_our_path(&full) {
                inline_depth = brace_delta(rhs).max(0);
                continue;
            }
        }
        out.push(line);
    }

    // One blank line separates what came before from what follows; at the end, it goes too.
    if skipping_table && out.last().is_some_and(|l| l.trim().is_empty()) {
        out.pop();
    }
    let mut s = out.join("\n");
    if !s.is_empty() && !s.ends_with('\n') {
        s.push('\n');
    }
    s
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
    let remove = format!("claude mcp remove --scope user {NAME}");
    run_claude_cmd(&remove, &remove, &remove)?;
    Ok(true)
}

/// A TOML config (Codex, Grok Build) with `[mcp_servers.writan]` holding just `url`. Everything
/// outside Writan's entries (including any subtables or inline `writan` definitions) stays as it was.
pub(crate) fn set_toml_server(text: &str, url: &str) -> String {
    let header = format!("[mcp_servers.{NAME}]");
    let entry = format!("{header}\nurl = \"{url}\"\n");
    let lines: Vec<&str> = text.lines().collect();
    if !lines.iter().any(|l| is_exact_our_table(l)) {
        let cleaned = remove_toml_server(text);
        let sep = if cleaned.is_empty() || cleaned.ends_with("\n\n") {
            ""
        } else if cleaned.ends_with('\n') {
            "\n"
        } else {
            "\n\n"
        };
        return format!("{cleaned}{sep}{entry}");
    }
    let mut out: Vec<String> = Vec::with_capacity(lines.len() + 2);
    let mut current_table: Vec<&str> = Vec::new();
    let mut skipping_table = false;
    let mut inserted = false;
    let mut need_gap_after_insert = false;
    let mut inline_depth = 0i32;

    for line in &lines {
        if inline_depth > 0 {
            inline_depth += brace_delta(line);
            continue;
        }
        if let Some(parts) = toml_table_parts(line) {
            if is_our_path(&parts) {
                if !inserted && parts == ["mcp_servers", NAME] {
                    out.push(header.clone());
                    out.push(format!("url = \"{url}\""));
                    inserted = true;
                    need_gap_after_insert = true;
                }
                skipping_table = true;
                current_table = parts;
                continue;
            }
            if need_gap_after_insert {
                out.push(String::new());
                need_gap_after_insert = false;
            }
            skipping_table = false;
            current_table = parts;
            out.push((*line).to_string());
            continue;
        }
        if skipping_table {
            continue;
        }
        if let Some((full, rhs)) = toml_assignment(&current_table, line) {
            if is_our_path(&full) {
                inline_depth = brace_delta(rhs).max(0);
                continue;
            }
        }
        out.push((*line).to_string());
    }
    let mut s = out.join("\n");
    s.push('\n');
    s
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
