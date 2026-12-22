//! Lets AI agents on this computer work in the documents that Writan, on someone else's screen, has
//! open from it (docs/internals/servers.md).
//!
//! Two processes of the helper take part. `writan-server mcp`, which the agent starts, speaks MCP
//! on standard input and output (`mcp`). `writan-server serve`, at the end of the app's connection,
//! passes its calls to the app (`bridge`). Between them is a Unix socket in `agents/`, in Writan's
//! folder, which only this account can open. It's there while the app has the bridge open, so the
//! newest socket belongs to the app that opened a file from here last.
//!
//! On the socket, frames (`proto.rs`) carry JSON: `{ id, session, client, params }` for a tool call,
//! and `{ id, result }` or `{ id, error }` for its answer. The two ends may be different versions of
//! the helper, so these have to stay as they are.
//!
//! Nothing here opens a file. An agent reaches the page's tools, as one on a paired computer does,
//! and the page takes it for an agent on the server it's connected to, whatever the agent says.

use std::collections::{HashMap, HashSet};
use std::ffi::OsStr;
use std::fs;
use std::io::{ErrorKind, Write};
use std::os::fd::AsRawFd;
use std::os::unix::ffi::OsStrExt;
use std::os::unix::fs::{DirBuilderExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, AsyncRead, AsyncWrite, AsyncWriteExt, BufReader};
use tokio::net::{UnixListener, UnixStream};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio::sync::oneshot;
use tokio::task::JoinSet;
use writan_server::history::sha256_hex;
use writan_server::mcp::{self, CALL_TIMEOUT};
use writan_server::proto::{self, Response, MAX_BRIDGE};

/// An agent's message bigger than this is refused, as over HTTP.
const MAX_MESSAGE: usize = 8 << 20;

/// How often `mcp` looks whether the list of tools has changed.
const LOOK: Duration = Duration::from_secs(3);

/// The bridge's own question for the page's tools. No agent's call has this id.
const TOOLS_ID: u64 = 0;

const NOTHING_OPEN: &str = "Writan has no file from this server open, or lost its connection to it. Ask your person to open one in Writan on their computer, then try again.";

fn folder(data: &Path) -> PathBuf {
    data.join("agents")
}

fn lock<T>(m: &Mutex<T>) -> MutexGuard<'_, T> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

/// Puts `bytes` at `path` in one step, unless they're there already.
fn put(path: &Path, bytes: &[u8], mode: u32) -> std::io::Result<()> {
    if fs::read(path).is_ok_and(|now| now == bytes) {
        return Ok(());
    }
    let dir = path.parent().ok_or(ErrorKind::InvalidInput)?;
    let mut new = tempfile::NamedTempFile::new_in(dir)?;
    new.write_all(bytes)?;
    new.as_file()
        .set_permissions(fs::Permissions::from_mode(mode))?;
    new.persist(path)?;
    Ok(())
}

/// Makes `<data>/mcp`, the command agents are set up with, start this helper. Each version of the
/// helper has a folder of its own, so its own path would change with every update.
pub fn install_command(data: &Path) -> std::io::Result<()> {
    let quoted = |p: &OsStr| {
        let mut out = b"'".to_vec();
        for b in p.as_bytes() {
            match b {
                b'\'' => out.extend(b"'\\''"),
                b => out.push(*b),
            }
        }
        out.push(b'\'');
        out
    };
    // The folder goes along because agents start their servers without most of the environment.
    let script = [
        b"#!/bin/sh\n# Writan's MCP server for AI agents on this computer. Writan replaces this file.\nexec "
            .as_slice(),
        &quoted(std::env::current_exe()?.as_os_str()),
        b" mcp ",
        &quoted(data.as_os_str()),
        b"\n",
    ]
    .concat();
    put(&data.join("mcp"), &script, 0o700)
}

/// Whether the process at the other end runs as this account. The folder keeps others out already.
fn ours(stream: &UnixStream) -> bool {
    let me = UnixStream::pair().and_then(|(a, _)| a.peer_cred());
    matches!((stream.peer_cred(), me), (Ok(other), Ok(me)) if other.uid() == me.uid())
}

// ── The helper's end, `writan-server serve`

/// The start of the names of this computer's sockets. A home folder may be on several computers,
/// where another one's socket looks like one whose helper is gone.
fn here() -> String {
    let name = fs::read("/proc/sys/kernel/hostname")
        .or_else(|_| fs::read("/etc/hostname"))
        .unwrap_or_default();
    format!("{}-", &sha256_hex(name.trim_ascii())[..8])
}

/// A bridge's socket, gone with it.
struct Listening {
    socket: UnixListener,
    path: PathBuf,
}

impl Drop for Listening {
    fn drop(&mut self) {
        let _ = fs::remove_file(&self.path);
    }
}

fn listen(data: &Path) -> std::io::Result<Listening> {
    static NEXT: AtomicU64 = AtomicU64::new(1);
    let dir = folder(data);
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(&dir)?;
    fs::set_permissions(&dir, fs::Permissions::from_mode(0o700))?;
    // One helper at a time, since another one's socket refuses connections until it listens.
    let one = fs::File::open(&dir)?;
    let _ = one.lock();
    let here = here();
    for path in sockets(data) {
        let mine = path
            .file_name()
            .is_some_and(|n| n.to_string_lossy().starts_with(&here));
        let gone = || {
            reachable(&path)
                .and_then(|(_dir, short)| std::os::unix::net::UnixStream::connect(short))
                .is_err_and(|e| e.kind() == ErrorKind::ConnectionRefused)
        };
        // Its helper was killed.
        if mine && gone() {
            let _ = fs::remove_file(&path);
        }
    }
    let n = NEXT.fetch_add(1, Ordering::Relaxed);
    let path = dir.join(format!("{here}{}-{n}.sock", std::process::id()));
    let (_dir, short) = reachable(&path)?;
    let listening = Listening {
        socket: UnixListener::bind(short)?,
        path,
    };
    fs::set_permissions(&listening.path, fs::Permissions::from_mode(0o600))?;
    Ok(listening)
}

/// `path` for the system, which takes a socket's path only up to 107 bytes: a longer one goes by its
/// open folder, for as long as the file here is.
fn reachable(path: &Path) -> std::io::Result<(Option<fs::File>, PathBuf)> {
    let (Some(dir), Some(name), true) = (
        path.parent(),
        path.file_name(),
        path.as_os_str().len() > 107,
    ) else {
        return Ok((None, path.to_path_buf()));
    };
    let dir = fs::File::open(dir)?;
    let short = Path::new("/proc/self/fd")
        .join(dir.as_raw_fd().to_string())
        .join(name);
    Ok((Some(dir), short))
}

/// The sockets of open bridges, the one that opened last first.
fn sockets(data: &Path) -> Vec<PathBuf> {
    let mut all: Vec<(SystemTime, PathBuf)> = fs::read_dir(folder(data))
        .into_iter()
        .flatten()
        .flatten()
        .map(|e| e.path())
        .filter(|p| p.extension() == Some(OsStr::new("sock")))
        .filter_map(|p| Some((fs::metadata(&p).ok()?.modified().ok()?, p)))
        .collect();
    all.sort_by(|a, b| b.cmp(a));
    all.into_iter().map(|(_, p)| p).collect()
}

/// A tool call from `mcp`.
#[derive(Serialize, Deserialize)]
struct Asked {
    id: u64,
    /// Names the agent's session for the page, also after its connection to the helper changes.
    session: String,
    /// What the agent calls itself (`clientInfo.name`).
    client: String,
    params: Value,
}

/// Calls the page owes an answer: which connection each came on, and its id there.
type Owed = Arc<Mutex<HashMap<u64, (u64, u64, UnboundedSender<Vec<u8>>)>>>;

/// Passes agents' calls to the app at the other end of this stream until either side ends it.
pub async fn bridge(
    data: &Path,
    recv: &mut (impl AsyncRead + Unpin),
    send: &mut (impl AsyncWrite + Unpin),
) {
    let listening = listen(data);
    let answer = Response {
        value: json!(listening.is_ok()),
        error: listening
            .as_ref()
            .err()
            .map(|e| format!("Agents on this server can't reach Writan: {e}")),
        code: None,
    };
    let told = proto::write_json(send, &answer).await.is_ok() && send.flush().await.is_ok();
    let Ok(listening) = listening else {
        let _ = send.shutdown().await;
        return;
    };
    if !told {
        return;
    }
    let owed: Owed = Arc::default();
    let (to_page, mut queue) = unbounded_channel::<String>();
    // Kept for agents that ask while no app is connected.
    let _ = to_page.send(
        json!({
            "t": "call", "id": TOOLS_ID, "session": "", "agent": null, "ask": null, "client": "",
            "local": false, "method": "tools/list", "params": null,
        })
        .to_string(),
    );
    let accept = async {
        let mut agents = JoinSet::new();
        for connection in 1..=u64::MAX {
            match listening.socket.accept().await {
                Ok((stream, _)) if ours(&stream) => {
                    agents.spawn(agent(connection, stream, to_page.clone(), owed.clone()));
                }
                Ok(_) => {}
                Err(_) => tokio::time::sleep(Duration::from_millis(200)).await,
            }
            while agents.try_join_next().is_some() {}
        }
    };
    let writer = async {
        while let Some(text) = queue.recv().await {
            if proto::write_frame(send, text.as_bytes()).await.is_err()
                || send.flush().await.is_err()
            {
                break;
            }
        }
    };
    let reader = async {
        while let Ok(Some(frame)) = proto::read_frame(recv, MAX_BRIDGE).await {
            if let Ok(msg) = serde_json::from_slice(&frame) {
                from_page(data, msg, &owed);
            }
        }
    };
    tokio::select! {
        () = accept => {}
        () = writer => {}
        () = reader => {}
    }
    // The agents' connections close with `accept`, so what they still wait for fails at once.
}

fn from_page(data: &Path, mut msg: Value, owed: &Owed) {
    let keep = |tools: &Value| {
        if tools.is_array() {
            let _ = put(
                &folder(data).join("tools.json"),
                tools.to_string().as_bytes(),
                0o600,
            );
        }
    };
    if msg["t"] == "tools" {
        return keep(&msg["tools"]);
    }
    let Some(id) = msg["id"].as_u64().filter(|_| msg["t"] == "result") else {
        return;
    };
    if id == TOOLS_ID {
        return keep(&msg["result"]["tools"]);
    }
    let Some((_, id, to)) = lock(owed).remove(&id) else {
        return;
    };
    let mut answer = json!({ "id": id });
    for part in ["result", "error"] {
        if let Some(value) = msg.get_mut(part) {
            answer[part] = value.take();
        }
    }
    let _ = to.send(answer.to_string().into_bytes());
}

/// The next call's id for the page. They start at the time in microseconds, since each connection
/// has a helper of its own, and an answer to a call from before a drop may come after it.
static NEXT_CALL: LazyLock<AtomicU64> = LazyLock::new(|| {
    let now = SystemTime::now().duration_since(UNIX_EPOCH);
    AtomicU64::new(1 + now.unwrap_or_default().as_micros() as u64)
});

/// One agent's connection, for as long as the agent runs.
async fn agent(connection: u64, stream: UnixStream, to_page: UnboundedSender<String>, owed: Owed) {
    let (mut recv, mut send) = stream.into_split();
    let (tx, mut answers) = unbounded_channel::<Vec<u8>>();
    let mut sessions = HashSet::new();
    let writer = async {
        while let Some(frame) = answers.recv().await {
            if proto::write_frame(&mut send, &frame).await.is_err() {
                break;
            }
        }
    };
    let reader = async {
        while let Ok(asked) = proto::read_json::<Asked>(&mut recv, MAX_BRIDGE).await {
            let id = NEXT_CALL.fetch_add(1, Ordering::Relaxed);
            lock(&owed).insert(id, (connection, asked.id, tx.clone()));
            let call = json!({
                "t": "call", "id": id, "session": asked.session, "agent": null, "ask": null,
                // Whatever reaches this socket runs on this computer.
                "client": asked.client, "local": true, "method": "tools/call", "params": asked.params,
            });
            sessions.insert(asked.session);
            if to_page.send(call.to_string()).is_err() {
                break;
            }
        }
    };
    tokio::select! {
        () = writer => {}
        () = reader => {}
    }
    lock(&owed).retain(|_, (from, ..)| *from != connection);
    // The agent ended, so it leaves its documents.
    for session in sessions {
        let _ = to_page.send(json!({ "t": "end", "session": session }).to_string());
    }
}

// ── The agent's end, `writan-server mcp`

type Waiting = HashMap<u64, oneshot::Sender<Value>>;

/// A connection to a helper whose app has the bridge open.
#[derive(Clone)]
struct Link {
    tx: UnboundedSender<Vec<u8>>,
    /// Calls waiting for an answer. `None` once the connection ended.
    waiting: Arc<Mutex<Option<Waiting>>>,
}

impl Link {
    fn start(stream: UnixStream) -> Link {
        let (tx, mut rx) = unbounded_channel::<Vec<u8>>();
        let waiting = Arc::new(Mutex::new(Some(Waiting::new())));
        let link = Link {
            tx,
            waiting: waiting.clone(),
        };
        let (mut recv, mut send) = stream.into_split();
        tokio::spawn(async move {
            let writer = async {
                while let Some(frame) = rx.recv().await {
                    if proto::write_frame(&mut send, &frame).await.is_err() {
                        break;
                    }
                }
            };
            let reader = async {
                while let Ok(answer) = proto::read_json::<Value>(&mut recv, MAX_BRIDGE).await {
                    let id = answer["id"].as_u64().unwrap_or_default();
                    let asked = lock(&waiting).as_mut().and_then(|w| w.remove(&id));
                    if let Some(asked) = asked {
                        let _ = asked.send(answer);
                    }
                }
            };
            tokio::select! {
                () = writer => {}
                () = reader => {}
            }
            // Whoever still waits hears that nothing comes.
            lock(&waiting).take();
        });
        link
    }
}

struct Server {
    data: PathBuf,
    session: String,
    client: Mutex<String>,
    /// By socket. One that isn't the newest any more stays, so its calls get their answers and its
    /// page hears when the agent ends.
    links: tokio::sync::Mutex<HashMap<PathBuf, Link>>,
    out: tokio::sync::Mutex<tokio::io::Stdout>,
    /// The state of the tools file when the agent last heard of it.
    listed: Mutex<Option<Stamp>>,
}

/// When the tools file was last written, or `None` when there's none.
type Stamp = Option<SystemTime>;

/// The MCP server on standard input and output, until the agent closes them.
pub async fn serve(data: PathBuf) {
    let started = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default();
    let server = Arc::new(Server {
        data,
        session: format!("{}-{:x}", std::process::id(), started.as_nanos()),
        client: Mutex::default(),
        links: tokio::sync::Mutex::default(),
        out: tokio::sync::Mutex::new(tokio::io::stdout()),
        listed: Mutex::default(),
    });
    tokio::spawn(server.clone().watch_tools());
    let mut input = BufReader::new(tokio::io::stdin());
    loop {
        let mut line = Vec::new();
        if !matches!(input.read_until(b'\n', &mut line).await, Ok(1..)) {
            break;
        }
        if !line.trim_ascii().is_empty() {
            server.clone().message(&line).await;
        }
    }
}

impl Server {
    async fn send(&self, msg: Value) {
        let mut line = msg.to_string().into_bytes();
        line.push(b'\n');
        let mut out = self.out.lock().await;
        // An agent that's gone closes standard input too.
        let _ = out.write_all(&line).await;
        let _ = out.flush().await;
    }

    async fn message(self: Arc<Self>, line: &[u8]) {
        let Ok(mut msg) = serde_json::from_slice::<Value>(line) else {
            return self
                .send(mcp::error(&Value::Null, -32700, "Not JSON."))
                .await;
        };
        // Notifications and responses get no answer.
        let (Some(id), Some(method)) = (
            msg.get("id").cloned(),
            msg["method"].as_str().map(str::to_owned),
        ) else {
            return;
        };
        let params = msg.get_mut("params").map(Value::take).unwrap_or_default();
        let answer = match method.as_str() {
            "initialize" => {
                *lock(&self.client) = params["clientInfo"]["name"]
                    .as_str()
                    .unwrap_or_default()
                    .to_owned();
                mcp::initialize(&id, &params, env!("CARGO_PKG_VERSION"), true)
            }
            "ping" => mcp::result(&id, json!({})),
            "tools/list" => mcp::result(&id, json!({ "tools": self.tools() })),
            "tools/call" if line.len() > MAX_MESSAGE => {
                mcp::error(&id, -32600, "That's too big to send to Writan.")
            }
            "tools/call" => {
                // Others go on meanwhile: one may wait for somebody's change.
                tokio::spawn(async move {
                    let answer = self.call(&id, params).await;
                    self.send(answer).await;
                });
                return;
            }
            _ => mcp::error(&id, -32601, &format!("Writan doesn't know {method}.")),
        };
        self.send(answer).await;
    }

    fn tools_file(&self) -> PathBuf {
        folder(&self.data).join("tools.json")
    }

    fn stamp(&self) -> Stamp {
        fs::metadata(self.tools_file())
            .and_then(|m| m.modified())
            .ok()
    }

    /// The tools an app last listed. Never waits for one, since agents start with this and one that
    /// waits too long goes without. None at all before the first app opened a file from here.
    fn tools(&self) -> Value {
        *lock(&self.listed) = Some(self.stamp());
        fs::read(self.tools_file())
            .ok()
            .and_then(|b| serde_json::from_slice::<Value>(&b).ok())
            .filter(Value::is_array)
            .unwrap_or_else(|| json!([]))
    }

    /// Tells the agent when the tools it listed have changed.
    async fn watch_tools(self: Arc<Self>) {
        loop {
            tokio::time::sleep(LOOK).await;
            let now = Some(self.stamp());
            let changed = {
                let mut listed = lock(&self.listed);
                listed.is_some() && std::mem::replace(&mut *listed, now) != now
            };
            if changed {
                self.send(
                    json!({ "jsonrpc": "2.0", "method": "notifications/tools/list_changed" }),
                )
                .await;
            }
        }
    }

    /// The connection to the app that opened a file from here last.
    async fn link(&self) -> Option<Link> {
        let mut links = self.links.lock().await;
        links.retain(|_, l| !l.tx.is_closed());
        for path in sockets(&self.data) {
            if let Some(link) = links.get(&path) {
                return Some(link.clone());
            }
            let Ok((_dir, short)) = reachable(&path) else {
                continue;
            };
            // One whose helper was killed refuses.
            if let Ok(stream) = UnixStream::connect(short).await {
                if ours(&stream) {
                    let link = Link::start(stream);
                    links.insert(path, link.clone());
                    return Some(link);
                }
            }
        }
        None
    }

    async fn call(&self, id: &Value, params: Value) -> Value {
        static NEXT: AtomicU64 = AtomicU64::new(1);
        // The tool's answer, not a protocol error, so that the agent reads it.
        let nothing_open = || {
            mcp::result(
                id,
                json!({ "content": [{ "type": "text", "text": NOTHING_OPEN }], "isError": true }),
            )
        };
        let Some(link) = self.link().await else {
            return nothing_open();
        };
        let asked = Asked {
            id: NEXT.fetch_add(1, Ordering::Relaxed),
            session: self.session.clone(),
            client: lock(&self.client).clone(),
            params,
        };
        let (tx, rx) = oneshot::channel();
        match lock(&link.waiting).as_mut() {
            Some(waiting) => waiting.insert(asked.id, tx),
            None => return nothing_open(),
        };
        let _ = link.tx.send(json!(asked).to_string().into_bytes());
        match tokio::time::timeout(CALL_TIMEOUT, rx).await {
            Ok(answer) => mcp::reply(id, answer.unwrap_or_else(|_| mcp::closed_early())),
            Err(_) => {
                if let Some(waiting) = lock(&link.waiting).as_mut() {
                    waiting.remove(&asked.id);
                }
                mcp::error(id, -32603, mcp::TOO_LONG)
            }
        }
    }
}
