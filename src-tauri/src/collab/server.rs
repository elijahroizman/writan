//! The relay on the network: a WebSocket server at `ws://<this machine>:<port>/v1/<session>`.
//!
//! Each connection gets a thread (see `socket.rs`). The relay itself sits behind one lock, and
//! messages are queued to their connections while that lock is held, so every client sees ops
//! in the order the relay numbered them. Nothing here needs Tauri, so the standalone relay in
//! `src-tauri/relay` runs the same code.
//!
//! The standalone relay serves Writan's MCP server for AI agents on the same port (`mcp.rs`), for
//! the browser build: `/mcp/<token>` is plain HTTP, and `/bridge/<key>` is the page's WebSocket
//! that answers agents' tool calls. The relay listens on every interface, so unlike the app's
//! server its MCP address keeps a secret. The app serves MCP from `background.rs` instead.
//!
//! Join codes are looked up on it too: `GET /join/<code>`, and UDP broadcasts on
//! `codes::DISCOVERY_PORT` (see `codes.rs`).
//!
//! In the app, each session is also kept in a file while it's shared, and what the relay answers
//! waits until the changes before it are on disk (`keep.rs`).
//!
//! The app starts a server when the first document is shared, and drops it when nothing is
//! shared any more, which closes the port. Connections already open finish on
//! their own. The app's server takes WebSockets from this computer only (`Server::start_app`):
//! guests on other computers reach its relay through `p2p.rs`, which is encrypted.

use std::collections::HashMap;
use std::io;
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::Duration;

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener as AsyncTcpListener, TcpStream as AsyncTcpStream};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tungstenite::http::StatusCode;
use tungstenite::protocol::WebSocketConfig;

use super::codes::{self, Found, SharedCodes};
use super::keep::{self, Done, Keeper};
use super::mcp::{self, Mcp, SharedMcp};
use super::relay::{Bytes, ConnId, Outgoing, Policy, Relay, Seat, Utf8Bytes, MAX_FRAME};
use super::socket::{pump, runtime, Cmd, Incoming};
use super::store::{self, Contents, Head, Note, OpenError, Record, Store, StoreError};

/// A connection must finish its handshake and send its hello within this long.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);

struct State {
    relay: Relay,
    queues: HashMap<ConnId, mpsc::UnboundedSender<Cmd>>,
    next: ConnId,
    keep: Option<Keep>,
}

/// Makes a session's file.
type Create = dyn Fn(&Head, &[u8]) -> Result<Store, OpenError> + Send + Sync;

/// The sessions' files (`keep.rs`), while there are any.
struct Keep {
    create: Arc<Create>,
    /// The longest anything waits for the disk, and how many bytes may.
    limit: Duration,
    most: usize,
    /// How long after a file failed the next is tried.
    again: Duration,
    sessions: HashMap<String, Keeper>,
    state: Weak<Mutex<State>>,
    runtime: tokio::runtime::Handle,
}

impl Keep {
    /// What hears from the store's thread how each of a session's records went.
    fn done(state: &Weak<Mutex<State>>, session: &str) -> impl Fn(u64) -> Done {
        let (state, session) = (state.clone(), session.to_owned());
        move |n| {
            let (state, session) = (state.clone(), session.clone());
            Box::new(move |result| {
                if let Some(state) = state.upgrade() {
                    state.lock().unwrap().kept(&session, n, result);
                }
            })
        }
    }
}

impl State {
    /// Queues the relay's answers. Called with the lock held, which keeps ops in order.
    fn dispatch(&mut self, out: Vec<Outgoing>) {
        for o in out {
            match o {
                Outgoing::Send(conn, text) => {
                    if let Some(q) = self.queues.get(&conn) {
                        let _ = q.send(Cmd::Text(text));
                    }
                }
                Outgoing::SendBinary(conn, data) => {
                    if let Some(q) = self.queues.get(&conn) {
                        let _ = q.send(Cmd::Binary(data));
                    }
                }
                Outgoing::Close(conn) => {
                    if let Some(q) = self.queues.remove(&conn) {
                        let _ = q.send(Cmd::Close);
                    }
                }
                // Without a file there's nowhere for it.
                Outgoing::Note(_) => {}
            }
        }
    }

    /// Hands the relay something from `conn`, and sends what it answers, or keeps that back until
    /// the session's file has what it rests on.
    fn run(&mut self, conn: ConnId, f: impl FnOnce(&mut Relay) -> Vec<Outgoing>) {
        let session = self.keep.as_ref().and(self.relay.session_of(conn));
        let session = session.map(str::to_owned);
        let out = f(&mut self.relay);
        match session {
            Some(session) => self.pass(&session, out),
            None => self.dispatch(out),
        }
    }

    /// A connection ended.
    fn gone(&mut self, conn: ConnId) {
        self.queues.remove(&conn);
        for keeper in self.keep.iter_mut().flat_map(|k| k.sessions.values_mut()) {
            keeper.forget(conn);
        }
        self.run(conn, |relay| relay.disconnect(conn));
    }

    fn pass(&mut self, session: &str, out: Vec<Outgoing>) {
        let Some(keep) = &mut self.keep else {
            return self.dispatch(out);
        };
        if !self.relay.has_session(session) {
            if let Some(mut keeper) = keep.sessions.remove(session) {
                let (store, waited) = keeper.give_up();
                match out.contains(&Outgoing::Note(Note::End)) {
                    true => keep::remove(store),
                    false => keep::pause(store),
                }
                self.dispatch(keep::after_the_end(waited));
            }
            return self.dispatch(out);
        }
        if !keep.sessions.contains_key(session) && !self.open(session) {
            return self.dispatch(out);
        }
        let keep = self.keep.as_mut().expect("checked above");
        let keeper = keep.sessions.get_mut(session).expect("made above");
        let done = Keep::done(&keep.state, session);
        let gone = keeper.is_off();
        let mut added = Ok(());
        let new = self.relay.changes(session, keeper.changes());
        for op in new.take_while(|_| !gone) {
            added = added.and_then(|()| keeper.change(op, &done));
        }
        let mut rest = Vec::with_capacity(out.len());
        for o in out {
            match o {
                Outgoing::Note(note) => {
                    added = added.and_then(|()| keeper.add(Record::Note(note), &done));
                }
                o => rest.push(o),
            }
        }
        let ready = keeper.pass(rest);
        if keeper.bytes() > keep.most {
            added = added.and(Err(StoreError::Slow));
        }
        let watch = keeper.waited().is_some() && !std::mem::replace(&mut keeper.watched, true);
        if watch {
            let watching = watch_disk(keep.state.clone(), session.to_owned(), keep.limit);
            keep.runtime.spawn(watching);
        }
        self.dispatch(ready);
        if let Err(e) = added {
            self.unkept(session, &e);
        }
    }

    /// Starts making a session's file, once the host has brought the document.
    fn open(&mut self, session: &str) -> bool {
        let Some(keep) = &mut self.keep else {
            return false;
        };
        let Some((head, opening)) = self.relay.head(session) else {
            return false;
        };
        let mut keeper = Keeper::new();
        if let Some(code) = self.relay.code(session) {
            // It came before the document did.
            let _ = keeper.add(Record::Note(code), Keep::done(&keep.state, session));
        }
        keep.sessions.insert(session.to_owned(), keeper);
        let (create, state) = (keep.create.clone(), keep.state.clone());
        keep::spawn(move || make_file(&*create, &state, &head, &opening));
        true
    }

    /// A session's file was made, or couldn't be. Returns it when it's no use any more: the
    /// session ended, or went on without one.
    fn made(&mut self, head: &Head, made: Result<Store, OpenError>) -> Option<Store> {
        let session = &head.session;
        let store = match made {
            Ok(store) => store,
            Err(e) => {
                let e = match e {
                    OpenError::Io(e) => StoreError::from(&e),
                    e => StoreError::Io(io::ErrorKind::Other, format!("{e:?}")),
                };
                self.unkept(session, &e);
                return None;
            }
        };
        let keep = self.keep.as_mut();
        let Some((keeper, done)) = keep.and_then(|k| {
            let done = Keep::done(&k.state, session);
            let keeper = k.sessions.get_mut(session)?;
            (keeper.is_opening() || keeper.is_again()).then_some((keeper, done))
        }) else {
            return Some(store);
        };
        if keeper.is_again() {
            keeper.catch_up(store);
            let mut notes = self.relay.notes(session).into_iter();
            let added = notes.try_for_each(|note| keeper.add(Record::Note(note), &done));
            let mut changes = self.relay.changes(session, 0);
            let added = added.and_then(|()| changes.try_for_each(|op| keeper.change(op, &done)));
            drop(changes);
            self.kept(session, 1, added);
            return None;
        }
        let opened = keeper.opened(store, done);
        self.relay.set_kept(session, true);
        self.kept(session, 1, opened);
        None
    }

    /// Record `n` of a session is on disk, or isn't known to be.
    fn kept(&mut self, session: &str, n: u64, result: Result<(), StoreError>) {
        if let Err(e) = result {
            return self.unkept(session, &e);
        }
        let keep = self.keep.as_mut();
        if let Some(keeper) = keep.and_then(|k| k.sessions.get_mut(session)) {
            let mut ready = keeper.kept(n);
            if keeper.caught_up() {
                self.relay.set_kept(session, true);
                let kept = Utf8Bytes::from_static(r#"{"t":"kept"}"#);
                let host = self.relay.host_conn(session);
                ready.extend(host.map(|host| Outgoing::Send(host, kept)));
            }
            self.dispatch(ready);
        }
    }

    /// Goes on sharing without a file, and tells the host's page.
    fn unkept(&mut self, session: &str, e: &StoreError) {
        let Some(keep) = &mut self.keep else { return };
        let failed = |k: &&mut Keeper| !k.is_off() || k.is_again();
        let Some(keeper) = keep.sessions.get_mut(session).filter(failed) else {
            return;
        };
        let (store, mut out) = keeper.give_up();
        keep::remove(store);
        // One that's too big stays so.
        if *e != StoreError::TooBig {
            let again = keep_again(keep.state.clone(), session.to_owned(), keep.again);
            keep.runtime.spawn(again);
        }
        self.relay.set_kept(session, false);
        if let Some(host) = self.relay.host_conn(session) {
            let text = serde_json::json!({ "t": "unkept", "why": keep::why(e) });
            out.push(Outgoing::Send(host, text.to_string().into()));
        }
        self.dispatch(out);
    }
}

/// Makes a session's file, on a thread of its own, and gives it to the session. If that ended, or
/// went on without one meanwhile, the file goes again.
fn make_file(create: &Create, state: &Weak<Mutex<State>>, head: &Head, opening: &Bytes) {
    let made = create(head, opening);
    let unused = match state.upgrade() {
        Some(state) => state.lock().unwrap().made(head, made),
        None => made.ok(),
    };
    if let Some(store) = unused {
        let _ = store.end().delete();
    }
}

/// Tries another file for a session that goes on without one.
async fn keep_again(state: Weak<Mutex<State>>, session: String, again: Duration) {
    tokio::time::sleep(again).await;
    let Some(state) = state.upgrade() else { return };
    let mut s = state.lock().unwrap();
    let Some((head, opening)) = s.relay.head(&session) else {
        return;
    };
    let Some(keep) = &mut s.keep else { return };
    let keeper = keep.sessions.get_mut(&session);
    if keeper.is_some_and(Keeper::again) {
        let (create, state) = (keep.create.clone(), keep.state.clone());
        keep::spawn(move || make_file(&*create, &state, &head, &opening));
    }
}

/// Gives up on a session's file when something has waited for it too long.
async fn watch_disk(state: Weak<Mutex<State>>, session: String, limit: Duration) {
    loop {
        tokio::time::sleep(limit / 4).await;
        let Some(state) = state.upgrade() else { return };
        let mut s = state.lock().unwrap();
        let keep = s.keep.as_mut();
        let Some(keeper) = keep.and_then(|k| k.sessions.get_mut(&session)) else {
            return;
        };
        match keeper.waited() {
            None => {
                keeper.watched = false;
                return;
            }
            Some(waited) if waited >= limit => return s.unkept(&session, &StoreError::Slow),
            Some(_) => {}
        }
    }
}

type Shared = Arc<Mutex<State>>;

/// Lets connections that aren't WebSockets (`p2p.rs`) into the relay.
#[derive(Clone)]
pub struct RelayBridge {
    state: Shared,
}

impl RelayBridge {
    pub fn connect_async(&self, session: &str) -> (ConnId, mpsc::UnboundedReceiver<Cmd>) {
        self.connect_guest(session, None)
    }

    /// See `Relay::connect_guest`.
    pub fn connect_guest(
        &self,
        session: &str,
        seat: Option<String>,
    ) -> (ConnId, mpsc::UnboundedReceiver<Cmd>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let mut s = self.state.lock().unwrap();
        let conn = s.next;
        s.next += 1;
        s.queues.insert(conn, tx);
        s.relay.connect_guest(conn, session, seat);
        (conn, rx)
    }

    /// See `Relay::let_in`. False when the session has ended.
    pub fn let_in(&self, session: &str, seat: &str, name: &str) -> bool {
        let mut s = self.state.lock().unwrap();
        let out = s.relay.let_in(session, seat, name);
        s.pass(session, out);
        s.relay.has_session(session)
    }

    /// See `Relay::seat`.
    pub fn seat(&self, session: &str, seat: &str) -> Option<Seat> {
        let s = self.state.lock().unwrap();
        s.relay.seat(session, seat).cloned()
    }

    /// See `Relay::is_paused`.
    pub fn is_paused(&self, session: &str) -> bool {
        self.state.lock().unwrap().relay.is_paused(session)
    }

    pub fn handle(&self, conn: ConnId, text: &str) {
        let mut s = self.state.lock().unwrap();
        s.run(conn, |relay| relay.handle(conn, text));
    }

    pub fn handle_binary(&self, conn: ConnId, frame: &[u8]) {
        let mut s = self.state.lock().unwrap();
        s.run(conn, |relay| relay.handle_binary(conn, frame));
    }

    pub fn disconnect(&self, conn: ConnId) {
        let mut s = self.state.lock().unwrap();
        s.gone(conn);
    }
}

/// A running relay server. Dropping it stops accepting connections.
pub struct Server {
    state: Shared,
    mcp: SharedMcp,
    codes: SharedCodes,
    port: u16,
    stop: Arc<AtomicBool>,
    stop_tx: watch::Sender<bool>,
    accept_done: Option<std::sync::mpsc::Receiver<()>>,
    discovering: Option<JoinHandle<()>>,
}

impl Server {
    /// Listens on every interface, on the first of `ports` that's free (0 lets the system pick).
    pub fn start(policy: Policy, ports: &[u16]) -> io::Result<Server> {
        Self::start_with(policy, ports, true)
    }

    /// The app's server: `start` with `Policy::Registered`, whose relay takes WebSockets only
    /// from this computer. Join codes are still looked up from the network.
    pub fn start_app(ports: &[u16]) -> io::Result<Server> {
        Self::start_with(Policy::Registered, ports, false)
    }

    fn start_with(policy: Policy, ports: &[u16], remote: bool) -> io::Result<Server> {
        let mut last = io::Error::new(io::ErrorKind::InvalidInput, "no port to try");
        let listener = ports
            .iter()
            .find_map(|&port| match TcpListener::bind(("0.0.0.0", port)) {
                Ok(l) => Some(l),
                Err(e) => {
                    last = e;
                    None
                }
            })
            .ok_or(last)?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let rt = runtime();
        let async_listener = {
            let _enter = rt.enter();
            AsyncTcpListener::from_std(listener)?
        };
        let state = Arc::new(Mutex::new(State {
            relay: Relay::new(policy),
            queues: HashMap::new(),
            next: 1,
            keep: None,
        }));
        let stop = Arc::new(AtomicBool::new(false));
        let (stop_tx, stop_rx) = watch::channel(false);
        let (done_tx, done_rx) = std::sync::mpsc::sync_channel(1);
        let mcp: SharedMcp = Arc::new(Mutex::new(None));
        let codes: SharedCodes = Arc::default();
        {
            let (state, mcp, codes) = (state.clone(), mcp.clone(), codes.clone());
            rt.spawn(accept(
                async_listener,
                state,
                mcp,
                codes,
                remote,
                stop_rx,
                done_tx,
            ));
        }
        // Without the UDP port (something else has it), codes are still found over TCP.
        let discovering = UdpSocket::bind(("0.0.0.0", codes::DISCOVERY_PORT))
            .ok()
            .and_then(|socket| {
                let (codes, stop) = (codes.clone(), stop.clone());
                std::thread::Builder::new()
                    .name("collab-discovery".into())
                    .spawn(move || codes::serve_udp(socket, codes, stop))
                    .ok()
            });
        Ok(Server {
            state,
            mcp,
            codes,
            port,
            stop,
            stop_tx,
            accept_done: Some(done_rx),
            discovering,
        })
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Keeps every session shared from now on in a file in `root` (`keep.rs`).
    /// Whoever comes back to one that's there already hears that it's paused.
    pub fn keep_files(&self, root: PathBuf) {
        let paused = store::sessions(&root);
        let mut state = self.state.lock().unwrap();
        paused.for_each(|session| state.relay.expect(session));
        drop(state);
        self.keep_with(
            keep::LIMIT,
            keep::MOST,
            keep::AGAIN,
            move |head, opening| Store::create(&root, head, opening),
        );
    }

    fn keep_with(
        &self,
        limit: Duration,
        most: usize,
        again: Duration,
        create: impl Fn(&Head, &[u8]) -> Result<Store, OpenError> + Send + Sync + 'static,
    ) {
        self.state.lock().unwrap().keep = Some(Keep {
            create: Arc::new(create),
            limit,
            most,
            again,
            sessions: HashMap::new(),
            state: Arc::downgrade(&self.state),
            runtime: runtime(),
        });
    }

    /// See `Relay::register`.
    pub fn register(&self, session: &str, token: &str, host_key: &str) {
        self.state
            .lock()
            .unwrap()
            .relay
            .register(session, token, host_key);
    }

    /// A six-digit code guests find `found.session` with, until it ends.
    pub fn add_code(&self, found: Found) -> Result<String, String> {
        self.codes.lock().unwrap().add(found)
    }

    /// The code it had before a pause, if that's still free.
    pub fn add_code_again(&self, old: &str, found: Found) -> Result<String, String> {
        let mut codes = self.codes.lock().unwrap();
        match codes.add_again(old, &found) {
            true => Ok(old.to_owned()),
            false => codes.add(found),
        }
    }

    /// Gives a session another code. The old one finds nobody any more.
    pub fn change_code(&self, found: Found) -> Result<String, String> {
        let mut codes = self.codes.lock().unwrap();
        codes.remove_session(&found.session);
        codes.add(found)
    }

    /// See `Relay::seat_of`.
    pub fn seat_of(&self, session: &str, client: &str) -> Option<String> {
        let s = self.state.lock().unwrap();
        s.relay.seat_of(session, client).map(str::to_owned)
    }

    /// See `Relay::remove`.
    pub fn remove(&self, session: &str, seat: &str) {
        let mut state = self.state.lock().unwrap();
        let out = state.relay.remove(session, seat);
        state.pass(session, out);
    }

    /// For connections that aren't WebSockets (`p2p.rs`).
    pub fn bridge(&self) -> RelayBridge {
        RelayBridge {
            state: self.state.clone(),
        }
    }

    /// Ends a session for everyone in it, as the host's `end` would.
    pub fn end_session(&self, session: &str) {
        self.codes.lock().unwrap().remove_session(session);
        let mut state = self.state.lock().unwrap();
        let out = state.relay.end_session(session);
        state.pass(session, out);
    }

    /// The host is gone for now: see `Relay::pause_session`. Whether the session can go on.
    pub fn pause_session(&self, session: &str) -> bool {
        self.codes.lock().unwrap().remove_session(session);
        let mut state = self.state.lock().unwrap();
        let out = state.relay.pause_session(session);
        state.pass(session, out);
        state.relay.is_paused(session)
    }

    /// Pauses every session, as when the app quits. Those that can go on.
    pub fn pause_all(&self) -> Vec<String> {
        let mut sessions = self.state.lock().unwrap().relay.session_ids();
        sessions.retain(|session| self.pause_session(session));
        sessions
    }

    /// See `Relay::is_paused`.
    pub fn is_paused(&self, session: &str) -> bool {
        self.state.lock().unwrap().relay.is_paused(session)
    }

    /// See `Relay::forget`.
    pub fn forget(&self, session: &str) {
        self.state.lock().unwrap().relay.forget(session);
    }

    /// See `Relay::is_idle`.
    pub fn is_idle(&self) -> bool {
        self.state.lock().unwrap().relay.is_idle()
    }

    /// Goes on with a session from its file. False when it's shared already.
    pub fn resume(&self, store: Store, contents: &Contents) -> bool {
        let mut state = self.state.lock().unwrap();
        if !state.relay.restore(contents) {
            return false;
        }
        let changes = state.relay.changes(&contents.head.session, 0).count();
        let keeper = Keeper::resumed(store, changes);
        let session = contents.head.session.clone();
        if let Some(keep) = &mut state.keep {
            keep.sessions.insert(session, keeper);
        }
        true
    }

    /// Something for a session's file, beside what the relay puts there.
    pub fn note(&self, session: &str, note: Note) {
        let mut state = self.state.lock().unwrap();
        let out = match note {
            Note::Code { .. } => state.relay.publish(session, note),
            note => vec![Outgoing::Note(note)],
        };
        state.pass(session, out);
    }

    /// See `Relay::code`.
    pub fn code(&self, session: &str) -> Option<Note> {
        self.state.lock().unwrap().relay.code(session)
    }

    pub fn session_count(&self) -> usize {
        self.state.lock().unwrap().relay.session_count()
    }

    /// See `Relay::session_tokens`.
    pub fn session_tokens(&self) -> Vec<(String, String)> {
        self.state.lock().unwrap().relay.session_tokens()
    }

    pub fn has_session(&self, session: &str) -> bool {
        self.state.lock().unwrap().relay.has_session(session)
    }

    /// Lets agents in at `/mcp/<token>`, with the page answering at `/bridge/<bridge_key>`, or
    /// (`None`) stops. Agents' sessions start over either way. The token stays because this
    /// server listens on every interface.
    pub fn set_mcp(&self, token_and_key: Option<(&str, &str)>) {
        *self.mcp.lock().unwrap() = token_and_key.map(|(token, key)| Mcp::new(Some(token), key));
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.stop_tx.send(true);
        if let Some(done) = self.accept_done.take() {
            let _ = done.recv_timeout(Duration::from_millis(500));
        }
        if let Some(t) = self.discovering.take() {
            let _ = t.join();
        }
    }
}

async fn accept(
    listener: AsyncTcpListener,
    state: Shared,
    mcp: SharedMcp,
    codes: SharedCodes,
    remote: bool,
    mut stop_rx: watch::Receiver<bool>,
    done_tx: std::sync::mpsc::SyncSender<()>,
) {
    loop {
        tokio::select! {
            _ = stop_rx.changed() => break,
            res = listener.accept() => {
                let Ok((stream, _)) = res else { continue };
                let _ = stream.set_nodelay(true);
                let (state, mcp, codes) = (state.clone(), mcp.clone(), codes.clone());
                tokio::spawn(serve(stream, state, mcp, codes, remote));
            }
        }
    }
    drop(listener);
    let _ = done_tx.send(());
}

/// The path a request is for, read without taking it off the socket, so the WebSocket
/// handshake can still read the whole request.
pub(super) async fn peek_path(stream: &AsyncTcpStream, by: Instant) -> Option<String> {
    let mut buf = [0u8; 4096];
    loop {
        let n = tokio::time::timeout_at(by, stream.peek(&mut buf))
            .await
            .ok()?
            .ok()?;
        if n == 0 {
            return None;
        }
        if let Some(end) = buf[..n].iter().position(|&b| b == b'\n') {
            let line = std::str::from_utf8(&buf[..end]).ok()?;
            let target = line.split(' ').nth(1)?;
            return Some(target.split('?').next().unwrap_or(target).to_owned());
        }
        if n == buf.len() || Instant::now() >= by {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// The longest head a request may have.
const MAX_HEAD: usize = 16 << 10;

/// Takes a request's head off the socket, without what came after it. `None` when it doesn't end
/// by `by`, or within 16 KB.
pub(super) async fn read_head(stream: &mut AsyncTcpStream, by: Instant) -> Option<Vec<u8>> {
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        match tokio::time::timeout_at(by, stream.read(&mut buf)).await {
            Ok(Ok(n)) if n > 0 => head.extend_from_slice(&buf[..n]),
            _ => return None,
        }
        if let Some(at) = head.windows(4).position(|w| w == b"\r\n\r\n") {
            head.truncate(at + 4);
            return (head.len() <= MAX_HEAD).then_some(head);
        }
        if head.len() >= MAX_HEAD {
            return None;
        }
    }
}

/// Answers a request with a status and nothing else, and closes. Closing with some of the request
/// unread resets the connection, which can cut the answer off, on Windows most of all. So this
/// reads the head first, and then what else comes until the other side closes, or `by`.
async fn turn_away(mut stream: AsyncTcpStream, status: &str, by: Instant) {
    if read_head(&mut stream, by).await.is_none() {
        return;
    }
    let answer = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    if stream.write_all(answer.as_bytes()).await.is_err() || stream.shutdown().await.is_err() {
        return;
    }
    let mut rest = [0u8; 4096];
    while let Ok(Ok(1..)) = tokio::time::timeout_at(by, stream.read(&mut rest)).await {}
}

pub(super) fn into_blocking_std(stream: AsyncTcpStream) -> Option<TcpStream> {
    let std_stream = stream.into_std().ok()?;
    std_stream.set_nonblocking(false).ok()?;
    std_stream.set_read_timeout(Some(HELLO_TIMEOUT)).ok()?;
    std_stream.set_write_timeout(Some(HELLO_TIMEOUT)).ok()?;
    Some(std_stream)
}

/// The page's end of the MCP server: agents' tool calls go out on it, and answers come back.
/// Only this computer can open it.
pub(super) async fn bridge(stream: AsyncTcpStream, mcp: SharedMcp, path: &str, by: Instant) {
    let local = stream.peer_addr().is_ok_and(|a| a.ip().is_loopback());
    if !local || !mcp::bridge_allowed(&mcp, path) {
        return turn_away(stream, "404 Not Found", by).await;
    }
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_FRAME))
        .max_frame_size(Some(MAX_FRAME));
    let Ok(Ok(mut ws)) = tokio::time::timeout_at(
        by,
        tokio_tungstenite::accept_async_with_config(stream, Some(config)),
    )
    .await
    else {
        return;
    };
    let (tx, mut rx) = mpsc::unbounded_channel();
    let id = mcp::bridge_opened(&mcp, tx);
    pump(&mut ws, &mut rx, None, |frame| {
        if let Incoming::Text(text) = frame {
            mcp::bridge_text(&mcp, id, text.as_str());
        }
    })
    .await;
    mcp::bridge_closed(&mcp, id);
}

/// The session id in a `/v1/<session>` path.
fn session_from_path(path: &str) -> Option<&str> {
    let id = path.strip_prefix("/v1/")?;
    (!id.is_empty() && !id.contains('/')).then_some(id)
}

/// One TCP connection. With `remote` false, a relay WebSocket from another computer is turned
/// away.
async fn serve(
    stream: AsyncTcpStream,
    state: Shared,
    mcp: SharedMcp,
    codes: SharedCodes,
    remote: bool,
) {
    let by = Instant::now() + HELLO_TIMEOUT;
    match peek_path(&stream, by).await {
        Some(p) if mcp::is_mcp_path(&p) => {
            if let Some(s) = into_blocking_std(stream) {
                tokio::task::spawn_blocking(move || mcp::serve_http(s, &mcp));
            }
            return;
        }
        Some(p) if p.starts_with("/bridge/") => return bridge(stream, mcp, &p, by).await,
        Some(p) if p.starts_with("/join/") => {
            if let Some(s) = into_blocking_std(stream) {
                tokio::task::spawn_blocking(move || codes::serve_http(s, &codes));
            }
            return;
        }
        _ => {}
    }
    if !remote && !stream.peer_addr().is_ok_and(|a| a.ip().is_loopback()) {
        return turn_away(stream, "403 Forbidden", by).await;
    }
    let mut session = String::new();
    // tungstenite's callback type; its error is an HTTP response, which is big.
    #[allow(clippy::result_large_err)]
    let check_path = |req: &Request, res: Response| -> Result<Response, ErrorResponse> {
        // The token comes in the hello, so a query string (from an invite link) is ignored.
        match session_from_path(req.uri().path()) {
            Some(id) => {
                session = id.to_owned();
                Ok(res)
            }
            None => {
                let mut err = ErrorResponse::new(Some("Not a Writan session.".into()));
                *err.status_mut() = StatusCode::NOT_FOUND;
                Err(err)
            }
        }
    };
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_FRAME))
        .max_frame_size(Some(MAX_FRAME));
    let Ok(Ok(mut ws)) = tokio::time::timeout_at(
        by,
        tokio_tungstenite::accept_hdr_async_with_config(stream, check_path, Some(config)),
    )
    .await
    else {
        return;
    };

    let (tx, mut rx) = mpsc::unbounded_channel();
    let conn = {
        let mut s = state.lock().unwrap();
        let conn = s.next;
        s.next += 1;
        s.queues.insert(conn, tx);
        s.relay.connect(conn, &session);
        conn
    };
    pump(&mut ws, &mut rx, Some(by), |frame| {
        let mut s = state.lock().unwrap();
        s.run(conn, |relay| match frame {
            Incoming::Text(text) => relay.handle(conn, text.as_str()),
            Incoming::Binary(data) => relay.handle_binary(conn, &data),
        });
    })
    .await;
    let mut s = state.lock().unwrap();
    s.gone(conn);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use tungstenite::{Message, WebSocket};

    type Ws = WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>;

    fn open(port: u16, session: &str) -> Ws {
        let url = format!("ws://127.0.0.1:{port}/v1/{session}?token=ignored");
        let (ws, _) = tungstenite::connect(url).unwrap();
        if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws.get_ref() {
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        }
        ws
    }

    fn send(ws: &mut Ws, v: Value) {
        ws.send(Message::text(v.to_string())).unwrap();
    }

    fn recv(ws: &mut Ws) -> Value {
        loop {
            match ws.read().unwrap() {
                Message::Text(t) => return serde_json::from_str(t.as_str()).unwrap(),
                _ => continue,
            }
        }
    }

    #[test]
    fn collab_two_clients_share_a_document_over_sockets() {
        let server = Server::start(Policy::Registered, &[0]).unwrap();
        server.register("doc", "tok", "hk");
        let port = server.port();

        let mut host = open(port, "doc");
        send(
            &mut host,
            json!({ "t": "hello", "v": 1, "token": "tok", "client": "h", "name": "Host",
                    "color": "#f00", "hostKey": "hk",
                    "snapshot": { "name": "Deck.pptx", "kind": "pptx", "bytes": "UEsDBA==" } }),
        );
        assert_eq!(recv(&mut host)["t"], "welcome");
        send(
            &mut host,
            json!({ "t": "op", "id": "h1", "base": 0, "steps": ["a"] }),
        );
        assert_eq!(recv(&mut host)["seq"], 1);

        let mut guest = open(port, "doc");
        send(
            &mut guest,
            json!({ "t": "hello", "v": 1, "token": "tok", "client": "g", "name": "Guest", "color": "#0f0" }),
        );
        let welcome = recv(&mut guest);
        assert_eq!(welcome["snapshot"], "UEsDBA==");
        assert_eq!(welcome["session"]["kind"], "pptx");
        assert_eq!(welcome["ops"][0]["steps"], json!(["a"]));
        assert_eq!(recv(&mut host)["t"], "join");

        // Both send at once; both see the same order.
        for i in 0..20 {
            send(
                &mut host,
                json!({ "t": "op", "id": format!("h{i}"), "base": 1, "steps": [i] }),
            );
            send(
                &mut guest,
                json!({ "t": "op", "id": format!("g{i}"), "base": 1, "steps": [i] }),
            );
        }
        let order = |ws: &mut Ws| -> Vec<(u64, String)> {
            (0..40)
                .map(|_| {
                    let m = recv(ws);
                    assert_eq!(m["t"], "op");
                    (
                        m["seq"].as_u64().unwrap(),
                        m["id"].as_str().unwrap().to_owned(),
                    )
                })
                .collect()
        };
        let seen_by_host = order(&mut host);
        let seen_by_guest = order(&mut guest);
        assert_eq!(seen_by_host, seen_by_guest);
        let seqs: Vec<u64> = seen_by_host.iter().map(|(s, _)| *s).collect();
        assert_eq!(seqs, (2..42).collect::<Vec<_>>());

        // Unsharing tells everyone and closes them.
        server.end_session("doc");
        assert_eq!(
            recv(&mut guest),
            json!({ "t": "end", "reason": "host-stopped" })
        );
        assert_eq!(recv(&mut host)["t"], "end");
        assert_eq!(server.session_count(), 0);
    }

    #[test]
    fn collab_server_turns_away_other_paths() {
        let server = Server::start(Policy::Registered, &[0]).unwrap();
        let url = format!("ws://127.0.0.1:{}/elsewhere", server.port());
        assert!(tungstenite::connect(url).is_err());
        assert_eq!(session_from_path("/v1/abc"), Some("abc"));
        assert_eq!(session_from_path("/v1/"), None);
        assert_eq!(session_from_path("/v1/a/b"), None);
    }

    /// The app's relay takes WebSockets from this computer only; another computer joins through
    /// `p2p.rs`. Reaching this computer at its own network address counts as another computer.
    #[test]
    fn collab_the_apps_relay_turns_away_websockets_from_the_network() {
        let server = Server::start_app(&[0]).unwrap();
        server.register("doc", "tok", "hk");
        let mut ws = open(server.port(), "doc");
        send(
            &mut ws,
            json!({ "t": "hello", "v": 1, "token": "tok", "client": "c", "hostKey": "hk", "snapshot": { "name": "a", "kind": "docx", "bytes": "" } }),
        );
        assert_eq!(recv(&mut ws)["t"], "welcome");
        let Some(ip) = super::super::lan_addresses().into_iter().next() else {
            eprintln!("no network address; skipped");
            return;
        };
        let url = format!("ws://{ip}:{}/v1/doc", server.port());
        let err = tungstenite::connect(url).unwrap_err().to_string();
        assert!(err.contains("403"), "{err}");
        // Codes are still looked up from the network.
        let code = server.add_code(codes::test_found("doc")).unwrap();
        let (status, _, _) = http_at(ip, server.port(), &format!("/join/{code}"));
        assert!(status.contains("200"), "{status}");
    }

    /// An answer given without reading the request leaves it unread, and closing then resets the
    /// connection, which can take the answer with it.
    #[test]
    fn collab_a_request_turned_away_gets_its_answer_and_a_clean_end() {
        use std::io::{Read, Write};
        let server = Server::start_app(&[0]).unwrap();
        let network = super::super::lan_addresses().into_iter().next();
        let here = std::net::Ipv4Addr::LOCALHOST;
        // One with a body has it arrive along with the head.
        for (ip, path, status, body) in [
            (Some(here), "/bridge/wrong", "404", 0),
            (network, "/v1/doc", "403", 0),
            (Some(here), "/bridge/wrong", "404", 5),
            (network, "/v1/doc", "403", 5),
        ] {
            let Some(ip) = ip else { continue };
            let mut s = TcpStream::connect((ip, server.port())).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let long = "x".repeat(6000);
            write!(
                s,
                "GET {path} HTTP/1.1\r\nHost: a\r\nX-Long: {long}\r\nContent-Length: {body}\r\n\r\n{}",
                "b".repeat(body)
            )
            .unwrap();
            let mut answer = String::new();
            s.read_to_string(&mut answer).expect("the end, not a reset");
            assert!(answer.contains(status), "{answer}");
        }
        // The rest of a body can still come after the answer.
        let mut s = TcpStream::connect((here, server.port())).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        write!(
            s,
            "GET /bridge/wrong HTTP/1.1\r\nContent-Length: 15\r\n\r\n"
        )
        .unwrap();
        for _ in 0..3 {
            std::thread::sleep(Duration::from_millis(100));
            s.write_all(b"later").expect("still open, not a reset");
        }
        let mut answer = String::new();
        s.read_to_string(&mut answer).expect("the end, not a reset");
        assert!(answer.contains("404"), "{answer}");
        // The limit is on the head alone, however much comes in one read.
        for (long, answered) in [((16 << 10) - 60, true), (16 << 10, false)] {
            let mut s = TcpStream::connect((here, server.port())).unwrap();
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
            let long = "x".repeat(long);
            let _ = write!(
                s,
                "GET /bridge/wrong HTTP/1.1\r\nX-Long: {long}\r\n\r\nbody"
            );
            let mut answer = String::new();
            let _ = s.read_to_string(&mut answer);
            assert_eq!(answer.contains("404"), answered, "{answer}");
        }
    }

    /// One HTTP request; returns the status line, headers and body.
    fn http(
        port: u16,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> (String, String, String) {
        http_to(
            std::net::Ipv4Addr::LOCALHOST,
            port,
            method,
            path,
            headers,
            body,
        )
    }

    fn http_at(ip: std::net::Ipv4Addr, port: u16, path: &str) -> (String, String, String) {
        http_to(ip, port, "GET", path, &[], "")
    }

    fn http_to(
        ip: std::net::Ipv4Addr,
        port: u16,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> (String, String, String) {
        use std::io::{Read, Write};
        let mut s = TcpStream::connect((ip, port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nContent-Length: {}\r\n",
            body.len()
        );
        if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
            req.push_str(&format!("Host: {ip}:{port}\r\n"));
        }
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        req.push_str(body);
        s.write_all(req.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        let (head, body) = out.split_once("\r\n\r\n").unwrap();
        let (status, headers) = head.split_once("\r\n").unwrap_or((head, ""));
        (status.to_owned(), headers.to_owned(), body.to_owned())
    }

    #[test]
    fn collab_join_codes_are_looked_up_over_http() {
        let server = Server::start(Policy::Registered, &[0]).unwrap();
        let port = server.port();
        server.register("doc", "tok", "hk");
        let code = server.add_code(codes::test_found("doc")).unwrap();
        let (status, _, body) = http(port, "GET", &format!("/join/{code}"), &[], "");
        assert!(status.contains("200"), "{status}");
        // The endpoint to ask at and a key to ask with, never the relay's token.
        let found: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            found,
            serde_json::to_value(codes::test_found("doc")).unwrap()
        );
        assert!(!body.contains("tok"), "{body}");
        // A web page can't look codes up, and a wrong code finds nothing.
        let (status, _, _) = http(
            port,
            "GET",
            &format!("/join/{code}"),
            &[("Origin", "http://evil.example")],
            "",
        );
        assert!(status.contains("403"), "{status}");
        // Nor can one that rebinds its own name to this computer.
        let (status, _, _) = http(
            port,
            "GET",
            &format!("/join/{code}"),
            &[("Host", "evil.example")],
            "",
        );
        assert!(status.contains("403"), "{status}");
        let wrong = if code == "000000" { "000001" } else { "000000" };
        assert!(http(port, "GET", &format!("/join/{wrong}"), &[], "")
            .0
            .contains("404"));
        // Once the session ends, its code does too.
        server.end_session("doc");
        assert!(http(port, "GET", &format!("/join/{code}"), &[], "")
            .0
            .contains("404"));
    }

    #[test]
    fn collab_mcp_calls_go_to_the_page_and_back() {
        let server = Server::start(Policy::Registered, &[0]).unwrap();
        let port = server.port();
        // Off until it's turned on.
        let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","clientInfo":{"name":"codex-mcp-client"}}}"#;
        assert!(http(port, "POST", "/mcp/tok", &[], init).0.contains("404"));
        server.set_mcp(Some(("tok", "key")));
        assert!(http(port, "POST", "/mcp/nope", &[], init).0.contains("404"));
        // A web page, and Tailscale Funnel passing on a request from the internet, are refused.
        for header in [
            ("Origin", "http://evil.example"),
            ("Tailscale-Funnel-Request", "?1"),
        ] {
            assert!(http(port, "POST", "/mcp/tok", &[header], init)
                .0
                .contains("403"));
        }
        // A web page can't drive it.
        assert!(http(
            port,
            "POST",
            "/mcp/tok",
            &[("Origin", "http://evil.example")],
            init
        )
        .0
        .contains("403"));

        let (status, headers, body) = http(
            port,
            "POST",
            "/mcp/tok?agent=codex",
            &[("Content-Type", "application/json")],
            init,
        );
        assert!(status.contains("200"), "{status}");
        let reply: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(reply["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(reply["result"]["serverInfo"]["name"], "writan");
        let session = headers
            .lines()
            .find_map(|l| l.strip_prefix("Mcp-Session-Id: "))
            .unwrap()
            .to_owned();

        // Without the page, a tool call says so.
        let list = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
        let (_, _, body) = http(
            port,
            "POST",
            "/mcp/tok",
            &[("Mcp-Session-Id", &session)],
            list,
        );
        assert!(body.contains("Writan is closed"), "{body}");

        // The page's bridge: the wrong key is refused, the right one gets the call.
        assert!(tungstenite::connect(format!("ws://127.0.0.1:{port}/bridge/nope")).is_err());
        let (mut page, _) =
            tungstenite::connect(format!("ws://127.0.0.1:{port}/bridge/key")).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let caller = std::thread::spawn(move || {
            http(
                port,
                "POST",
                "/mcp/tok",
                &[("Mcp-Session-Id", &session)],
                list,
            )
        });
        let call: Value = loop {
            if let Message::Text(t) = page.read().unwrap() {
                break serde_json::from_str(t.as_str()).unwrap();
            }
        };
        assert_eq!(call["t"], "call");
        assert_eq!(call["method"], "tools/list");
        assert_eq!(call["agent"], "codex");
        assert_eq!(call["client"], "codex-mcp-client");
        page.send(Message::text(
            json!({ "t": "result", "id": call["id"], "result": { "tools": [] } }).to_string(),
        ))
        .unwrap();
        let (status, _, body) = caller.join().unwrap();
        assert!(status.contains("200"));
        let reply: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            reply,
            json!({ "jsonrpc": "2.0", "id": 2, "result": { "tools": [] } })
        );
        assert_eq!(call["local"], true);

        // Tailscale passes a call from another device on from 127.0.0.1, with X-Forwarded-For.
        let session = call["session"].as_str().unwrap().to_owned();
        let session2 = session.clone();
        let caller = std::thread::spawn(move || {
            let headers = [
                ("Mcp-Session-Id", session2.as_str()),
                ("X-Forwarded-For", "100.100.1.2"),
            ];
            http(port, "POST", "/mcp/tok", &headers, list)
        });
        let call: Value = loop {
            if let Message::Text(t) = page.read().unwrap() {
                break serde_json::from_str(t.as_str()).unwrap();
            }
        };
        assert_eq!(call["local"], false);
        page.send(Message::text(
            json!({ "t": "result", "id": call["id"], "result": { "tools": [] } }).to_string(),
        ))
        .unwrap();
        caller.join().unwrap();

        // The page's list of tools answers tools/list once the page is gone.
        page.send(Message::text(
            json!({ "t": "tools", "tools": [{ "name": "list_documents" }] }).to_string(),
        ))
        .unwrap();
        page.close(None).unwrap();
        while page.read().is_ok() {}
        std::thread::sleep(Duration::from_millis(100));
        let (_, _, body) = http(
            port,
            "POST",
            "/mcp/tok",
            &[("Mcp-Session-Id", &session)],
            list,
        );
        let reply: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            reply["result"]["tools"][0]["name"], "list_documents",
            "{body}"
        );

        // A notification gets no answer; an unknown session starts over.
        let note = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert!(http(
            port,
            "POST",
            "/mcp/tok",
            &[("Mcp-Session-Id", call["session"].as_str().unwrap())],
            note
        )
        .0
        .contains("202"));
        assert!(http(
            port,
            "POST",
            "/mcp/tok",
            &[("Mcp-Session-Id", "gone")],
            list
        )
        .0
        .contains("404"));
        // The newer handshake isn't spoken; clients fall back to initialize.
        let discover = r#"{"jsonrpc":"2.0","id":3,"method":"server/discover"}"#;
        let (_, _, body) = http(port, "POST", "/mcp/tok", &[], discover);
        assert!(body.contains("-32601"), "{body}");
        // The relay still works on the same port.
        let mut ws = open(port, "nothing");
        send(
            &mut ws,
            json!({ "t": "hello", "v": 1, "token": "x", "client": "c" }),
        );
    }

    #[test]
    fn collab_async_socket_delivers_burst_past_batch_limit_before_close() {
        let server = Server::start(Policy::Open, &[0]).unwrap();
        let url = format!("ws://127.0.0.1:{}/v1/burst", server.port());
        let (htx, hrx) = std::sync::mpsc::channel::<String>();
        let host = super::super::client::connect(&url)
            .unwrap()
            .run(
                move |t| {
                    let _ = htx.send(t.to_owned());
                },
                |_| {},
            )
            .unwrap();
        assert!(host.send(
            r#"{"t":"hello","v":1,"token":"t","client":"h","hostKey":"k","snapshot":{"name":"a.docx","kind":"docx","bytes":"AAAA"}}"#
                .into()
        ));
        assert!(hrx
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .contains("welcome"));

        let (gtx, grx) = std::sync::mpsc::channel::<String>();
        let (closed_tx, closed_rx) = std::sync::mpsc::channel::<String>();
        let guest = super::super::client::connect(&url)
            .unwrap()
            .run(
                move |t| {
                    let _ = gtx.send(t.to_owned());
                },
                move |r| {
                    let _ = closed_tx.send(r);
                },
            )
            .unwrap();
        assert!(guest.send(r#"{"t":"hello","v":1,"token":"t","client":"g"}"#.into()));
        assert!(grx
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .contains("welcome"));

        // Queue 65 frames (> MAX_BATCH = 64) back-to-back followed immediately by `end` + close.
        for i in 1..=65u64 {
            assert!(host.send(format!(
                r#"{{"t":"op","id":"b{i}","base":{},"steps":[{i}]}}"#,
                i - 1
            )));
        }
        assert!(host.send(r#"{"t":"end"}"#.into()));
        host.close();

        for i in 1..=65u64 {
            let msg: Value =
                serde_json::from_str(&grx.recv_timeout(Duration::from_secs(5)).unwrap()).unwrap();
            assert_eq!(msg["t"], "op");
            assert_eq!(msg["seq"], i);
            assert_eq!(msg["id"], format!("b{i}"));
        }
        let end: Value =
            serde_json::from_str(&grx.recv_timeout(Duration::from_secs(5)).unwrap()).unwrap();
        assert_eq!(end["t"], "end");
        assert!(closed_rx.recv_timeout(Duration::from_secs(5)).is_ok());
    }

    #[test]
    fn collab_binary_snapshot_transfers_over_async_websockets() {
        let server = Server::start(Policy::Open, &[0]).unwrap();
        let url = format!("ws://127.0.0.1:{}/v1/bin-doc", server.port());
        let doc_bytes: Vec<u8> = (0..(512 << 10)).map(|i| (i * 13 + 5) as u8).collect();

        let (htx, hrx) = std::sync::mpsc::channel::<Incoming>();
        let host = super::super::client::connect(&url)
            .unwrap()
            .run_frames(
                move |f| {
                    let _ = htx.send(f);
                },
                |_| {},
            )
            .unwrap();
        let host_hdr = json!({
            "t": "hello", "v": 1, "binary": true, "token": "tok", "client": "h",
            "hostKey": "hk", "snapshot": { "name": "Big.docx", "kind": "docx" }
        })
        .to_string();
        assert!(
            host.send_binary(super::super::relay::encode_binary_envelope(
                &host_hdr, &doc_bytes
            ))
        );
        let Incoming::Binary(hw) = hrx.recv_timeout(Duration::from_secs(5)).unwrap() else {
            panic!("expected binary welcome for host");
        };
        let (_, hp) = super::super::relay::decode_binary_envelope(&hw).unwrap();
        assert_eq!(hp, doc_bytes.as_slice());

        let (gtx, grx) = std::sync::mpsc::channel::<Incoming>();
        let guest = super::super::client::connect(&url)
            .unwrap()
            .run_frames(
                move |f| {
                    let _ = gtx.send(f);
                },
                |_| {},
            )
            .unwrap();
        assert!(
            guest.send(r#"{"t":"hello","v":1,"binary":true,"token":"tok","client":"g"}"#.into())
        );
        let Incoming::Binary(gw) = grx.recv_timeout(Duration::from_secs(5)).unwrap() else {
            panic!("expected binary welcome for guest");
        };
        let (gh, gp) = super::super::relay::decode_binary_envelope(&gw).unwrap();
        let parsed: Value = serde_json::from_str(gh).unwrap();
        assert_eq!(parsed["t"], "welcome");
        assert_eq!(parsed["binarySnapshot"], true);
        assert_eq!(gp, doc_bytes.as_slice());
        // Binary wire frame must be strictly smaller than raw base64 alone (4/3 inflation).
        assert!(gw.len() < (doc_bytes.len() * 4) / 3);

        host.close();
        guest.close();
    }
}

/// Sessions kept in files, on disks that behave and ones that don't.
#[cfg(test)]
mod file_tests {
    use super::super::store::tests::{create_on, Fake, Plan};
    use super::super::store::{Contents, Note, OnDisk};
    use super::*;
    use serde_json::{json, Value};
    use std::path::Path;
    use std::time::Instant as Clock;

    const SOON: Duration = Duration::from_secs(5);

    struct Room {
        server: Server,
        disk: Fake,
        tmp: tempfile::TempDir,
    }

    struct Person {
        bridge: RelayBridge,
        conn: ConnId,
        rx: mpsc::UnboundedReceiver<Cmd>,
        name: String,
        made: u64,
    }

    fn room(limit: Duration, plan: Plan) -> Room {
        room_again(limit, plan, keep::AGAIN)
    }

    /// `room`, trying another file that soon after one failed.
    fn room_again(limit: Duration, plan: Plan, again: Duration) -> Room {
        let tmp = tempfile::tempdir().unwrap();
        let server = Server::start(Policy::Registered, &[0]).unwrap();
        let disk = Fake(Arc::new(Mutex::new(plan)));
        let (root, on) = (tmp.path().join("collab"), disk.clone());
        server.keep_with(limit, keep::MOST, again, move |head, opening| {
            create_on(&on, &root, head, opening)
        });
        Room { server, disk, tmp }
    }

    impl Room {
        fn root(&self) -> PathBuf {
            self.tmp.path().join("collab")
        }

        fn folder(&self, session: &str) -> PathBuf {
            self.root().join(format!("host-{session}"))
        }

        fn plan(&self, f: impl FnOnce(&mut Plan)) {
            f(&mut self.disk.0.lock().unwrap());
        }

        /// Someone says hello, the host with the document. Doesn't wait for the welcome.
        fn hello(&self, session: &str, name: &str) -> Person {
            let bridge = self.server.bridge();
            let (conn, rx) = bridge.connect_async(session);
            let mut hello =
                json!({ "t": "hello", "v": 1, "token": "t", "client": name, "clientKey": name });
            if name == "host" {
                let file = json!({ "path": "/a.docx", "sha": "s0", "engine": "e", "version": "1" });
                hello["hostKey"] = "h".into();
                hello["snapshot"] =
                    json!({ "name": "a.docx", "kind": "docx", "bytes": "AAEC", "file": file });
            }
            bridge.handle(conn, &hello.to_string());
            Person {
                bridge,
                conn,
                rx,
                name: name.into(),
                made: 0,
            }
        }

        fn share(&self, session: &str) -> (Person, Person) {
            self.server.register(session, "t", "h");
            let mut host = self.hello(session, "host");
            host.until("welcome");
            let mut guest = self.hello(session, "guest");
            guest.until("welcome");
            host.until("join");
            (host, guest)
        }
    }

    impl Person {
        fn send(&self, msg: Value) {
            self.bridge.handle(self.conn, &msg.to_string());
        }

        fn change(&mut self) {
            self.made += 1;
            let id = format!("{}:{}", self.name, self.made);
            self.send(json!({ "t": "op", "id": id, "base": 0, "steps": { "n": self.made } }));
        }

        /// What came so far: messages, and `null` for the end of the connection.
        fn heard(&mut self) -> Vec<Value> {
            let mut all = Vec::new();
            while let Ok(cmd) = self.rx.try_recv() {
                all.push(match cmd {
                    Cmd::Text(text) => serde_json::from_str(text.as_str()).unwrap(),
                    Cmd::Binary(_) => json!({ "t": "binary" }),
                    Cmd::Close => Value::Null,
                });
            }
            all
        }

        /// Everything up to the first message of a kind.
        fn until(&mut self, t: &str) -> Vec<Value> {
            let by = Clock::now() + SOON;
            let mut all = Vec::new();
            loop {
                all.extend(self.heard());
                if all.iter().any(|m| m["t"] == t) {
                    return all;
                }
                assert!(Clock::now() < by, "{} never heard {t}: {all:?}", self.name);
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn kinds(all: &[Value]) -> Vec<&str> {
        all.iter()
            .map(|m| m["t"].as_str().unwrap_or("close"))
            .collect()
    }

    fn wait_for(what: &str, ok: impl Fn() -> bool) {
        let by = Clock::now() + SOON;
        while !ok() {
            assert!(Clock::now() < by, "{what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Opens a copy of a session's folder, as a launch after a power cut now would find it.
    fn read(root: &Path, session: &str) -> Contents {
        let tmp = tempfile::tempdir().unwrap();
        let to = tmp.path().join("collab").join(format!("host-{session}"));
        std::fs::create_dir_all(&to).unwrap();
        let from = root.join(format!("host-{session}"));
        std::fs::copy(from.join("log"), to.join("log")).unwrap();
        let opened = Store::open(&tmp.path().join("collab"), session);
        opened.unwrap().1
    }

    #[test]
    fn nobody_hears_of_a_change_before_its_on_disk() {
        let room = room(SOON * 4, Plan::default());
        let (mut host, mut guest) = room.share("doc");
        room.plan(|p| p.stuck = true);
        guest.change();
        host.send(json!({ "t": "presence", "data": 1 }));
        host.send(json!({ "t": "settled" }));
        host.change();
        // Someone who comes now would be told of the change too.
        let mut late = room.hello("doc", "late");
        std::thread::sleep(Duration::from_millis(100));
        for person in [&mut host, &mut guest, &mut late] {
            assert_eq!(person.heard(), Vec::<Value>::new());
        }
        room.plan(|p| p.stuck = false);
        assert_eq!(
            kinds(&guest.until("join")),
            ["op", "presence", "op", "join"]
        );
        assert_eq!(kinds(&host.until("join")), ["op", "settled", "op", "join"]);
        let welcome = &late.until("welcome")[0];
        assert_eq!(welcome["ops"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn a_stuck_disk_holds_up_nothing_else() {
        let room = room(SOON * 4, Plan::default());
        let (_host, mut guest) = room.share("doc");
        room.server.register("other", "t", "h");
        room.plan(|p| p.stuck = true);
        guest.change();
        // Neither the relay's lock nor another document waits for it.
        let began = Clock::now();
        for _ in 0..100 {
            guest.change();
            assert!(room.server.has_session("other"));
        }
        assert!(began.elapsed() < Duration::from_secs(1));
        room.plan(|p| p.stuck = false);
        wait_for("the changes", || guest.rx.len() == 101);
    }

    #[test]
    fn sharing_goes_on_when_the_disk_doesnt() {
        let short = Duration::from_millis(200);
        type Trouble = fn(&mut Plan);
        let cases: [(&str, Duration, Trouble); 3] = [
            ("slow", short, |p| p.stuck = true),
            ("full", SOON * 4, |p| p.room = Some(p.bytes.len() + 200)),
            ("failed", SOON * 4, |p| p.bad_sync = Some(p.syncs + 1)),
        ];
        for (why, limit, trouble) in cases {
            let room = room(limit, Plan::default());
            let (mut host, mut guest) = room.share("doc");
            room.plan(trouble);
            for _ in 0..20 {
                guest.change();
                host.change();
            }
            let heard = host.until("unkept");
            let told = heard.iter().find(|m| m["t"] == "unkept").unwrap();
            assert_eq!(told["why"], why);
            // And from here on nothing waits, or is told twice.
            host.change();
            host.send(json!({ "t": "save", "seq": 1, "sha": "s1", "path": "/a.docx" }));
            let mut all = heard;
            all.extend(host.until("noted"));
            for (who, all) in [
                ("host", all),
                ("guest", {
                    wait_for("the guest's", || guest.rx.len() >= 41);
                    guest.heard()
                }),
            ] {
                let seqs = all
                    .iter()
                    .filter(|m| m["t"] == "op")
                    .map(|m| m["seq"].as_u64().unwrap());
                assert_eq!(
                    seqs.collect::<Vec<_>>(),
                    (1..=41).collect::<Vec<_>>(),
                    "{why} {who}"
                );
                let unkept = all.iter().filter(|m| m["t"] == "unkept").count();
                assert_eq!(unkept, usize::from(who == "host"), "{why}");
            }
            room.plan(|p| p.stuck = false);
            wait_for("the file to go", || !room.folder("doc").exists());
        }
    }

    #[test]
    fn sharing_goes_on_when_the_file_cant_be_made() {
        let tmp = tempfile::tempdir().unwrap();
        std::fs::write(tmp.path().join("collab"), b"in the way").unwrap();
        let room = room(SOON, Plan::default());
        room.server.keep_files(tmp.path().join("collab"));
        room.server.register("doc", "t", "h");
        let mut host = room.hello("doc", "host");
        assert_eq!(kinds(&host.until("unkept")), ["welcome", "unkept"]);
        host.change();
        host.until("op");
    }

    #[test]
    fn a_file_made_too_late_goes_again() {
        let room = room(SOON, Plan::default());
        let gate = Arc::new(Mutex::new(()));
        for ended in [false, true] {
            let held = gate.lock().unwrap();
            let (root, theirs) = (room.root(), gate.clone());
            let limit = if ended {
                SOON * 4
            } else {
                Duration::from_millis(100)
            };
            room.server
                .keep_with(limit, keep::MOST, keep::AGAIN, move |head, opening| {
                    drop(theirs.lock().unwrap());
                    Store::create(&root, head, opening)
                });
            room.server.register("doc", "t", "h");
            let mut host = room.hello("doc", "host");
            if ended {
                room.server.end_session("doc");
            } else {
                assert_eq!(kinds(&host.until("unkept")), ["welcome", "unkept"]);
            }
            drop(held);
            wait_for("it to come and go", || {
                room.root().join("lock").exists() && !room.folder("doc").exists()
            });
            keep::settle(SOON);
            assert!(!room.folder("doc").exists());
            room.server.end_session("doc");
        }
    }

    #[test]
    fn the_file_has_what_everyone_heard_and_goes_with_the_session() {
        for quit in [false, true] {
            let room = room(SOON, Plan::default());
            room.server.keep_files(room.root());
            let (mut host, mut guest) = room.share("doc");
            guest.change();
            host.until("op");
            host.send(
                json!({ "t": "save", "seq": 1, "sha": "s1", "path": "/a.docx", "old": "s0" }),
            );
            host.until("noted");
            let c = read(&room.root(), "doc");
            assert_eq!(
                (c.cut, c.last_seq(), c.opening.as_slice()),
                (0, 1, &[0u8, 1, 2][..])
            );
            assert_eq!(
                (c.head.path.as_deref(), c.head.sha.as_deref()),
                (Some("/a.docx"), Some("s0"))
            );
            assert_eq!(
                (c.head.client.as_str(), c.head.engine.as_str()),
                ("host", "e")
            );
            assert!(matches!(
                c.on_disk("/a.docx", Some("s1")),
                OnDisk::Unnoted(1, Note::Saved { .. })
            ));
            // A guest can't say it was saved.
            guest.send(json!({ "t": "saved", "seq": 1, "sha": "s1", "path": "/a.docx" }));
            assert_eq!(guest.until("error").last().unwrap()["code"], "not-host");
            host.send(json!({ "t": "saved", "seq": 1, "sha": "s1", "path": "/a.docx" }));
            host.change();
            host.until("op");
            let c = read(&room.root(), "doc");
            assert_eq!(
                (c.last_seq(), c.on_disk("/a.docx", Some("s1"))),
                (2, OnDisk::Holds(1))
            );
            if quit {
                room.server.end_session("doc");
            } else {
                host.bridge.disconnect(host.conn);
            }
            guest.until("end");
            wait_for("the file to go", || !room.folder("doc").exists());
        }
    }

    #[test]
    fn a_change_nobody_heard_of_isnt_taken_when_sharing_ends() {
        let room = room(SOON * 4, Plan::default());
        let (mut host, mut guest) = room.share("doc");
        guest.change();
        guest.until("op");
        room.plan(|p| p.stuck = true);
        guest.change();
        host.send(json!({ "t": "presence", "data": 1 }));
        let mut late = room.hello("doc", "late");
        host.send(json!({ "t": "end" }));
        // Nor someone who came meanwhile, whose welcome has it.
        let heard = late.until("end");
        assert_eq!(kinds(&heard)[0], "end");
        assert!(!heard.iter().any(|m| m.to_string().contains("steps")));
        let heard = guest.until("end");
        assert_eq!(kinds(&heard)[0], "end");
        host.until("end");
        room.plan(|p| p.stuck = false);
        wait_for("the file to go", || !room.folder("doc").exists());
    }

    #[test]
    fn what_waits_has_a_limit() {
        let room = room(SOON * 4, Plan::default());
        let (on, root) = (room.disk.clone(), room.root());
        room.server
            .keep_with(SOON * 4, 10_000, keep::AGAIN, move |head, opening| {
                create_on(&on, &root, head, opening)
            });
        let (mut host, mut guest) = room.share("doc");
        room.plan(|p| p.stuck = true);
        guest.change();
        for i in 0..9 {
            let text = "x".repeat(1000);
            guest.send(json!({ "t": "presence", "data": [i, text] }));
        }
        assert_eq!(host.heard(), Vec::<Value>::new());
        host.send(json!({ "t": "presence", "data": "y".repeat(1000) }));
        // Nothing is lost by it, or comes out of order.
        let told = host.until("unkept");
        assert_eq!(told.last().unwrap()["why"], "slow");
        assert_eq!(kinds(&told)[..2], ["op", "presence"]);
        assert_eq!(told.len(), 11);
        assert_eq!(kinds(&guest.until("presence")), ["op", "presence"]);
        room.plan(|p| p.stuck = false);
    }

    #[test]
    fn nothing_waits_for_a_connection_thats_gone() {
        let room = room(SOON * 4, Plan::default());
        let (mut host, mut guest) = room.share("doc");
        room.plan(|p| p.stuck = true);
        guest.change();
        let waits = || {
            let s = room.server.state.lock().unwrap();
            s.keep.as_ref().unwrap().sessions["doc"].waits_for()
        };
        let here = [host.conn, guest.conn];
        // It drops, and the relay hears of that.
        let gone = room.hello("doc", "late");
        assert_eq!(waits(), [host.conn, guest.conn, gone.conn].into());
        gone.bridge.disconnect(gone.conn);
        assert_eq!(waits(), here.into());
        // Or the relay finds out when it comes back.
        room.hello("doc", "late");
        let mut again = room.hello("doc", "late");
        assert_eq!(waits(), [host.conn, guest.conn, again.conn].into());
        room.plan(|p| p.stuck = false);
        assert_eq!(kinds(&again.until("welcome")), ["welcome"]);
        host.until("op");
        guest.until("op");
    }

    #[test]
    fn everyone_hears_everything_in_order_on_a_slow_disk() {
        let slow = Duration::from_millis(7);
        let room = room(
            SOON,
            Plan {
                slow,
                ..Plan::default()
            },
        );
        let (host, guest) = room.share("doc");
        let mut people = [host, guest];
        std::thread::scope(|s| {
            for person in &mut people {
                s.spawn(move || {
                    for i in 0..200 {
                        person.change();
                        if i % 3 == 0 {
                            person.send(json!({ "t": "presence", "data": i }));
                        }
                        if i % 20 == 0 {
                            std::thread::sleep(Duration::from_millis(3));
                        }
                    }
                });
            }
        });
        for person in &mut people {
            wait_for("all of it", || person.rx.len() >= 400 + 67);
            let heard = person.heard();
            let seqs = heard.iter().filter_map(|m| m["seq"].as_u64());
            assert_eq!(seqs.collect::<Vec<_>>(), (1..=400).collect::<Vec<_>>());
            // A caret comes after its own person's changes before it.
            let mut made = 0;
            for m in &heard {
                match m["t"].as_str().unwrap() {
                    "op" if m["client"] != person.name.as_str() => made += 1,
                    "presence" => assert_eq!(made, m["data"].as_u64().unwrap() + 1),
                    _ => {}
                }
            }
        }
        // Many changes to a sync, or this would have taken seconds.
        assert!(room.disk.0.lock().unwrap().syncs < 200);
    }

    /// The file says who was let in, whose client ids are whose, and who was removed, all with
    /// hashes only, and nobody hears of a removal before it's there.
    #[test]
    fn the_file_has_who_was_let_in_and_removed() {
        use super::super::relay::hashed;
        let room = room(SOON * 4, Plan::default());
        let (mut host, _) = room.share("doc");
        let seat = hashed("lee's seat");
        let bridge = room.server.bridge();
        assert!(bridge.let_in("doc", &seat, "Lee"));
        let (conn, rx) = bridge.connect_guest("doc", Some(seat.clone()));
        let mut lee = Person {
            bridge,
            conn,
            rx,
            name: "lee".into(),
            made: 0,
        };
        lee.send(
            json!({ "t": "hello", "v": 1, "token": "t", "client": "lee", "clientKey": "lee's key" }),
        );
        lee.until("welcome");
        assert_eq!(room.server.seat_of("doc", "lee"), Some(seat.clone()));
        room.plan(|p| p.stuck = true);
        host.heard();
        room.server.remove("doc", &seat);
        std::thread::sleep(Duration::from_millis(50));
        assert!(lee.heard().is_empty() && host.heard().is_empty());
        room.plan(|p| p.stuck = false);
        assert_eq!(kinds(&host.until("removed")), ["leave", "removed"]);
        assert_eq!(lee.until("end")[0]["reason"], "removed");
        // And without a file.
        let away = hashed("another seat");
        lee.bridge.let_in("doc", &away, "Bo");
        room.server
            .state
            .lock()
            .unwrap()
            .unkept("doc", &StoreError::Slow);
        room.server.remove("doc", &away);
        host.until("removed");
    }

    #[test]
    fn who_was_let_in_and_removed_reads_back() {
        use super::super::relay::hashed;
        let room = room(SOON, Plan::default());
        room.server.keep_files(room.root());
        let (mut host, _) = room.share("doc");
        let seat = hashed("lee's seat");
        let bridge = room.server.bridge();
        bridge.let_in("doc", &seat, "Lee");
        let (conn, _rx) = bridge.connect_guest("doc", Some(seat.clone()));
        let hello = json!({ "t": "hello", "v": 1, "token": "t", "client": "lee", "clientKey": "lee's key" });
        bridge.handle(conn, &hello.to_string());
        room.server.remove("doc", &seat);
        host.until("removed");
        let notes = read(&room.root(), "doc").records;
        let guest = |removed| {
            Record::Note(Note::Guest {
                seat: seat.clone(),
                name: "Lee".into(),
                removed,
            })
        };
        let claim = |client: &str, key: &str, seat: &str| {
            Record::Note(Note::Claim {
                client: client.into(),
                key: hashed(key),
                seat: seat.into(),
            })
        };
        // The host's own client isn't in there: the head has it.
        assert_eq!(
            notes,
            [
                claim("guest", "guest", ""),
                guest(false),
                claim("lee", "lee's key", &seat),
                guest(true),
            ]
        );
        let log = std::fs::read(room.folder("doc").join("log")).unwrap();
        let has = |s: &str| log.windows(s.len()).any(|w| w == s.as_bytes());
        assert!(!has("lee's seat") && !has("lee's key"));
    }

    // ── Pausing and going on ──

    /// `room`, on this computer's own disk.
    fn real_room() -> Room {
        let room = room(SOON, Plan::default());
        room.server.keep_files(room.root());
        room
    }

    fn a_code() -> Note {
        Note::Code {
            code: "012345".into(),
            key: "k".into(),
            secret: None,
            url: None,
        }
    }

    /// Writan starts again on the same folder, with this session going on.
    fn restarted(root: &Path, session: &str) -> Server {
        let server = Server::start(Policy::Registered, &[0]).unwrap();
        server.keep_files(root.to_owned());
        let by = Clock::now() + SOON;
        let (store, contents) = loop {
            match Store::open(root, session) {
                Ok(opened) => break opened,
                Err(OpenError::Busy) if Clock::now() < by => {
                    std::thread::sleep(Duration::from_millis(1))
                }
                Err(e) => panic!("{e:?}"),
            }
        };
        assert!(server.resume(store, &contents));
        server
    }

    /// A copy says hello to `server`, with `extra`.
    fn come(server: &Server, name: &str, seat: Option<&str>, extra: Value) -> Person {
        let bridge = server.bridge();
        let seat = seat.map(super::super::relay::hashed);
        let (conn, rx) = bridge.connect_guest("doc", seat);
        let mut hello =
            json!({ "t": "hello", "v": 1, "token": "t", "client": name, "clientKey": name });
        let hello_map = hello.as_object_mut().unwrap();
        hello_map.extend(extra.as_object().unwrap().clone());
        bridge.handle(conn, &hello.to_string());
        Person {
            bridge,
            conn,
            rx,
            name: name.into(),
            made: 0,
        }
    }

    #[test]
    fn a_paused_document_goes_on_where_it_was_with_the_same_people() {
        use super::super::relay::hashed;
        let room = real_room();
        let root = room.root();
        room.server.register("doc", "t", "h");
        // The code comes before the document does.
        room.server.note("doc", a_code());
        let mut host = room.hello("doc", "host");
        host.until("welcome");
        let bridge = room.server.bridge();
        for (seat, name) in [("lee", "Lee"), ("kim", "Kim"), ("max", "Max")] {
            assert!(bridge.let_in("doc", &hashed(seat), name));
        }
        let mut lee = come(&room.server, "lee", Some("lee"), json!({}));
        let mut kim = come(&room.server, "kim", Some("kim"), json!({}));
        let epoch = lee.until("welcome")[0]["epoch"].clone();
        lee.change();
        host.change();
        let first = lee.until("op");
        wait_for("both", || host.rx.len() >= 4);
        let h = first.iter().find(|m| m["seq"] == 1).unwrap()["h"].clone();
        room.server.remove("doc", &hashed("kim"));
        kim.until("end");

        // Everyone hears that it's paused, not that it's over.
        assert!(room.server.pause_session("doc"));
        assert_eq!(kinds(&lee.until("pause")).last(), Some(&"close"));
        assert!(!room.server.has_session("doc") && !room.server.is_idle());
        assert!(bridge.is_paused("doc"));
        assert!(bridge.seat("doc", &hashed("kim")).unwrap().removed);
        assert!(!bridge.seat("doc", &hashed("lee")).unwrap().removed);

        let server = restarted(&root, "doc");
        assert_eq!(server.code("doc"), Some(a_code()));
        let mut host = come(&server, "host2", None, json!({ "hostKey": "h" }));
        let welcome = host.until("welcome").remove(0);
        assert_eq!(welcome["snapshot"], "AAEC");
        assert_eq!(welcome["ops"].as_array().unwrap().len(), 2);
        // Who can come back, and be removed: not who was, nor who never came.
        let away = json!([{ "client": "lee", "name": "Lee" }]);
        assert_eq!(welcome["away"], away);
        // Lee gets what was missed, and a change that was sent before the pause counts once.
        let back = json!({ "since": 1, "epoch": epoch, "h": h });
        let mut lee = come(&server, "lee", Some("lee"), back);
        let welcome = lee.until("welcome").remove(0);
        assert_eq!(welcome["ops"].as_array().unwrap().len(), 1);
        lee.change();
        let again = lee.until("op").pop().unwrap();
        assert_eq!((&again["seq"], &again["id"]), (&json!(1), &json!("lee:1")));
        lee.change();
        let next = lee.until("op").pop().unwrap();
        assert_eq!(next["seq"], 3, "{next}");
        for (seat, client) in [("kim", "kim"), ("nobody", "x")] {
            let mut turned_away = come(&server, client, Some(seat), json!({}));
            assert_eq!(turned_away.until("error")[0]["code"], "removed");
        }
        // Nobody takes someone else's place.
        let mut other = come(&server, "lee", Some("max"), json!({ "clientKey": "max" }));
        assert_eq!(other.until("error")[0]["code"], "bad-message");
        // And once more, after a crash this time.
        host.until("op");
        assert_eq!(read(&root, "doc").last_seq(), 3);
    }

    /// Whatever the log holds after a crash at any byte, the document goes on from what was there
    /// then: every copy can tell whether it had more.
    #[test]
    fn a_crash_at_any_byte_of_the_log_leaves_a_document_that_goes_on() {
        let room = real_room();
        room.server.register("doc", "t", "h");
        room.server.note("doc", a_code());
        let mut host = room.hello("doc", "host");
        host.until("welcome");
        assert!(room
            .server
            .bridge()
            .let_in("doc", &super::super::relay::hashed("lee"), "Lee"));
        let mut lee = come(&room.server, "lee", Some("lee"), json!({}));
        let epoch = lee.until("welcome")[0]["epoch"].clone();
        for _ in 0..3 {
            lee.change();
        }
        wait_for("the changes", || lee.rx.len() >= 3);
        let last = lee.heard().pop().unwrap();
        host.send(
            json!({ "t": "save", "id": 1, "seq": 3, "sha": "s1", "old": "s0", "path": "/a.docx" }),
        );
        host.until("noted");
        let log = std::fs::read(room.folder("doc").join("log")).unwrap();
        let head = 8 + u32::from_be_bytes(log[..4].try_into().unwrap()) as usize;
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("collab");
        let folder = root.join("host-doc");
        let mut seen = std::collections::BTreeSet::new();
        for end in head..=log.len() {
            let _ = std::fs::remove_dir_all(&folder);
            std::fs::create_dir_all(&folder).unwrap();
            std::fs::write(folder.join("log"), &log[..end]).unwrap();
            let (_store, contents) = Store::open(&root, "doc").unwrap();
            let mut relay = Relay::new(Policy::Registered);
            assert!(relay.restore(&contents));
            let seq = contents.last_seq();
            let had = relay.changes("doc", 0).count() as u64;
            assert_eq!(had, seq, "at {end}");
            // The host opens it, and Lee comes back having seen everything.
            relay.connect(1, "doc");
            let hello =
                json!({ "t": "hello", "v": 1, "token": "t", "client": "h2", "hostKey": "h" });
            let out = relay.handle(1, &hello.to_string());
            assert!(
                matches!(&out[1], Outgoing::Send(1, m) if m.contains("welcome")),
                "{out:?}"
            );
            if relay
                .seat("doc", &super::super::relay::hashed("lee"))
                .is_some()
            {
                relay.connect_guest(2, "doc", Some(super::super::relay::hashed("lee")));
                let back = json!({ "t": "hello", "v": 1, "token": "t", "client": "lee", "clientKey": "lee", "since": 3, "epoch": epoch, "h": last["h"] });
                let out = format!("{:?}", relay.handle(2, &back.to_string()));
                let whole = seq == 3;
                assert_eq!(out.contains("welcome"), whole, "at {end}: {out}");
                assert_eq!(out.contains("resync-required"), !whole, "at {end}: {out}");
            }
            seen.insert(seq);
        }
        assert_eq!(seen, [0, 1, 2, 3].into());
    }

    #[test]
    fn a_document_that_cant_go_on_ends_instead() {
        // Only agents were in it.
        let first = room(SOON, Plan::default());
        let (_host, mut guest) = first.share("doc");
        assert!(!first.server.pause_session("doc"));
        assert_eq!(kinds(&guest.until("end")), ["end", "close"]);
        assert!(first.server.is_idle());
        wait_for("the file to go", || !first.folder("doc").exists());
        // Its file failed.
        let second = room(SOON * 4, Plan::default());
        let (mut host, mut guest) = second.share("doc");
        second.server.note("doc", a_code());
        second.plan(|p| p.bad_sync = Some(p.syncs + 1));
        host.change();
        host.until("unkept");
        second.server.note("doc", a_code());
        assert!(!second.server.pause_session("doc"));
        guest.until("end");
        wait_for("the file to go", || !second.folder("doc").exists());
    }

    #[test]
    fn a_document_whose_file_failed_gets_another_with_everything_in_it() {
        use super::super::relay::hashed;
        let room = room_again(SOON * 4, Plan::default(), Duration::from_millis(50));
        let (mut host, mut guest) = room.share("doc");
        room.server.note("doc", a_code());
        let bridge = room.server.bridge();
        assert!(bridge.let_in("doc", &hashed("lee"), "Lee"));
        let _lee = come(&room.server, "lee", Some("lee"), json!({}));
        for t in ["save", "saved"] {
            host.send(json!({ "t": t, "id": 1, "seq": 0, "sha": "s1", "path": "/b.docx" }));
        }
        // It stays full for a while, and nobody waits for that.
        room.plan(|p| p.room = Some(p.bytes.len()));
        guest.change();
        host.until("unkept");
        let began = Clock::now();
        for _ in 0..20 {
            guest.change();
            std::thread::sleep(Duration::from_millis(5));
        }
        wait_for("the changes", || guest.rx.len() >= 21);
        assert!(began.elapsed() < Duration::from_secs(2));
        room.plan(|p| {
            p.room = None;
            p.bytes.clear();
        });
        host.until("kept");
        guest.change();
        guest.until("op");
        let all = room
            .server
            .state
            .lock()
            .unwrap()
            .relay
            .changes("doc", 0)
            .count();
        assert!(room.server.pause_session("doc"), "it can go on again");

        // What's in the new file is what the document was.
        keep::settle(SOON);
        let root = room.root();
        let log = room.folder("doc").join("log");
        let mut whole = std::fs::read(&log).unwrap();
        whole.extend(&room.disk.0.lock().unwrap().bytes);
        std::fs::write(&log, whole).unwrap();
        let contents = read(&root, "doc");
        assert_eq!(contents.last_seq(), all as u64);
        assert_eq!(contents.on_disk("/b.docx", Some("s1")), OnDisk::Holds(0));
        let server = restarted(&root, "doc");
        assert_eq!(server.code("doc"), Some(a_code()));
        assert!(server.bridge().seat("doc", &hashed("lee")).is_some());
        assert_eq!(server.seat_of("doc", "lee"), Some(hashed("lee")));
    }
}
