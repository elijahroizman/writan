//! Opening files on other computers, as if they were on this one: a server over SSH (`ssh.rs`), or
//! a computer added with a code.
//!
//! A computer with files to share shows a code, and the one that enters it may open the folders the
//! first one chose (`pair.rs`). It goes one way: entering a code lets nobody into this computer.
//! The server process (`collab/background.rs`) answers over `iroh` (`host.rs`): QUIC, direct when
//! it can be and through n0's relays when it can't, encrypted either way. iroh checks that each
//! side holds the key its id names, so a computer lets in only the ids it paired with, and only to
//! paths inside the folders it shares.
//!
//! The app reaches another computer's files through the same commands it reads and writes this
//! computer's with (`files.rs`): a path `remote:<id>:<path there>` goes to that computer
//! (`client.rs`). So a tab, the folder sidebar and autosave work on those files unchanged, and the
//! other computer writes each save to its own disk.
//!
//! Agents on a computer that shares files use its MCP server as usual. While its own Writan isn't
//! open, the server passes their calls to a Writan that has its files open (`client.rs` opens that
//! bridge), which runs them on the open documents from that computer only.

pub mod askpass;
pub mod client;
pub mod delta;
pub mod host;
pub mod keys;
pub mod pair;
pub mod proto;
pub mod servers;
pub mod ssh;
#[cfg(all(test, target_os = "linux"))]
mod ssh_tests;

use std::io::Write;
use std::path::{Path, PathBuf};

use iroh::{EndpointAddr, EndpointId, SecretKey};
use serde::{Deserialize, Serialize};

use crate::collab::background::data_dir;

/// What a path on another computer starts with: `remote:<id>:<path>`.
pub const PREFIX: &str = "remote:";

/// How many characters of a computer's id its paths carry.
const SHORT: usize = 10;

/// A computer this one has paired with.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Machine {
    pub name: String,
    /// The id its server answers on, which this computer dials.
    pub host: EndpointId,
    /// The id it dials other computers with, which this computer's server lets in.
    pub client: EndpointId,
    /// Where it was when it paired. iroh finds it by its id when this is out of date.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub addr: Option<EndpointAddr>,
    /// This computer opens its files.
    #[serde(default = "both_ways")]
    pub opens: bool,
    /// It opens this computer's files.
    #[serde(default = "both_ways")]
    pub let_in: bool,
    /// From before a pairing went one way: it goes both ways, until the computer is added again.
    #[serde(default = "both_ways")]
    pub old: bool,
}

fn both_ways() -> bool {
    true
}

impl Machine {
    /// The id in its paths.
    pub fn id(&self) -> String {
        short(&self.host)
    }
}

pub fn short(id: &EndpointId) -> String {
    id.to_string().chars().take(SHORT).collect()
}

/// `remote.json`: this computer's ids, what it shares and the computers it paired with.
#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Config {
    /// This computer's name, as other computers list it.
    #[serde(default)]
    pub name: String,
    /// The secret behind the id its server answers on.
    #[serde(default)]
    host_key: String,
    /// The secret behind the id the app dials with. A second key, since iroh can't have the server
    /// and the app online with one id at once.
    #[serde(default)]
    client_key: String,
    /// Share the whole home folder rather than only `folders`. Nobody's does unless they chose it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    all_folders: Option<bool>,
    /// Someone set `all_folders`. Before it was a choice, everyone's was on.
    #[serde(default)]
    chose_folders: bool,
    /// The folders it shares when it doesn't share them all.
    #[serde(default)]
    pub folders: Vec<String>,
    #[serde(default)]
    pub machines: Vec<Machine>,
}

fn new_key() -> String {
    let mut bytes = [0u8; 32];
    getrandom::fill(&mut bytes).expect("random bytes");
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn key_from(hex: &str) -> Option<SecretKey> {
    if hex.len() != 64 {
        return None;
    }
    let mut bytes = [0u8; 32];
    for (i, b) in bytes.iter_mut().enumerate() {
        *b = u8::from_str_radix(&hex[i * 2..i * 2 + 2], 16).ok()?;
    }
    Some(SecretKey::from_bytes(&bytes))
}

/// This computer's name for others: what the system calls it.
fn computer_name() -> String {
    #[cfg(windows)]
    if let Some(name) = std::env::var_os("COMPUTERNAME") {
        return name.to_string_lossy().into_owned();
    }
    #[cfg(target_os = "macos")]
    if let Ok(out) = std::process::Command::new("/usr/sbin/scutil")
        .args(["--get", "ComputerName"])
        .output()
    {
        let name = String::from_utf8_lossy(&out.stdout).trim().to_owned();
        if out.status.success() && !name.is_empty() {
            return name;
        }
    }
    if let Ok(name) = std::fs::read_to_string("/etc/hostname") {
        let name = name.trim();
        if !name.is_empty() {
            return name.to_owned();
        }
    }
    std::process::Command::new("hostname")
        .output()
        .ok()
        .map(|o| String::from_utf8_lossy(&o.stdout).trim().to_owned())
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| "Writan".into())
}

impl Config {
    fn file() -> Option<PathBuf> {
        Some(data_dir()?.join("remote.json"))
    }

    /// The config, with a name and keys made the first time.
    pub fn load() -> Config {
        let mut config: Config = Config::file()
            .and_then(|f| std::fs::read(f).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default();
        let mut changed = false;
        if config.name.trim().is_empty() {
            config.name = computer_name();
            changed = true;
        }
        if key_from(&config.host_key).is_none() {
            config.host_key = new_key();
            changed = true;
        }
        if key_from(&config.client_key).is_none() {
            config.client_key = new_key();
            changed = true;
        }
        changed |= config.settle_sharing();
        if changed {
            let _ = config.save();
        }
        config
    }

    /// Shares everything only when someone chose that. It used to be the default, so with nobody let
    /// in yet it's off until they do. Whether that changed anything.
    fn settle_sharing(&mut self) -> bool {
        let chose = self.chose_folders || self.machines.iter().any(|m| m.let_in);
        let all = self.all_folders() && chose;
        let changed = self.all_folders != Some(all);
        self.all_folders = Some(all);
        changed
    }

    /// Writes it whole. A new temporary file is readable only by its owner, and so is the config,
    /// which holds this computer's keys.
    pub fn save(&self) -> Result<(), String> {
        let dir = data_dir().ok_or("Couldn't find Writan's data folder.")?;
        std::fs::create_dir_all(&dir)
            .map_err(|e| format!("Couldn't make {}: {e}", dir.display()))?;
        let text = serde_json::to_string_pretty(self).map_err(|e| e.to_string())?;
        let mut tmp = tempfile::NamedTempFile::new_in(&dir)
            .map_err(|e| format!("Couldn't write in {}: {e}", dir.display()))?;
        tmp.write_all(text.as_bytes())
            .map_err(|e| format!("Couldn't save the computers' settings: {e}"))?;
        tmp.persist(dir.join("remote.json"))
            .map_err(|e| format!("Couldn't save the computers' settings: {e}"))?;
        Ok(())
    }

    pub fn host_key(&self) -> SecretKey {
        key_from(&self.host_key).expect("loaded with a key")
    }

    pub fn client_key(&self) -> SecretKey {
        key_from(&self.client_key).expect("loaded with a key")
    }

    /// Whether it shares all folders.
    pub fn all_folders(&self) -> bool {
        self.all_folders.unwrap_or(false)
    }

    /// Shares all folders, or only `folders`.
    pub fn share_all(&mut self, all: bool) {
        self.all_folders = Some(all);
        self.chose_folders = true;
    }

    /// The folders paired computers can open: the home folder when it shares them all.
    pub fn shared(&self) -> Vec<String> {
        if !self.all_folders() {
            return self.folders.clone();
        }
        crate::agents::home()
            .map(|home| vec![crate::cli::plain_path(&home.to_string_lossy())])
            .unwrap_or_default()
    }

    /// What sharing all folders leaves out. `None` when it shares chosen folders.
    pub fn private(&self) -> Option<Private> {
        if !self.all_folders() {
            return None;
        }
        let home = std::fs::canonicalize(crate::agents::home().ok()?).ok()?;
        // Where the settings folders really are, in case one is a link.
        let settings = [home.join("Library"), home.join("AppData")]
            .into_iter()
            .chain(data_dir())
            .filter_map(|d| std::fs::canonicalize(d).ok())
            .map(|d| plain(&d))
            .collect();
        Some(Private {
            home: plain(&home),
            settings,
        })
    }

    /// `path` with its links resolved, if paired computers may open it.
    pub fn serves(&self, path: &str) -> Option<PathBuf> {
        let full = inside(&self.shared(), path)?;
        match self.private() {
            Some(private) if private.covers(&full) => None,
            _ => Some(full),
        }
    }

    /// Whether this computer's server has anything to serve.
    pub fn sharing(&self) -> bool {
        !self.shared().is_empty() && self.machines.iter().any(|m| m.let_in)
    }

    /// Whether `id` may reach this computer's server.
    pub fn allows(&self, id: &EndpointId) -> bool {
        self.machines
            .iter()
            .any(|m| m.let_in && (&m.client == id || &m.host == id))
    }

    /// The paired computer whose paths start with `short`.
    pub fn machine(&self, short: &str) -> Option<&Machine> {
        self.machines.iter().find(|m| m.opens && m.id() == short)
    }

    /// Adds `machine`, or replaces the one with the same server id, keeping what goes the other way.
    pub fn remember(&mut self, mut machine: Machine) {
        if let Some(old) = self.machines.iter().find(|m| m.host == machine.host) {
            // One added each way keeps the other way. An old one becomes the way it was added now.
            machine.opens |= old.opens && !old.old;
            machine.let_in |= old.let_in && !old.old;
        }
        self.machines.retain(|m| m.host != machine.host);
        self.machines.push(machine);
    }

    /// Adds folders to share, each once, by its full path. Only these are shared after it.
    pub fn share(&mut self, folders: &[PathBuf]) -> Result<(), String> {
        for folder in folders {
            let full =
                std::fs::canonicalize(folder).map_err(|e| format!("{}: {e}", folder.display()))?;
            if !full.is_dir() {
                return Err(format!("{} isn't a folder.", folder.display()));
            }
            let full = crate::cli::plain_path(&full.to_string_lossy());
            if !self.folders.contains(&full) {
                self.folders.push(full);
            }
        }
        if !folders.is_empty() {
            self.share_all(false);
        }
        Ok(())
    }
}

/// `remote:<id>:<path>` split into the computer's id and the path there.
pub fn split(path: &str) -> Option<(&str, &str)> {
    let rest = path.strip_prefix(PREFIX)?;
    let (id, path) = rest.split_once(':')?;
    (!id.is_empty() && !path.is_empty()).then_some((id, path))
}

pub fn join(id: &str, path: &str) -> String {
    format!("{PREFIX}{id}:{path}")
}

/// `path` with its symlinks resolved, if it's inside one of `folders`. A file that doesn't exist yet
/// counts by the folder it would go in. `..` can't climb out, and neither can a link.
pub fn inside(folders: &[String], path: &str) -> Option<PathBuf> {
    let path = Path::new(path);
    if !path.is_absolute() {
        return None;
    }
    let full = match std::fs::canonicalize(path) {
        Ok(full) => full,
        Err(_) => {
            let name = path.file_name()?;
            if name == ".." {
                return None;
            }
            std::fs::canonicalize(path.parent()?).ok()?.join(name)
        }
    };
    folders
        .iter()
        .filter_map(|f| std::fs::canonicalize(f).ok())
        .any(|root| full.starts_with(&root))
        .then_some(full)
}

/// A path without Windows' `\\?\` prefix, as listings give them.
fn plain(path: &Path) -> PathBuf {
    PathBuf::from(crate::cli::plain_path(&path.to_string_lossy()))
}

/// What sharing all folders leaves out of the home folder: hidden files and folders, like
/// `~/.ssh`, and the folders apps keep their settings in, which hold this computer's keys.
pub struct Private {
    home: PathBuf,
    /// `~/Library`, `~/AppData` and Writan's data folder, with their links resolved.
    settings: Vec<PathBuf>,
}

impl Private {
    /// Whether it leaves out `path`, a path with its links resolved.
    pub fn covers(&self, path: &Path) -> bool {
        let path = plain(path);
        let Ok(rest) = path.strip_prefix(&self.home) else {
            return true;
        };
        let hidden = rest
            .components()
            .any(|c| c.as_os_str().to_string_lossy().starts_with('.'));
        let settings = ["Library", "AppData"].iter().any(|d| rest.starts_with(d))
            || self.settings.iter().any(|d| path.starts_with(d));
        hidden || settings
    }
}

// ── The app's commands

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Status {
    name: String,
    /// It shares the home folder, and not only `folders`.
    all_folders: bool,
    folders: Vec<String>,
    /// The computers this one opens files on.
    machines: Vec<MachineInfo>,
    /// The computers that open this one's.
    let_in: Vec<MachineInfo>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct MachineInfo {
    pub id: String,
    pub name: String,
    /// `ssh` for a server, `paired` for a computer added with a code.
    pub kind: &'static str,
    /// Added before pairings went one way: each opens the other's files.
    pub both_ways: bool,
}

impl From<&servers::Server> for MachineInfo {
    fn from(s: &servers::Server) -> Self {
        MachineInfo {
            id: s.id(),
            name: s.name(),
            kind: "ssh",
            both_ways: false,
        }
    }
}

impl From<&Machine> for MachineInfo {
    fn from(m: &Machine) -> Self {
        MachineInfo {
            id: m.id(),
            name: m.name.clone(),
            kind: "paired",
            both_ways: m.old,
        }
    }
}

fn status_of(config: &Config) -> Status {
    Status {
        name: config.name.clone(),
        all_folders: config.all_folders(),
        folders: config.folders.clone(),
        machines: servers::list()
            .iter()
            .map(MachineInfo::from)
            .chain(
                config
                    .machines
                    .iter()
                    .filter(|m| m.opens)
                    .map(MachineInfo::from),
            )
            .collect(),
        let_in: config
            .machines
            .iter()
            .filter(|m| m.let_in)
            .map(MachineInfo::from)
            .collect(),
    }
}

/// Starts or stops this computer's server to match what it shares.
async fn apply(config: &Config) -> Result<(), String> {
    let sharing = config.sharing();
    tauri::async_runtime::spawn_blocking(move || crate::collab::background::set_sharing(sharing))
        .await
        .map_err(|e| e.to_string())?
}

#[tauri::command]
pub async fn remote_status() -> Status {
    status_of(&Config::load())
}

#[tauri::command]
pub async fn remote_set_folders(folders: Vec<String>) -> Result<Status, String> {
    let mut config = Config::load();
    config.folders.clear();
    let paths: Vec<PathBuf> = folders.iter().map(PathBuf::from).collect();
    config.share(&paths)?;
    config.save()?;
    apply(&config).await?;
    Ok(status_of(&config))
}

/// Shares all folders, or only the chosen ones.
#[tauri::command]
pub async fn remote_share_all(all: bool) -> Result<Status, String> {
    let mut config = Config::load();
    config.share_all(all);
    config.save()?;
    apply(&config).await?;
    Ok(status_of(&config))
}

#[tauri::command]
pub async fn remote_set_name(name: String) -> Result<Status, String> {
    let name = name.trim();
    if name.is_empty() {
        return Err("Give this computer a name.".into());
    }
    let mut config = Config::load();
    config.name = name.chars().take(64).collect();
    config.save()?;
    Ok(status_of(&config))
}

#[tauri::command]
pub async fn remote_forget(id: String) -> Result<Status, String> {
    if servers::is_server(&id) {
        servers::remove(&id)?;
        client::forget(&id);
        return Ok(status_of(&Config::load()));
    }
    let mut config = Config::load();
    config.machines.retain(|m| m.id() != id);
    config.save()?;
    client::forget(&id);
    apply(&config).await?;
    Ok(status_of(&config))
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SharedFolder {
    name: String,
    path: String,
}

/// The folders a paired computer shares, as paths this app opens.
#[tauri::command]
pub async fn remote_folders(id: String) -> Result<Vec<SharedFolder>, String> {
    let hello = client::run(client::hello(id.clone())).await?;
    Ok(hello
        .folders
        .into_iter()
        .map(|path| SharedFolder {
            name: Path::new(&path)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| path.clone()),
            path: join(&id, &path),
        })
        .collect())
}

/// The documents under a folder on another computer that a person may want to read, up to `limit`.
#[tauri::command]
pub async fn remote_documents(
    root: String,
    extensions: Vec<String>,
    limit: usize,
) -> Result<Vec<writan_server::files::Document>, String> {
    let (id, there) = split(&root).ok_or("That folder isn't on another computer.")?;
    client::run(client::documents(
        id.into(),
        there.into(),
        extensions,
        limit,
    ))
    .await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_split_at_the_id() {
        assert_eq!(
            split("remote:ab12cd34ef:/home/e/a.md"),
            Some(("ab12cd34ef", "/home/e/a.md"))
        );
        assert_eq!(
            split(r"remote:ab12cd34ef:C:\Users\e\a.docx"),
            Some(("ab12cd34ef", r"C:\Users\e\a.docx"))
        );
        assert_eq!(split("/home/e/remote:x:y"), None);
        assert_eq!(split("remote::/a"), None);
        assert_eq!(join("ab", "/x"), "remote:ab:/x");
    }

    #[test]
    fn only_paths_inside_a_shared_folder_are_served() {
        let dir = tempfile::tempdir().unwrap();
        let shared = dir.path().join("shared");
        let other = dir.path().join("other");
        std::fs::create_dir_all(shared.join("sub")).unwrap();
        std::fs::create_dir_all(&other).unwrap();
        std::fs::write(shared.join("sub/a.md"), "a").unwrap();
        std::fs::write(other.join("secret.md"), "s").unwrap();
        let folders = vec![shared.to_string_lossy().into_owned()];
        let s = |p: PathBuf| p.to_string_lossy().into_owned();
        assert!(inside(&folders, &s(shared.join("sub/a.md"))).is_some());
        assert!(inside(&folders, &s(shared.join("new.md"))).is_some());
        assert!(inside(&folders, &s(shared.clone())).is_some());
        assert!(inside(&folders, &s(other.join("secret.md"))).is_none());
        assert!(inside(&folders, &s(shared.join("../other/secret.md"))).is_none());
        assert!(inside(&folders, &s(shared.join("sub/../../other/x.md"))).is_none());
        assert!(inside(&folders, &s(shared.join(".."))).is_none());
        assert!(inside(&folders, "relative/a.md").is_none());
        #[cfg(unix)]
        {
            std::os::unix::fs::symlink(&other, shared.join("link")).unwrap();
            assert!(inside(&folders, &s(shared.join("link/secret.md"))).is_none());
            assert!(inside(&folders, &s(shared.join("link/new.md"))).is_none());
        }
    }

    #[test]
    fn nothing_is_shared_until_someone_chooses() {
        let fresh: Config = serde_json::from_str("{}").unwrap();
        assert!(!fresh.all_folders() && fresh.shared().is_empty());
        let mut chosen = Config::default();
        let dir = tempfile::tempdir().unwrap();
        chosen.share(&[dir.path().to_path_buf()]).unwrap();
        assert_eq!(chosen.shared().len(), 1);
        assert!(!chosen.sharing(), "nobody is let in yet");
        chosen.share_all(true);
        assert_eq!(chosen.shared().len(), 1);
        assert_ne!(chosen.shared(), [dir.path().to_string_lossy()]);
        // It stays chosen when the settings are read again, before anyone is let in.
        assert!(!chosen.settle_sharing() && chosen.all_folders());

        let mut old: Config = serde_json::from_str(r#"{ "allFolders": true }"#).unwrap();
        assert!(old.settle_sharing() && !old.all_folders());
    }

    #[test]
    fn a_pairing_goes_one_way_and_an_old_one_both() {
        let id = |n: u8| SecretKey::from_bytes(&[n; 32]).public();
        let machine = |n: u8, opens, let_in| Machine {
            name: "x".into(),
            host: id(n),
            client: id(n + 1),
            addr: None,
            opens,
            let_in,
            old: false,
        };
        let mut c = Config {
            folders: vec!["/x".into()],
            ..Config::default()
        };
        c.remember(machine(1, true, false));
        assert!(!c.allows(&id(1)) && !c.allows(&id(2)) && !c.sharing());
        assert!(c.machine(&short(&id(1))).is_some());
        c.remember(machine(3, false, true));
        assert!(c.allows(&id(4)) && c.sharing());
        assert!(c.machine(&short(&id(3))).is_none());
        // The other way too, once that's added as well.
        c.remember(machine(1, false, true));
        assert!(c.allows(&id(2)) && c.machine(&short(&id(1))).is_some());

        let old = format!(r#"{{"name":"x","host":"{}","client":"{}"}}"#, id(5), id(6));
        c.machines.push(serde_json::from_str(&old).unwrap());
        assert!(c.allows(&id(6)) && c.machine(&short(&id(5))).is_some());
        // Added again, it's one way.
        c.remember(machine(5, true, false));
        assert!(!c.allows(&id(6)));
        // One added each way stays both when it's added again, and when it's read again.
        let kept = serde_json::to_string(c.machines.iter().find(|m| m.host == id(1)).unwrap());
        c.machines = vec![serde_json::from_str(&kept.unwrap()).unwrap()];
        c.remember(machine(1, true, false));
        assert!(c.allows(&id(2)) && c.machine(&short(&id(1))).is_some());
    }

    #[test]
    fn sharing_all_folders_leaves_out_hidden_and_settings_folders() {
        let private = Private {
            home: "/home/e".into(),
            settings: vec!["/home/e/Writan data".into(), "/home/e/prefs".into()],
        };
        let covers = |p: &str| private.covers(Path::new(p));
        assert!(!covers("/home/e"));
        assert!(!covers("/home/e/reports/a.md"));
        assert!(covers("/home/e/.ssh/id_ed25519"));
        assert!(covers("/home/e/code/.git/config"));
        assert!(covers("/home/e/Library/Preferences/x.plist"));
        assert!(covers("/home/e/AppData/Roaming/x"));
        assert!(covers("/home/e/Writan data/remote.json"));
        assert!(
            covers("/home/e/prefs/x.plist"),
            "where a linked ~/Library leads"
        );
        assert!(covers("/etc/passwd"));
    }

    #[test]
    fn keys_round_trip() {
        let hex = new_key();
        let key = key_from(&hex).unwrap();
        assert_eq!(key_from(&hex).unwrap().public(), key.public());
        assert!(key_from("zz").is_none());
    }
}
