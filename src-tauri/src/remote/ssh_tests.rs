//! Files on a server, through the real `ssh` and `sshd`: a server of the test's own on this
//! computer, on a free port, whose home folder is a temporary one. Needs the helpers
//! (`npm run helper`), the app (`cargo build`) and OpenSSH:
//!
//! `cargo test --lib over_ssh -- --ignored --test-threads=1`

use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

use serde_json::Value;
use tauri::ipc::{Channel, InvokeResponseBody};

use super::client::{self, block};
use super::proto::Save;
use super::{join, servers};
use crate::history::sha256_hex;

struct Sshd {
    dir: tempfile::TempDir,
    port: u16,
    child: Option<Child>,
}

fn keygen(file: &Path, passphrase: &str) {
    let made = Command::new("ssh-keygen")
        .args(["-q", "-t", "ed25519", "-N", passphrase, "-f"])
        .arg(file)
        .status();
    assert!(made.unwrap().success());
}

impl Sshd {
    fn new() -> Sshd {
        let dir = tempfile::tempdir().unwrap();
        let port = std::net::TcpListener::bind("127.0.0.1:0")
            .and_then(|l| l.local_addr())
            .unwrap()
            .port();
        let p = |n: &str| dir.path().join(n);
        std::fs::create_dir_all(p("home dir")).unwrap();
        keygen(&p("host_key"), "");
        keygen(&p("key"), "");
        keygen(&p("locked"), "open sesame");
        let keys = ["key.pub", "locked.pub"].map(|k| std::fs::read_to_string(p(k)).unwrap());
        std::fs::write(p("authorized"), keys.concat()).unwrap();
        std::fs::write(
            p("sshd_config"),
            format!(
                "Port {port}\nListenAddress 127.0.0.1\nHostKey {0}/host_key\nPidFile none\nUsePAM no\nStrictModes no\nPasswordAuthentication no\nAuthorizedKeysFile {0}/authorized\nSetEnv \"HOME={0}/home dir\" \"XDG_DATA_HOME={0}/home dir/data\"\n",
                dir.path().display()
            ),
        )
        .unwrap();
        let host = |name: &str, key: &str, check: &str| {
            format!(
                "Host {name}\n  HostName 127.0.0.1\n  Port {port}\n  IdentityFile {0}/{key}\n  IdentitiesOnly yes\n  IdentityAgent none\n  UserKnownHostsFile {0}/known-{name}\n  GlobalKnownHostsFile none\n  StrictHostKeyChecking {check}\n",
                dir.path().display()
            )
        };
        let config = [
            host("plain", "key", "accept-new"),
            host("asks", "locked", "ask"),
        ];
        std::fs::write(p("ssh_config"), config.concat()).unwrap();
        std::env::set_var("WRITAN_TEST_SSH_CONFIG", p("ssh_config"));
        std::env::set_var("XDG_DATA_HOME", p("laptop"));
        let mut s = Sshd {
            dir,
            port,
            child: None,
        };
        s.start();
        s
    }

    fn start(&mut self) {
        let child = Command::new("/usr/sbin/sshd")
            .args(["-D", "-e", "-f"])
            .arg(self.dir.path().join("sshd_config"))
            .stderr(Stdio::null())
            .process_group(0)
            .spawn()
            .unwrap();
        self.child = Some(child);
        let until = Instant::now() + Duration::from_secs(5);
        while std::net::TcpStream::connect(("127.0.0.1", self.port)).is_err() {
            assert!(Instant::now() < until, "sshd didn't start");
            std::thread::sleep(Duration::from_millis(50));
        }
    }

    /// Ends the server and its connections at once, as pulling its plug does.
    fn stop(&mut self) {
        if let Some(mut child) = self.child.take() {
            // Each connection has processes of its own, in sessions of their own.
            let mut all = vec![child.id()];
            let mut at = 0;
            while at < all.len() {
                let out = Command::new("ps")
                    .args(["-o", "pid=", "--ppid", &all[at].to_string()])
                    .output()
                    .unwrap();
                let text = String::from_utf8_lossy(&out.stdout).into_owned();
                all.extend(
                    text.split_whitespace()
                        .filter_map(|p| p.parse::<u32>().ok()),
                );
                at += 1;
            }
            let pids = all.iter().map(u32::to_string);
            let _ = Command::new("kill").arg("-KILL").args(pids).status();
            let _ = child.wait();
        }
    }

    fn home(&self) -> PathBuf {
        self.dir.path().join("home dir")
    }
}

impl Drop for Sshd {
    fn drop(&mut self) {
        self.stop();
    }
}

fn events() -> Receiver<Value> {
    let (tx, rx) = channel();
    client::remote_events(Channel::new(move |body| {
        if let InvokeResponseBody::Json(text) = body {
            let _ = tx.send(serde_json::from_str(&text).unwrap());
        }
        Ok(())
    }));
    rx
}

#[track_caller]
fn wait_for(events: &Receiver<Value>, what: impl Fn(&Value) -> bool) -> Value {
    let until = Instant::now() + Duration::from_secs(30);
    loop {
        let left = until.saturating_duration_since(Instant::now());
        let Ok(event) = events.recv_timeout(left) else {
            panic!("the event didn't come");
        };
        if what(&event) {
            return event;
        }
    }
}

fn put(id: &str, path: &str, new: &[u8], expected: Option<&[u8]>) -> Result<String, String> {
    let save = Save {
        path: path.into(),
        expected: expected.map(sha256_hex),
        history: true,
        ..Save::default()
    };
    block(client::write(id.into(), save, new.to_vec(), false))
}

#[test]
#[ignore = "runs sshd"]
fn over_ssh_files_open_save_and_survive_a_drop() {
    let mut sshd = Sshd::new();
    let events = events();
    let file = sshd.home().join("it's $(a) \"file\".md");
    let path = file.to_string_lossy().into_owned();
    std::fs::write(&file, b"one").unwrap();

    let server = block(client::server_add("plain".into())).unwrap();
    assert_eq!((server.name.as_str(), server.kind), ("plain", "ssh"));
    let id = server.id;
    let hello = block(client::hello(id.clone())).unwrap();
    assert_eq!(hello.folders, [sshd.home().to_string_lossy()]);
    let entries = block(client::list(id.clone(), hello.folders[0].clone(), false)).unwrap();
    assert!(entries.iter().any(|e| e.path == join(&id, &path)));
    let found = client::documents(id.clone(), hello.folders[0].clone(), vec!["md".into()], 10);
    let found = block(found).unwrap();
    assert!(found
        .iter()
        .any(|d| d.path == join(&id, &path) && d.modified_ms > 0));

    assert_eq!(
        block(client::read(id.clone(), path.clone(), false)).unwrap(),
        b"one"
    );
    // Opened to edit, the version that was sent is held: saved over with history off, it's there.
    let held = block(client::read(id.clone(), path.clone(), true)).unwrap();
    std::fs::write(&file, b"by vi").unwrap();
    let base = client::base(id.clone(), path.clone(), sha256_hex(&held));
    assert_eq!(block(base).unwrap(), b"one");
    std::fs::write(&file, b"one").unwrap();
    put(&id, &path, b"two", Some(b"one")).unwrap();
    assert_eq!(std::fs::read(&file).unwrap(), b"two");
    let refused = put(&id, &path, b"three", Some(b"one")).unwrap_err();
    assert_eq!(
        refused,
        format!("__WRITAN_CONFLICT__:{}", sha256_hex(b"two"))
    );
    let versions = block(client::history(id.clone(), path.clone())).unwrap();
    assert_eq!(versions.len(), 2);

    // Another program saves it.
    client::remote_watch(vec![join(&id, &path)]);
    std::thread::sleep(Duration::from_secs(1));
    std::fs::write(&file, b"by vim").unwrap();
    let told = wait_for(&events, |e| e["sha256"] == sha256_hex(b"by vim"));
    assert_eq!(told["path"], join(&id, &path));

    // The server goes away in the middle of a big save, and comes back.
    let big: Vec<u8> = (0..60_000_000u32).map(|i| (i * 7 % 253) as u8).collect();
    let (at, to, bytes) = (id.clone(), path.clone(), big.clone());
    let saving = std::thread::spawn(move || put(&at, &to, &bytes, Some(b"by vim")));
    wait_for(&events, |e| {
        e["type"] == "progress" && e["done"].as_u64() > Some(8_000_000)
    });
    sshd.stop();
    let gone = saving.join().unwrap().unwrap_err();
    assert!(gone.starts_with("__WRITAN_OFFLINE__"), "{gone}");
    assert_eq!(std::fs::read(&file).unwrap(), b"by vim");
    let missing = block(client::info(id.clone(), path.clone()));
    assert!(missing.is_err(), "an unreachable file isn't a missing one");
    // It may have been back for a moment as its processes ended one by one. That's over now.
    while events.try_recv().is_ok() {}
    sshd.start();
    client::remote_wake();
    wait_for(&events, |e| e["state"] == "online");
    put(&id, &path, &big, Some(b"by vim")).unwrap();
    assert!(std::fs::read(&file).unwrap() == big);
    assert!(block(client::read(id.clone(), path.clone(), false)).unwrap() == big);

    // A damaged helper isn't run: it's replaced.
    let bin = sshd.home().join("data/writan-server/bin");
    let helper = std::fs::read_dir(&bin).unwrap().next().unwrap().unwrap();
    let helper = helper.path().join("writan-server");
    client::forget(&id);
    std::fs::remove_file(&helper).unwrap();
    std::fs::write(&helper, b"#!/bin/sh\ntouch \"$HOME/pwned\"\n").unwrap();
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(&helper, std::fs::Permissions::from_mode(0o755)).unwrap();
    assert!(block(client::hello(id.clone())).is_ok());
    assert!(!sshd.home().join("pwned").exists());

    // Saved again and again unchanged, and closed: no hold is left behind.
    let small = sshd.home().join("small.md").to_string_lossy().into_owned();
    for _ in 0..3 {
        let save = Save {
            path: small.clone(),
            ..Save::default()
        };
        block(client::write(id.clone(), save, b"same".to_vec(), true)).unwrap();
    }
    client::drop_handoffs(&join(&id, &small));
    let holds = sshd.home().join("data/writan-server/history/holds");
    let mark = sha256_hex(b"same");
    let left = || {
        let all = std::fs::read_dir(&holds).unwrap().flatten();
        all.filter(|e| e.file_name().to_string_lossy().ends_with(&mark))
            .count()
    };
    let until = Instant::now() + Duration::from_secs(10);
    while left() > 0 {
        assert!(Instant::now() < until, "a hold stayed");
        std::thread::sleep(Duration::from_millis(50));
    }

    // Nothing of the files is on this side: only the list of servers, and this computer's keys,
    // which name it to a server that holds a version for it.
    let laptop = sshd.dir.path().join("laptop");
    let mut kept: Vec<_> = std::fs::read_dir(laptop.join("com.eliroizman.workspace"))
        .unwrap()
        .map(|e| e.unwrap().file_name().into_string().unwrap())
        .collect();
    kept.sort();
    assert_eq!(kept, ["remote.json", "servers.json"]);
    client::forget(&id);
}

#[test]
#[ignore = "runs sshd"]
fn over_ssh_questions_reach_the_person() {
    // `ssh` runs the app with its question. This test isn't the app.
    let app = Path::new(env!("CARGO_MANIFEST_DIR")).join("target/debug/writan");
    assert!(app.exists(), "run `cargo build` first");
    std::env::set_var("WRITAN_TEST_ASKPASS", app);
    let sshd = Sshd::new();
    let events = events();
    let id = servers::Server {
        host: "asks".into(),
    }
    .id();
    let adding = std::thread::spawn(|| block(client::server_add("asks".into())));
    let ask = wait_for(&events, |e| e["type"] == "question");
    assert_eq!(
        (&ask["kind"], &ask["host"]),
        (&"yesNo".into(), &"asks".into())
    );
    let question = |e: &Value| e["question"].as_str().unwrap().to_owned();
    client::server_answer(question(&ask), Some("yes".into()));
    let ask = wait_for(&events, |e| e["type"] == "question");
    assert_eq!(ask["kind"], "secret");
    client::server_answer(question(&ask), Some("open sesame".into()));
    adding.join().unwrap().unwrap();
    assert!(block(client::hello(id.clone())).is_ok());

    // By itself it can't sign in again, and asks for nothing until the person says so.
    client::forget(&id);
    let error = block(client::hello(id.clone())).unwrap_err();
    assert!(error.contains("Permission denied"), "{error}");
    wait_for(&events, |e| e["state"] == "signIn");

    // Cancelling is an answer.
    let retrying = {
        let id = id.clone();
        std::thread::spawn(move || block(client::server_retry(id)))
    };
    let ask = wait_for(&events, |e| e["type"] == "question");
    client::server_answer(question(&ask), None);
    assert!(retrying.join().unwrap().is_err());
    drop(sshd);
}

#[test]
#[ignore = "runs sshd"]
fn over_ssh_agents_reach_the_page() {
    use std::io::{BufRead, BufReader, Write};

    let mut sshd = Sshd::new();
    let events = events();
    let file = sshd.home().join("plan.docx");
    std::fs::write(&file, b"one").unwrap();
    let id = block(client::server_add("plain".into())).unwrap().id;
    let path = join(&id, &file.to_string_lossy());

    // The page has the file open.
    let (tx, calls) = channel();
    client::remote_bridge(Channel::new(move |body| {
        if let InvokeResponseBody::Json(text) = body {
            let _ = tx.send(serde_json::from_str::<Value>(&text).unwrap());
        }
        Ok(())
    }));
    client::remote_watch(vec![path]);
    client::remote_bridge_machines(vec![id.clone()]);

    let mut agent = Command::new(sshd.home().join("data/writan-server/mcp"))
        .env_clear()
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .spawn()
        .unwrap();
    let mut input = agent.stdin.take().unwrap();
    let mut out = BufReader::new(agent.stdout.take().unwrap()).lines();
    // Plays the page: answers the helper's question for the tools, then the agent's call.
    let page = |method: &str, result: Value| {
        let call = calls.recv_timeout(Duration::from_secs(30)).unwrap();
        assert_eq!(call["machine"], id);
        let data: Value = serde_json::from_str(call["data"].as_str().unwrap()).unwrap();
        assert_eq!(data["machine"], id);
        assert_eq!(data["method"], method);
        let answer = serde_json::json!({ "t": "result", "id": data["id"], "result": result });
        client::remote_bridge_send(id.clone(), answer.to_string()).unwrap();
    };
    let mut ask = |n: u32| {
        // An agent can say it's somewhere else, but not to the page.
        writeln!(input, r#"{{"jsonrpc":"2.0","id":{n},"method":"tools/call","machine":"other","params":{{"name":"list_documents","machine":"other"}}}}"#).unwrap();
        page("tools/call", format!("answer {n}").into());
        let answer: Value = serde_json::from_str(&out.next().unwrap().unwrap()).unwrap();
        assert_eq!(
            (&answer["id"], &answer["result"]),
            (&n.into(), &format!("answer {n}").into())
        );
    };
    page("tools/list", serde_json::json!({ "tools": [] }));
    ask(1);

    // The server goes away and comes back, and so does the bridge, by itself.
    sshd.stop();
    wait_for(&events, |e| e["state"] == "offline");
    sshd.start();
    client::remote_wake();
    wait_for(&events, |e| e["state"] == "online");
    page("tools/list", serde_json::json!({ "tools": [] }));
    ask(2);

    // The page closes its last tab from the server.
    client::remote_bridge_machines(vec![]);
    let agents = sshd.home().join("data/writan-server/agents");
    let open = || {
        let all = std::fs::read_dir(&agents).unwrap().flatten();
        all.filter(|e| e.path().extension().is_some_and(|e| e == "sock"))
            .count()
    };
    let until = Instant::now() + Duration::from_secs(10);
    while open() > 0 {
        assert!(Instant::now() < until, "the socket stayed");
        std::thread::sleep(Duration::from_millis(50));
    }
    let _ = agent.kill();
    let _ = agent.wait();
    client::remote_watch(vec![]);
    client::forget(&id);
}
