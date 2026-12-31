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
use iroh::{Endpoint, EndpointAddr};
use n0_future::time::{sleep, timeout};
use refusals::{dial_error, refusal, HUNG_UP, UNEXPECTED};
use serde::{Deserialize, Serialize};
use tokio::sync::mpsc;
use wasm_bindgen::prelude::*;

mod refusals;

/// Names Writan's stream to iroh (`ALPN` in p2p.rs).
const ALPN: &[u8] = b"writan/collab/1";
/// The host's answers before the relay's messages are at most this long (`MAX_JOIN_FRAME`).
const MAX_JOIN_FRAME: usize = 256 << 10;
/// Aligned with the relay's 64 MiB frame cap (`MAX_FRAME` in relay.rs) for uploads and normal frames.
const MAX_FRAME: usize = 64 << 20;
/// Welcome frames can bundle a snapshot plus accumulated ops above `MAX_FRAME` (`MAX_INCOMING`
/// in client.rs); post-welcome frames and uploads are capped at `MAX_FRAME`.
const MAX_WELCOME: usize = 1 << 30;
/// Leading byte for binary snapshot envelopes (`BINARY_MAGIC` in relay.rs).
const BINARY_MAGIC: u8 = 0x01;
/// Reusable scratch capacity kept across frames; oversized snapshot buffers shrink back to this.
const SCRATCH_CAP: usize = 256 << 10;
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

/// A guest's first frame (`Join` in p2p.rs). A browser has no agents; a seat only goes back
/// with `resume` on a reconnect, which the host doesn't have to approve again.
#[derive(Serialize)]
struct Join<'a> {
    session: &'a str,
    key: &'a str,
    name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    seat: Option<&'a str>,
    #[serde(skip_serializing_if = "is_false")]
    resume: bool,
    /// This build's engine, which has to be the host's.
    engine: &'a str,
    /// Where this copy knows the session is (`Place` in turns.rs).
    #[serde(skip_serializing_if = "Option::is_none")]
    at: Option<serde_json::Value>,
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// The host's answers (`Answer` in p2p.rs).
#[derive(Deserialize, Default)]
#[serde(default)]
struct Answer {
    ok: bool,
    waiting: bool,
    token: String,
    seat: String,
    error: String,
    /// Where the session is now, when the error is `moved`.
    at: Option<serde_json::Value>,
}

async fn write_frame(send: &mut SendStream, payload: &[u8]) -> Result<(), String> {
    if payload.len() > MAX_FRAME {
        return Err("Frame too large.".to_owned());
    }
    let len = u32::try_from(payload.len()).map_err(|_| "Frame too large.".to_owned())?;
    for part in std::iter::once(&len.to_be_bytes()[..]).chain(payload.chunks(64 << 10)) {
        timeout(WRITE_TIMEOUT, send.write_all(part))
            .await
            .map_err(|_| "The person sharing stopped reading.".to_owned())?
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Reads the next length-prefixed frame directly into `buf` without a throwaway intermediate
/// chunk allocation. Grows `buf` in 64 KiB steps so an untrusted length prefix cannot allocate
/// up front before data arrives. Returns `Ok(false)` when the host finished the stream.
async fn read_frame_into(recv: &mut RecvStream, max: usize, buf: &mut Vec<u8>) -> Result<bool, String> {
    let mut len = [0u8; 4];
    match recv.read_exact(&mut len).await {
        Ok(()) => {}
        Err(iroh::endpoint::ReadExactError::FinishedEarly(0)) => return Ok(false),
        Err(e) => return Err(e.to_string()),
    }
    let len = u32::from_be_bytes(len) as usize;
    if len > max {
        return Err("Frame too large.".into());
    }
    buf.clear();
    let mut filled = 0usize;
    while filled < len {
        let target = len.min(filled + (64 << 10));
        if buf.len() < target {
            buf.resize(target, 0);
        }
        match recv.read(&mut buf[filled..target]).await.map_err(|e| e.to_string())? {
            Some(n) => filled += n,
            None => return Err("The connection ended mid-message.".into()),
        }
    }
    buf.truncate(len);
    Ok(true)
}

fn trim_scratch(buf: &mut Vec<u8>) {
    if buf.capacity() > SCRATCH_CAP {
        buf.clear();
        buf.shrink_to(SCRATCH_CAP);
    }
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

    /// Sends one text relay message. False once the connection has ended.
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

/// Joins the session `entry` (the directory's `endpointAddr`, as JSON) as `name`, with
/// this build's `engine` (scripts/engine-id.mjs). `waiting` is called once the
/// host has been asked, unless this copy has a `seat` already. `at` is where it knows the session is, as JSON, when that
/// went from one computer to another. The promise resolves once they let this copy in. After
/// that `on_message` gets each relay message (a string for JSON text, or a `Uint8Array` for a
/// binary snapshot envelope), and `on_closed` why the connection ended, once.
#[wasm_bindgen]
#[allow(clippy::too_many_arguments)] // JavaScript calls it, from one place (webJoin.ts).
pub async fn join(
    entry: String,
    name: String,
    engine: String,
    seat: Option<String>,
    resume: bool,
    at: Option<String>,
    waiting: js_sys::Function,
    on_message: js_sys::Function,
    on_closed: js_sys::Function,
) -> Result<Guest, JsError> {
    let entry: Entry = serde_json::from_str(&entry).map_err(|_| error("That isn’t an internet invite."))?;
    let endpoint = Endpoint::bind(presets::N0).await.map_err(|e| error(format!("Couldn’t connect over the internet: {e}")))?;
    let join = Join {
        session: &entry.session,
        key: &entry.key,
        name: &name,
        seat: seat.as_deref(),
        resume,
        engine: &engine,
        at: at.and_then(|at| serde_json::from_str(&at).ok()),
    };
    let joined = admit(&endpoint, &entry, &join, &waiting).await;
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
                    // The host's last words may still be unread (`connect_with` in p2p.rs).
                    sleep(Duration::from_secs(2)).await;
                    return "closed".to_owned();
                }
            }
            let _ = send.finish();
            let _ = timeout(Duration::from_secs(2), send.stopped()).await;
            "closed".to_owned()
        };
        let reader = async {
            let mut buf = Vec::new();
            let mut first = true;
            loop {
                let limit = if first { MAX_WELCOME } else { MAX_FRAME };
                match read_frame_into(&mut recv, limit, &mut buf).await {
                    Ok(true) => {
                        first = false;
                        if buf.first() == Some(&BINARY_MAGIC) {
                            let arr = js_sys::Uint8Array::from(buf.as_slice());
                            let _ = on_message.call1(&JsValue::NULL, &arr.into());
                        } else {
                            match std::str::from_utf8(&buf) {
                                Ok(text) => {
                                    let _ = on_message.call1(&JsValue::NULL, &JsValue::from_str(text));
                                }
                                Err(_) => break "Frame isn't UTF-8.".to_owned(),
                            }
                        }
                        trim_scratch(&mut buf);
                    }
                    Ok(false) => break "closed".to_owned(),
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

/// The host's next answer, within `wait`, without repeating what the host wrote or closed the
/// connection with (`next_answer` in p2p.rs).
async fn next_answer(recv: &mut RecvStream, wait: Duration) -> Result<Answer, String> {
    let mut buf = Vec::new();
    let got =
        timeout(wait, read_frame_into(recv, MAX_JOIN_FRAME, &mut buf)).await.map_err(|_| "The person sharing didn’t answer.".to_owned())?;
    if !got.unwrap_or(false) {
        return Err(HUNG_UP.to_owned());
    }
    let a: Answer = serde_json::from_slice(&buf).map_err(|_| UNEXPECTED.to_owned())?;
    match a.at {
        _ if a.error.is_empty() => Ok(a),
        // For webJoin.ts.
        Some(at) if a.error == "moved" => Err(format!("moved: {at}")),
        _ => Err(refusal(&a.error).to_owned()),
    }
}

/// Dials the host, asks to join, and waits for their answer (`join` in p2p.rs).
async fn admit(
    endpoint: &Endpoint,
    entry: &Entry,
    join: &Join<'_>,
    waiting: &js_sys::Function,
) -> Result<(Connection, SendStream, RecvStream, Answer), String> {
    let unreachable = |e: String| format!("Couldn’t reach the person sharing: {e}");
    let hung_up = |_| HUNG_UP.to_owned();
    let (conn, send, mut recv) = timeout(HANDSHAKE, async {
        let conn = endpoint.connect(entry.addr.clone(), ALPN).await.map_err(|e| unreachable(dial_error(&e.to_string()).to_owned()))?;
        let (mut send, recv) = conn.open_bi().await.map_err(|_| HUNG_UP.to_owned())?;
        write_frame(&mut send, serde_json::to_string(join).unwrap_or_default().as_bytes()).await.map_err(hung_up)?;
        Ok::<_, String>((conn, send, recv))
    })
    .await
    .map_err(|_| unreachable("it took too long".into()))??;
    let mut a = next_answer(&mut recv, HANDSHAKE).await?;
    if a.waiting {
        if join.seat.is_none_or(str::is_empty) {
            let _ = waiting.call0(&JsValue::NULL);
        }
        a = next_answer(&mut recv, APPROVAL).await?;
    }
    if !a.ok {
        return Err(UNEXPECTED.to_owned());
    }
    Ok((conn, send, recv, a))
}
