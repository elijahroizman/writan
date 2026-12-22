//! Runs the system's `ssh` to a server and starts Writan's helper there, installing it first when
//! it's missing or damaged (docs/internals/servers.md).
//!
//! Two things keep this safe. The host is an argument of its own after `--`, checked by
//! `servers::checked`. And the only command that ever runs on the server is `script`, a constant
//! apart from the digests of the helpers inside this app: no path, file name or setting goes in it.

use std::process::Stdio;
use std::sync::{Arc, Mutex};
use std::time::Duration;

use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::process::{Child, ChildStdout, Command};
use tokio::sync::oneshot;
use writan_server::mux::{self, Opener};

use super::askpass::{self, Asking};

mod built {
    include!(concat!(env!("OUT_DIR"), "/helpers.rs"));
}

/// How long a connection nobody watches may take, sign-in and installing included.
const QUIET_LIMIT: Duration = Duration::from_secs(60);
/// The same when someone may be typing a password, or waiting for a code.
const ASKING_LIMIT: Duration = Duration::from_secs(10 * 60);

/// What a login shell may print before the helper starts.
const MAX_GREETING: usize = 256 << 10;

/// How much of what `ssh` said is kept to show.
const MAX_SAID: usize = 4 << 10;

const MARK: &str = "WRITAN-SERVER ";

/// A helper running on a server. Dropping it ends the connection.
pub struct Link {
    pub open: Opener,
    said: Arc<Mutex<Vec<u8>>>,
    _end: oneshot::Sender<()>,
}

impl Link {
    /// Why it ended, in ssh's words.
    pub fn said(&self) -> String {
        tidy(&self.said)
    }
}

#[derive(Debug, PartialEq)]
pub struct Failed {
    pub error: String,
    /// `ssh` needs an answer that only the person has.
    pub sign_in: bool,
}

impl From<String> for Failed {
    fn from(error: String) -> Self {
        Failed {
            error,
            sign_in: false,
        }
    }
}

/// The command for the account's login shell, whichever that is. Inside single quotes, fish and
/// csh would still change a quote, a backslash, a `!` or a line break, so it has none.
fn script() -> String {
    let digest = |arch: &str| {
        built::HELPERS
            .iter()
            .find(|(a, ..)| *a == arch)
            .map_or("none", |(_, sha256, _)| sha256)
    };
    let (x86, arm) = (digest("x86_64"), digest("aarch64"));
    let script = [
        "umask 077",
        "u=$(uname -s) m=$(uname -m)",
        &format!("case $u-$m in Linux-x86_64|Linux-amd64) h={x86};; Linux-aarch64|Linux-arm64) h={arm};; *) h=none;; esac"),
        "d=${XDG_DATA_HOME:-$HOME/.local/share}/writan-server/bin/$h",
        "b=$d/writan-server",
        "s() { { if command -v sha256sum >/dev/null; then sha256sum <$1; elif command -v shasum >/dev/null; then shasum -a 256 <$1; else openssl dgst -sha256 -r <$1; fi; } 2>/dev/null | cut -c1-64; }",
        "if [ -f \"$b\" ] && [ \"$(s \"$b\")\" = $h ]; then exec \"$b\" serve; fi",
        "echo",
        "echo WRITAN-SERVER need $u $m",
        "read -r n || exit 1",
        "t=$d/new.$$",
        "mkdir -p \"$d\" && head -c \"$n\" | gzip -dc >\"$t\" && [ \"$(s \"$t\")\" = $h ] && chmod 700 \"$t\" && mv -f \"$t\" \"$b\" && exec \"$b\" serve",
        "rm -f \"$t\"",
        "echo WRITAN-SERVER failed",
    ]
    .join("; ")
    // The file is quoted where a home folder's name has a space.
    .replace("<$1", "<\"$1\"");
    format!("exec sh -c '{script}'")
}

fn arch_of(machine: &str) -> &str {
    match machine {
        "amd64" => "x86_64",
        "arm64" => "aarch64",
        other => other,
    }
}

/// Whether this is a Windows `ssh` older than 9, from what `ssh -V` says. Those, which Windows 10 and
/// the first Windows 11 came with, wait out all of `ConnectTimeout` before they go on signing in.
#[cfg_attr(not(windows), allow(dead_code))]
fn waits_out_timeout(version: &str) -> bool {
    let number = version.split("OpenSSH_for_Windows_").nth(1);
    let major = number.and_then(|n| n.split('.').next()?.parse::<u32>().ok());
    major.is_some_and(|m| m < 9)
}

#[cfg(windows)]
async fn old_windows_ssh() -> bool {
    let mut c = Command::new("ssh");
    c.arg("-V").stdin(Stdio::null()).kill_on_drop(true);
    c.creation_flags(NO_WINDOW);
    let said = tokio::time::timeout(Duration::from_secs(5), c.output()).await;
    matches!(said, Ok(Ok(out)) if waits_out_timeout(&String::from_utf8_lossy(&out.stderr)))
}

#[cfg(not(windows))]
async fn old_windows_ssh() -> bool {
    false
}

#[cfg(windows)]
const NO_WINDOW: u32 = 0x0800_0000; // CREATE_NO_WINDOW

/// `own_timeout`: `connect` keeps the time instead of `ssh`.
fn command(host: &str, asking: Option<&Asking>, own_timeout: bool) -> Command {
    let mut c = Command::new("ssh");
    // -T no terminal, and nothing of this computer's goes along: no agent (-a), no display (-x).
    c.args(["-T", "-a", "-x"]);
    for option in [
        "ClearAllForwardings=yes",
        "RemoteCommand=none",
        "PermitLocalCommand=no",
        "ServerAliveInterval=5",
        "ServerAliveCountMax=3",
        // Without someone to ask, a question is an error.
        if asking.is_some() {
            "BatchMode=no"
        } else {
            "BatchMode=yes"
        },
    ] {
        c.args(["-o", option]);
    }
    // 0 is none, also when their own settings have one.
    let timeout = if own_timeout { 0 } else { 15 };
    c.arg("-o").arg(format!("ConnectTimeout={timeout}"));
    // Tests sign in to a server of their own, with settings of their own.
    #[cfg(debug_assertions)]
    if let Some(config) = std::env::var_os("WRITAN_TEST_SSH_CONFIG") {
        c.arg("-F").arg(config);
    }
    c.arg("--").arg(host).arg(script());
    c.env_remove(askpass::VAR);
    if let (Some(asking), Ok(me)) = (asking, std::env::current_exe()) {
        #[cfg(debug_assertions)]
        let me = std::env::var_os("WRITAN_TEST_ASKPASS").map_or(me, Into::into);
        c.env(askpass::VAR, asking.var())
            .env("SSH_ASKPASS", me)
            .env("SSH_ASKPASS_REQUIRE", "force");
        // An ssh older than 8.4 only asks this way with a display.
        if std::env::var_os("DISPLAY").is_none() {
            c.env("DISPLAY", ":0");
        }
    }
    #[cfg(windows)]
    c.creation_flags(NO_WINDOW);
    c.stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    c
}

/// Ends once `alone` has said `limit` or more: how long `ssh` has waited for nobody but the server.
async fn stalled(limit: Duration, alone: impl Fn() -> Option<Duration>) {
    while let Some(left) = limit.checked_sub(alone().unwrap_or_default()) {
        if left.is_zero() {
            break;
        }
        tokio::time::sleep(left.min(limit / 60)).await;
    }
}

/// Connects to `host`. With `ask`, `ssh` may ask the person questions.
pub async fn connect(host: &str, ask: bool) -> Result<Link, Failed> {
    if built::HELPERS.is_empty() {
        return Err(Failed::from(
            "This build of Writan can’t open files on servers. Run “npm run helper”, then build it again.".to_owned(),
        ));
    }
    let asking = ask.then(|| Asking::start(host)).transpose()?;
    let own_timeout = old_windows_ssh().await;
    let mut child = command(host, asking.as_ref(), own_timeout)
        .spawn()
        .map_err(|e| {
            if e.kind() == std::io::ErrorKind::NotFound {
                "Couldn’t find ssh on this computer. Install OpenSSH, then try again.".to_owned()
            } else {
                format!("Couldn’t start ssh: {e}")
            }
        })?;
    let said = Arc::new(Mutex::new(Vec::new()));
    let mut errors = child.stderr.take().expect("piped");
    let keep = said.clone();
    let listening = tokio::spawn(async move {
        let mut buf = [0u8; 1024];
        while let Ok(n @ 1..) = errors.read(&mut buf).await {
            let mut said = keep.lock().unwrap_or_else(|e| e.into_inner());
            said.extend_from_slice(&buf[..n]);
            let over = said.len().saturating_sub(MAX_SAID);
            said.drain(..over);
        }
    });
    let limit = if ask { ASKING_LIMIT } else { QUIET_LIMIT };
    // Without `ConnectTimeout`, a server that takes the connection and then says nothing would keep
    // someone waiting for all of `ASKING_LIMIT`. While `ssh` waits for an answer, it's their time.
    let silent = async {
        match asking.as_ref().filter(|_| own_timeout) {
            Some(asking) => stalled(QUIET_LIMIT, || asking.alone()).await,
            None => std::future::pending().await,
        }
    };
    let started = tokio::select! {
        started = tokio::time::timeout(limit, start(&mut child)) => started.ok(),
        () = silent => None,
    };
    let out = match started {
        Some(Ok(out)) => out,
        Some(Err(error)) => {
            // `ssh` says why as it ends. A connection it shares with another one of its processes
            // can keep standard error open for longer.
            let code = tokio::time::timeout(Duration::from_secs(2), child.wait()).await;
            let _ = tokio::time::timeout(Duration::from_millis(500), listening).await;
            let words = tidy(&said);
            let sign_in = !ask && needs_person(&words);
            let error = match (error, words.is_empty(), code) {
                (Some(e), true, _) => e,
                (Some(e), false, _) => format!("{e}\n{words}"),
                (None, false, _) => words,
                (None, true, Ok(Ok(c))) => format!("ssh ended without a reason ({c})."),
                (None, true, _) => "ssh ended without a reason.".into(),
            };
            return Err(Failed { error, sign_in });
        }
        None => {
            let words = tidy(&said);
            return Err(Failed::from(if words.is_empty() {
                "The server took too long to answer.".to_owned()
            } else {
                words
            }));
        }
    };
    drop(asking);
    let stdin = child.stdin.take().expect("piped");
    let (open, drive) = mux::client(tokio::io::join(out, stdin));
    let (end, ended) = oneshot::channel::<()>();
    tokio::spawn(async move {
        tokio::select! {
            () = drive => {}
            _ = child.wait() => {}
            // The `Link` was dropped.
            _ = ended => {}
        }
        // Its last words arrive as it ends.
        if tokio::time::timeout(Duration::from_millis(300), child.wait())
            .await
            .is_err()
        {
            let _ = child.kill().await;
        }
    });
    Ok(Link {
        open,
        said,
        _end: end,
    })
}

/// Reads up to the helper's `ready`, sending the helper when the server has none. An error of
/// `None` means `ssh` itself has the reason.
async fn start(child: &mut Child) -> Result<BufReader<ChildStdout>, Option<String>> {
    let mut out = BufReader::new(child.stdout.take().expect("piped"));
    let mut sent = false;
    let mut greeting = 0;
    loop {
        let mut line = Vec::new();
        let limit = (MAX_GREETING - greeting) as u64;
        let n = (&mut out)
            .take(limit)
            .read_until(b'\n', &mut line)
            .await
            .map_err(|_| None)?;
        if n == 0 {
            return Err((greeting >= MAX_GREETING)
                .then(|| "The server’s login shell printed too much for Writan to start.".into()));
        }
        greeting += n;
        let line = String::from_utf8_lossy(&line);
        let Some(word) = line.trim_end().strip_prefix(MARK) else {
            continue;
        };
        let words: Vec<&str> = word.split(' ').collect();
        match words[..] {
            ["ready"] => return Ok(out),
            ["need", system, machine] if !sent => {
                sent = true;
                let Some((.., packed)) = built::HELPERS
                    .iter()
                    .find(|(arch, ..)| system == "Linux" && *arch == arch_of(machine))
                else {
                    return Err(Some(format!(
                        "Writan can open files on Linux servers with an x86-64 or ARM64 processor. This one is {system} on {machine}. If it has Writan, add it with a code instead."
                    )));
                };
                let stdin = child.stdin.as_mut().expect("piped");
                let size = format!("{}\n", packed.len());
                stdin.write_all(size.as_bytes()).await.map_err(|_| None)?;
                stdin.write_all(packed).await.map_err(|_| None)?;
                stdin.flush().await.map_err(|_| None)?;
            }
            _ => {
                return Err(Some(
                    "Writan couldn’t put its helper on the server. Its home folder may be full or read-only."
                        .into(),
                ))
            }
        }
    }
}

/// What `ssh` said, without the control characters a server could put in it.
fn tidy(said: &Mutex<Vec<u8>>) -> String {
    let said = said.lock().unwrap_or_else(|e| e.into_inner());
    String::from_utf8_lossy(&said)
        .lines()
        .map(|l| l.chars().filter(|c| !c.is_control()).collect::<String>())
        .filter(|l| !l.trim().is_empty())
        .collect::<Vec<_>>()
        .join("\n")
}

/// Whether `ssh` ended for want of an answer.
fn needs_person(said: &str) -> bool {
    [
        "Permission denied",
        "Host key verification failed",
        "Too many authentication failures",
        "No more authentication methods",
    ]
    .iter()
    .any(|s| said.contains(s))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_has_nothing_that_ends_or_changes_its_quotes() {
        let s = script();
        let inner = s
            .strip_prefix("exec sh -c '")
            .and_then(|s| s.strip_suffix('\''))
            .unwrap();
        assert!(!inner.contains(['\'', '\\', '!', '\n', '`']), "{inner}");
    }

    #[test]
    fn knows_the_windows_ssh_that_waits_out_its_timeout() {
        for old in [
            "OpenSSH_for_Windows_8.1p1, LibreSSL 3.0.2",
            "OpenSSH_for_Windows_7.7p1, LibreSSL 2.6.5",
            "OpenSSH_for_Windows_8.6p1",
        ] {
            assert!(waits_out_timeout(old), "{old}");
        }
        for new in [
            "OpenSSH_for_Windows_9.5p2, LibreSSL 3.8.2",
            "OpenSSH_for_Windows_10.4p1 Win32-OpenSSH-GitHub",
            "OpenSSH_8.1p1, OpenSSL 1.1.1",
            "",
        ] {
            assert!(!waits_out_timeout(new), "{new}");
        }
    }

    #[tokio::test]
    async fn a_stall_after_an_answer_ends_as_soon_as_one_before_it() {
        let limit = Duration::from_millis(300);
        let began = std::time::Instant::now();
        // Alone for a while, then a question for twice the limit, then alone again.
        let alone = || match began.elapsed().as_millis() as u64 {
            t @ 0..200 => Some(Duration::from_millis(t)),
            200..800 => None,
            t => Some(Duration::from_millis(t - 800)),
        };
        stalled(limit, alone).await;
        let took = began.elapsed();
        assert!(
            took >= Duration::from_millis(1100) && took < Duration::from_millis(2000),
            "{took:?}"
        );
    }

    #[test]
    fn the_host_is_never_an_option() {
        let c = command("bbb", None, false);
        let args: Vec<_> = c.as_std().get_args().map(|a| a.to_string_lossy()).collect();
        let at = args.iter().position(|a| a == "--").unwrap();
        assert_eq!(args[at + 1], "bbb");
        assert_eq!(args.len(), at + 3);
    }
}
