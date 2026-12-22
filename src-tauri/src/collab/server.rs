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
//! The app starts a server when the first document is shared, and drops it when nothing is
//! shared any more, which closes the port. Connections already open finish on
//! their own. The app's server takes WebSockets from this computer only (`Server::start_app`):
//! guests on other computers reach its relay through `p2p.rs`, which is encrypted.

use std::collections::HashMap;
use std::io;
use std::net::{TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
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
use super::mcp::{self, Mcp, SharedMcp};
use super::relay::{ConnId, Outgoing, Policy, Relay, MAX_FRAME};
use super::socket::{pump, runtime, Cmd, Incoming};

/// A connection must finish its handshake and send its hello within this long.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);

struct State {
    relay: Relay,
    queues: HashMap<ConnId, mpsc::UnboundedSender<Cmd>>,
    next: ConnId,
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
            }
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
        let (tx, rx) = mpsc::unbounded_channel();
        let mut s = self.state.lock().unwrap();
        let conn = s.next;
        s.next += 1;
        s.queues.insert(conn, tx);
        s.relay.connect(conn, session);
        (conn, rx)
    }

    pub fn handle(&self, conn: ConnId, text: &str) {
        let mut s = self.state.lock().unwrap();
        let out = s.relay.handle(conn, text);
        s.dispatch(out);
    }

    pub fn handle_binary(&self, conn: ConnId, frame: &[u8]) {
        let mut s = self.state.lock().unwrap();
        let out = s.relay.handle_binary(conn, frame);
        s.dispatch(out);
    }

    pub fn disconnect(&self, conn: ConnId) {
        let mut s = self.state.lock().unwrap();
        s.queues.remove(&conn);
        let out = s.relay.disconnect(conn);
        s.dispatch(out);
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
        state.dispatch(out);
    }

    /// Ends every session (see `Relay::end_all`).
    pub fn end_all(&self) {
        self.codes.lock().unwrap().clear();
        let mut state = self.state.lock().unwrap();
        let out = state.relay.end_all();
        state.dispatch(out);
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
        let out = match frame {
            Incoming::Text(text) => s.relay.handle(conn, text.as_str()),
            Incoming::Binary(data) => s.relay.handle_binary(conn, &data),
        };
        s.dispatch(out);
    })
    .await;
    let mut s = state.lock().unwrap();
    s.queues.remove(&conn);
    let out = s.relay.disconnect(conn);
    s.dispatch(out);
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
