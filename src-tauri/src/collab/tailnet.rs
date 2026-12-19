//! Letting agents on the person's other devices reach the MCP server (`background.rs`) through
//! Tailscale Serve:
//!
//! ```text
//! tailscale serve --bg --yes --https=<port> --set-path=/mcp http://127.0.0.1:<port>/mcp
//! ```
//!
//! Tailscale then answers at `https://<device>.<tailnet>.ts.net:<port>/mcp`, on the tailnet only,
//! with a certificate of its own. It passes only `/mcp` on, so the page's bridge and the server's
//! controls stay on this computer. Tailscale keeps the setting itself, across restarts, until it's
//! turned off. A request it passes on comes from 127.0.0.1 with `X-Forwarded-For`, which is how
//! `mcp.rs` knows the agent isn't on this computer, and keeps its `Host`, the device's name, which
//! `mcp.rs` checks with `is_this_device`.
//!
//! The first time, a tailnet that hasn't turned on Serve and HTTPS certificates makes the command
//! print a link to turn them on, and wait. Writan opens the link in the browser and keeps waiting.

use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{mpsc, Mutex};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde_json::Value;

/// How long Tailscale may take to answer a question.
const ASK_TIMEOUT: Duration = Duration::from_secs(10);

/// How long turning Serve on may take, including the person turning it on for their tailnet.
const SERVE_TIMEOUT: Duration = Duration::from_secs(5 * 60);

#[derive(Serialize, Clone, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Tailnet {
    /// Tailscale's command is on this computer.
    pub installed: bool,
    /// This device is connected to its tailnet.
    pub running: bool,
    /// Tailscale passes the MCP address on.
    pub on: bool,
    /// Where other devices reach the server, without `/mcp`:
    /// `https://macbook.tail1234.ts.net:47815`.
    pub url: Option<String>,
}

/// Tailscale's command. An app opened from the Dock or Start menu doesn't get the terminal's
/// PATH, so the places each installer puts it are tried too.
fn cli() -> Option<PathBuf> {
    let name = if cfg!(windows) {
        "tailscale.exe"
    } else {
        "tailscale"
    };
    let known: &[&str] = if cfg!(target_os = "macos") {
        &[
            "/Applications/Tailscale.app/Contents/MacOS/Tailscale",
            "/opt/homebrew/bin/tailscale",
            "/usr/local/bin/tailscale",
        ]
    } else if cfg!(windows) {
        &[r"C:\Program Files\Tailscale\tailscale.exe"]
    } else {
        &[
            "/usr/bin/tailscale",
            "/usr/local/bin/tailscale",
            "/usr/sbin/tailscale",
            "/snap/bin/tailscale",
        ]
    };
    let path = std::env::var_os("PATH").unwrap_or_default();
    std::env::split_paths(&path)
        .map(|dir| dir.join(name))
        .chain(known.iter().map(PathBuf::from))
        .find(|p| p.is_file())
}

/// What a command printed, and whether it worked.
struct Output {
    ok: bool,
    stdout: String,
    stderr: String,
}

/// Runs Tailscale with `args` for at most `timeout`, showing `on_line` each line it prints.
fn run(
    cli: &PathBuf,
    args: &[&str],
    timeout: Duration,
    mut on_line: impl FnMut(&str),
) -> Result<Output, String> {
    let mut cmd = Command::new(cli);
    cmd.args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    // The Mac app's executable opens its window instead when it isn't started from a terminal.
    #[cfg(target_os = "macos")]
    cmd.env("TAILSCALE_BE_CLI", "1");
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd
        .spawn()
        .map_err(|e| format!("Couldn't run Tailscale: {e}"))?;
    let (tx, rx) = mpsc::channel::<(bool, String)>();
    let readers = [
        child
            .stdout
            .take()
            .map(|s| (true, Box::new(s) as Box<dyn std::io::Read + Send>)),
        child
            .stderr
            .take()
            .map(|s| (false, Box::new(s) as Box<dyn std::io::Read + Send>)),
    ];
    for (is_stdout, pipe) in readers.into_iter().flatten() {
        let tx = tx.clone();
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines().map_while(Result::ok) {
                let _ = tx.send((is_stdout, line));
            }
        });
    }
    drop(tx);
    let by = Instant::now() + timeout;
    let mut out = Output {
        ok: false,
        stdout: String::new(),
        stderr: String::new(),
    };
    loop {
        match rx.recv_timeout(by.saturating_duration_since(Instant::now())) {
            Ok((is_stdout, line)) => {
                on_line(&line);
                let text = if is_stdout {
                    &mut out.stdout
                } else {
                    &mut out.stderr
                };
                text.push_str(&line);
                text.push('\n');
            }
            // Both pipes closed: the command is done.
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let _ = child.kill();
                let _ = child.wait();
                return Err("Tailscale took too long.".into());
            }
        }
    }
    out.ok = child.wait().is_ok_and(|s| s.success());
    Ok(out)
}

/// This device's name on its tailnet (`macbook.tail1234.ts.net`), while it's connected.
fn device_name(cli: &PathBuf) -> Option<String> {
    let out = run(cli, &["status", "--json"], ASK_TIMEOUT, |_| {}).ok()?;
    let status: Value = serde_json::from_str(&out.stdout).ok()?;
    if status["BackendState"] != "Running" {
        return None;
    }
    let name = status["Self"]["DNSName"].as_str()?.trim_end_matches('.');
    (!name.is_empty()).then(|| name.to_owned())
}

/// Whether `name` (lowercase, without a port) is this device's name on its tailnet, for the
/// `Host` of a request Tailscale Serve passed on. The name Tailscale gave is kept for `KEEP`, so
/// a renamed device's old name stops working, and a page trying names can't keep Tailscale busy.
/// A lookup that failed is tried again after `RETRY`. One lookup runs at a time; requests that
/// come during it wait for its answer.
pub fn is_this_device(name: &str) -> bool {
    const KEEP: Duration = Duration::from_secs(60);
    const RETRY: Duration = Duration::from_secs(5);
    static KNOWN: Mutex<Option<(Option<String>, Instant)>> = Mutex::new(None);
    let mut known = KNOWN.lock().unwrap_or_else(|e| e.into_inner());
    let fresh = known
        .as_ref()
        .is_some_and(|(device, at)| at.elapsed() < if device.is_some() { KEEP } else { RETRY });
    if !fresh {
        *known = Some((cli().and_then(|cli| device_name(&cli)), Instant::now()));
    }
    known
        .as_ref()
        .and_then(|(device, _)| device.as_deref())
        .is_some_and(|device| device.eq_ignore_ascii_case(name))
}

/// This device's tailnet addresses and the addresses of the other devices online on the tailnet,
/// for finding Writans to pair with (`remote/pair.rs`). `None` without Tailscale connected.
pub fn devices() -> Option<(Vec<std::net::IpAddr>, Vec<std::net::IpAddr>)> {
    let cli = cli()?;
    let out = run(&cli, &["status", "--json"], ASK_TIMEOUT, |_| {}).ok()?;
    let status: Value = serde_json::from_str(&out.stdout).ok()?;
    if status["BackendState"] != "Running" {
        return None;
    }
    Some(device_addresses(&status))
}

fn device_addresses(status: &Value) -> (Vec<std::net::IpAddr>, Vec<std::net::IpAddr>) {
    let ips = |node: &Value| -> Vec<std::net::IpAddr> {
        node["TailscaleIPs"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|ip| ip.as_str()?.parse().ok())
            .collect()
    };
    let mine = ips(&status["Self"]);
    let peers = status["Peer"]
        .as_object()
        .into_iter()
        .flat_map(|peers| peers.values())
        .filter(|p| p["Online"] == true)
        .flat_map(ips)
        .collect();
    (mine, peers)
}

/// Whether Tailscale's Serve settings (`tailscale serve status --json`) pass the MCP address on.
fn serves(config: &Value, device: &str, port: u16) -> bool {
    config["Web"][format!("{device}:{port}")]["Handlers"]["/mcp"]["Proxy"]
        == format!("http://127.0.0.1:{port}/mcp").as_str()
}

/// Whether Tailscale is here and passes the MCP server on `port` to the tailnet.
pub fn status(port: u16) -> Tailnet {
    let Some(cli) = cli() else {
        return Tailnet::default();
    };
    let Some(device) = device_name(&cli) else {
        return Tailnet {
            installed: true,
            ..Tailnet::default()
        };
    };
    connected(&device, port, serving(&cli, &device, port).unwrap_or(false))
}

/// Whether Tailscale passes the MCP address on, as it says now. `None` when it didn't answer.
fn serving(cli: &PathBuf, device: &str, port: u16) -> Option<bool> {
    let out = run(cli, &["serve", "status", "--json"], ASK_TIMEOUT, |_| {})
        .ok()
        .filter(|out| out.ok)?;
    let config = serde_json::from_str::<Value>(&out.stdout).ok()?;
    Some(serves(&config, device, port))
}

fn connected(device: &str, port: u16, on: bool) -> Tailnet {
    Tailnet {
        installed: true,
        running: true,
        on,
        url: on.then(|| format!("https://{device}:{port}")),
    }
}

/// The link Tailscale prints for turning Serve on for the tailnet, if `line` has it.
fn approval_link(line: &str) -> Option<&str> {
    let start = line.find("https://login.tailscale.com/")?;
    line[start..].split_whitespace().next()
}

/// Says what went wrong, in a line.
fn explain(out: &Output) -> String {
    let text = format!("{}\n{}", out.stderr, out.stdout);
    if text.contains("Access denied") || text.contains("permission denied") {
        return "Tailscale needs permission first. Run `sudo tailscale set --operator=$USER` in a terminal, then try again.".into();
    }
    match text.lines().map(str::trim).rfind(|l| !l.is_empty()) {
        Some(line) => format!("Tailscale said: {line}"),
        None => "Tailscale couldn't do it.".into(),
    }
}

/// Passes the MCP server on `port` to the tailnet, or stops. `open_link` opens a link the
/// person has to follow first.
pub fn set(port: u16, on: bool, open_link: impl Fn(&str)) -> Result<Tailnet, String> {
    let cli = cli().ok_or("Tailscale isn't installed.")?;
    let device = device_name(&cli).ok_or("Tailscale isn't connected.")?;
    let https = format!("--https={port}");
    let target = format!("http://127.0.0.1:{port}/mcp");
    let mut opened = false;
    let mut follow = |line: &str| {
        if let Some(link) = approval_link(line).filter(|_| !opened) {
            opened = true;
            open_link(link);
        }
    };
    // Only Writan's handler, so another on the same port stays.
    let mut args = if on {
        vec!["serve", "--bg", "--yes", &https, "--set-path=/mcp", &target]
    } else {
        vec!["serve", "--yes", &https, "--set-path=/mcp", "off"]
    };
    let timeout = if on { SERVE_TIMEOUT } else { ASK_TIMEOUT };
    let mut out = run(&cli, &args, timeout, &mut follow)?;
    // Tailscale before 1.62 has no --yes.
    if !out.ok && out.stderr.contains("flag provided but not defined") {
        args.retain(|a| *a != "--yes");
        out = run(&cli, &args, timeout, &mut follow)?;
    }
    if !out.ok {
        return Err(explain(&out));
    }
    // Checked, not assumed: a status that can't be read isn't taken as off.
    if serving(&cli, &device, port) != Some(on) {
        return Err("Tailscale didn't change it. Try again.".into());
    }
    Ok(connected(&device, port, on))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn serve_settings_are_read() {
        let config: Value = serde_json::from_str(
            r#"{"TCP":{"47815":{"HTTPS":true}},"Web":{"mac.tail1.ts.net:47815":{"Handlers":{"/mcp":{"Proxy":"http://127.0.0.1:47815/mcp"}}},"mac.tail1.ts.net:443":{"Handlers":{"/":{"Proxy":"http://127.0.0.1:3000"}}}}}"#,
        )
        .unwrap();
        assert!(serves(&config, "mac.tail1.ts.net", 47815));
        assert!(!serves(&config, "mac.tail1.ts.net", 443));
        assert!(!serves(&config, "other.tail1.ts.net", 47815));
        assert!(!serves(&Value::Null, "mac.tail1.ts.net", 47815));
    }

    /// Needs Tailscale connected, with HTTPS on for the tailnet and permission to change Serve:
    /// `cargo test --lib -- --ignored real_tailnet`.
    #[test]
    #[ignore]
    fn a_real_tailnet_reaches_only_mcp_and_says_it_came_through_tailscale() {
        use std::io::{Read, Write};
        let listener = std::net::TcpListener::bind("127.0.0.1:0").unwrap();
        let port = listener.local_addr().unwrap().port();
        std::thread::spawn(move || {
            for mut stream in listener.incoming().flatten() {
                let mut buf = [0u8; 8192];
                let n = stream.read(&mut buf).unwrap_or(0);
                let head = String::from_utf8_lossy(&buf[..n]).into_owned();
                let answer = format!(
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{head}",
                    head.len()
                );
                let _ = stream.write_all(answer.as_bytes());
            }
        });
        let on = set(port, true, |link| panic!("Tailscale wants {link}")).unwrap();
        assert!(on.on, "{on:?}");
        let url = on.url.clone().unwrap();
        let got = crate::files::http_agent()
            .get(format!("{url}/mcp"))
            .call()
            .unwrap()
            .into_body()
            .read_to_string()
            .unwrap();
        let other = crate::files::http_agent()
            .get(format!("{url}/bridge/key"))
            .call();
        let off = set(port, false, |_| {}).unwrap();
        assert!(got.starts_with("GET /mcp "), "{got}");
        // The device's name, which `mcp.rs` takes as this computer's.
        let device = url.trim_start_matches("https://").to_ascii_lowercase();
        assert!(
            got.to_ascii_lowercase()
                .contains(&format!("\nhost: {device}")),
            "{got}"
        );
        assert!(
            got.to_ascii_lowercase().contains("x-forwarded-for:"),
            "{got}"
        );
        assert!(other.is_err(), "Tailscale passed on more than /mcp");
        assert!(!off.on && off.url.is_none(), "{off:?}");
    }

    #[test]
    fn devices_online_are_listed() {
        let status: Value = serde_json::from_str(
            r#"{"Self":{"TailscaleIPs":["100.1.1.1","fd7a::1"]},"Peer":{"a":{"Online":true,"TailscaleIPs":["100.2.2.2"]},"b":{"Online":false,"TailscaleIPs":["100.3.3.3"]}}}"#,
        )
        .unwrap();
        let (mine, peers) = device_addresses(&status);
        assert_eq!(mine.len(), 2);
        assert_eq!(
            peers,
            vec!["100.2.2.2".parse::<std::net::IpAddr>().unwrap()]
        );
    }

    #[test]
    fn the_approval_link_is_found() {
        assert_eq!(
            approval_link("  https://login.tailscale.com/f/serve?node=abc123  "),
            Some("https://login.tailscale.com/f/serve?node=abc123")
        );
        assert_eq!(approval_link("Serve started"), None);
    }
}
