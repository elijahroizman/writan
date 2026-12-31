//! The app's side: reads, writes and lists files on servers and paired computers for `files.rs`,
//! tells the page how each server's connection is, and opens the bridges that let the agents on
//! those computers reach this app's page.
//!
//! A server is reached with `ssh` (`ssh.rs`) and a paired computer over iroh, dialed with this
//! computer's client id (`Config::client_key`). Either way there's one connection to each, and the
//! same requests go over it. A server's is made when the app starts and a paired computer's on
//! first use. They run on a runtime of their own, so `files.rs`'s
//! commands, which block, can wait for them from Tauri's.

use std::collections::{HashMap, HashSet};
use std::future::Future;
use std::sync::{Arc, LazyLock, Mutex, MutexGuard};
use std::time::{Duration, Instant};

use iroh::endpoint::{presets, Connection};
use iroh::{Endpoint, EndpointAddr};
use serde::de::DeserializeOwned;
use serde_json::{json, Value};
use tauri::ipc::Channel;
use tokio::io::{AsyncRead, AsyncWrite, AsyncWriteExt};
use tokio::sync::mpsc::{unbounded_channel, UnboundedSender};
use tokio::sync::{Notify, OnceCell};
use writan_server::files::Document;
use writan_server::history::{sha256_hex, Version};

use super::proto::{
    self, Changed, Hello, Opened, Read, Request, Response, Save, Staged, ALPN, CHUNK, CONFLICT,
    GONE, INLINE, MAX_ANSWER, MAX_BRIDGE, MAX_FILE, MAX_REQUEST, PROTO,
};
use super::servers::{self, is_server, Server};
use super::ssh::{self, Link};
use super::{join, Config, Machine, MachineInfo};
use crate::files::{DirEntry, PathInfo};

/// Dialing a paired computer takes at most this long.
const DIAL: Duration = Duration::from_secs(15);

/// A request's answer has to start within this long. Reading or writing a big file then takes as
/// long as it takes.
const ANSWER: Duration = Duration::from_secs(30);

/// The same for the answer to a save, which comes after the other side has checked and written it.
const SAVED: Duration = Duration::from_secs(120);

/// How often the app tries again to open bridges to computers it couldn't reach.
const RETRY_BRIDGES: Duration = Duration::from_secs(120);

/// How long to wait before each new try to reach a server that's needed; the last one repeats.
const RETRY_SERVER: [u64; 5] = [1, 2, 5, 10, 30];

/// Requests that come together with a failed connection share the failure instead of each trying.
const JUST_FAILED: Duration = Duration::from_secs(2);

/// How long to wait before watching files again when that stopped by itself.
const REWATCH: Duration = Duration::from_secs(5);

/// How long a file on its way may stand still. A server that stops answering while `ssh` stays
/// connected isn't noticed any other way.
const STALLED: Duration = Duration::from_secs(60);

/// How often the helper hears that the app is still there. It ends after five minutes without.
const PING: Duration = Duration::from_secs(60);

/// What an error starts with when the server can't be reached, for the page to tell it from others.
const OFFLINE: &str = "__WRITAN_OFFLINE__";

static RT: LazyLock<tokio::runtime::Runtime> = LazyLock::new(|| {
    tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_name("writan-remote")
        .enable_all()
        .build()
        .expect("remote files runtime")
});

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
    /// The `PROTO` each paired computer's Writan speaks.
    protos: HashMap<String, u32>,
    servers: HashMap<String, ServerState>,
    /// The page's channel for `tell`.
    events: Option<Channel<Value>>,
    /// The files the page has open on other computers.
    watched: Vec<String>,
    /// Open bridges, by computer, to send the page's answers on.
    bridges: HashMap<String, UnboundedSender<Vec<u8>>>,
    /// Computers one is being opened to (`Opening`).
    opening: HashMap<String, u64>,
    turns: u64,
    /// The page's channel for agents' calls, once it asked for them.
    page: Option<Channel<Value>>,
    retrying: bool,
    /// Computers the page has tabs from (`remote_bridge_machines`). Only these get a bridge, so
    /// an app with nothing open from a computer doesn't take its agents' calls from one that has.
    used: HashSet<String>,
}

/// A server's connection, and what the page knows of it.
#[derive(Default)]
struct ServerState {
    link: Option<Arc<Link>>,
    /// `connecting`, `online`, `offline` or `signIn`.
    state: &'static str,
    error: Option<String>,
    failed: Option<Instant>,
    /// One sign-in at a time.
    dialing: Arc<tokio::sync::Mutex<()>>,
    /// A task is trying to reach it again.
    retrying: bool,
}

static STATE: LazyLock<Mutex<State>> = LazyLock::new(|| {
    Mutex::new(State {
        endpoint: None,
        conns: HashMap::new(),
        protos: HashMap::new(),
        servers: HashMap::new(),
        events: None,
        watched: Vec::new(),
        bridges: HashMap::new(),
        opening: HashMap::new(),
        turns: 0,
        page: None,
        retrying: false,
        used: HashSet::new(),
    })
});

fn state() -> MutexGuard<'static, State> {
    STATE.lock().unwrap_or_else(|e| e.into_inner())
}

/// Woken when a server may be reachable again: the window came back, or the network did.
static WAKE: Notify = Notify::const_new();

/// Woken when `State::watched` changed.
static WATCHED: Notify = Notify::const_new();

/// One dial at a time, so requests that come together share a connection.
static DIALING: LazyLock<tokio::sync::Mutex<()>> = LazyLock::new(Default::default);

async fn endpoint() -> Result<Endpoint, String> {
    if let Some(ep) = state().endpoint.clone() {
        return Ok(ep);
    }
    let ep = Endpoint::builder(presets::N0)
        .secret_key(Config::load().client_key())
        .bind()
        .await
        .map_err(|e| format!("Couldn't start connecting to your computers: {e}"))?;
    let mut state = self::state();
    Ok(state.endpoint.get_or_insert(ep).clone())
}

fn machine(id: &str) -> Result<Machine, String> {
    Config::load()
        .machine(id)
        .cloned()
        .ok_or_else(|| "That computer isn't paired with this one any more.".into())
}

fn cached(id: &str) -> Option<Connection> {
    let state = self::state();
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
        let mut state = self::state();
        state.conns.insert(id.to_owned(), conn.clone());
        state.used.contains(id)
    };
    if used {
        tokio::spawn(open_bridge(id.to_owned(), Opening::start(id)));
    }
    Ok(conn)
}

fn unreachable(name: &str) -> String {
    format!("Couldn't reach {name}. Is it on, with Writan sharing folders?")
}

/// Tells the page something. False when no page listens.
pub fn tell(event: Value) -> bool {
    let events = state().events.clone();
    events.is_some_and(|e| e.send(event).is_ok())
}

fn server_event(id: &str, s: &ServerState) -> Value {
    json!({ "type": "state", "id": id, "state": s.state, "error": s.error })
}

fn set_server(id: &str, change: impl FnOnce(&mut ServerState)) {
    let event = {
        let mut state = self::state();
        // One forgotten while it connected stays forgotten.
        let Some(s) = state.servers.get_mut(id) else {
            return;
        };
        change(s);
        server_event(id, s)
    };
    tell(event);
}

fn offline(error: &str) -> String {
    format!("{OFFLINE}{error}")
}

fn live(id: &str) -> Option<Arc<Link>> {
    let link = state().servers.get(id)?.link.clone()?;
    (!link.open.is_closed()).then_some(link)
}

/// The connection to server `id`, signing in if there's none. With `ask`, `ssh` may ask the person.
async fn server(id: &str, ask: bool) -> Result<Arc<Link>, String> {
    if let Some(link) = live(id) {
        return Ok(link);
    }
    let server = servers::by_id(id).ok_or("That server isn’t in Writan any more.")?;
    sign_in(id, &server, ask).await
}

async fn sign_in(id: &str, server: &Server, ask: bool) -> Result<Arc<Link>, String> {
    let dialing = {
        let mut state = self::state();
        let s = state.servers.entry(id.to_owned()).or_default();
        s.dialing.clone()
    };
    let _one = dialing.lock().await;
    if let Some(link) = live(id) {
        return Ok(link);
    }
    if !ask {
        let state = self::state();
        if let Some(s) = state.servers.get(id) {
            let just = s.failed.is_some_and(|t| t.elapsed() < JUST_FAILED);
            // Only the person can help: don't knock again, which could lock the account.
            if just || s.state == "signIn" {
                return Err(offline(s.error.as_deref().unwrap_or_default()));
            }
        }
    }
    set_server(id, |s| {
        s.state = "connecting";
        s.link = None;
    });
    match ssh::connect(&server.host, ask).await {
        Ok(link) => {
            let link = Arc::new(link);
            set_server(id, |s| {
                s.link = Some(link.clone());
                s.state = "online";
                s.error = None;
                s.failed = None;
            });
            let (known, used) = {
                let state = self::state();
                (state.servers.contains_key(id), state.used.contains(id))
            };
            if known {
                tokio::spawn(look_after(id.to_owned(), Arc::downgrade(&link)));
            }
            if used {
                tokio::spawn(open_bridge(id.to_owned(), Opening::start(id)));
            }
            Ok(link)
        }
        Err(f) => {
            set_server(id, |s| {
                s.state = if f.sign_in { "signIn" } else { "offline" };
                s.error = Some(f.error.clone());
                s.failed = Some(Instant::now());
            });
            retry(id);
            Err(offline(&f.error))
        }
    }
}

/// Keeps a server's connection in use, tells the page about changes to its files, and tries again
/// once it ends.
async fn look_after(id: String, link: std::sync::Weak<Link>) {
    let Some(open) = link.upgrade().map(|l| l.open.clone()) else {
        return;
    };
    let ping = async {
        loop {
            tokio::time::sleep(PING).await;
            if !answers(&open).await {
                break;
            }
        }
    };
    tokio::select! {
        () = open.closed() => {}
        () = ping => {}
        () = watch(&id, &open) => {}
    }
    drop(open);
    let Some(link) = link.upgrade() else { return };
    let said = link.said();
    let mut mine = false;
    set_server(&id, |s| {
        mine = s.link.as_ref().is_some_and(|l| Arc::ptr_eq(l, &link));
        if mine {
            s.link = None;
            s.state = "offline";
            s.error = Some(if said.is_empty() {
                "The connection dropped.".into()
            } else {
                said
            });
        }
    });
    if mine {
        retry(&id);
    }
}

/// Whether the helper at the other end still answers.
async fn answers(open: &writan_server::mux::Opener) -> bool {
    matches!(
        tokio::time::timeout(Duration::from_secs(10), ping(open)).await,
        Ok(Ok(()))
    )
}

async fn ping(open: &writan_server::mux::Opener) -> Result<(), String> {
    let mut stream = open.open().await?;
    proto::write_json(&mut stream, &Request::Ping).await?;
    stream.flush().await.map_err(|e| e.to_string())?;
    proto::read_json::<Response>(&mut stream, MAX_ANSWER)
        .await
        .map(|_| ())
}

/// The files the page has open on server `id`, as the server names them.
fn watched_on(id: &str) -> Vec<String> {
    self::state()
        .watched
        .iter()
        .filter_map(|p| super::split(p))
        .filter(|(on, _)| *on == id)
        .map(|(_, path)| path.to_owned())
        .collect()
}

/// Passes on the server's word of changed files, for as long as the connection lasts.
async fn watch(id: &str, open: &writan_server::mux::Opener) {
    loop {
        let changed = WATCHED.notified();
        tokio::pin!(changed);
        changed.as_mut().enable();
        let paths = watched_on(id);
        let listen = async {
            if paths.is_empty() {
                return std::future::pending().await;
            }
            let Ok(mut stream) = open.open().await else {
                return tokio::time::sleep(REWATCH).await;
            };
            let asked = Request::Watch {
                paths: paths.clone(),
            };
            let _ = proto::write_json(&mut stream, &asked).await;
            let _ = stream.flush().await;
            let _ = proto::read_json::<Response>(&mut stream, MAX_ANSWER).await;
            while let Ok(c) = proto::read_json::<Changed>(&mut stream, MAX_REQUEST).await {
                tell(json!({ "type": "changed", "path": join(id, &c.path), "sha256": c.sha256 }));
            }
            // The connection's end is noticed elsewhere. If only this ended, start it again: what
            // changed meanwhile is told then.
            tokio::time::sleep(REWATCH).await;
        };
        tokio::select! {
            () = listen => {}
            () = changed => {}
        }
        // Tabs open and close in groups.
        tokio::time::sleep(Duration::from_millis(200)).await;
    }
}

/// Tries to reach server `id` until that works, someone has to sign in, or nothing needs it.
fn retry(id: &str) {
    {
        let mut state = self::state();
        let Some(s) = state.servers.get_mut(id) else {
            return;
        };
        if std::mem::replace(&mut s.retrying, true) {
            return;
        }
    }
    let id = id.to_owned();
    RT.spawn(async move {
        let mut waits = RETRY_SERVER.iter();
        let mut wait = 1;
        loop {
            wait = *waits.next().unwrap_or(&wait.max(30));
            tokio::select! {
                () = tokio::time::sleep(Duration::from_secs(wait)) => {}
                () = WAKE.notified() => waits = RETRY_SERVER.iter(),
            }
            let state = self::state().servers.get(&id).map(|s| s.state);
            let needed = !watched_on(&id).is_empty();
            if state != Some("offline") || !needed || server(&id, false).await.is_ok() {
                break;
            }
        }
        if let Some(s) = self::state().servers.get_mut(&id) {
            s.retrying = false;
        }
    });
}

type Reading = Box<dyn AsyncRead + Send + Unpin>;
type Writing = Box<dyn AsyncWrite + Send + Unpin>;

/// A new stream to computer `id`, for one request.
async fn stream(id: &str) -> Result<(Writing, Reading), Failure> {
    if is_server(id) {
        let link = server(id, false).await.map_err(Failure::Answer)?;
        let stream = step(link.open.open()).await?;
        let (recv, send) = tokio::io::split(stream);
        return Ok((Box::new(send), Box::new(recv)));
    }
    let conn = connection(id).await.map_err(Failure::Answer)?;
    let (send, recv) = conn
        .open_bi()
        .await
        .map_err(|e| Failure::Connection(e.to_string()))?;
    Ok((Box::new(send), Box::new(recv)))
}

enum Failure {
    /// The connection didn't work: worth dialing again.
    Connection(String),
    /// The other computer answered with an error, or can't be reached at all.
    Answer(String),
    /// The other computer answered with one of `proto`'s codes.
    Code(String, Response),
}

/// Runs `exchange`, once more on a new connection when the first one dropped. A save that says what
/// it replaces can be sent twice too: one the other side already has counts as saved.
async fn twice<T, F: Future<Output = Result<T, Failure>>>(
    id: &str,
    mut exchange: impl FnMut() -> F,
) -> Result<T, Failure> {
    match exchange().await {
        Err(Failure::Connection(_)) => {}
        done => return done,
    }
    dropped(id).await;
    match exchange().await {
        Err(Failure::Connection(e)) => {
            dropped(id).await;
            Err(gone(id, &e))
        }
        done => done,
    }
}

/// Runs `exchange` once, for what can't be sent twice. A connection left from before a sleep is
/// noticed first.
async fn once<T, F: Future<Output = Result<T, Failure>>>(
    id: &str,
    exchange: impl FnOnce() -> F,
) -> Result<T, Failure> {
    dropped(id).await;
    match exchange().await {
        Err(Failure::Connection(e)) => {
            dropped(id).await;
            Err(gone(id, &e))
        }
        done => done,
    }
}

fn gone(id: &str, e: &str) -> Failure {
    let e = format!("The connection dropped: {e}");
    Failure::Answer(if is_server(id) { offline(&e) } else { e })
}

/// Lets go of a connection that stopped working. A server's that still answers stays: another
/// request may have made it since this one failed.
async fn dropped(id: &str) {
    state().conns.remove(id);
    let link = state().servers.get(id).and_then(|s| s.link.clone());
    let Some(link) = link else {
        return;
    };
    if answers(&link.open).await {
        return;
    }
    let mine = state().servers.get_mut(id).is_some_and(|s| {
        let mine = s.link.as_ref().is_some_and(|l| Arc::ptr_eq(l, &link));
        if mine {
            s.link = None;
        }
        mine
    });
    if mine {
        set_server(id, |s| s.state = "offline");
        retry(id);
    }
}

fn words(f: Failure) -> String {
    match f {
        Failure::Connection(e) | Failure::Answer(e) => e,
        Failure::Code(code, r) if code == CONFLICT => {
            format!("__WRITAN_CONFLICT__:{}", r.value.as_str().unwrap_or(""))
        }
        Failure::Code(code, r) if code == GONE => {
            format!("__WRITAN_GONE__{}", r.error.unwrap_or_default())
        }
        Failure::Code(_, r) => r.error.unwrap_or_default(),
    }
}

/// One step of a transfer, which has to get done in `STALLED`.
async fn step<T>(work: impl Future<Output = Result<T, String>>) -> Result<T, Failure> {
    match tokio::time::timeout(STALLED, work).await {
        Ok(done) => done.map_err(Failure::Connection),
        Err(_) => Err(Failure::Connection("nothing moved for a minute".into())),
    }
}

/// Says that this side has sent everything.
async fn finish(send: &mut Writing) -> Result<(), Failure> {
    step(async { send.shutdown().await.map_err(|e| e.to_string()) }).await
}

async fn send_request(send: &mut Writing, req: &Request) -> Result<(), Failure> {
    step(proto::write_json(send, req)).await
}

async fn receive(recv: &mut Reading, limit: Duration) -> Result<Value, Failure> {
    let response: Response = tokio::time::timeout(limit, proto::read_json(recv, MAX_ANSWER))
        .await
        .map_err(|_| Failure::Answer("The other computer didn't answer.".into()))?
        .map_err(Failure::Connection)?;
    match (response.code.clone(), response.error.clone()) {
        (Some(code), _) => Err(Failure::Code(code, response)),
        (None, Some(e)) => Err(Failure::Answer(e)),
        (None, None) => Ok(response.value),
    }
}

/// Sends `req` to computer `id` and returns the answer's value.
async fn request(id: &str, req: &Request) -> Result<Value, String> {
    twice(id, || async move {
        let (mut send, mut recv) = stream(id).await?;
        send_request(&mut send, req).await?;
        finish(&mut send).await?;
        receive(&mut recv, ANSWER).await
    })
    .await
    .map_err(words)
}

/// The pieces of a file, up to the empty one.
async fn pieces(
    recv: &mut Reading,
    all: &mut Vec<u8>,
    mut got: impl FnMut(usize),
) -> Result<(), Failure> {
    loop {
        let piece = step(proto::read_frame(recv, CHUNK))
            .await?
            .ok_or_else(|| Failure::Connection("the file didn't all arrive".into()))?;
        if piece.is_empty() {
            return Ok(());
        }
        if all.len() + piece.len() > MAX_FILE {
            return Err(Failure::Answer("The file is too big to open here.".into()));
        }
        all.extend_from_slice(&piece);
        got(all.len());
    }
}

/// Sends `req`, whose answer is a number of bytes, and returns the bytes.
async fn request_bytes(id: &str, req: &Request) -> Result<Vec<u8>, String> {
    twice(id, || async move {
        let (mut send, mut recv) = stream(id).await?;
        send_request(&mut send, req).await?;
        finish(&mut send).await?;
        let size = receive(&mut recv, SAVED).await?;
        let mut all = Vec::new();
        pieces(&mut recv, &mut all, |_| {}).await?;
        if size.as_u64() != Some(all.len() as u64) {
            return Err(Failure::Connection("the file didn't all arrive".into()));
        }
        Ok(all)
    })
    .await
    .map_err(words)
}

/// The number of the protocol computer `id` speaks. A server's helper speaks this app's, since the
/// app brought it.
async fn proto_of(id: &str) -> Result<u32, String> {
    if is_server(id) {
        return Ok(PROTO);
    }
    let known = state().protos.get(id).copied();
    match known {
        Some(proto) => Ok(proto),
        None => Ok(hello(id.to_owned()).await?.proto),
    }
}

/// Whether computer `id` takes `open` and `save`.
async fn new_proto(id: &str) -> Result<bool, String> {
    Ok(proto_of(id).await? >= 2)
}

fn parse<T: DeserializeOwned>(value: Value) -> Result<T, String> {
    serde_json::from_value(value)
        .map_err(|_| "The other computer sent something unexpected.".into())
}

pub async fn hello(id: String) -> Result<Hello, String> {
    let hello: Hello = parse(request(&id, &Request::Hello).await?)?;
    state().protos.insert(id, hello.proto);
    Ok(hello)
}

type Download = Arc<OnceCell<Result<Arc<Vec<u8>>, String>>>;

/// Files on their way, so asking for one again meanwhile doesn't fetch it twice.
static DOWNLOADS: LazyLock<Mutex<HashMap<String, Download>>> = LazyLock::new(Default::default);

/// With `hold`, the server keeps the version it sends for this computer's edits.
pub async fn read(id: String, path: String, hold: bool) -> Result<Vec<u8>, String> {
    let key = format!("{hold} {}", join(&id, &path));
    let downloads = || DOWNLOADS.lock().unwrap_or_else(|e| e.into_inner());
    let cell = downloads().entry(key.clone()).or_default().clone();
    let result = cell
        .get_or_init(|| async { download(&id, &path, hold).await.map(Arc::new) })
        .await
        .clone();
    {
        let mut all = downloads();
        if all.get(&key).is_some_and(|c| Arc::ptr_eq(c, &cell)) {
            all.remove(&key);
        }
    }
    drop(cell);
    result.map(|bytes| Arc::try_unwrap(bytes).unwrap_or_else(|b| b.to_vec()))
}

/// Tells the page how far a big file is, ten times a second at most.
fn progress(id: &str, path: &str, total: u64) -> impl FnMut(usize) {
    let path = join(id, path);
    let mut told = Instant::now();
    move |done| {
        let end = done as u64 == total;
        if total > INLINE && (end || told.elapsed() > Duration::from_millis(100)) {
            told = Instant::now();
            tell(json!({ "type": "progress", "path": path, "done": done, "total": total }));
        }
    }
}

async fn download(id: &str, path: &str, hold: bool) -> Result<Vec<u8>, String> {
    if !new_proto(id).await? {
        return twice(id, || async move {
            let (mut send, mut recv) = stream(id).await?;
            send_request(&mut send, &Request::Read { path: path.into() }).await?;
            finish(&mut send).await?;
            receive(&mut recv, ANSWER).await?;
            proto::read_moving_frame(&mut recv, MAX_FILE, STALLED)
                .await
                .map_err(Failure::Connection)?
                .ok_or_else(|| Failure::Connection("no file".into()))
        })
        .await
        .map_err(words);
    }
    let mut bytes: Vec<u8> = Vec::new();
    let mut stamp: Option<String> = None;
    let mut drops = 0;
    let mut changes = 0;
    loop {
        let had = bytes.len();
        match piece_of(id, path, hold, &mut bytes, &mut stamp).await {
            Ok(true) => return Ok(bytes),
            // It was saved by something else while it was read.
            Ok(false) => {
                changes += 1;
                if changes >= 5 {
                    return Err(
                        "The file keeps changing on the other computer. Try again in a moment."
                            .into(),
                    );
                }
                bytes.clear();
                stamp = None;
            }
            Err(Failure::Connection(e)) => {
                dropped(id).await;
                // A slow line that keeps dropping still gets there, as long as it gets further.
                drops = if bytes.len() > had { 1 } else { drops + 1 };
                if drops > 2 {
                    return Err(words(Failure::Answer(offline(&e))));
                }
            }
            Err(f) => return Err(words(f)),
        }
    }
}

/// Reads a file from where `bytes` ends. False when it changed meanwhile.
async fn piece_of(
    id: &str,
    path: &str,
    hold: bool,
    bytes: &mut Vec<u8>,
    stamp: &mut Option<String>,
) -> Result<bool, Failure> {
    let (mut send, mut recv) = stream(id).await?;
    let who = (hold && is_server(id)).then(opener);
    let req = Request::Open {
        path: path.into(),
        offset: bytes.len() as u64,
        stamp: stamp.clone(),
        hold: who.clone(),
    };
    send_request(&mut send, &req).await?;
    finish(&mut send).await?;
    let opened: Opened = parse(receive(&mut recv, ANSWER).await?).map_err(Failure::Answer)?;
    if opened.offset != bytes.len() as u64 {
        bytes.clear();
    }
    *stamp = Some(opened.stamp);
    bytes.reserve((opened.size.min(MAX_FILE as u64) as usize).saturating_sub(bytes.len()));
    pieces(&mut recv, bytes, progress(id, path, opened.size)).await?;
    let end: Read = step(proto::read_json(&mut recv, MAX_REQUEST)).await?;
    let whole = !end.changed && end.sha256 == sha256_hex(bytes);
    if let Some(who) = who.filter(|_| whole) {
        hand_off(id, path, &end.sha256, who);
    }
    Ok(whole)
}

/// Saves `bytes` as `save` says. Returns their digest. `save`'s own digest and size are set here.
/// With `hold`, a server keeps the saved version for the edits made after it.
pub async fn write(
    id: String,
    mut save: Save,
    bytes: Vec<u8>,
    hold: bool,
) -> Result<String, String> {
    save.hold = (hold && is_server(&id)).then(opener);
    let who = save.hold.clone();
    save.sha256 = sha256_hex(&bytes);
    save.size = bytes.len() as u64;
    let sha256 = save.sha256.clone();
    // Over a file whatever is in it (Save As): sent again after a lost answer, it could replace
    // what someone saved in between.
    let blind = save.expected.is_none() && !save.create;
    if !new_proto(&id).await? {
        if save.keep_current {
            return Err("The Writan on that computer is too old to keep the other version, so nothing was replaced. Update it, or choose Keep both.".into());
        }
        let req = Request::Write {
            path: save.path,
            expected_sha256: save.expected,
            no_clobber: save.create,
        };
        let (at, req, bytes) = (&id, &req, &bytes);
        let exchange = || async move {
            let (mut send, mut recv) = stream(at).await?;
            send_request(&mut send, req).await?;
            // One frame for all of it, however long that takes.
            proto::write_frame(&mut send, bytes)
                .await
                .map_err(Failure::Connection)?;
            finish(&mut send).await?;
            receive(&mut recv, SAVED).await
        };
        let done = if blind {
            once(&id, exchange).await
        } else {
            twice(&id, exchange).await
        };
        return done.map_err(words).and_then(parse);
    }
    let path = save.path.clone();
    let req = Request::Save(save);
    let (at, req, path, all) = (&id, &req, &path, &bytes);
    let exchange = || async move {
        let (mut send, mut recv) = stream(at).await?;
        send_request(&mut send, req).await?;
        let mut have = 0;
        if all.len() as u64 > INLINE {
            step(async { send.flush().await.map_err(|e| e.to_string()) }).await?;
            let staged: Staged =
                parse(receive(&mut recv, ANSWER).await?).map_err(Failure::Answer)?;
            have = usize::try_from(staged.have).unwrap_or(0).min(all.len());
        }
        let mut told = progress(at, path, all.len() as u64);
        let mut sent = have;
        proto::write_pieces(&mut send, &all[have..], |n| {
            sent += n;
            told(sent);
        })
        .await
        .map_err(Failure::Connection)?;
        finish(&mut send).await?;
        receive(&mut recv, SAVED).await
    };
    let done = if blind {
        once(&id, exchange).await
    } else {
        twice(&id, exchange).await
    };
    done.map_err(words)?;
    if let Some(who) = who {
        hand_off(&id, path, &sha256, who);
    }
    Ok(sha256)
}

pub async fn info(id: String, path: String) -> Result<PathInfo, String> {
    let info = request(&id, &Request::Info { path }).await.and_then(parse);
    // A paired computer that can't be reached reads as missing, like a drive that's gone.
    if is_server(&id) {
        info
    } else {
        Ok(info.unwrap_or_default())
    }
}

/// Whether two paths on computer `id` lead to one file there. A paired computer whose Writan is
/// older than `SameFile` can't tell, which reads as no.
pub async fn same_file(id: String, a: String, b: String) -> Result<bool, String> {
    if proto_of(&id).await? < 3 {
        return Ok(false);
    }
    parse(request(&id, &Request::SameFile { a, b }).await?)
}

/// Calls the file at `path` on computer `id` `name`, in the same folder.
pub async fn rename(id: String, path: String, name: String) -> Result<(), String> {
    if proto_of(&id).await? < 5 {
        return Err("Update Writan on that computer to rename its files from here.".into());
    }
    let to = writan_server::files::renamed(&path, &name);
    let req = &Request::Rename {
        path: path.clone(),
        name,
    };
    let tries = std::sync::atomic::AtomicU32::new(0);
    let id = id.as_str();
    let done = twice(id, || async {
        tries.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
        let (mut send, mut recv) = stream(id).await?;
        send_request(&mut send, req).await?;
        finish(&mut send).await?;
        receive(&mut recv, ANSWER).await
    })
    .await;
    let Err(e) = done else { return Ok(()) };
    // The first try can have done it, with only its answer lost.
    if tries.into_inner() > 1 {
        // Not `info`, where a paired computer that can't be reached has no files.
        let there = |path: String| async {
            let asked = request(id, &Request::Info { path }).await;
            asked.and_then(parse::<PathInfo>).map(|i| i.exists)
        };
        if there(to).await == Ok(true) && there(path).await == Ok(false) {
            return Ok(());
        }
    }
    Err(words(e))
}

/// A folder's entries, with paths this app opens.
pub async fn list(id: String, path: String, hidden: bool) -> Result<Vec<DirEntry>, String> {
    let mut entries: Vec<DirEntry> = parse(request(&id, &Request::List { path, hidden }).await?)?;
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
    let paths: Vec<String> = parse(request(&id, &req).await?)?;
    Ok(paths.into_iter().map(|p| join(&id, &p)).collect())
}

/// The documents under `root`, without those in folders of software. A paired computer whose Writan
/// is older than `Documents` finds them all, and doesn't say when they changed.
pub async fn documents(
    id: String,
    root: String,
    extensions: Vec<String>,
    limit: usize,
) -> Result<Vec<Document>, String> {
    if proto_of(&id).await? < 4 {
        let paths = walk(id, root, extensions, limit).await?;
        let found = paths.into_iter().map(|path| Document {
            path,
            modified_ms: 0,
        });
        return Ok(found.collect());
    }
    let req = Request::Documents {
        root,
        extensions,
        limit,
    };
    let mut found: Vec<Document> = parse(request(&id, &req).await?)?;
    for d in &mut found {
        d.path = join(&id, &d.path);
    }
    Ok(found)
}

pub async fn history(id: String, path: String) -> Result<Vec<Version>, String> {
    parse(request(&id, &Request::History { path }).await?)
}

pub async fn history_read(at: String, path: String, id: String) -> Result<Vec<u8>, String> {
    request_bytes(&at, &Request::HistoryRead { path, id }).await
}

pub async fn history_label(
    at: String,
    path: String,
    id: String,
    label: Option<String>,
) -> Result<(), String> {
    let req = Request::HistoryLabel { path, id, label };
    request(&at, &req).await.map(|_| ())
}

pub async fn history_delete(at: String, path: String, id: String) -> Result<(), String> {
    let req = Request::HistoryDelete { path, id };
    request(&at, &req).await.map(|_| ())
}

/// Version `sha256` of a file, which unsaved edits were made on.
pub async fn base(id: String, path: String, sha256: String) -> Result<Vec<u8>, String> {
    let req = Request::Base {
        path,
        sha256: sha256.clone(),
    };
    let bytes = request_bytes(&id, &req).await?;
    if sha256_hex(&bytes) != sha256 {
        return Err("The other computer sent another version than the one asked for.".into());
    }
    Ok(bytes)
}

// ── The page's commands for servers

/// The page listens for what `tell` says, starting with every server's state and what `ssh` is waiting to hear.
#[tauri::command]
pub fn remote_events(events: Channel<Value>) {
    let now: Vec<Value> = {
        let mut state = self::state();
        state.events = Some(events);
        state
            .servers
            .iter()
            .map(|(id, s)| server_event(id, s))
            .collect()
    };
    for event in now {
        tell(event);
    }
    super::askpass::repeat(|question| {
        tell(question);
    });
}

/// The `remote:` files the page has open. Their servers are kept connected.
#[tauri::command]
pub fn remote_watch(paths: Vec<String>) {
    self::state().watched = paths;
    WATCHED.notify_waiters();
    let offline: Vec<String> = {
        let state = self::state();
        let ids = state.servers.iter().filter(|(_, s)| s.state == "offline");
        ids.map(|(id, _)| id.clone()).collect()
    };
    for id in offline {
        retry(&id);
    }
}

/// The app started, the window came back or the network did: every server gets connected, so its
/// files are there at once. One that was unreachable may not be any more, and a connection from
/// before a sleep may be gone. Nobody is asked anything: a server that needs a password waits.
#[tauri::command(async)]
pub fn remote_wake() {
    WAKE.notify_waiters();
    for id in servers::list().iter().map(Server::id) {
        RT.spawn(async move {
            if let Some(link) = live(&id) {
                if answers(&link.open).await {
                    return;
                }
                if live(&id).is_some_and(|l| Arc::ptr_eq(&l, &link)) {
                    dropped(&id).await;
                }
            }
            let _ = server(&id, false).await;
        });
    }
}

#[tauri::command(async)]
pub fn server_hosts() -> Vec<String> {
    servers::known_hosts()
}

/// Adds the server someone typed or picked, once signing in worked.
#[tauri::command]
pub async fn server_add(host: String) -> Result<MachineInfo, String> {
    let new = Server {
        host: servers::checked(&host)?,
    };
    let info = MachineInfo::from(&new);
    let id = info.id.clone();
    run(async move {
        let known = servers::by_id(&id).is_some();
        let signed_in = sign_in(&id, &new, true).await;
        let added = signed_in.and_then(|_| servers::add(new));
        if added.is_err() && !known {
            forget(&id);
        }
        added
    })
    .await
    .map_err(|e| e.trim_start_matches(OFFLINE).to_owned())?;
    Ok(info)
}

/// Connects to a server now, with `ssh`'s questions.
#[tauri::command]
pub async fn server_retry(id: String) -> Result<(), String> {
    run(async move { server(&id, true).await.map(|_| ()) }).await
}

#[tauri::command]
pub fn server_answer(question: String, answer: Option<String>) {
    super::askpass::answer(&question, answer);
}

/// A name for this computer that says nothing about it, for its holds on servers.
fn holder() -> String {
    let key = Config::load().client_key().public().to_string();
    sha256_hex(key.as_bytes())[..16].to_owned()
}

/// Versions held while a file was opened or saved, until the page holds them itself: each under a
/// name of its own, by path and digest. The page's request lets go only of those there were when it
/// came, so it can't take one from a tab that opened the file since.
type Handoffs = HashMap<(String, String), Vec<String>>;
static HANDOFFS: LazyLock<Mutex<Handoffs>> = LazyLock::new(Default::default);

fn handoffs() -> MutexGuard<'static, Handoffs> {
    HANDOFFS.lock().unwrap_or_else(|e| e.into_inner())
}

/// Remembers that `who` holds a version for the page. It covers what an earlier one still waiting
/// to be taken did, so that one goes: saving an unchanged file again and again leaves one.
fn hand_off(id: &str, path: &str, sha256: &str, who: String) {
    let key = (join(id, path), sha256.to_owned());
    let old = handoffs().insert(key.clone(), vec![who]);
    let_go(key, old.unwrap_or_default());
}

/// The last tab with this file closed: nothing takes these any more.
pub fn drop_handoffs(path: &str) {
    let gone: Vec<_> = handoffs().extract_if(|(p, _), _| p == path).collect();
    for (key, names) in gone {
        let_go(key, names);
    }
}

fn let_go((path, sha256): (String, String), names: Vec<String>) {
    let Ok((id, path)) = on_other(&path) else {
        return;
    };
    RT.spawn(async move {
        for who in names {
            let (path, sha256) = (path.clone(), sha256.clone());
            let _ = request(&id, &Request::Release { path, sha256, who }).await;
        }
    });
}

/// A new name to hold a version under.
fn opener() -> String {
    static NEXT: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);
    let n = NEXT.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
    format!("{}x{}x{n}", holder(), std::process::id())
}

fn on_other(path: &str) -> Result<(String, String), String> {
    super::split(path)
        .map(|(id, there)| (id.to_owned(), there.to_owned()))
        .ok_or_else(|| "That file is on this computer.".into())
}

#[tauri::command]
pub async fn unsaved_hold(path: String, sha256: String) -> Result<bool, String> {
    let (id, path) = on_other(&path)?;
    let who = holder();
    run(async move {
        let hold = Request::Hold {
            path: path.clone(),
            sha256: sha256.clone(),
            who,
        };
        let key = (join(&id, &path), sha256.clone());
        let before = handoffs().remove(&key).unwrap_or_default();
        let held = request(&id, &hold).await.and_then(parse::<bool>);
        if held != Ok(true) {
            handoffs().entry(key).or_default().extend(before);
            return held;
        }
        for who in before {
            let (path, sha256) = (path.clone(), sha256.clone());
            let _ = request(&id, &Request::Release { path, sha256, who }).await;
        }
        held
    })
    .await
}

#[tauri::command]
pub async fn unsaved_release(path: String, sha256: String) -> Result<(), String> {
    let (id, path) = on_other(&path)?;
    let who = holder();
    let req = Request::Release { path, sha256, who };
    run(async move { request(&id, &req).await.map(|_| ()) }).await
}

#[tauri::command]
pub async fn unsaved_base(path: String, sha256: String) -> Result<tauri::ipc::Response, String> {
    let (id, path) = on_other(&path)?;
    run(base(id, path, sha256))
        .await
        .map(tauri::ipc::Response::new)
}

/// Closes the connections when the app quits, so the other computers' servers stop sending this
/// page their agents' calls at once. Waits a second at most.
pub fn shutdown() {
    for server in state().servers.values_mut() {
        server.link = None;
    }
    let Some(ep) = state().endpoint.take() else {
        return;
    };
    block(async move {
        let _ = tokio::time::timeout(Duration::from_secs(1), ep.close()).await;
    });
}

/// Lets go of computer `id`, which was forgotten.
pub fn forget(id: &str) {
    let mut state = self::state();
    state.servers.remove(id);
    state.protos.remove(id);
    if let Some(conn) = state.conns.remove(id) {
        conn.close(0u32.into(), b"forgotten");
    }
    state.bridges.remove(id);
    state.used.remove(id);
    handoffs().retain(|(path, _), _| super::split(path).is_some_and(|(on, _)| on != id));
}

// ── Agents on servers and paired computers

/// A new stream to computer `id` over the connection there is, if there is one.
async fn open_stream(id: &str) -> Option<(Writing, Reading)> {
    if is_server(id) {
        let stream = live(id)?.open.open().await.ok()?;
        let (recv, send) = tokio::io::split(stream);
        return Some((Box::new(send), Box::new(recv)));
    }
    let (send, recv) = cached(id)?.open_bi().await.ok()?;
    Some((Box::new(send), Box::new(recv)))
}

/// Marks a bridge as being opened, until it's in `State::bridges` or couldn't be. Without it two
/// reasons to open one, close together, would open two, and the second closes the first with any
/// call that had come on it.
struct Opening {
    id: String,
    /// Tells it from a later one, for a newer connection.
    turn: u64,
}

impl Opening {
    /// For a new connection, instead of whatever was being opened on the last one.
    fn start(id: &str) -> Opening {
        Opening::claim(&mut self::state(), id)
    }

    /// Only when there's none and nobody is opening one.
    fn missing(id: &str) -> Option<Opening> {
        let mut state = self::state();
        let free = !state.bridges.contains_key(id) && !state.opening.contains_key(id);
        free.then(|| Opening::claim(&mut state, id))
    }

    fn claim(state: &mut State, id: &str) -> Opening {
        state.turns += 1;
        state.opening.insert(id.to_owned(), state.turns);
        Opening {
            id: id.to_owned(),
            turn: state.turns,
        }
    }

    fn current(&self, state: &State) -> bool {
        state.opening.get(&self.id) == Some(&self.turn)
    }
}

impl Drop for Opening {
    fn drop(&mut self) {
        let mut state = self::state();
        if self.current(&state) {
            state.opening.remove(&self.id);
        }
    }
}

/// Opens the bridge to computer `id` on the connection there is, if the page wants agents' calls.
/// It takes the place of an older one, whose connection may be gone without anyone having noticed.
async fn open_bridge(id: String, opening: Opening) {
    if state().page.is_none() {
        return;
    }
    let Some((mut send, mut recv)) = open_stream(&id).await else {
        return;
    };
    if proto::write_json(&mut send, &Request::Bridge)
        .await
        .is_err()
        || send.flush().await.is_err()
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
        let mut state = self::state();
        // The page may have closed its last tab from that computer while this one opened.
        // Or the connection was replaced, and its own bridge is on its way.
        if !state.used.contains(&id) || !opening.current(&state) {
            return;
        }
        if let Some(old) = state.bridges.insert(id.clone(), tx.clone()) {
            let _ = old.send(Vec::new());
        }
    }
    drop(opening);
    let writer = async {
        while let Some(data) = rx.recv().await {
            // Empty: the page has no tab from that computer any more, or there's a newer bridge.
            if data.is_empty()
                || proto::write_frame(&mut send, &data).await.is_err()
                || send.flush().await.is_err()
            {
                break;
            }
        }
    };
    let reader = async {
        while let Ok(Some(frame)) = proto::read_frame(&mut recv, MAX_BRIDGE).await {
            let Ok(Value::Object(mut msg)) = serde_json::from_slice(&frame) else {
                continue;
            };
            // Whatever the message says: which computer it's from is the connection's to say.
            msg.insert("machine".into(), json!(id));
            let page = state().page.clone();
            if let Some(page) = page {
                let _ = page.send(json!({ "machine": id, "data": Value::Object(msg).to_string() }));
            }
        }
    };
    tokio::select! {
        () = writer => {}
        () = reader => {}
    }
    let mut state = self::state();
    if state.bridges.get(&id).is_some_and(|b| b.same_channel(&tx)) {
        state.bridges.remove(&id);
    }
}

/// Opens the missing bridges to the computers the page has tabs from, so their agents reach this
/// page. A server that isn't connected gets its bridge once it is (`sign_in`).
async fn connect_all() {
    let used: Vec<String> = {
        let state = self::state();
        let missing = state
            .used
            .iter()
            .filter(|id| !state.bridges.contains_key(*id));
        missing.cloned().collect()
    };
    for id in used {
        if is_server(&id) || cached(&id).is_some() {
            if let Some(opening) = Opening::missing(&id) {
                tokio::spawn(open_bridge(id, opening));
            }
        } else if machine(&id).is_ok() {
            tokio::spawn(async move {
                let _ = connection(&id).await;
            });
        }
    }
}

/// The page asks for the calls of agents on servers and paired computers, on `events`:
/// `{ machine, data }`, where data is that computer's bridge message with `machine` added.
#[tauri::command]
pub fn remote_bridge(events: Channel<Value>) {
    let start_retry = {
        let mut state = self::state();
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
#[tauri::command]
pub fn remote_bridge_machines(machines: Vec<String>) {
    {
        let mut state = self::state();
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
#[tauri::command]
pub fn remote_bridge_send(machine: String, data: String) -> Result<(), String> {
    let tx = state().bridges.get(&machine).cloned();
    match tx {
        Some(tx) => tx
            .send(data.into_bytes())
            .map_err(|_| "That computer's agents left.".into()),
        None => Err("That computer's agents left.".into()),
    }
}
