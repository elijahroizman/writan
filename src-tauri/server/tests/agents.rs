//! An agent on a server (`writan-server mcp`) reaching the app through the helper of its connection
//! (`writan-server serve`). The test is the app.
#![cfg(target_os = "linux")]

use std::os::unix::fs::PermissionsExt;
use std::path::{Path, PathBuf};
use std::process::Stdio;
use std::time::Duration;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader, Lines};
use tokio::process::{Child, ChildStdin, ChildStdout, Command};
use writan_server::mux::{self, Opener};
use writan_server::proto::{self, Response, MAX_ANSWER, MAX_BRIDGE};

const HELPER: &str = env!("CARGO_BIN_EXE_writan-server");

/// A laptop's connection, with its helper.
struct Laptop {
    child: Child,
    open: Opener,
}

async fn connect(helper: &Path, home: &Path) -> Laptop {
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
    Laptop { child, open }
}

/// The page's end of a bridge.
struct Page(mux::Stream);

impl Page {
    /// Opens a bridge and lists one tool on it, called `tool`.
    async fn open(laptop: &Laptop, tool: &str) -> Page {
        let mut s = laptop.open.open().await.unwrap();
        proto::write_json(&mut s, &json!({ "op": "bridge" }))
            .await
            .unwrap();
        let r: Response = proto::read_json(&mut s, MAX_ANSWER).await.unwrap();
        assert_eq!(r.error, None);
        let mut page = Page(s);
        let ask = page.next().await;
        assert_eq!(ask["method"], "tools/list");
        page.answer(&ask, json!({ "tools": [{ "name": tool }] }))
            .await;
        page
    }

    async fn next(&mut self) -> Value {
        let msg = proto::read_json(&mut self.0, MAX_BRIDGE);
        tokio::time::timeout(Duration::from_secs(10), msg)
            .await
            .expect("nothing came to the page")
            .unwrap()
    }

    async fn answer(&mut self, call: &Value, result: Value) {
        let msg = json!({ "t": "result", "id": call["id"], "result": result });
        proto::write_json(&mut self.0, &msg).await.unwrap();
        self.0.flush().await.unwrap();
    }
}

struct Agent {
    _child: Child,
    input: ChildStdin,
    out: Lines<BufReader<ChildStdout>>,
}

impl Agent {
    /// Starts the command an agent is set up with, without the environment it was installed in.
    fn start(home: &Path) -> Agent {
        let mut child = Command::new(home.join(".local/share/writan-server/mcp"))
            .env_clear()
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .kill_on_drop(true)
            .spawn()
            .unwrap();
        Agent {
            input: child.stdin.take().unwrap(),
            out: BufReader::new(child.stdout.take().unwrap()).lines(),
            _child: child,
        }
    }

    async fn send(&mut self, id: u64, method: &str, params: Value) {
        let msg = json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params });
        let line = format!("{msg}\n");
        self.input.write_all(line.as_bytes()).await.unwrap();
    }

    async fn next(&mut self) -> Value {
        let line = tokio::time::timeout(Duration::from_secs(10), self.out.next_line());
        let line = line.await.expect("nothing came to the agent").unwrap();
        serde_json::from_str(&line.expect("the server ended")).unwrap()
    }

    async fn ask(&mut self, id: u64, method: &str, params: Value) -> Value {
        self.send(id, method, params).await;
        let answer = self.next().await;
        assert_eq!(answer["id"], id);
        answer
    }

    async fn initialize(&mut self) -> Value {
        let params =
            json!({ "protocolVersion": "2025-06-18", "clientInfo": { "name": "claude-code" } });
        let answer = self.ask(1, "initialize", params).await;
        let note = b"{\"jsonrpc\":\"2.0\",\"method\":\"notifications/initialized\"}\n";
        self.input.write_all(note).await.unwrap();
        answer
    }
}

fn sockets(home: &Path) -> Vec<PathBuf> {
    std::fs::read_dir(home.join(".local/share/writan-server/agents"))
        .into_iter()
        .flatten()
        .map(|e| e.unwrap().path())
        .filter(|p| p.extension().is_some_and(|e| e == "sock"))
        .collect()
}

async fn until(what: &str, mut done: impl FnMut() -> bool) {
    for _ in 0..200 {
        if done() {
            return;
        }
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
    panic!("{what}");
}

/// Waits until the helper has kept the tool list with `tool` in it.
async fn kept(home: &Path, tool: &str) {
    let file = home.join(".local/share/writan-server/agents/tools.json");
    until("the tools weren't kept", || {
        std::fs::read_to_string(&file).is_ok_and(|t| t.contains(tool))
    })
    .await;
}

fn says_nothing_is_open(answer: &Value) -> bool {
    answer["result"]["isError"] == true
        && answer["result"]["content"][0]["text"]
            .as_str()
            .is_some_and(|t| t.starts_with("Writan has no file from this server open"))
}

#[tokio::test(flavor = "multi_thread")]
async fn an_agent_reaches_the_app() {
    let home = tempfile::Builder::new()
        .prefix("it's $(home) ")
        .tempdir()
        .unwrap();
    let home = home.path();
    let mut laptop = connect(Path::new(HELPER), home).await;
    let mut agent = Agent::start(home);

    // Before any app has opened a file from here.
    let hello = agent.initialize().await;
    assert_eq!(hello["result"]["protocolVersion"], "2025-06-18");
    assert_eq!(hello["result"]["serverInfo"]["name"], "writan");
    assert!(hello["result"]["instructions"]
        .as_str()
        .unwrap()
        .contains("list_documents"));
    let listed = agent.ask(2, "tools/list", json!({})).await;
    assert_eq!(listed["result"]["tools"], json!([]));
    let call = json!({ "name": "list_documents", "arguments": { "a": 1 } });
    let answer = agent.ask(3, "tools/call", call.clone()).await;
    assert!(says_nothing_is_open(&answer), "{answer}");
    assert_eq!(sockets(home), Vec::<PathBuf>::new());

    // The app opens one, and the agent hears that there are tools now.
    let mut page = Page::open(&laptop, "one").await;
    let note = agent.next().await;
    assert_eq!(note["method"], "notifications/tools/list_changed");
    let listed = agent.ask(4, "tools/list", json!({})).await;
    assert_eq!(listed["result"]["tools"][0]["name"], "one");

    // Only this account can reach it.
    let socket = sockets(home).remove(0);
    let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
    assert_eq!(mode(&socket), 0o600);
    assert_eq!(mode(socket.parent().unwrap()), 0o700);

    // Two calls at once, answered in the other order.
    agent.send(5, "tools/call", call.clone()).await;
    let first = page.next().await;
    assert_eq!(
        (&first["t"], &first["method"], &first["params"]),
        (&json!("call"), &json!("tools/call"), &call)
    );
    assert_eq!(first["client"], "claude-code");
    assert_eq!(first["local"], true);
    agent.send(6, "tools/call", call.clone()).await;
    let second = page.next().await;
    assert_eq!(first["session"], second["session"]);
    page.answer(&second, json!("two")).await;
    assert_eq!(
        agent.next().await,
        json!({ "jsonrpc": "2.0", "id": 6, "result": "two" })
    );
    page.answer(&first, json!("one")).await;
    assert_eq!(agent.next().await["result"], "one");
    let unknown = agent.ask(7, "resources/list", json!({})).await;
    assert_eq!(unknown["error"]["code"], -32601);

    // The laptop goes away with a call on its way.
    agent.send(8, "tools/call", call.clone()).await;
    page.next().await;
    laptop.child.kill().await.unwrap();
    let lost = agent.next().await;
    assert_eq!(
        (&lost["id"], &lost["error"]["code"]),
        (&json!(8), &json!(-32603))
    );
    let answer = agent.ask(9, "tools/call", call.clone()).await;
    assert!(says_nothing_is_open(&answer), "{answer}");
    let listed = agent.ask(10, "tools/list", json!({})).await;
    assert_eq!(listed["result"]["tools"][0]["name"], "one");

    // It comes back. The killed helper's socket is cleared away, the agent keeps its session, and
    // no call has an id from before.
    assert_eq!(sockets(home), std::slice::from_ref(&socket));
    let laptop = connect(Path::new(HELPER), home).await;
    let mut page = Page::open(&laptop, "one").await;
    assert!(!socket.exists());
    assert_eq!(sockets(home).len(), 1);
    agent.send(11, "tools/call", call.clone()).await;
    let again = page.next().await;
    assert_eq!(again["session"], first["session"]);
    assert!(again["id"].as_u64() > first["id"].as_u64());
    page.answer(&again, json!("back")).await;
    assert_eq!(agent.next().await["result"], "back");

    // The agent ends, and the page hears of it.
    drop(agent);
    let end = page.next().await;
    assert_eq!(end, json!({ "t": "end", "session": first["session"] }));

    // The page closes its last tab from here.
    drop(page);
    until("the socket stayed", || sockets(home).is_empty()).await;
}

#[tokio::test(flavor = "multi_thread")]
async fn the_app_that_opened_a_file_last_gets_the_calls() {
    // Too long for a socket's path.
    let home = tempfile::Builder::new()
        .prefix(&"long".repeat(20))
        .tempdir()
        .unwrap();
    let home = home.path();
    let bin = home.join(".local/share/writan-server/bin");
    // Two versions of the app, each with a helper of its own.
    let helpers = ["a", "b"].map(|version| {
        let dir = bin.join(version.repeat(64));
        std::fs::create_dir_all(&dir).unwrap();
        let helper = dir.join("writan-server");
        std::fs::copy(HELPER, &helper).unwrap();
        helper
    });
    let command = || std::fs::read_to_string(home.join(".local/share/writan-server/mcp")).unwrap();
    let old = connect(&helpers[0], home).await;
    assert!(command().contains(helpers[0].to_str().unwrap()));
    let new = connect(&helpers[1], home).await;
    assert!(command().contains(helpers[1].to_str().unwrap()));

    let mut agent = Agent::start(home);
    agent.initialize().await;
    let mut first = Page::open(&new, "from-new").await;
    kept(home, "from-new").await;
    agent.send(2, "tools/call", json!({ "name": "x" })).await;
    let waiting = first.next().await;

    let mut second = Page::open(&old, "from-old").await;
    kept(home, "from-old").await;
    let listed = agent.ask(3, "tools/list", json!({})).await;
    assert_eq!(listed["result"]["tools"][0]["name"], "from-old");
    agent.send(4, "tools/call", json!({ "name": "y" })).await;
    let call = second.next().await;
    assert_eq!(call["params"]["name"], "y");
    second.answer(&call, json!("second")).await;
    assert_eq!(agent.next().await["result"], "second");
    // The other one still answers what it was asked.
    first.answer(&waiting, json!("first")).await;
    assert_eq!(agent.next().await["result"], "first");

    // The newest closes its files, so calls go to the other one again.
    drop(second);
    until("the socket stayed", || sockets(home).len() == 1).await;
    agent.send(5, "tools/call", json!({ "name": "z" })).await;
    let call = first.next().await;
    assert_eq!(call["params"]["name"], "z");
    first.answer(&call, json!("first again")).await;
    assert_eq!(agent.next().await["result"], "first again");
}
