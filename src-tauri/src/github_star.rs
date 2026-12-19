//! Stars Writan's GitHub repository for the person, with the GitHub account this computer is
//! already signed in to: a `GH_TOKEN` or `GITHUB_TOKEN` variable, or the GitHub CLI's login.
//! Without one, the app opens the repository page instead.

use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const STARRED: &str = "https://api.github.com/user/starred/elijahroizman/writan";

/// The token for github.com: from the environment, else `gh auth token`.
fn token() -> Option<String> {
    for name in ["GH_TOKEN", "GITHUB_TOKEN"] {
        if let Some(t) = std::env::var(name).ok().filter(|t| !t.trim().is_empty()) {
            return Some(t.trim().to_owned());
        }
    }
    let (path, gh) = crate::agent_launch::locate("gh")?;
    let mut cmd = Command::new(gh);
    cmd.args(["auth", "token", "--hostname", "github.com"])
        .env("PATH", path)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        cmd.creation_flags(CREATE_NO_WINDOW);
    }
    let mut child = cmd.spawn().ok()?;
    // A keyring that waits for a password is given up on.
    let start = Instant::now();
    loop {
        match child.try_wait() {
            Ok(Some(_)) => break,
            Ok(None) if start.elapsed() < Duration::from_secs(10) => {
                std::thread::sleep(Duration::from_millis(50))
            }
            _ => {
                let _ = child.kill();
                let _ = child.wait();
                return None;
            }
        }
    }
    let out = child.wait_with_output().ok()?;
    let t = String::from_utf8(out.stdout).ok()?.trim().to_owned();
    (out.status.success() && !t.is_empty()).then_some(t)
}

/// GitHub's status for a request to the starred endpoint; none without a token or a reply.
fn request(method: &str, token: &str) -> Option<u16> {
    let agent = crate::files::http_agent();
    let auth = format!("Bearer {token}");
    let result = if method == "PUT" {
        agent
            .put(STARRED)
            .header("Authorization", &auth)
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "Writan")
            .header("Content-Length", "0")
            .send_empty()
    } else {
        agent
            .get(STARRED)
            .header("Authorization", &auth)
            .header("Accept", "application/vnd.github+json")
            .header("User-Agent", "Writan")
            .call()
    };
    match result {
        Ok(response) => Some(response.status().as_u16()),
        Err(ureq::Error::StatusCode(code)) => Some(code),
        Err(_) => None,
    }
}

/// Whether this computer's GitHub account has starred Writan: none when it can't tell.
#[tauri::command]
pub async fn github_starred() -> Option<bool> {
    tauri::async_runtime::spawn_blocking(|| match request("GET", &token()?)? {
        204 => Some(true),
        404 => Some(false),
        _ => None,
    })
    .await
    .ok()
    .flatten()
}

/// Stars Writan with this computer's GitHub account. False when there's no account or GitHub
/// refused, such as a token without permission to star.
#[tauri::command]
pub async fn github_star() -> bool {
    tauri::async_runtime::spawn_blocking(|| token().and_then(|t| request("PUT", &t)) == Some(204))
        .await
        .unwrap_or(false)
}
