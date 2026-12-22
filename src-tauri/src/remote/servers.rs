//! The servers someone added, in `servers.json` in Writan's data folder, and the hosts their
//! `~/.ssh/config` names. A server is only what they'd type after `ssh`: how to reach it and who
//! signs in stay in ssh's own settings.

use std::io::Write;
use std::path::{Path, PathBuf};

use serde::{Deserialize, Serialize};

use crate::collab::background::data_dir;

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Server {
    /// What to give `ssh`: `bbb`, `eli@10.0.0.2`.
    pub host: String,
}

impl Server {
    /// The id in its files' paths. It comes from the host, so a server added again finds its
    /// recent files. A paired computer's id is all hex, so it never starts with `s`.
    pub fn id(&self) -> String {
        format!(
            "s{}",
            &crate::history::sha256_hex(self.host.as_bytes())[..9]
        )
    }

    /// Its name to the person: the host, without who signs in.
    pub fn name(&self) -> String {
        let host = self.host.rsplit('@').next().unwrap_or_default();
        host.to_owned()
    }
}

/// Whether a path's or a machine's id is a server's.
pub fn is_server(id: &str) -> bool {
    id.starts_with('s')
}

/// `host` as `ssh` may be given it: nothing that could be an option, or that a `ProxyCommand` in
/// their settings could take for part of a command.
pub fn checked(host: &str) -> Result<String, String> {
    let host = host.trim();
    // Pasted with the command.
    let host = host.strip_prefix("ssh ").unwrap_or(host).trim();
    let plain = |c: char| c.is_ascii_alphanumeric() || "._%+@:[]-".contains(c);
    if host.is_empty() {
        return Err("Type the server’s name or address.".into());
    }
    if host.len() > 255 || host.starts_with('-') || host.contains("@-") || !host.chars().all(plain)
    {
        return Err(
            "That isn’t a server’s name. Type what you’d type after “ssh”, like eli@example.com. Other options go in ~/.ssh/config."
                .into(),
        );
    }
    Ok(host.to_owned())
}

fn file() -> Option<PathBuf> {
    Some(data_dir()?.join("servers.json"))
}

pub fn list() -> Vec<Server> {
    let mut servers: Vec<Server> = file()
        .and_then(|f| std::fs::read(f).ok())
        .and_then(|b| serde_json::from_slice(&b).ok())
        .unwrap_or_default();
    // The file is only settings, but what's in it goes to `ssh`.
    servers.retain(|s| checked(&s.host).is_ok_and(|h| h == s.host));
    servers
}

pub fn by_id(id: &str) -> Option<Server> {
    list().into_iter().find(|s| s.id() == id)
}

pub fn add(server: Server) -> Result<(), String> {
    let mut servers = list();
    if !servers.contains(&server) {
        servers.push(server);
        save(&servers)?;
    }
    Ok(())
}

pub fn remove(id: &str) -> Result<(), String> {
    let mut servers = list();
    servers.retain(|s| s.id() != id);
    save(&servers)
}

fn save(servers: &[Server]) -> Result<(), String> {
    let dir = data_dir().ok_or("Couldn't find Writan's data folder.")?;
    let write = || -> std::io::Result<()> {
        std::fs::create_dir_all(&dir)?;
        let mut tmp = tempfile::NamedTempFile::new_in(&dir)?;
        tmp.write_all(&serde_json::to_vec_pretty(servers)?)?;
        tmp.persist(dir.join("servers.json")).map_err(|e| e.error)?;
        Ok(())
    };
    write().map_err(|e| format!("Couldn't save the list of servers: {e}"))
}

/// The hosts `~/.ssh/config` names, in its order, to pick from. Patterns aren't hosts.
pub fn known_hosts() -> Vec<String> {
    let Ok(home) = crate::agents::home() else {
        return Vec::new();
    };
    let ssh = home.join(".ssh");
    let mut hosts = Vec::new();
    read_config(&ssh, &home, &ssh.join("config"), 0, &mut hosts);
    hosts
}

fn read_config(ssh: &Path, home: &Path, file: &Path, depth: usize, hosts: &mut Vec<String>) {
    // As deep as ssh itself goes, and a file that includes itself ends.
    if depth > 16 || hosts.len() > 1000 {
        return;
    }
    let Ok(text) = std::fs::read_to_string(file) else {
        return;
    };
    for line in text.lines() {
        let line = line.trim();
        let Some((word, rest)) = line.split_once(|c: char| c.is_whitespace() || c == '=') else {
            continue;
        };
        let rest = rest.trim_start_matches(|c: char| c.is_whitespace() || c == '=');
        let names = rest
            .split_whitespace()
            .map(|n| n.trim_matches('"'))
            .take_while(|n| !n.starts_with('#'));
        if word.eq_ignore_ascii_case("host") {
            for name in names {
                let pattern = name.contains(['*', '?', '!']);
                let host = name.to_owned();
                if !pattern && checked(name).is_ok_and(|h| h == host) && !hosts.contains(&host) {
                    hosts.push(host);
                }
            }
        } else if word.eq_ignore_ascii_case("include") {
            for name in names {
                let path = match name.strip_prefix("~/") {
                    Some(rest) => home.join(rest),
                    None => ssh.join(name),
                };
                for file in matching(&path) {
                    read_config(ssh, home, &file, depth + 1, hosts);
                }
            }
        }
    }
}

/// The files an `Include` means. Only its last part may have a `*`, which covers `config.d/*`.
fn matching(path: &Path) -> Vec<PathBuf> {
    let name = path.file_name().unwrap_or_default().to_string_lossy();
    let Some((before, after)) = name.split_once('*') else {
        return vec![path.to_owned()];
    };
    let Some(entries) = path.parent().and_then(|dir| std::fs::read_dir(dir).ok()) else {
        return Vec::new();
    };
    let mut files: Vec<PathBuf> = entries
        .flatten()
        .filter(|e| {
            let n = e.file_name().to_string_lossy().into_owned();
            !n.starts_with('.')
                && n.len() >= before.len() + after.len()
                && n.starts_with(before)
                && n.ends_with(after)
        })
        .map(|e| e.path())
        .collect();
    files.sort();
    files
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hosts_cannot_be_options_or_commands() {
        for ok in ["bbb", "eli@10.0.0.2", "a-b.example.com", "u@[fe80::1%eth0]"] {
            assert_eq!(checked(ok).unwrap(), ok);
        }
        assert_eq!(checked(" ssh eli@bbb ").unwrap(), "eli@bbb");
        for bad in [
            "",
            "-oProxyCommand=x",
            "eli@-oProxyCommand",
            "a b",
            "a;b",
            "$(x)",
            "a`x`",
            "a'b",
            "a\nb",
            "a/b",
            "ssh -p 22 x",
            "x|y",
        ] {
            assert!(checked(bad).is_err(), "{bad}");
        }
        let id = Server { host: "bbb".into() }.id();
        assert!(is_server(&id) && id.len() == 10);
    }

    #[test]
    fn reads_the_hosts_of_a_config_and_what_it_includes() {
        let home = tempfile::tempdir().unwrap();
        let ssh = home.path().join(".ssh");
        std::fs::create_dir_all(ssh.join("config.d")).unwrap();
        std::fs::write(
            ssh.join("config"),
            "Include config.d/*.conf config\nHost bbb prod-* !x\n  HostName 10.0.0.2\nHost=web # note\nhost \"nas\"\nHost -bad\nMatch host foo\n",
        )
        .unwrap();
        std::fs::write(ssh.join("config.d/a.conf"), "Host work\nHost *\n").unwrap();
        std::fs::write(ssh.join("config.d/a.bak"), "Host old\n").unwrap();
        let mut hosts = Vec::new();
        read_config(&ssh, home.path(), &ssh.join("config"), 0, &mut hosts);
        assert_eq!(hosts, ["work", "bbb", "web", "nas"]);
    }
}
