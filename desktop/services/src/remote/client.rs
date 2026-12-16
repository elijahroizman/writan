//! The app's side: reads, writes and lists files on paired computers for `files.rs`, and opens
//! the bridge that lets their agents reach this app's page.
//!
//! It dials with this computer's client id (`Config::client_key`) and keeps one connection to each
//! computer, made on first use. Requests run on a runtime of their own, so `files.rs`'s commands,
//! which block, can wait for them from desktop's.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{LazyLock, Mutex};
use std::time::Duration;

use iroh::endpoint::{presets, Connection};
use iroh::{Endpoint, EndpointAddr};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedSender as Channel;
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};

use super::proto::{
    self, Hello, Request, Response, ALPN, MAX_ANSWER, MAX_BRIDGE, MAX_FILE, MAX_REQUEST,
};
use super::{join, Config, Machine};
use crate::files::{DirEntry, PathInfo};

/// Dialing a computer takes at most this long.
const DIAL: Duration = Duration::from_secs(15);

/// A request's answer has to start within this long. Reading or writing a big file then takes as
/// long as it takes.
const ANSWER: Duration = Duration::from_secs(30);

/// How often the app tries again to open bridges to computers it couldn't reach.
const RETRY_BRIDGES: Duration = Duration::from_secs(120);

static RT: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("writan-remote")
        .enable_all()
        .build()
        .expect("remote files runtime")
});

/// Stop advertising as soon as the last GPUI handle for a document closes.
/// Cleanup must survive cancellation of the window's foreground tasks.
pub fn end_share(session: String) {
    RT.spawn(crate::collab::collab_unshare(session));
}

/// Runs `fut` on this module's runtime and waits for it from a thread that may be any runtime's.
pub fn block<T: Send + 'static>(fut: impl Future<Output = T> + Send + 'static) -> T {
    let (tx, rx) = std::sync::mpsc::channel();
    RT.spawn(async move {
        let _ = tx.send(fut.await);
    });
    rx.recv().expect("remote files runtime stopped")
}

/// Runs `fut` on this module's runtime, from async code on another.
pub async fn run<T: Send + 'static>(
    fut: impl Future<Output = Result<T, String>> + Send + 'static,
) -> Result<T, String> {
    RT.spawn(fut).await.map_err(|e| e.to_string())?
}

struct State {
    endpoint: Option<Endpoint>,
    conns: HashMap<String, Connection>,
    /// Open bridges, by computer, to send the page's answers on.
    bridges: HashMap<String, UnboundedSender<Vec<u8>>>,
    /// The page's channel for agents' calls, once it asked for them.
    page: Option<Channel<Value>>,
    retrying: bool,
    /// Computers the page has tabs from (`remote_bridge_machines`). Only these get a bridge, so
    /// an app with nothing open from a computer doesn't take its agents' calls from one that has.
    used: HashSet<String>,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| {
    Mutex::new(State {
        endpoint: None,
        conns: HashMap::new(),
        bridges: HashMap::new(),
        page: None,
        retrying: false,
        used: HashSet::new(),
    })
});

/// One dial at a time, so requests that come together share a connection.
static DIALING: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(Default::default);

async fn endpoint() -> Result<Endpoint, String> {
    if let Some(ep) = STATE.lock().unwrap().endpoint.clone() {
        return Ok(ep);
    }
    let ep = Endpoint::builder(presets::N0)
        .secret_key(Config::load().client_key())
        .bind()
        .await
        .map_err(|e| format!("Couldn't start connecting to your computers: {e}"))?;
    let mut state = STATE.lock().unwrap();
    Ok(state.endpoint.get_or_insert(ep).clone())
}

fn machine(id: &str) -> Result<Machine, String> {
    Config::load()
        .machine(id)
        .cloned()
        .ok_or_else(|| "That computer isn't paired with this one any more.".into())
}

fn cached(id: &str) -> Option<Connection> {
    let state = STATE.lock().unwrap();
    state
        .conns
        .get(id)
        .filter(|c| c.close_reason().is_none())
        .cloned()
}

/// The connection to computer `id`, dialing it if there's none.
async fn connection(id: &str) -> Result<Connection, String> {
    if let Some(conn) = cached(id) {
        return Ok(conn);
    }
    let _one = DIALING.lock().await;
    if let Some(conn) = cached(id) {
        return Ok(conn);
    }
    let m = machine(id)?;
    let ep = endpoint().await?;
    let addr = m.addr.clone().unwrap_or_else(|| EndpointAddr::new(m.host));
    let conn = tokio::time::timeout(DIAL, ep.connect(addr, ALPN))
        .await
        .map_err(|_| unreachable(&m.name))?
        .map_err(|_| unreachable(&m.name))?;
    let used = {
        let mut state = STATE.lock().unwrap();
        state.conns.insert(id.to_owned(), conn.clone());
        state.used.contains(id)
    };
    if used {
        tokio::spawn(open_bridge(id.to_owned(), conn.clone()));
    }
    Ok(conn)
}

fn unreachable(name: &str) -> String {
    format!("Couldn't reach {name}. Is it on, with Writan sharing folders?")
}

/// Sends `req` (and `body`) to computer `id`. Returns the answer's value, and the bytes after it
/// when `bytes`.
async fn request(
    id: &str,
    req: &Request,
    body: Option<&[u8]>,
    bytes: bool,
) -> Result<(Value, Option<Vec<u8>>), String> {
    // A connection that dropped since it was last used is dialed again, once.
    let mut tries = 0;
    loop {
        tries += 1;
        let conn = connection(id).await?;
        match exchange(&conn, req, body, bytes).await {
            Err(Failure::Connection(e)) => {
                STATE.lock().unwrap().conns.remove(id);
                if tries >= 2 {
                    return Err(e);
                }
            }
            Err(Failure::Answer(e)) => return Err(e),
            Ok(done) => return Ok(done),
        }
    }
}

enum Failure {
    /// The connection didn't work: worth dialing again.
    Connection(String),
    /// The other computer answered with an error.
    Answer(String),
}

async fn exchange(
    conn: &Connection,
    req: &Request,
    body: Option<&[u8]>,
    bytes: bool,
) -> Result<(Value, Option<Vec<u8>>), Failure> {
    let lost = |e: String| Failure::Connection(format!("The connection dropped: {e}"));
    let (mut send, mut recv) = conn.open_bi().await.map_err(|e| lost(e.to_string()))?;
    proto::write_json(&mut send, req).await.map_err(lost)?;
    if let Some(body) = body {
        proto::write_frame(&mut send, body).await.map_err(lost)?;
    }
    let _ = send.finish();
    let response: Response = tokio::time::timeout(ANSWER, proto::read_json(&mut recv, MAX_ANSWER))
        .await
        .map_err(|_| Failure::Answer("The other computer didn't answer.".into()))?
        .map_err(lost)?;
    if let Some(e) = response.error {
        return Err(Failure::Answer(e));
    }
    let data = if bytes {
        Some(
            proto::read_frame(&mut recv, MAX_FILE)
                .await
                .map_err(lost)?
                .ok_or_else(|| lost("no file".into()))?,
        )
    } else {
        None
    };
    Ok((response.value, data))
}

fn parse<T: DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value)
        .map_err(|_| "The other computer sent something unexpected.".into())
}

pub async fn hello(id: String) -> Result<Hello, String> {
    parse(request(&id, &Request::Hello, None, false).await?.0)
}

pub async fn read(id: String, path: String) -> Result<Vec<u8>, String> {
    let (_, bytes) = request(&id, &Request::Read { path }, None, true).await?;
    bytes.ok_or_else(|| "The other computer sent no file.".into())
}

pub async fn write(
    id: String,
    path: String,
    bytes: Vec<u8>,
    expected_sha256: Option<String>,
    no_clobber: bool,
) -> Result<String, String> {
    let req = Request::Write {
        path,
        expected_sha256,
        no_clobber,
    };
    parse(request(&id, &req, Some(&bytes), false).await?.0)
}

pub async fn info(id: String, path: String) -> Result<PathInfo, String> {
    parse(request(&id, &Request::Info { path }, None, false).await?.0)
}

/// A folder's entries, with paths this app opens.
pub async fn list(id: String, path: String) -> Result<Vec<DirEntry>, String> {
    let mut entries: Vec<DirEntry> =
        parse(request(&id, &Request::List { path }, None, false).await?.0)?;
    for e in &mut entries {
        e.path = join(&id, &e.path);
    }
    Ok(entries)
}

pub async fn walk(
    id: String,
    root: String,
    extensions: Vec<String>,
    limit: usize,
) -> Result<Vec<String>, String> {
    let req = Request::Walk {
        root,
        extensions,
        limit,
    };
    let paths: Vec<String> = parse(request(&id, &req, None, false).await?.0)?;
    Ok(paths.into_iter().map(|p| join(&id, &p)).collect())
}

/// Closes the connections when the app quits, so the other computers' servers stop sending this
/// page their agents' calls at once. Waits a second at most.
pub fn shutdown() {
    let Some(ep) = STATE.lock().unwrap().endpoint.take() else {
        return;
    };
    block(async move {
        let _ = tokio::time::timeout(Duration::from_secs(1), ep.close()).await;
    });
}

/// Lets go of computer `id`, which was forgotten.
pub fn forget(id: &str) {
    let mut state = STATE.lock().unwrap();
    if let Some(conn) = state.conns.remove(id) {
        conn.close(0u32.into(), b"forgotten");
    }
    state.bridges.remove(id);
    state.used.remove(id);
}

// ── Agents on paired computers

/// Opens the bridge on `conn`, if the page wants agents' calls and there's none to `id` yet.
async fn open_bridge(id: String, conn: Connection) {
    {
        let state = STATE.lock().unwrap();
        if state.page.is_none() || state.bridges.contains_key(&id) {
            return;
        }
    }
    let Ok((mut send, mut recv)) = conn.open_bi().await else {
        return;
    };
    if proto::write_json(&mut send, &Request::Bridge)
        .await
        .is_err()
    {
        return;
    }
    let ok = matches!(
        tokio::time::timeout(ANSWER, proto::read_json::<Response>(&mut recv, MAX_REQUEST)).await,
        Ok(Ok(Response { error: None, .. }))
    );
    if !ok {
        // That computer doesn't let agents in.
        return;
    }
    let (tx, mut rx) = unbounded_channel::<Vec<u8>>();
    {
        let mut state = STATE.lock().unwrap();
        // The page may have closed its last tab from that computer while this one opened.
        if state.bridges.contains_key(&id) || !state.used.contains(&id) {
            return;
        }
        state.bridges.insert(id.clone(), tx.clone());
    }
    let writer = async {
        while let Some(data) = rx.recv().await {
            // Empty: the page has no tab from that computer any more.
            if data.is_empty() || proto::write_frame(&mut send, &data).await.is_err() {
                break;
            }
        }
    };
    let reader = async {
        while let Ok(Some(frame)) = proto::read_frame(&mut recv, MAX_BRIDGE).await {
            let Ok(mut msg) = serde_json::from_slice::<Value>(&frame) else {
                continue;
            };
            msg["machine"] = json!(id);
            let page = STATE.lock().unwrap().page.clone();
            if let Some(page) = page {
                let _ = page.send(json!({ "machine": id, "data": msg.to_string() }));
            }
        }
    };
    tokio::select! {
        () = writer => {}
        () = reader => {}
    }
    let mut state = STATE.lock().unwrap();
    if state.bridges.get(&id).is_some_and(|b| b.same_channel(&tx)) {
        state.bridges.remove(&id);
    }
}

/// Connects to each computer the page has tabs from that has no bridge now, so its
/// agents reach this page.
async fn connect_all() {
    let used = STATE.lock().unwrap().used.clone();
    let ids: Vec<String> = Config::load().machines.iter().map(Machine::id).collect();
    for id in ids.into_iter().filter(|id| used.contains(id)) {
        let has = STATE.lock().unwrap().bridges.contains_key(&id);
        if has {
            continue;
        }
        match cached(&id) {
            Some(conn) => {
                tokio::spawn(open_bridge(id, conn));
            }
            None => {
                tokio::spawn(async move {
                    let _ = connection(&id).await;
                });
            }
        }
    }
}

/// The page asks for paired computers' agents' calls on `events`: `{ machine, data }`, where data
/// is the server's bridge message with `machine` added.
pub fn remote_bridge(events: Channel<Value>) {
    let start_retry = {
        let mut state = STATE.lock().unwrap();
        state.page = Some(events);
        !std::mem::replace(&mut state.retrying, true)
    };
    RT.spawn(connect_all());
    if start_retry {
        RT.spawn(async {
            loop {
                tokio::time::sleep(RETRY_BRIDGES).await;
                connect_all().await;
            }
        });
    }
}

/// The computers the page has tabs from, each time that changes. Their agents reach this page;
/// others' bridges close, so their agents reach an app that has their files open.
pub fn remote_bridge_machines(machines: Vec<String>) {
    {
        let mut state = STATE.lock().unwrap();
        let next: HashSet<String> = machines.into_iter().collect();
        let gone: Vec<String> = state.used.difference(&next).cloned().collect();
        for id in gone {
            if let Some(tx) = state.bridges.remove(&id) {
                let _ = tx.send(Vec::new());
            }
        }
        state.used = next;
    }
    RT.spawn(connect_all());
}

/// The page's answer to computer `machine`'s server.
pub fn remote_bridge_send(machine: String, data: String) -> Result<(), String> {
    let tx = STATE.lock().unwrap().bridges.get(&machine).cloned();
    match tx {
        Some(tx) => tx
            .send(data.into_bytes())
            .map_err(|_| "That computer's agents left.".into()),
        None => Err("That computer's agents left.".into()),
    }
}
