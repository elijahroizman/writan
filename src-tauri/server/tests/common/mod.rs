//! What the tests share: a helper started with `serve`, as a laptop's connection starts it.

use std::path::Path;
use std::process::Stdio;

use tokio::io::{AsyncBufReadExt, BufReader};
use tokio::process::{Child, Command};
use writan_server::mux::{self, Opener};

/// A helper process and the opener of its streams.
pub struct Helper {
    pub child: Child,
    pub open: Opener,
}

/// Starts `helper serve` with `home` as its home, and waits until it says it's ready.
pub async fn serve(helper: &Path, home: &Path) -> Helper {
    let mut child = Command::new(helper)
        .arg("serve")
        .env("HOME", home)
        .env_remove("XDG_DATA_HOME")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    while line.trim() != "WRITAN-SERVER ready" {
        line.clear();
        assert_ne!(out.read_line(&mut line).await.unwrap(), 0);
    }
    let (open, drive) = mux::client(tokio::io::join(out, child.stdin.take().unwrap()));
    tokio::spawn(drive);
    Helper { child, open }
}
