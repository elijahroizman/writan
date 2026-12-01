//! Joining a document shared over the internet, from a browser.
//!
//! This is the guest's side of `src-tauri/src/collab/p2p.rs`, which the host's app runs: dial the
//! host's iroh endpoint at the address the code directory keeps, send the code's key and a name,
//! wait for the host to let this copy in, then carry the relay's messages, one per
//! length-prefixed frame. In a browser iroh has no UDP, so it always goes through n0's relays,
//! which the host's endpoint is reachable through anyway. The bytes on the stream are the same as
//! the app's, so a host needs nothing new for a guest in a browser.

use std::time::Duration;

use iroh::endpoint::{presets, Connection, RecvStream, SendStream};
use iroh::{Endpoint, EndpointAddr, RelayUrl, TransportAddr};
use n0_future::time::timeout;
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use wasm_bindgen::prelude::*;

/// Names Writan's stream to iroh (`ALPN` in p2p.rs).
const ALPN: &[u8] = b"writan/collab/1";
/// The host's answers before the relay's messages are at most this long (`MAX_JOIN_FRAME`).
const MAX_JOIN_FRAME: usize = 4096;
/// A welcome holds the document and every change, so it can be big (`MAX_INCOMING`).
const MAX_INCOMING: usize = 1 << 30;
/// Dialing, opening the stream and sending the key take at most this long (`HANDSHAKE`).
const HANDSHAKE: Duration = Duration::from_secs(20);
/// How long the host has to let this copy in (`APPROVAL`, with some slack).
const APPROVAL: Duration = Duration::from_secs(75);
/// A host that reads nothing for this long is given up on (`WRITE_TIMEOUT`).
const WRITE_TIMEOUT: Duration = Duration::from_secs(30);

/// What the directory keeps for a code (`DirectoryEntry` in p2p.rs).
#[derive(Deserialize)]
struct Entry {
    addr: EndpointAddr,
    session: String,
    key: String,
}

/// A guest's first frame (`Join` in p2p.rs). A browser has no agents, so no seat.
#[derive(Serialize)]
struct Join<'a> {
    session: &'a str,
    key: &'a str,
    name: &'a str,
}

/// The host's answers (`Answer` in p2p.rs).
#[derive(Deserialize, Default)]
#[serde(default)]
struct Answer {
    ok: bool,
    waiting: bool,
    token: String,
    seat: String,
    message: String,
}

async fn write_frame(send: &mut SendStream, payload: &[u8]) -> Result<(), String> {
    let len = u32::try_from(payload.len()).map_err(|_| "Frame too large.".to_owned())?;
    for part in std::iter::once(&len.to_be_bytes()[..]).chain(payload.chunks(64 << 10)) {
        timeout(WRITE_TIMEOUT, send.write_all(part))
            .await
            .map_err(|_| "The person sharing stopped reading.".to_owned())?
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// The next frame, or `None` when the host finished the stream.
async fn read_frame(recv: &mut RecvStream, max: usize) -> Result<Option<String>, String> {
    let mut len = [0u8; 4];
    match recv.read_exact(&mut len).await {
        Ok(()) => {}
        Err(iroh::endpoint::ReadExactError::FinishedEarly(0)) => return Ok(None),
        Err(e) => return Err(e.to_string()),
    }
    let len = u32::from_be_bytes(len) as usize;
    if len > max {
        return Err("Frame too large.".into());
    }
    let mut buf = Vec::with_capacity(len.min(1 << 20));
    let mut chunk = vec![0u8; len.min(64 << 10)];
    while buf.len() < len {
        let want = (len - buf.len()).min(chunk.len());
        match recv.read(&mut chunk[..want]).await.map_err(|e| e.to_string())? {
            Some(n) => buf.extend_from_slice(&chunk[..n]),
            None => return Err("The connection ended mid-message.".into()),
        }
    }
    String::from_utf8(buf).map(Some).map_err(|_| "Frame isn't UTF-8.".into())
}

/// A connection to the person sharing, once they let this copy in.
#[wasm_bindgen]
pub struct Guest {
    tx: mpsc::UnboundedSender<Option<String>>,
    token: String,
    seat: String,
}

#[wasm_bindgen]
impl Guest {
    /// The session's token, for the relay's hello.
    #[wasm_bindgen(getter)]
    pub fn token(&self) -> String {
        self.token.clone()
    }

    /// What this person's agents would join with. A browser has none, but the host gives it.
    #[wasm_bindgen(getter)]
    pub fn seat(&self) -> String {
        self.seat.clone()
    }

    /// Sends one of the relay's messages. False once the connection has ended.
    pub fn send(&self, text: String) -> bool {
        self.tx.send(Some(text)).is_ok()
    }

    /// Ends the connection, after what's been sent.
    pub fn close(&self) {
        let _ = self.tx.send(None);
    }
}

fn error(message: impl Into<String>) -> JsError {
    JsError::new(&message.into())
}

/// The address as WebKit can dial it. iroh quite rightly publishes fully-qualified relay names
/// (`relay.example.com.`), but WebKit's TLS stack doesn't accept a trailing dot in the WebSocket
/// host, even though it names the same server. Chromium does. Strip it only for the browser's
/// dial; the directory keeps the canonical address.
fn browser_addr(addr: &EndpointAddr) -> EndpointAddr {
    let mut normalized = EndpointAddr::new(addr.id);
    for transport in &addr.addrs {
        let mut insert = transport.clone();
        if let TransportAddr::Relay(relay) = transport {
            let mut url = url::Url::from(relay.clone());
            let trimmed = url.host_str().and_then(|host| host.strip_suffix('.')).filter(|host| !host.is_empty()).map(str::to_owned);
            if let Some(host) = trimmed {
                if url.set_host(Some(&host)).is_ok() {
                    insert = TransportAddr::Relay(RelayUrl::from(url));
                }
            }
        }
        normalized.addrs.insert(insert);
    }
    normalized
}

/// Joins the session `entry` (the directory's `endpointAddr`, as JSON) as `name`. `waiting` is
/// called once the host has been asked; the promise resolves once they let this copy in. After
/// that `on_text` gets each relay message, and `on_closed` why the connection ended, once.
#[wasm_bindgen]
pub async fn join(
    entry: String,
    name: String,
    waiting: js_sys::Function,
    on_text: js_sys::Function,
    on_closed: js_sys::Function,
) -> Result<Guest, JsError> {
    let entry: Entry = serde_json::from_str(&entry).map_err(|_| error("That isn’t an internet invite."))?;
    let endpoint = Endpoint::bind(presets::N0).await.map_err(|e| error(format!("Couldn’t connect over the internet: {e}")))?;
    let joined = admit(&endpoint, &entry, &name, &waiting).await;
    let (conn, mut send, mut recv, answer) = match joined {
        Ok(v) => v,
        Err(e) => {
            endpoint.close().await;
            return Err(error(e));
        }
    };
    let (tx, mut rx) = mpsc::unbounded_channel::<Option<String>>();
    wasm_bindgen_futures::spawn_local(async move {
        let writer = async {
            while let Some(Some(text)) = rx.recv().await {
                if write_frame(&mut send, text.as_bytes()).await.is_err() {
                    break;
                }
            }
            let _ = send.finish();
            let _ = timeout(Duration::from_secs(2), send.stopped()).await;
            "closed".to_owned()
        };
        let reader = async {
            loop {
                match read_frame(&mut recv, MAX_INCOMING).await {
                    Ok(Some(text)) => {
                        let _ = on_text.call1(&JsValue::NULL, &JsValue::from_str(&text));
                    }
                    Ok(None) => break "closed".to_owned(),
                    Err(e) => break e,
                }
            }
        };
        let reason = n0_future::future::or(writer, reader).await;
        conn.close(0u32.into(), b"");
        endpoint.close().await;
        let _ = on_closed.call1(&JsValue::NULL, &JsValue::from_str(&reason));
    });
    Ok(Guest { tx, token: answer.token, seat: answer.seat })
}

/// Dials the host, asks to join, and waits for their answer.
async fn admit(
    endpoint: &Endpoint,
    entry: &Entry,
    name: &str,
    waiting: &js_sys::Function,
) -> Result<(Connection, SendStream, RecvStream, Answer), String> {
    let unreachable = |e: String| format!("Couldn’t reach the person sharing: {e}");
    let (conn, send, mut recv) = timeout(HANDSHAKE, async {
        let conn = endpoint.connect(browser_addr(&entry.addr), ALPN).await.map_err(|e| unreachable(e.to_string()))?;
        let (mut send, recv) = conn.open_bi().await.map_err(|e| unreachable(e.to_string()))?;
        let join = Join { session: &entry.session, key: &entry.key, name };
        write_frame(&mut send, serde_json::to_string(&join).unwrap_or_default().as_bytes()).await?;
        Ok::<_, String>((conn, send, recv))
    })
    .await
    .map_err(|_| unreachable("it took too long".into()))??;
    let mut wait = HANDSHAKE;
    loop {
        let text = timeout(wait, read_frame(&mut recv, MAX_JOIN_FRAME))
            .await
            .map_err(|_| "The person sharing didn’t answer.".to_owned())??
            .ok_or("The person sharing closed the connection.")?;
        let a: Answer = serde_json::from_str(&text).map_err(|_| "The person sharing sent something unexpected.".to_owned())?;
        if a.ok {
            return Ok((conn, send, recv, a));
        }
        if !a.waiting {
            conn.close(0u32.into(), b"");
            return Err(if a.message.is_empty() { "Couldn’t join.".into() } else { a.message });
        }
        let _ = waiting.call0(&JsValue::NULL);
        wait = APPROVAL;
    }
}
