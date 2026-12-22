//! Sharing over the internet, and on the local network.
//!
//! While something is shared over the internet, the app runs one `iroh` endpoint: QUIC, direct
//! when hole punching works and through n0's public relays when it doesn't, encrypted end to end
//! either way. The code directory (`directory.rs`) maps each session's six-digit code to the
//! endpoint's address, the session id and a key that's new with each code. A guest dials that
//! address, sends the key and a name, gets the two words both people compare (`words.rs`), waits
//! for the host to let them in, always, and gets the session's token and a seat: a secret of their
//! own that their AI agents join with later, after the code has stopped working too. An agent asks
//! to be let in like a person, and the host sees it as theirs ("Yoav's Claude").
//! From then on the stream carries the relay's messages (`relay.rs`), one per length-prefixed
//! frame, into the host's relay as if they came over a WebSocket.
//!
//! The directory knows every code and could give out another address, and on the network anyone can
//! answer a lookup. iroh checks that the endpoint dialed is the one at that address, and the two
//! words show whether anyone is in between. The key is 128 random bits, so only someone who looked
//! the current code up has it: guessing is the directory's to limit, and an invite from
//! an earlier code stops working when the host makes a new one. A code works for as long as its
//! document is shared: the host renews it in the directory every couple of minutes, so it also
//! stops soon after the app does, crashed or not.
//!
//! Without the internet, the app runs a second endpoint that has no relays and asks no servers
//! (`P2pHost::local`), and the relay's code lookup on the network (`codes.rs`) answers with that
//! endpoint, the session and a key, in place of the directory. Everything after that is the same:
//! QUIC between the two computers, and the host lets each guest in or not.

use std::collections::{HashMap, VecDeque};
use std::future::Future;
use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use iroh::endpoint::{
    presets, Connection, Incoming, PortmapperConfig, QuicTransportConfig, RecvStream, SendStream,
};
use iroh::{Endpoint, EndpointAddr, EndpointId, SecretKey};
use serde::{Deserialize, Serialize};
use tokio::sync::{mpsc, oneshot, OwnedSemaphorePermit, Semaphore};

use super::client::MAX_INCOMING;
use super::directory;
use super::relay::{hashed, Bytes, Seat, BINARY_MAGIC, MAX_FRAME};
use super::server::RelayBridge;
use super::socket::{Cmd, WRITE_TIMEOUT};
use super::store::Note;
use words::{dial_error, refusal, GuestSide, HostSide, HUNG_UP, NO_WORDS, UNEXPECTED};

/// The browser's guest compiles this file too, and formats it.
#[rustfmt::skip]
#[path = "../../../crates/collab-wasm/src/words.rs"]
pub(crate) mod words;

/// Borrowed incoming relay frame on a P2P stream.
pub enum Frame<'a> {
    Text(&'a str),
    Binary(&'a [u8]),
}

/// Reusable read-buffer capacity retained across frames so small ops perform zero allocations
/// while an occasional multi-MB welcome snapshot does not stay pinned for the session lifetime.
const SCRATCH_CAP: usize = 256 << 10;

/// Names Writan's stream to iroh.
const ALPN: &[u8] = b"writan/collab/1";

/// What `collab_find` returns for a session found in the directory, for `collab_connect_p2p`.
pub const SCHEME: &str = "writan-p2p://";

/// A guest's first frame, before they're let in, is at most this long.
const MAX_JOIN_FRAME: usize = 4096;
/// Dialing, opening the stream and sending the code take at most this long.
const HANDSHAKE: Duration = Duration::from_secs(15);
/// How long a guest waits for the host to let them in.
const APPROVAL: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 60 });
/// After being let in, a guest says hello to the relay within this long.
const HELLO: Duration = Duration::from_secs(10);
/// Sharing waits this long for the endpoint to reach n0's relays, so its address has one.
const ONLINE: Duration = Duration::from_secs(5);
/// A side that says nothing for this long is gone: asleep, off the network, or crashed. iroh asks
/// every 5 seconds, so that's two misses. A guest that was only out of reach comes back by itself.
/// It's also QUIC's own limit, of which the shorter of the two sides' counts, so the host's holds
/// for guests in a browser too. iroh's is 30.
const SILENCE: Duration = Duration::from_secs(12);
/// What's still being sent when a stream ends gets this long to arrive.
const DRAIN: Duration = Duration::from_secs(2);
/// Guests that haven't said hello to the relay yet, at once, across sessions.
const MAX_HANDSHAKES: usize = 16;
/// Guests waiting for the host to let them in, per session.
const MAX_WAITING: usize = 5;
/// People the host was asked about and didn't let in, per session in `TRY_WINDOW`. Each is a chance
/// for someone in between to get the words right (`words.rs`).
const MAX_TRIES: usize = 10;
/// Longer than one guest's words can be on their screen while a request the host was asked about
/// before still waits (`HANDSHAKE` twice, and `APPROVAL` twice), so `MAX_TRIES` is all that anyone
/// in between gets for each time a guest presses Join.
const TRY_WINDOW: Duration = Duration::from_secs(180);
/// How often the host renews its codes. The directory keeps one for ten minutes, so a few can
/// fail before it runs out.
const RENEW: Duration = Duration::from_secs(120);
/// The UDP port the local network's endpoint takes when it's free, so a firewall can allow it.
/// The relay's TCP port and its lookups' UDP port are one below.
pub const LOCAL_PORT: u16 = 47812;

/// The last join request's number, across both endpoints, so the page's answer finds the one.
static REQUESTS: AtomicU64 = AtomicU64::new(0);

/// Which engine a copy applies edits with (scripts/engine-id.mjs), and its version, for messages
/// and links. Only copies with the same engine edit together: others could end up with different
/// documents without anyone noticing. Empty from Writan before it had this.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Build {
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub engine: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub version: String,
}

/// What the directory keeps for a code, as `endpointAddr`.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DirectoryEntry {
    pub addr: EndpointAddr,
    pub session: String,
    /// New with each code, so an invite from an earlier one doesn't work.
    pub key: String,
    /// The host's, which the guest's page checks before it dials (src/collab/version.ts).
    #[serde(flatten)]
    pub build: Build,
}

/// `writan-p2p://<base64url(entry)>`.
pub fn encode_invite(entry: &DirectoryEntry) -> Result<String, String> {
    let raw = serde_json::to_vec(entry).map_err(|e| e.to_string())?;
    Ok(format!("{SCHEME}{}", URL_SAFE_NO_PAD.encode(raw)))
}

pub fn parse_invite(uri: &str) -> Result<DirectoryEntry, String> {
    let bad = || "That isn't an internet invite.".to_owned();
    let payload = uri.trim().strip_prefix(SCHEME).ok_or_else(bad)?;
    let bytes = URL_SAFE_NO_PAD.decode(payload).map_err(|_| bad())?;
    serde_json::from_slice(&bytes).map_err(|_| bad())
}

fn constant_time_eq(a: &[u8], b: &[u8]) -> bool {
    a.len() == b.len() && a.iter().zip(b).fold(0u8, |acc, (x, y)| acc | (x ^ y)) == 0
}

/// Sends one frame. The other side limits what it takes. Like a WebSocket's write timeout, a
/// side that takes nothing for `WRITE_TIMEOUT` is given up on, so what's waiting for it can't pile
/// up for good.
async fn write_frame(send: &mut SendStream, payload: &[u8]) -> Result<(), String> {
    let len = u32::try_from(payload.len()).map_err(|_| "Frame too large.".to_owned())?;
    for part in std::iter::once(&len.to_be_bytes()[..]).chain(payload.chunks(64 << 10)) {
        tokio::time::timeout(WRITE_TIMEOUT, send.write_all(part))
            .await
            .map_err(|_| "The other side stopped reading.".to_owned())?
            .map_err(|e| e.to_string())?;
    }
    Ok(())
}

/// Reads the next length-prefixed frame directly into `buf` without a throwaway intermediate
/// chunk allocation. Grows `buf` in 64 KiB steps so an untrusted length prefix cannot force a
/// huge upfront allocation before data arrives. Returns `Ok(false)` on clean EOF.
async fn read_frame_into(
    recv: &mut RecvStream,
    max: usize,
    buf: &mut Vec<u8>,
) -> Result<bool, String> {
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
        match recv
            .read(&mut buf[filled..target])
            .await
            .map_err(|e| e.to_string())?
        {
            Some(n) => filled += n,
            None => return Err("The connection ended mid-message.".into()),
        }
    }
    buf.truncate(len);
    Ok(true)
}

/// Shrinks an oversized scratch buffer back to `SCRATCH_CAP` after a large snapshot frame.
fn trim_scratch(buf: &mut Vec<u8>) {
    if buf.capacity() > SCRATCH_CAP {
        buf.clear();
        buf.shrink_to(SCRATCH_CAP);
    }
}

fn transport() -> QuicTransportConfig {
    let silence = SILENCE.try_into().expect("fits a QUIC timeout");
    QuicTransportConfig::builder()
        .max_idle_timeout(Some(silence))
        .build()
}

/// Finishes once nothing has come from the other side for `SILENCE`. QUIC's own limit starts again
/// when iroh looks for another way to the other side, so it can take twice as long.
async fn silent(conn: &Connection) {
    let mut heard = conn.stats().udp_rx.datagrams;
    let mut quiet = 0;
    while quiet < SILENCE.as_secs() {
        tokio::time::sleep(Duration::from_secs(1)).await;
        let now = conn.stats().udp_rx.datagrams;
        quiet = if now == heard { quiet + 1 } else { 0 };
        heard = now;
    }
}

/// The next UTF-8 text frame, or `None` when the other side finished the stream.
async fn read_frame(recv: &mut RecvStream, max: usize) -> Result<Option<String>, String> {
    let mut buf = Vec::new();
    if !read_frame_into(recv, max, &mut buf).await? {
        return Ok(None);
    }
    String::from_utf8(buf)
        .map(Some)
        .map_err(|_| "Frame isn't UTF-8.".into())
}

/// Finishes `send` and gives what's in it a moment to arrive.
async fn finish(send: &mut SendStream) {
    let _ = send.finish();
    let _ = tokio::time::timeout(DRAIN, send.stopped()).await;
}

/// A guest's first frame. An agent joining through a guest's app sends the guest's `seat`
/// instead of the code's key, and which agent it is.
#[derive(Serialize, Deserialize)]
struct Join {
    session: String,
    #[serde(default)]
    key: String,
    name: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    seat: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    agent: Option<String>,
    /// A person coming back with their own seat after a dropped connection. They were already
    /// let in once, so the host isn't asked again.
    #[serde(default, skip_serializing_if = "is_false")]
    resume: bool,
    /// The guest's engine (`Build`). Writan before it had this sends none.
    #[serde(default)]
    engine: String,
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// The host's answers to it: for a person without a seat, `commit`, which they answer with a
/// `Reveal`; `waiting` while the host decides, with that person's `value`; then `ok` with the token
/// (and for a person, their seat). Or `error` (`no-session`, `expired`, `no-seat`, `version`,
/// `paused`, `removed`, `busy`, `tries`, `denied`, `timeout`, `bad-message`), which guests have their own words for (`refusal`),
/// and `message`, which guests from before the two words show as it is.
#[derive(Serialize, Deserialize, Default)]
struct Answer {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    waiting: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    commit: Option<words::Value>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    value: Option<words::Value>,
    #[serde(default)]
    token: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    seat: String,
    #[serde(default)]
    error: String,
    #[serde(default)]
    message: String,
}

/// A guest's second frame, once they have the host's `commit`.
#[derive(Serialize, Deserialize)]
struct Reveal {
    value: words::Value,
}

async fn answer(send: &mut SendStream, a: &Answer) -> Result<(), String> {
    write_frame(
        send,
        serde_json::to_string(a).unwrap_or_default().as_bytes(),
    )
    .await
}

/// What the host's page hears about.
pub trait HostEvents: Send + Sync + 'static {
    /// Someone with the code, or a guest's agent (`agent`), asks to join `session` (`waiting`), or
    /// stopped waiting: let in, turned away, gave up, or ran out of time. A person always comes
    /// with the two `words` their own screen shows, and an agent never does.
    fn join_request(
        &self,
        request: &str,
        session: &str,
        name: &str,
        agent: Option<&str>,
        words: Option<&str>,
        waiting: bool,
    );
}

/// The directory's room for a session, which only its secret changes.
#[derive(Clone)]
pub struct Room {
    pub url: String,
    pub secret: String,
}

/// How people join a session: its code, the key that stands for, and the directory's room for it.
/// A code for the local network has none.
#[derive(Clone)]
pub struct Listing {
    pub code: String,
    pub key: String,
    pub room: Option<Room>,
}

impl Listing {
    /// As the session's file has it.
    pub fn note(&self) -> Note {
        let room = self.room.as_ref();
        Note::Code {
            code: self.code.clone(),
            key: self.key.clone(),
            secret: room.map(|r| r.secret.clone()),
            url: room.map(|r| r.url.clone()),
        }
    }

    pub fn from_note(note: Note) -> Option<Listing> {
        let Note::Code {
            code,
            key,
            secret,
            url,
        } = note
        else {
            return None;
        };
        let room = secret.zip(url).map(|(secret, url)| Room { url, secret });
        Some(Listing { code, key, room })
    }
}

struct Entry {
    token: String,
    code: String,
    key: String,
    waiting: usize,
    /// When the host was asked about people who aren't let in, or not yet (`MAX_TRIES`).
    tries: VecDeque<Instant>,
    room: Option<Room>,
}

/// Someone waiting to be let in.
struct Asking {
    session: String,
    /// For a guest's agent: the hash of that guest's seat.
    seat: Option<String>,
    answer: oneshot::Sender<bool>,
}

impl Entry {
    /// Counts a person the host is about to be asked about, unless `MAX_TRIES` were asked about
    /// lately and not let in.
    fn may_ask(&mut self, now: Instant) -> bool {
        self.tries.retain(|t| now.duration_since(*t) < TRY_WINDOW);
        let ok = self.tries.len() < MAX_TRIES;
        if ok {
            self.tries.push_back(now);
        }
        ok
    }
}

#[derive(Default)]
struct Inner {
    /// This app's.
    build: Build,
    sessions: HashMap<String, Entry>,
    /// Sessions being put in the directory, which keep the endpoint open too.
    registering: usize,
    /// Guests waiting to be let in, by request id.
    approvals: HashMap<String, Asking>,
    closed: bool,
}

type Shared = Arc<Mutex<Inner>>;

/// One of the app's endpoints: for the internet while something is shared there, or for the local
/// network while something is shared only there.
pub struct P2pHost {
    endpoint: Endpoint,
    inner: Shared,
    accept: tokio::task::JoinHandle<()>,
    renew: tokio::task::JoinHandle<()>,
    /// One code change at a time.
    rotating: tokio::sync::Mutex<()>,
}

impl P2pHost {
    pub async fn start(
        bridge: RelayBridge,
        events: Arc<dyn HostEvents>,
        build: Build,
        key: SecretKey,
    ) -> Result<Self, String> {
        let endpoint = Endpoint::builder(presets::N0)
            .secret_key(key)
            .transport_config(transport())
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .map_err(|e| format!("Couldn't start sharing over the internet: {e}"))?;
        // Without a relay, guests behind another router couldn't reach this one.
        if tokio::time::timeout(ONLINE, endpoint.online())
            .await
            .is_err()
        {
            endpoint.close().await;
            return Err("Couldn't reach the internet relays.".into());
        }
        Ok(Self::with(endpoint, bridge, events, build))
    }

    /// The local network's endpoint: no relays, nothing asked of servers or the router, on
    /// `LOCAL_PORT` when it's free. Guests find it through the relay's code lookup (`codes.rs`).
    pub async fn local(
        bridge: RelayBridge,
        events: Arc<dyn HostEvents>,
        build: Build,
        key: SecretKey,
    ) -> Result<Self, String> {
        let key = &key;
        let bind = |port: u16| async move {
            local_builder()
                .secret_key(key.clone())
                .alpns(vec![ALPN.to_vec()])
                .clear_ip_transports()
                .bind_addr(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))
                .map_err(|e| e.to_string())?
                .bind()
                .await
                .map_err(|e| e.to_string())
        };
        let endpoint = match bind(LOCAL_PORT).await {
            Ok(endpoint) => endpoint,
            Err(_) => bind(0)
                .await
                .map_err(|e| format!("Couldn't start sharing: {e}"))?,
        };
        Ok(Self::with(endpoint, bridge, events, build))
    }

    /// The endpoint's id and its IPv4 port, for the code lookup's answer.
    pub fn local_addr(&self) -> Result<(EndpointId, u16), String> {
        let port = self
            .endpoint
            .bound_sockets()
            .into_iter()
            .find(SocketAddr::is_ipv4)
            .map(|a| a.port())
            .ok_or("Couldn't share on the network: no IPv4 socket.")?;
        Ok((self.endpoint.id(), port))
    }

    /// Lets guests who found `session` on the network ask to join it with the key this returns: the
    /// `old` one, when it goes on.
    pub fn add_local(
        &self,
        session: &str,
        token: &str,
        old: Option<&Listing>,
    ) -> Result<String, String> {
        let key = match old {
            Some(old) => old.key.clone(),
            None => super::random_text(16)?,
        };
        self.inner.lock().unwrap().sessions.insert(
            session.to_owned(),
            Entry {
                token: token.to_owned(),
                code: String::new(),
                key: key.clone(),
                waiting: 0,
                tries: VecDeque::new(),
                room: None,
            },
        );
        Ok(key)
    }

    fn with(
        endpoint: Endpoint,
        bridge: RelayBridge,
        events: Arc<dyn HostEvents>,
        build: Build,
    ) -> Self {
        Self::renewing(endpoint, bridge, events, build, RENEW)
    }

    /// `with`, renewing codes every `every`.
    fn renewing(
        endpoint: Endpoint,
        bridge: RelayBridge,
        events: Arc<dyn HostEvents>,
        build: Build,
        every: Duration,
    ) -> Self {
        let inner: Shared = Arc::new(Mutex::new(Inner {
            build,
            ..Inner::default()
        }));
        let (ep, shared, me) = (endpoint.clone(), inner.clone(), endpoint.id());
        let accept = tokio::spawn(async move {
            let handshakes = Arc::new(Semaphore::new(MAX_HANDSHAKES));
            while let Some(incoming) = ep.accept().await {
                let Ok(permit) = handshakes.clone().try_acquire_owned() else {
                    incoming.refuse();
                    continue;
                };
                let (inner, bridge, events) = (shared.clone(), bridge.clone(), events.clone());
                tokio::spawn(peer(incoming, me, permit, inner, bridge, events));
            }
        });
        let renew = tokio::spawn(renew_codes(inner.clone(), every));
        Self {
            endpoint,
            inner,
            accept,
            renew,
            rotating: tokio::sync::Mutex::new(()),
        }
    }

    /// A new key, and the directory's entry with it.
    fn entry(&self, session: &str) -> Result<(String, serde_json::Value), String> {
        let key = super::random_text(16)?;
        let entry = serde_json::to_value(DirectoryEntry {
            addr: self.endpoint.addr(),
            session: session.to_owned(),
            key: key.clone(),
            build: self.inner.lock().unwrap().build.clone(),
        })
        .map_err(|e| e.to_string())?;
        Ok((key, entry))
    }

    /// Puts `session` in the directory under a new code, which works until it's unregistered.
    pub async fn register(
        &self,
        session: &str,
        token: &str,
        url: String,
    ) -> Result<String, String> {
        let (key, entry) = self.entry(session)?;
        let base = url.clone();
        self.inner.lock().unwrap().registering += 1;
        let created = tokio::task::spawn_blocking(move || directory::create_room(&base, &entry))
            .await
            .map_err(|e| e.to_string());
        let mut inner = self.inner.lock().unwrap();
        inner.registering -= 1;
        let room = created??;
        if inner.closed {
            drop(inner);
            delete_room(
                Room {
                    url,
                    secret: room.host_secret,
                },
                room.code,
            );
            return Err("Sharing stopped.".into());
        }
        inner.sessions.insert(
            session.to_owned(),
            Entry {
                token: token.to_owned(),
                code: room.code.clone(),
                key,
                waiting: 0,
                tries: VecDeque::new(),
                room: Some(Room {
                    url,
                    secret: room.host_secret,
                }),
            },
        );
        Ok(room.code)
    }

    /// Lets people into `session` with the code it had before it paused. False when the directory
    /// has given that up, which it does a day after it was last renewed: then it needs another.
    pub async fn register_again(
        &self,
        session: &str,
        token: &str,
        old: &Listing,
    ) -> Result<bool, String> {
        let Some(room) = old.room.clone() else {
            return Ok(false);
        };
        let code = old.code.clone();
        self.inner.lock().unwrap().registering += 1;
        let renewed = tokio::task::spawn_blocking(move || {
            directory::renew_room(&room.url, &code, &room.secret)
        })
        .await
        .map_err(|e| e.to_string());
        let mut inner = self.inner.lock().unwrap();
        inner.registering -= 1;
        if !renewed?? {
            return Ok(false);
        }
        if inner.closed {
            return Err("Sharing stopped.".into());
        }
        let entry = Entry {
            token: token.to_owned(),
            code: old.code.clone(),
            key: old.key.clone(),
            waiting: 0,
            tries: VecDeque::new(),
            room: old.room.clone(),
        };
        inner.sessions.insert(session.to_owned(), entry);
        Ok(true)
    }

    /// How people join `session` in the directory, to go on with after a pause.
    pub fn listing(&self, session: &str) -> Option<Listing> {
        let inner = self.inner.lock().unwrap();
        let s = inner.sessions.get(session)?;
        Some(Listing {
            code: s.code.clone(),
            key: s.key.clone(),
            room: Some(s.room.clone()?),
        })
    }

    /// Gives `session` a new code. The old one stops working.
    pub async fn rotate(&self, session: &str) -> Result<String, String> {
        let _one = self.rotating.lock().await;
        let (old, url, secret) = {
            let inner = self.inner.lock().unwrap();
            let s = inner
                .sessions
                .get(session)
                .ok_or("This document isn't shared over the internet.")?;
            let room = s
                .room
                .as_ref()
                .ok_or("This document isn't in the directory.")?;
            (s.code.clone(), room.url.clone(), room.secret.clone())
        };
        let (key, entry) = self.entry(session)?;
        let (base, old_secret) = (url.clone(), secret.clone());
        let (code, new_secret) = tokio::task::spawn_blocking(move || {
            match directory::rotate_room(&base, &old, &old_secret, &entry)? {
                Some(r) => Ok::<_, String>((r.code, None)),
                // The directory forgot the room (it keeps one a day after it runs out).
                None => {
                    let r = directory::create_room(&base, &entry)?;
                    Ok((r.code, Some(r.host_secret)))
                }
            }
        })
        .await
        .map_err(|e| e.to_string())??;
        let mut inner = self.inner.lock().unwrap();
        let Some(s) = inner.sessions.get_mut(session) else {
            // Stopped sharing meanwhile, which removed the old code, not this one.
            drop(inner);
            let secret = new_secret.unwrap_or(secret);
            delete_room(Room { url, secret }, code);
            return Err("This document isn't shared any more.".into());
        };
        s.code = code.clone();
        s.key = key;
        if let (Some(secret), Some(room)) = (new_secret, s.room.as_mut()) {
            room.secret = secret;
        }
        Ok(code)
    }

    /// The host's answer to a request to join. False when it's no longer waiting.
    pub fn answer(&self, request: &str, allow: bool) -> bool {
        let waiting = self.inner.lock().unwrap().approvals.remove(request);
        waiting.is_some_and(|a| a.answer.send(allow).is_ok())
    }

    /// Turns away agents still waiting to join with a seat that has ended (`Relay::remove`).
    pub fn turn_away(&self, session: &str, seat: &str) {
        let mut inner = self.inner.lock().unwrap();
        inner
            .approvals
            .retain(|_, a| a.session != session || a.seat.as_deref() != Some(seat));
    }

    /// Gives `session` another key, so that nobody can ask to join with the code there was: whoever
    /// is removed knows it. Seats don't need it. `None` when it isn't shared here.
    pub fn change_key(&self, session: &str) -> Result<Option<String>, String> {
        let key = super::random_text(16)?;
        let mut inner = self.inner.lock().unwrap();
        Ok(inner.sessions.get_mut(session).map(|s| {
            s.key.clone_from(&key);
            key
        }))
    }

    /// The build guests need.
    pub fn build(&self) -> Build {
        self.inner.lock().unwrap().build.clone()
    }

    /// Stops letting anyone into `session` and takes its code out of the directory. Whoever is
    /// still waiting is turned away.
    pub fn unregister(&self, session: &str) {
        let mut inner = self.inner.lock().unwrap();
        inner.approvals.retain(|_, a| a.session != session);
        if let Some(Entry {
            room: Some(room),
            code,
            ..
        }) = inner.sessions.remove(session)
        {
            delete_room(room, code);
        }
    }

    /// The host is gone from `session` for now. Its code stays in the directory until that lets it go,
    /// and works again when the session goes on (`register_again`).
    pub fn pause(&self, session: &str) {
        let mut inner = self.inner.lock().unwrap();
        inner.approvals.retain(|_, a| a.session != session);
        inner.sessions.remove(session);
    }

    /// Whether nothing is shared or being shared, so the endpoint can close.
    pub fn is_empty(&self) -> bool {
        let inner = self.inner.lock().unwrap();
        inner.sessions.is_empty() && inner.registering == 0
    }

    /// Unregisters everything and closes the endpoint, after what's being sent (the relay's
    /// `end`) has had a moment to arrive.
    pub fn shutdown(&self) {
        self.close();
        let endpoint = self.endpoint.clone();
        tokio::spawn(async move {
            tokio::time::sleep(DRAIN).await;
            endpoint.close().await;
        });
    }

    /// `shutdown`, waiting until it's done, for quitting.
    pub async fn shutdown_and_wait(&self) {
        let deletes = self.close();
        tokio::time::sleep(DRAIN).await;
        let _ = tokio::time::timeout(DRAIN, self.endpoint.close()).await;
        let joined =
            tokio::task::spawn_blocking(move || deletes.into_iter().for_each(|d| drop(d.join())));
        let _ = tokio::time::timeout(DRAIN, joined).await;
    }

    /// Lets nobody else in and takes every code out of the directory.
    fn close(&self) -> Vec<std::thread::JoinHandle<()>> {
        let sessions: Vec<Entry> = {
            let mut inner = self.inner.lock().unwrap();
            inner.closed = true;
            inner.approvals.clear();
            inner.sessions.drain().map(|(_, e)| e).collect()
        };
        self.accept.abort();
        self.renew.abort();
        sessions
            .into_iter()
            .filter_map(|e| Some(delete_room(e.room?, e.code)))
            .collect()
    }
}

/// This computer's endpoint for good, from `endpoint.key` in `root`, so that guests can come back to
/// it after Writan quit. Whoever has the file can pose as this computer to them. Without one that
/// can be read or written, sharing works all the same, until Writan quits.
pub fn endpoint_key(root: &Path) -> SecretKey {
    let path = root.join("endpoint.key");
    let read = std::fs::read(&path).ok();
    if let Some(key) = read.and_then(|k| <[u8; 32]>::try_from(k).ok()) {
        return SecretKey::from_bytes(&key);
    }
    let key = SecretKey::generate();
    if let Err(e) = super::store::replace_private(&path, &key.to_bytes()) {
        eprintln!("writan: couldn't keep this computer's sharing key: {e}");
    }
    key
}

fn delete_room(room: Room, code: String) -> std::thread::JoinHandle<()> {
    std::thread::spawn(move || directory::delete_room(&room.url, &code, &room.secret))
}

/// Keeps every shared session's code in the directory, `every` so often, until the host closes.
async fn renew_codes(inner: Shared, every: Duration) {
    loop {
        tokio::time::sleep(every).await;
        let rooms: Vec<(String, String, String)> = inner
            .lock()
            .unwrap()
            .sessions
            .values()
            .filter_map(|s| {
                let room = s.room.as_ref()?;
                Some((room.url.clone(), s.code.clone(), room.secret.clone()))
            })
            .collect();
        for (url, code, secret) in rooms {
            // A code replaced meanwhile isn't the directory's any more, which is fine. One that
            // fails is tried again next time, before the directory lets it go.
            let renewed =
                tokio::task::spawn_blocking(move || directory::renew_room(&url, &code, &secret))
                    .await;
            if let Ok(Err(e)) = renewed {
                eprintln!("writan: couldn't renew a join code: {e}");
            }
        }
    }
}

/// The answer for `error`, with why.
fn refuse(error: &str) -> Answer {
    Answer {
        error: error.into(),
        message: refusal(error).into(),
        ..Answer::default()
    }
}

/// Checks a guest's key, or an agent's `seat`, and that their engine is this app's. The key and the
/// seat last as long as the session, though a new code replaces the key and the host can end a seat.
/// For an agent joining with a guest's seat, that guest's name.
fn check(
    inner: &mut Inner,
    join: &Join,
    seat: Option<Seat>,
    paused: bool,
) -> Result<Option<String>, (&'static str, &'static str)> {
    let no = |why| Err((why, refusal(why)));
    let Some(s) = inner.sessions.get_mut(&join.session) else {
        return no(match seat {
            Some(seat) if seat.removed => "removed",
            _ if paused => "paused",
            _ => "no-session",
        });
    };
    let owner = if join.seat.is_empty() {
        if !constant_time_eq(s.key.as_bytes(), join.key.as_bytes()) {
            return no("expired");
        }
        None
    } else {
        match seat {
            Some(seat) if seat.removed => return no("removed"),
            Some(seat) if join.agent.is_some() || join.resume => Some(seat.name),
            _ => return no("no-seat"),
        }
    };
    // Before the host is asked. A guest's page checks first (src/collab/version.ts), so this is for
    // Writan from before it did, which shows the message as it is.
    if join.engine != inner.build.engine {
        return Err((
            "version",
            if s.room.is_some() {
                "You and the person sharing have different versions of Writan, which can't edit together. Update Writan, or ask them for the browser link in their Share panel."
            } else {
                "You and the person sharing have different versions of Writan, which can't edit together. Update Writan on both computers."
            },
        ));
    }
    if s.waiting >= MAX_WAITING {
        return no("busy");
    }
    s.waiting += 1;
    Ok(owner)
}

/// A name as people see it: trimmed, at most 64 characters, `Someone` when empty.
fn clean_name(name: &str) -> String {
    let name: String = name.trim().chars().take(64).collect();
    if name.is_empty() {
        "Someone".to_owned()
    } else {
        name
    }
}

/// One guest: the code, the host's approval, then the relay.
async fn peer(
    incoming: Incoming,
    me: EndpointId,
    permit: OwnedSemaphorePermit,
    inner: Shared,
    bridge: RelayBridge,
    events: Arc<dyn HostEvents>,
) {
    let opened = tokio::time::timeout(HANDSHAKE, async {
        let conn = incoming.await.ok()?;
        let (send, mut recv) = conn.accept_bi().await.ok()?;
        let text = read_frame(&mut recv, MAX_JOIN_FRAME).await.ok()??;
        Some((conn, send, recv, text))
    })
    .await;
    let Ok(Some((conn, mut send, mut recv, text))) = opened else {
        return;
    };
    let admitted = admit(
        &conn, me, &mut send, &mut recv, &text, &inner, &bridge, &*events,
    )
    .await;
    match admitted {
        Some((session, seat)) => relay(&conn, send, recv, &session, seat, &bridge, permit).await,
        None => finish(&mut send).await,
    }
    conn.close(0u32.into(), b"");
}

/// The host's half of the two words (`words.rs`): what the host's person is shown, and the host's
/// value, which may go to the guest only once they've been asked. `None` when the guest hung up,
/// took too long, or sent anything else, and then nobody is asked.
async fn compare(
    conn: &Connection,
    me: EndpointId,
    send: &mut SendStream,
    recv: &mut RecvStream,
    session: &str,
) -> Option<(String, words::Value)> {
    let side = HostSide::new(conn.remote_id().as_bytes(), me.as_bytes(), session).ok()?;
    let first = Answer {
        commit: Some(side.commitment()),
        ..Answer::default()
    };
    answer(send, &first).await.ok()?;
    let text = tokio::time::timeout(HANDSHAKE, read_frame(recv, MAX_JOIN_FRAME))
        .await
        .ok()?
        .ok()??;
    let guest: Reveal = serde_json::from_str(&text).ok()?;
    Some(side.open(&guest.value))
}

/// Answers a guest's `Join`. The session they're let into and the hash of their seat, if they are.
#[allow(clippy::too_many_arguments)]
async fn admit(
    conn: &Connection,
    me: EndpointId,
    send: &mut SendStream,
    recv: &mut RecvStream,
    text: &str,
    inner: &Shared,
    bridge: &RelayBridge,
    events: &dyn HostEvents,
) -> Option<(String, String)> {
    let Ok(join) = serde_json::from_str::<Join>(text) else {
        let _ = answer(send, &refuse("bad-message")).await;
        return None;
    };
    let theirs = (!join.seat.is_empty()).then(|| hashed(&join.seat));
    let seat = theirs.as_ref().and_then(|s| bridge.seat(&join.session, s));
    let paused = bridge.is_paused(&join.session);
    let checked = check(&mut inner.lock().unwrap(), &join, seat, paused);
    let owner = match checked {
        Ok(v) => v,
        Err((why, message)) => {
            let refused = Answer {
                message: message.into(),
                ..refuse(why)
            };
            let _ = answer(send, &refused).await;
            return None;
        }
    };
    // Everyone without a seat compares words. A seat only came over a connection whose words were
    // compared, and its holder dials that same endpoint.
    let (words, value) = if owner.is_some() {
        (None, None)
    } else if let Some((words, value)) = compare(conn, me, send, recv, &join.session).await {
        (Some(words), Some(value))
    } else {
        if let Some(s) = inner.lock().unwrap().sessions.get_mut(&join.session) {
            s.waiting = s.waiting.saturating_sub(1);
        }
        return None;
    };
    let name = clean_name(&join.name);
    // A guest's agent shows as theirs.
    let shown = match &owner {
        Some(owner) => format!("{owner}'s {name}"),
        None => name.clone(),
    };
    let agent = owner.as_ref().and(join.agent.as_deref());
    let resuming = join.resume && join.agent.is_none() && !join.seat.is_empty();
    let (tx, rx) = oneshot::channel();
    let asked = Instant::now();
    let request = format!("join-{}", REQUESTS.fetch_add(1, Ordering::Relaxed) + 1);
    let asks = {
        let mut inner = inner.lock().unwrap();
        let asks = match inner.sessions.get_mut(&join.session) {
            None => Err("no-session"),
            Some(s) => {
                if words.is_none() || s.may_ask(asked) {
                    Ok(())
                } else {
                    s.waiting = s.waiting.saturating_sub(1);
                    Err("tries")
                }
            }
        };
        if asks.is_ok() && !resuming {
            let asking = Asking {
                session: join.session.clone(),
                seat: theirs.clone(),
                answer: tx,
            };
            inner.approvals.insert(request.clone(), asking);
        }
        asks
    };
    if let Err(why) = asks {
        let _ = answer(send, &refuse(why)).await;
        return None;
    }
    let waiting = Answer {
        waiting: true,
        value,
        ..Answer::default()
    };
    // `None` when the host said neither yes nor no.
    let decision = if resuming {
        Some(true)
    } else {
        // Before the value goes out, so nobody learns the host's words before the host is asked.
        events.join_request(
            &request,
            &join.session,
            &shown,
            agent,
            words.as_deref(),
            true,
        );
        if answer(send, &waiting).await.is_err() {
            None
        } else {
            tokio::select! {
                r = rx => Some(r.unwrap_or(false)),
                () = tokio::time::sleep(APPROVAL) => None,
                _ = conn.closed() => None,
            }
        }
    };
    let token = {
        let mut inner = inner.lock().unwrap();
        inner.approvals.remove(&request);
        inner.sessions.get_mut(&join.session).map(|s| {
            s.waiting = s.waiting.saturating_sub(1);
            if decision == Some(true) {
                if let Some(i) = s.tries.iter().position(|t| *t == asked) {
                    s.tries.remove(i);
                }
            }
            s.token.clone()
        })
    };
    if !resuming {
        events.join_request(
            &request,
            &join.session,
            &shown,
            agent,
            words.as_deref(),
            false,
        );
    }
    // Removed meanwhile, the guest's agent that was waiting too.
    let ended = |s: &String| {
        let seat = bridge.seat(&join.session, s);
        seat.is_none_or(|s| s.removed)
    };
    if token.is_some() && theirs.as_ref().is_some_and(ended) {
        let _ = answer(send, &refuse("removed")).await;
        return None;
    }
    let token = match token {
        Some(t) if decision == Some(true) => t,
        Some(_) => {
            let why = if decision.is_some() {
                "denied"
            } else {
                "timeout"
            };
            let _ = answer(send, &refuse(why)).await;
            return None;
        }
        None => {
            let _ = answer(send, &refuse("no-session")).await;
            return None;
        }
    };
    // A person gets a seat, for their agents too; an agent doesn't pass one on.
    let (seat, theirs) = match theirs {
        Some(theirs) if resuming => (join.seat.clone(), theirs),
        Some(theirs) => (String::new(), theirs),
        None => {
            let seat = super::random_text(16).ok()?;
            let theirs = hashed(&seat);
            if !bridge.let_in(&join.session, &theirs, &name) {
                let _ = answer(send, &refuse("no-session")).await;
                return None;
            }
            (seat, theirs)
        }
    };
    let ok = Answer {
        ok: true,
        token,
        seat,
        ..Answer::default()
    };
    answer(send, &ok).await.ok()?;
    Some((join.session, theirs))
}

/// Carries a guest's relay messages until either side stops. The guest counts against
/// `MAX_HANDSHAKES` (`permit`) until their hello.
async fn relay(
    conn: &Connection,
    mut send: SendStream,
    mut recv: RecvStream,
    session: &str,
    seat: String,
    bridge: &RelayBridge,
    permit: OwnedSemaphorePermit,
) {
    let (id, mut out) = bridge.connect_guest(session, Some(seat));
    let writer = async {
        while let Some(cmd) = out.recv().await {
            let res = match cmd {
                Cmd::Text(text) => write_frame(&mut send, text.as_bytes()).await,
                Cmd::Binary(data) => write_frame(&mut send, &data).await,
                Cmd::Close => break,
            };
            if res.is_err() {
                break;
            }
        }
        finish(&mut send).await;
    };
    let reader = async {
        let mut buf = Vec::new();
        // The hello comes first, and soon, as over a WebSocket.
        let Ok(Ok(true)) =
            tokio::time::timeout(HELLO, read_frame_into(&mut recv, MAX_FRAME, &mut buf)).await
        else {
            return;
        };
        if buf.first() == Some(&BINARY_MAGIC) {
            bridge.handle_binary(id, &buf);
        } else if let Ok(hello) = std::str::from_utf8(&buf) {
            bridge.handle(id, hello);
        } else {
            return;
        }
        trim_scratch(&mut buf);
        drop(permit);
        while let Ok(true) = read_frame_into(&mut recv, MAX_FRAME, &mut buf).await {
            if buf.first() == Some(&BINARY_MAGIC) {
                bridge.handle_binary(id, &buf);
            } else if let Ok(text) = std::str::from_utf8(&buf) {
                bridge.handle(id, text);
            } else {
                break;
            }
            trim_scratch(&mut buf);
        }
    };
    tokio::select! {
        () = writer => {}
        () = reader => {}
        () = silent(conn) => {}
        _ = conn.closed() => {}
    }
    bridge.disconnect(id);
}

/// An endpoint for the local network only: no relays and no address lookup (`presets::Minimal`),
/// and no asking the router to open a port to the internet (UPnP, PCP, NAT-PMP).
fn local_builder() -> iroh::endpoint::Builder {
    Endpoint::builder(presets::Minimal)
        .transport_config(transport())
        .portmapper_config(PortmapperConfig::Disabled)
}

/// A guest's connection to a host.
pub struct P2pClient {
    tx: mpsc::UnboundedSender<Cmd>,
}

impl P2pClient {
    pub fn send(&self, text: String) -> bool {
        self.tx
            .send(Cmd::Text(tungstenite::Utf8Bytes::from(text)))
            .is_ok()
    }

    pub fn send_binary(&self, data: Bytes) -> bool {
        self.tx.send(Cmd::Binary(data)).is_ok()
    }

    pub fn close(&self) {
        let _ = self.tx.send(Cmd::Close);
    }
}

/// Who joins: a person with the code's key, or an agent with its person's seat.
pub struct Guest {
    pub name: String,
    /// Empty for a person joining with the code. A reconnecting person sends theirs here too.
    pub seat: String,
    pub agent: Option<String>,
    /// True on a reconnect, when the host doesn't have to let this copy in again.
    pub resume: bool,
    /// This copy's engine (`Build`).
    pub engine: String,
}

/// What joining gives: the connection, the session's token for the hello, and for a person the
/// seat their agents join with (empty from a host that has none).
pub type Joined = (P2pClient, String, String);

/// Joins a session found in the directory, or on the network. `on_frame` gets each relay message
/// (text or binary), and `on_closed` why the connection ended. When `cancel` finishes first, the
/// join is given up, and the host hears that. An invite without a relay, from the network, is
/// dialed without asking any server, so it works with no internet. `on_words` gets the two words
/// once the host is asked, unless the guest has a seat already.
pub async fn connect(
    invite: DirectoryEntry,
    guest: Guest,
    on_words: impl FnOnce(String) + Send,
    on_frame: impl FnMut(Frame<'_>) + Send + 'static,
    on_closed: impl FnOnce(String) + Send + 'static,
    cancel: impl Future<Output = ()>,
) -> Result<Joined, String> {
    let local = invite.addr.relay_urls().next().is_none();
    let endpoint = if local {
        local_builder().bind().await
    } else {
        Endpoint::builder(presets::N0)
            .transport_config(transport())
            .bind()
            .await
    }
    .map_err(|e| format!("Couldn't connect: {e}"))?;
    connect_with(
        endpoint, invite, guest, on_words, on_frame, on_closed, cancel,
    )
    .await
}

async fn connect_with(
    endpoint: Endpoint,
    invite: DirectoryEntry,
    guest: Guest,
    on_words: impl FnOnce(String) + Send,
    mut on_frame: impl FnMut(Frame<'_>) + Send + 'static,
    on_closed: impl FnOnce(String) + Send + 'static,
    cancel: impl Future<Output = ()>,
) -> Result<Joined, String> {
    let joined = tokio::select! {
        r = join(&endpoint, invite, guest, on_words) => r,
        () = cancel => Err("Cancelled.".to_owned()),
    };
    let (conn, mut send, mut recv, token, seat) = match joined {
        Ok(v) => v,
        Err(e) => {
            endpoint.close().await;
            return Err(e);
        }
    };
    let (tx, mut rx) = mpsc::unbounded_channel::<Cmd>();
    tokio::spawn(async move {
        let writer = async {
            while let Some(cmd) = rx.recv().await {
                let res = match cmd {
                    Cmd::Text(text) => write_frame(&mut send, text.as_bytes()).await,
                    Cmd::Binary(data) => write_frame(&mut send, &data).await,
                    Cmd::Close => break,
                };
                if res.is_err() {
                    break;
                }
            }
            finish(&mut send).await;
            "closed".to_owned()
        };
        let reader = async {
            let mut buf = Vec::new();
            loop {
                // A welcome holds the document and every change, so it can be big.
                match read_frame_into(&mut recv, MAX_INCOMING, &mut buf).await {
                    Ok(true) => {
                        if buf.first() == Some(&BINARY_MAGIC) {
                            on_frame(Frame::Binary(&buf));
                        } else {
                            match std::str::from_utf8(&buf) {
                                Ok(text) => on_frame(Frame::Text(text)),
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
        let reason = tokio::select! {
            r = writer => r,
            r = reader => r,
            () = silent(&conn) => "The other side stopped answering.".to_owned(),
        };
        conn.close(0u32.into(), b"");
        // Told first: with no network, closing the endpoint can take a while.
        on_closed(reason);
        endpoint.close().await;
    });
    Ok((P2pClient { tx }, token, seat))
}

/// The host's next answer, within `wait`. What the host wrote or closed the connection with isn't
/// repeated: whoever is in between could put words of their own there.
async fn next_answer(recv: &mut RecvStream, wait: Duration) -> Result<Answer, String> {
    let text = tokio::time::timeout(wait, read_frame(recv, MAX_JOIN_FRAME))
        .await
        .map_err(|_| "The person sharing didn't answer.".to_owned())?
        .ok()
        .flatten()
        .ok_or(HUNG_UP)?;
    let a: Answer = serde_json::from_str(&text).map_err(|_| UNEXPECTED.to_owned())?;
    if a.error.is_empty() {
        Ok(a)
    } else {
        Err(refusal(&a.error).to_owned())
    }
}

async fn join(
    endpoint: &Endpoint,
    invite: DirectoryEntry,
    guest: Guest,
    on_words: impl FnOnce(String),
) -> Result<(Connection, SendStream, RecvStream, String, String), String> {
    let unreachable = |e: String| format!("Couldn't reach the person sharing: {e}");
    let compares = guest.seat.is_empty();
    let session = invite.session.clone();
    let (conn, mut send, mut recv) = tokio::time::timeout(HANDSHAKE, async {
        let conn = endpoint
            .connect(invite.addr, ALPN)
            .await
            .map_err(|e| unreachable(dial_error(&e.to_string()).to_owned()))?;
        let (mut send, recv) = conn.open_bi().await.map_err(|_| HUNG_UP.to_owned())?;
        let join = Join {
            session: invite.session,
            key: invite.key,
            name: guest.name,
            seat: guest.seat,
            agent: guest.agent,
            resume: guest.resume,
            engine: guest.engine,
        };
        write_frame(
            &mut send,
            serde_json::to_string(&join).unwrap_or_default().as_bytes(),
        )
        .await
        .map_err(|_| HUNG_UP.to_owned())?;
        Ok::<_, String>((conn, send, recv))
    })
    .await
    .map_err(|_| unreachable("it took too long".into()))??;
    let mut a = next_answer(&mut recv, HANDSHAKE).await?;
    if compares {
        // Without a commitment there's no going on, whatever else the answer says.
        let commitment = a.commit.ok_or(NO_WORDS)?;
        let (me, host) = (endpoint.id(), conn.remote_id());
        let side = GuestSide::new(me.as_bytes(), host.as_bytes(), &session, commitment)?;
        let reveal = Reveal {
            value: side.value(),
        };
        write_frame(
            &mut send,
            serde_json::to_string(&reveal)
                .unwrap_or_default()
                .as_bytes(),
        )
        .await
        .map_err(|_| HUNG_UP.to_owned())?;
        a = next_answer(&mut recv, HANDSHAKE).await?;
        let value = a.value.filter(|_| a.waiting).ok_or(UNEXPECTED)?;
        on_words(side.open(&value).ok_or(UNEXPECTED)?);
    }
    // One wait and no more, so the words can't be kept on screen for longer (`TRY_WINDOW`).
    if a.waiting {
        a = next_answer(&mut recv, APPROVAL + HANDSHAKE).await?;
    }
    if !a.ok {
        return Err(UNEXPECTED.into());
    }
    Ok((conn, send, recv, a.token, a.seat))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collab::relay::Policy;
    use crate::collab::server::Server;

    #[derive(Default)]
    struct Events {
        requests: Mutex<Vec<(String, String, bool)>>,
        agents: Mutex<Vec<Option<String>>>,
        words: Mutex<Vec<Option<String>>>,
    }

    impl HostEvents for Events {
        fn join_request(
            &self,
            request: &str,
            _session: &str,
            name: &str,
            agent: Option<&str>,
            words: Option<&str>,
            waiting: bool,
        ) {
            self.requests
                .lock()
                .unwrap()
                .push((request.into(), name.into(), waiting));
            self.agents.lock().unwrap().push(agent.map(str::to_owned));
            self.words.lock().unwrap().push(words.map(str::to_owned));
        }
    }

    async fn host(server: &Server, events: Arc<Events>) -> P2pHost {
        let endpoint = Endpoint::builder(presets::Minimal)
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .unwrap();
        P2pHost::with(endpoint, server.bridge(), events, Build::default())
    }

    fn add(host: &P2pHost, session: &str, token: &str, key: &str) {
        host.inner.lock().unwrap().sessions.insert(
            session.into(),
            Entry {
                token: token.into(),
                code: "123456".into(),
                key: key.into(),
                waiting: 0,
                tries: VecDeque::new(),
                room: None,
            },
        );
    }

    /// The host letting in everyone who asks, until it's aborted.
    fn let_everyone_in(host: &Arc<P2pHost>) -> tokio::task::JoinHandle<()> {
        let host = host.clone();
        tokio::spawn(async move {
            loop {
                let asking: Vec<String> = host
                    .inner
                    .lock()
                    .unwrap()
                    .approvals
                    .keys()
                    .cloned()
                    .collect();
                for id in asking {
                    host.answer(&id, true);
                }
                tokio::time::sleep(Duration::from_millis(10)).await;
            }
        })
    }

    fn invite(host: &P2pHost, session: &str, key: &str) -> DirectoryEntry {
        DirectoryEntry {
            addr: host.endpoint.addr(),
            session: session.into(),
            key: key.into(),
            build: Build::default(),
        }
    }

    fn person(name: &str) -> Guest {
        Guest {
            name: name.into(),
            seat: String::new(),
            agent: None,
            resume: false,
            engine: String::new(),
        }
    }

    async fn join_as(
        invite: DirectoryEntry,
        who: Guest,
    ) -> Result<(P2pClient, String, String, mpsc::UnboundedReceiver<String>), String> {
        let endpoint = Endpoint::bind(presets::Minimal).await.unwrap();
        let (tx, rx) = mpsc::unbounded_channel();
        let tx2 = tx.clone();
        let (client, token, seat) = connect_with(
            endpoint,
            invite,
            who,
            |_| {},
            move |f| {
                if let Frame::Text(t) = f {
                    drop(tx.send(t.to_owned()));
                }
            },
            move |_| drop(tx2.send("<closed>".into())),
            std::future::pending(),
        )
        .await?;
        Ok((client, token, seat, rx))
    }

    async fn guest(
        invite: DirectoryEntry,
        name: &str,
    ) -> Result<(P2pClient, String, mpsc::UnboundedReceiver<String>), String> {
        join_as(invite, person(name))
            .await
            .map(|(client, token, _, rx)| (client, token, rx))
    }

    async fn next(rx: &mut mpsc::UnboundedReceiver<String>) -> String {
        tokio::time::timeout(Duration::from_secs(5), rx.recv())
            .await
            .unwrap()
            .unwrap()
    }

    const HOST_HELLO: &str = r##"{"t":"hello","v":1,"token":"tok","client":"h","name":"Host","color":"#f00","hostKey":"hk","snapshot":{"name":"Doc.docx","kind":"docx","bytes":"UEsDBA=="}}"##;
    const GUEST_HELLO: &str =
        r##"{"t":"hello","v":1,"token":"tok","client":"g","name":"Alex","color":"#0f0"}"##;

    #[test]
    fn joins_with_the_key_and_hears_the_end() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let server = Server::start(Policy::Registered, &[0]).unwrap();
            server.register("doc", "tok", "hk");
            let (h, _rx) = server.bridge().connect_async("doc");
            server.bridge().handle(h, HOST_HELLO);
            let host = Arc::new(host(&server, Arc::default()).await);
            add(&host, "doc", "tok", "key-1");
            let _host_lets_in = let_everyone_in(&host);

            let wrong = guest(invite(&host, "doc", "key-0"), "Mallory").await;
            assert_eq!(
                wrong.err().as_deref(),
                Some("That code has expired. Ask for a new one.")
            );

            let (client, token, mut rx) =
                guest(invite(&host, "doc", "key-1"), "Alex").await.unwrap();
            assert_eq!(token, "tok");
            assert!(client.send(GUEST_HELLO.into()));
            assert!(next(&mut rx).await.contains(r#""t":"welcome""#));

            // A new code's key turns away an invite from the old one.
            host.inner
                .lock()
                .unwrap()
                .sessions
                .get_mut("doc")
                .unwrap()
                .key = "key-2".into();
            assert!(guest(invite(&host, "doc", "key-1"), "Alex").await.is_err());

            // Stopping sharing reaches the guest as the relay's `end`, before the endpoint closes.
            server.end_session("doc");
            host.unregister("doc");
            host.shutdown();
            assert!(next(&mut rx).await.contains(r#""t":"end""#));
            assert_eq!(next(&mut rx).await, "<closed>");
        });
    }

    /// Without the internet: the guest finds the code on the network, gets an invite with no
    /// token, dials the local endpoint over QUIC without asking any server, and waits to be let in.
    /// The relay turns away the plain WebSocket the old invite pointed at. Needs the usual ports.
    #[test]
    fn on_the_network_a_guest_finds_the_code_and_waits_to_be_let_in() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let Ok(server) = Server::start_app(&[crate::collab::codes::DISCOVERY_PORT]) else {
                eprintln!("the relay's port is taken; skipped");
                return;
            };
            server.register("doc", "tok", "hk");
            let (h, _rx) = server.bridge().connect_async("doc");
            server.bridge().handle(h, HOST_HELLO);
            let events = Arc::new(Events::default());
            let host = Arc::new(
                P2pHost::local(
                    server.bridge(),
                    events.clone(),
                    Build::default(),
                    SecretKey::generate(),
                )
                .await
                .unwrap(),
            );
            let (id, port) = host.local_addr().unwrap();
            let key = host.add_local("doc", "tok", None).unwrap();
            let code = server
                .add_code(crate::collab::codes::Found {
                    session: "doc".into(),
                    key: key.clone(),
                    id,
                    port,
                    build: Build::default(),
                })
                .unwrap();

            let asked = code.clone();
            let found =
                tokio::task::spawn_blocking(move || crate::collab::codes::find(&asked, &[]))
                    .await
                    .unwrap()
                    .unwrap();
            assert!(
                found.starts_with(SCHEME) && !found.contains("tok"),
                "{found}"
            );
            let invite = parse_invite(&found).unwrap();
            assert_eq!(invite.key, key);
            assert_eq!(invite.addr.relay_urls().count(), 0);

            let (tx, mut rx) = mpsc::unbounded_channel();
            let joining = tokio::spawn(connect(
                invite,
                person("Alex"),
                |_| {},
                move |f| {
                    if let Frame::Text(t) = f {
                        drop(tx.send(t.to_owned()));
                    }
                },
                |_| {},
                std::future::pending(),
            ));
            // Alex waits until the host says yes.
            let request = loop {
                let asked = events
                    .requests
                    .lock()
                    .unwrap()
                    .iter()
                    .find(|r| r.2)
                    .cloned();
                if let Some((request, name, _)) = asked {
                    assert_eq!(name, "Alex");
                    break request;
                }
                assert!(!joining.is_finished(), "joined without being let in");
                tokio::time::sleep(Duration::from_millis(10)).await;
            };
            tokio::time::sleep(Duration::from_millis(200)).await;
            assert!(!joining.is_finished(), "joined without being let in");
            assert!(host.answer(&request, true));
            let (client, token, seat) = joining.await.unwrap().unwrap();
            assert_eq!(token, "tok");
            assert!(!seat.is_empty());
            assert!(client.send(GUEST_HELLO.into()));
            assert!(next(&mut rx).await.contains(r#""t":"welcome""#));
            host.shutdown();

            let wrong = if code == "000000" { "000001" } else { "000000" };
            let missed =
                tokio::task::spawn_blocking(move || crate::collab::codes::find(wrong, &[]))
                    .await
                    .unwrap();
            assert!(missed.unwrap_err().contains("Nobody"));
        });
    }

    #[test]
    fn a_welcome_bigger_than_a_guest_frame_arrives() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let server = Server::start(Policy::Registered, &[0]).unwrap();
            server.register("doc", "tok", "hk");
            let (h, _rx) = server.bridge().connect_async("doc");
            server.bridge().handle(h, HOST_HELLO);
            // Changes adding up to more than one frame from a guest may hold.
            let steps = "x".repeat(MAX_FRAME / 4);
            for base in 0..5 {
                let op = format!(r#"{{"t":"op","id":"h:{base}","base":{base},"steps":"{steps}"}}"#);
                server.bridge().handle(h, &op);
            }
            let host = Arc::new(host(&server, Arc::default()).await);
            add(&host, "doc", "tok", "key");
            let _host_lets_in = let_everyone_in(&host);
            let (client, _, mut rx) = guest(invite(&host, "doc", "key"), "Alex").await.unwrap();
            assert!(client.send(GUEST_HELLO.into()));
            let welcome = tokio::time::timeout(Duration::from_secs(30), rx.recv())
                .await
                .unwrap()
                .unwrap();
            assert!(welcome.len() > MAX_FRAME, "{}", welcome.len());
            assert!(welcome.starts_with(r#"{"t":"welcome""#));
        });
    }

    #[test]
    fn the_host_lets_guests_in_or_not() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let server = Server::start(Policy::Registered, &[0]).unwrap();
            server.register("doc", "tok", "hk");
            let events = Arc::new(Events::default());
            let host = Arc::new(host(&server, events.clone()).await);
            add(&host, "doc", "tok", "key");

            for (name, allow) in [("Bob", false), ("Carol", true)] {
                let (host2, events2) = (host.clone(), events.clone());
                let decide = tokio::spawn(async move {
                    loop {
                        let asked = events2
                            .requests
                            .lock()
                            .unwrap()
                            .iter()
                            .find(|r| r.1 == name && r.2)
                            .cloned();
                        if let Some((id, ..)) = asked {
                            assert!(host2.answer(&id, allow));
                            return;
                        }
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                });
                let joined = guest(invite(&host, "doc", "key"), name).await;
                decide.await.unwrap();
                match joined {
                    Ok((_, token, _)) => assert!(allow && token == "tok"),
                    Err(e) => assert!(
                        !allow && e == "The person sharing didn't let you in.",
                        "{e}"
                    ),
                }
            }
            // Each request was settled for the page too.
            let settled = events
                .requests
                .lock()
                .unwrap()
                .iter()
                .filter(|r| !r.2)
                .count();
            assert_eq!(settled, 2);
            assert_eq!(host.inner.lock().unwrap().sessions["doc"].waiting, 0);
        });
    }

    #[test]
    fn a_guest_giving_up_settles_the_request() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let server = Server::start(Policy::Registered, &[0]).unwrap();
            server.register("doc", "tok", "hk");
            let events = Arc::new(Events::default());
            let host = host(&server, events.clone()).await;
            add(&host, "doc", "tok", "key");
            let (cancel, cancelled) = oneshot::channel::<()>();
            let endpoint = Endpoint::bind(presets::Minimal).await.unwrap();
            let joining = tokio::spawn(connect_with(
                endpoint,
                invite(&host, "doc", "key"),
                person("Dee"),
                |_| {},
                |_| {},
                |_| {},
                async move { drop(cancelled.await) },
            ));
            let asked = |waiting: bool| {
                let events = events.clone();
                async move {
                    while !events
                        .requests
                        .lock()
                        .unwrap()
                        .iter()
                        .any(|r| r.1 == "Dee" && r.2 == waiting)
                    {
                        tokio::time::sleep(Duration::from_millis(10)).await;
                    }
                }
            };
            tokio::time::timeout(Duration::from_secs(5), asked(true))
                .await
                .unwrap();
            // What `collab_cancel_joins` does.
            cancel.send(()).unwrap();
            assert_eq!(joining.await.unwrap().err().as_deref(), Some("Cancelled."));
            tokio::time::timeout(Duration::from_secs(5), asked(false))
                .await
                .unwrap();
            assert_eq!(host.inner.lock().unwrap().sessions["doc"].waiting, 0);
        });
    }

    #[test]
    fn a_guests_agent_joins_with_their_seat_after_a_new_code() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let server = Server::start(Policy::Registered, &[0]).unwrap();
            server.register("doc", "tok", "hk");
            let events = Arc::new(Events::default());
            let host = Arc::new(host(&server, events.clone()).await);
            add(&host, "doc", "tok", "key");
            let lets_in = let_everyone_in(&host);
            let (_alex, _, seat, _rx) = join_as(invite(&host, "doc", "key"), person("Alex"))
                .await
                .unwrap();
            assert!(!seat.is_empty());
            lets_in.abort();
            events.requests.lock().unwrap().clear();
            events.agents.lock().unwrap().clear();

            // The host makes a new code: the old one stops working, and Alex's agent still gets
            // to ask.
            host.inner
                .lock()
                .unwrap()
                .sessions
                .get_mut("doc")
                .unwrap()
                .key = "key-2".into();
            assert!(guest(invite(&host, "doc", "key"), "Late").await.is_err());
            let agent = |seat: &str| Guest {
                name: "Claude".into(),
                seat: seat.into(),
                agent: Some("claude".into()),
                resume: false,
                engine: String::new(),
            };
            let host2 = host.clone();
            let events2 = events.clone();
            let decide = tokio::spawn(async move {
                loop {
                    let asked = events2
                        .requests
                        .lock()
                        .unwrap()
                        .iter()
                        .find(|r| r.2)
                        .cloned();
                    if let Some((id, name, _)) = asked {
                        assert!(host2.answer(&id, true));
                        return name;
                    }
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
            });
            let (_, token, agent_seat, _) = join_as(invite(&host, "doc", "stale"), agent(&seat))
                .await
                .unwrap();
            assert_eq!(decide.await.unwrap(), "Alex's Claude");
            assert_eq!(events.agents.lock().unwrap()[0].as_deref(), Some("claude"));
            assert_eq!(token, "tok");
            // An agent doesn't pass a seat on.
            assert!(agent_seat.is_empty());

            // A seat nobody was given, or one used by something that isn't an agent, doesn't work.
            let wrong = join_as(invite(&host, "doc", "key"), agent("nope")).await;
            assert!(wrong.err().unwrap().contains("doesn't know this copy"));
            let mut not_agent = agent(&seat);
            not_agent.agent = None;
            assert!(join_as(invite(&host, "doc", "key"), not_agent)
                .await
                .is_err());
        });
    }

    #[test]
    fn a_guest_resumes_with_their_seat_without_asking_again() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let server = Server::start(Policy::Registered, &[0]).unwrap();
            server.register("doc", "tok", "hk");
            let events = Arc::new(Events::default());
            let host = Arc::new(host(&server, events.clone()).await);
            add(&host, "doc", "tok", "key");
            let lets_in = let_everyone_in(&host);
            let invite = invite(&host, "doc", "key");
            let (_first, _, seat, _rx) = join_as(invite.clone(), person("Alex")).await.unwrap();
            lets_in.abort();
            events.requests.lock().unwrap().clear();

            // Even after the code changed, the copy already let in comes back without asking.
            host.inner
                .lock()
                .unwrap()
                .sessions
                .get_mut("doc")
                .unwrap()
                .key = "key-2".into();
            let mut again = person("Alex");
            again.seat = seat.clone();
            again.resume = true;
            let (_client, token, returned, _rx) = join_as(invite, again).await.unwrap();
            assert_eq!(token, "tok");
            assert_eq!(returned, seat);
            assert!(events.requests.lock().unwrap().is_empty());
        });
    }

    /// A document's host closes it and Writan, and opens both again: whoever was let in finds the
    /// same computer, without a code and without the host being asked.
    #[test]
    fn a_guest_comes_back_to_a_document_that_paused() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().join("data").join("collab");
            let key = endpoint_key(&root);
            assert_eq!(endpoint_key(&root).public(), key.public());
            #[cfg(unix)]
            {
                use std::os::unix::fs::PermissionsExt;
                let meta = std::fs::metadata(root.join("endpoint.key")).unwrap();
                assert_eq!(meta.permissions().mode() & 0o777, 0o600);
            }
            let with_key = |server: &Server, key: SecretKey| {
                let (bridge, events) = (server.bridge(), Arc::new(Events::default()));
                async move {
                    let endpoint = Endpoint::builder(presets::Minimal)
                        .secret_key(key)
                        .alpns(vec![ALPN.to_vec()]);
                    let endpoint = endpoint.bind().await.unwrap();
                    Arc::new(P2pHost::with(endpoint, bridge, events, Build::default()))
                }
            };
            let share = |server: &Server| {
                server.keep_files(root.clone());
                server.register("doc", "tok", "hk");
                let (h, rx) = server.bridge().connect_async("doc");
                server.bridge().handle(h, HOST_HELLO);
                rx
            };
            let server = Server::start(Policy::Registered, &[0]).unwrap();
            let host = with_key(&server, key.clone()).await;
            let _hrx = share(&server);
            add(&host, "doc", "tok", "key");
            server.note(
                "doc",
                host.listing("doc").map_or_else(
                    || {
                        Listing {
                            code: "012345".into(),
                            key: "key".into(),
                            room: None,
                        }
                        .note()
                    },
                    |l| l.note(),
                ),
            );
            let lets_in = let_everyone_in(&host);
            let first = invite(&host, "doc", "key");
            let (client, _, seat, mut rx) = join_as(first.clone(), person("Alex")).await.unwrap();
            assert!(client.send(
                r#"{"t":"hello","v":1,"token":"tok","client":"alex","clientKey":"k"}"#.into()
            ));
            assert!(next(&mut rx).await.contains("welcome"));
            let (_, _, other, _rx) = join_as(first.clone(), person("Kim")).await.unwrap();
            lets_in.abort();
            server.remove("doc", &hashed(&other));
            let back = |seat: &str| Guest {
                seat: seat.into(),
                resume: true,
                ..person("Alex")
            };

            // The host's page closed the document. Writan is still open.
            tokio::time::sleep(Duration::from_millis(100)).await;
            assert!(server.pause_session("doc"));
            host.pause("doc");
            assert!(next(&mut rx).await.contains(r#""t":"pause""#));
            for (seat, why) in [(&seat, "paused"), (&other, "removed")] {
                let refused = join_as(first.clone(), back(seat)).await.err().unwrap();
                assert_eq!(refused, refusal(why));
            }
            let stranger = join_as(first.clone(), person("Lou")).await.err().unwrap();
            assert_eq!(stranger, refusal("paused"));
            let mut elsewhere = first.clone();
            elsewhere.session = "never".into();
            let never = join_as(elsewhere, back(&seat)).await.err().unwrap();
            assert_eq!(never, refusal("no-session"));

            // Writan quits, and starts again.
            host.shutdown_and_wait().await;
            drop(server);
            crate::collab::keep::settle(Duration::from_secs(5));
            let server = Server::start(Policy::Registered, &[0]).unwrap();
            server.keep_files(root.clone());
            let (store, contents) = crate::collab::store::Store::open(&root, "doc").unwrap();
            assert!(server.resume(store, &contents));
            let host = with_key(&server, endpoint_key(&root)).await;
            let old = Listing::from_note(server.code("doc").unwrap()).unwrap();
            let kept = host.add_local("doc", "tok", Some(&old)).unwrap();
            assert_eq!(kept, "key");
            let again = invite(&host, "doc", "");
            assert_eq!(again.addr.id, first.addr.id);
            let (_client, token, returned, _rx) =
                join_as(again.clone(), back(&seat)).await.unwrap();
            assert_eq!((token.as_str(), returned), ("tok", seat));
            let refused = join_as(again, back(&other)).await.err().unwrap();
            assert_eq!(refused, refusal("removed"));
        });
    }

    #[test]
    fn a_damaged_key_gives_way_to_a_new_one() {
        let tmp = tempfile::tempdir().unwrap();
        let first = endpoint_key(tmp.path());
        std::fs::write(tmp.path().join("endpoint.key"), b"short").unwrap();
        let second = endpoint_key(tmp.path());
        assert_ne!(first.public(), second.public());
        assert_eq!(endpoint_key(tmp.path()).public(), second.public());
        // Without a place to keep it, sharing still gets one.
        let nowhere = tmp.path().join("endpoint.key");
        endpoint_key(&nowhere);
    }

    /// The next text the relay sends a connection on the host's computer.
    async fn next_local(rx: &mut mpsc::UnboundedReceiver<crate::collab::socket::Cmd>) -> String {
        loop {
            let cmd = tokio::time::timeout(Duration::from_secs(5), rx.recv())
                .await
                .unwrap()
                .unwrap();
            if let crate::collab::socket::Cmd::Text(t) = cmd {
                return t.as_str().to_owned();
            }
        }
    }

    fn agent_hello(client: &str, owner: &str) -> String {
        format!(
            r##"{{"t":"hello","v":1,"token":"tok","client":"{client}","name":"Claude","color":"#D97757","agent":"claude","owner":"{owner}"}}"##
        )
    }

    #[test]
    fn the_hosts_agent_and_a_guests_agent_see_each_others_edits() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let server = Server::start(Policy::Registered, &[0]).unwrap();
            server.register("doc", "tok", "hk");
            let (h, _hrx) = server.bridge().connect_async("doc");
            server.bridge().handle(h, HOST_HELLO);
            // The host's agent, on the host's computer.
            let (a, mut arx) = server.bridge().connect_async("doc");
            server.bridge().handle(a, &agent_hello("mine", "Host"));
            assert!(next_local(&mut arx)
                .await
                .contains(r#""features":["binary"]"#));

            // Alex joins from elsewhere, and Alex's agent with Alex's seat, over iroh.
            let host = Arc::new(host(&server, Arc::default()).await);
            add(&host, "doc", "tok", "key");
            let _host_lets_in = let_everyone_in(&host);
            let (_alex, _, seat, _) = join_as(invite(&host, "doc", "key"), person("Alex"))
                .await
                .unwrap();
            let theirs = Guest {
                name: "Claude".into(),
                seat,
                agent: Some("claude".into()),
                resume: false,
                engine: String::new(),
            };
            let (client, token, _, mut grx) =
                join_as(invite(&host, "doc", "key"), theirs).await.unwrap();
            assert!(client.send(agent_hello("theirs", "Alex").replace("tok", &token)));
            let welcome = next(&mut grx).await;
            assert!(welcome.contains(r#""features":["binary"]"#), "{welcome}");
            // The host's agent hears it arrive.
            let join = next_local(&mut arx).await;
            assert!(join.contains(r#""t":"join""#), "{join}");

            server
                .bridge()
                .handle(a, r#"{"t":"op","id":"o1","base":0,"steps":[1]}"#);
            let theirs = next(&mut grx).await;
            assert!(theirs.contains(r#""client":"mine""#), "{theirs}");
            assert_eq!(next_local(&mut arx).await, theirs);
            assert!(client.send(r#"{"t":"op","id":"o2","base":1,"steps":[2]}"#.into()));
            let ours = next_local(&mut arx).await;
            assert!(ours.contains(r#""client":"theirs""#), "{ours}");
        });
    }

    /// A code works while it's shared, and stops when sharing does, or soon after the app stops
    /// renewing it. Against a directory whose codes last a few seconds: `WRITAN_JOIN_URL=<url>
    /// cargo test codes_last_while_shared -- --ignored`.
    #[test]
    #[ignore = "needs a directory with short codes"]
    fn codes_last_while_shared() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let server = Server::start(Policy::Registered, &[0]).unwrap();
            let endpoint = Endpoint::builder(presets::Minimal)
                .alpns(vec![ALPN.to_vec()])
                .bind()
                .await
                .unwrap();
            let host = P2pHost::renewing(
                endpoint,
                server.bridge(),
                Arc::new(Events::default()),
                Build::default(),
                Duration::from_secs(1),
            );
            let url = directory::directory_url();
            let found = |code: String| {
                let url = url.clone();
                async move {
                    tokio::task::spawn_blocking(move || directory::lookup_room(&url, &code))
                        .await
                        .unwrap()
                        .unwrap()
                        .is_some()
                }
            };
            let a = host.register("a", "tok", url.clone()).await.unwrap();
            let b = host.register("b", "tok", url.clone()).await.unwrap();
            tokio::time::sleep(Duration::from_secs(8)).await;
            assert!(found(a.clone()).await, "a shared code ran out");
            assert!(found(b.clone()).await, "a shared code ran out");
            // Stopping sharing takes it out at once.
            host.unregister("a");
            tokio::time::sleep(Duration::from_millis(500)).await;
            assert!(!found(a).await, "a code works after sharing stopped");
            // An app that stops renewing (it crashed, say) loses its codes soon after.
            host.renew.abort();
            tokio::time::sleep(Duration::from_secs(8)).await;
            assert!(
                !found(b).await,
                "a code works after the app stopped renewing it"
            );
        });
    }

    /// Through the real directory and n0's relays: `cargo test over_the_internet -- --ignored`.
    #[test]
    #[ignore = "needs the internet"]
    fn over_the_internet() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let server = Server::start(Policy::Registered, &[0]).unwrap();
            server.register("doc", "tok", "hk");
            let (h, _rx) = server.bridge().connect_async("doc");
            server.bridge().handle(h, HOST_HELLO);
            let host = Arc::new(
                P2pHost::start(
                    server.bridge(),
                    Arc::new(Events::default()),
                    Build::default(),
                    SecretKey::generate(),
                )
                .await
                .unwrap(),
            );
            let _host_lets_in = let_everyone_in(&host);
            let url = directory::directory_url();
            let code = host.register("doc", "tok", url.clone()).await.unwrap();

            assert!(!crate::collab::codes::is_local(&code), "{code}");
            let found = directory::lookup_room(&url, &code).unwrap().unwrap();
            let mut entry: DirectoryEntry = serde_json::from_value(found.endpoint_addr).unwrap();
            // Only the relay, as for a guest on another network.
            entry
                .addr
                .addrs
                .retain(|a| matches!(a, iroh::TransportAddr::Relay(_)));
            assert!(!entry.addr.addrs.is_empty(), "the address has no relay");
            let (tx, mut rx) = mpsc::unbounded_channel();
            let endpoint = Endpoint::bind(presets::N0).await.unwrap();
            let invite = entry;
            let stale = invite.clone();
            let (client, token, _) = connect_with(
                endpoint,
                invite,
                person("Alex"),
                |_| {},
                move |f| {
                    if let Frame::Text(t) = f {
                        drop(tx.send(t.to_owned()));
                    }
                },
                |_| {},
                std::future::pending(),
            )
            .await
            .unwrap();
            assert_eq!(token, "tok");
            assert!(client.send(agent_hello("theirs", "Alex")));
            assert!(next(&mut rx).await.contains(r#""features":["binary"]"#));
            // An agent on the host's computer and one on the guest's, through n0's relay only, see
            // each other's edits.
            let (a, mut arx) = server.bridge().connect_async("doc");
            server.bridge().handle(a, &agent_hello("mine", "Host"));
            next_local(&mut arx).await;
            assert!(next(&mut rx).await.contains(r#""t":"join""#));
            server
                .bridge()
                .handle(a, r#"{"t":"op","id":"o1","base":0,"steps":[1]}"#);
            assert!(next(&mut rx).await.contains(r#""client":"mine""#));
            next_local(&mut arx).await;
            assert!(client.send(r#"{"t":"op","id":"o2","base":1,"steps":[2]}"#.into()));
            assert!(next_local(&mut arx).await.contains(r#""client":"theirs""#));

            let new = host.rotate("doc").await.unwrap();
            assert_ne!(new, code);
            assert!(directory::lookup_room(&url, &code).unwrap().is_none());
            assert!(directory::lookup_room(&url, &new).unwrap().is_some());
            // The host keeps the new code in the directory; the old one is gone.
            let secret = host.inner.lock().unwrap().sessions["doc"]
                .room
                .as_ref()
                .unwrap()
                .secret
                .clone();
            assert!(directory::renew_room(&url, &new, &secret).unwrap());
            assert!(!directory::renew_room(&url, &code, &secret).unwrap());
            let endpoint = Endpoint::bind(presets::N0).await.unwrap();
            let old = connect_with(
                endpoint,
                stale,
                person("Alex"),
                |_| {},
                |_| {},
                |_| {},
                std::future::pending(),
            )
            .await;
            assert!(old.is_err(), "an invite from the old code still works");
            host.unregister("doc");
            host.shutdown();
            tokio::time::sleep(Duration::from_secs(3)).await;
            assert!(directory::lookup_room(&url, &new).unwrap().is_none());
        });
    }

    #[test]
    fn binary_snapshot_transfers_over_p2p() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let server = Server::start(Policy::Registered, &[0]).unwrap();
            server.register("doc", "tok", "hk");
            let doc_bytes: Vec<u8> = (0..(128 << 10)).map(|i| (i * 29 + 3) as u8).collect();
            let (h, _hrx) = server.bridge().connect_async("doc");
            let host_hdr = r##"{"t":"hello","v":1,"binary":true,"token":"tok","client":"h","name":"Host","color":"#f00","hostKey":"hk","snapshot":{"name":"Doc.docx","kind":"docx"}}"##;
            let host_frame = crate::collab::relay::encode_binary_envelope(host_hdr, &doc_bytes);
            server.bridge().handle_binary(h, &host_frame);

            let host = Arc::new(host(&server, Arc::default()).await);
            add(&host, "doc", "tok", "key");
            let _host_lets_in = let_everyone_in(&host);

            let endpoint = Endpoint::bind(presets::Minimal).await.unwrap();
            let (btx, mut brx) = mpsc::unbounded_channel::<Vec<u8>>();
            let (client, token, _) = connect_with(
                endpoint,
                invite(&host, "doc", "key"),
                person("Alex"),
                |_| {},
                move |f| {
                    if let Frame::Binary(b) = f {
                        let _ = btx.send(b.to_vec());
                    }
                },
                |_| {},
                std::future::pending(),
            )
            .await
            .unwrap();
            assert!(client.send(format!(
                r##"{{"t":"hello","v":1,"binary":true,"token":"{token}","client":"g","name":"Alex","color":"#0f0"}}"##
            )));
            let frame = tokio::time::timeout(Duration::from_secs(5), brx.recv())
                .await
                .unwrap()
                .unwrap();
            let (hdr, payload) = crate::collab::relay::decode_binary_envelope(&frame).unwrap();
            assert!(hdr.contains(r#""binarySnapshot":true"#));
            assert_eq!(payload, doc_bytes.as_slice());
            client.close();
        });
    }

    /// A guest whose engine isn't the host's is told so without the host being asked, whether they
    /// send another or, from Writan before it had this, none. The same engine gets in.
    #[test]
    fn only_the_hosts_engine_joins() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let server = Server::start(Policy::Registered, &[0]).unwrap();
            server.register("doc", "tok", "hk");
            let events = Arc::new(Events::default());
            let host = Arc::new(host(&server, events.clone()).await);
            host.inner.lock().unwrap().build = Build {
                engine: "new".into(),
                version: "1.2.0".into(),
            };
            add(&host, "doc", "tok", "key");
            for engine in ["", "other"] {
                let who = Guest {
                    engine: engine.into(),
                    ..person("Lee")
                };
                let err = join_as(invite(&host, "doc", "key"), who).await.err();
                assert!(err.unwrap().contains("different versions of Writan"));
            }
            // A wrong key is still only that.
            let err = join_as(invite(&host, "doc", "wrong"), person("Lee")).await;
            assert!(err.err().unwrap().contains("expired"));
            assert!(events.requests.lock().unwrap().is_empty());
            assert_eq!(host.inner.lock().unwrap().sessions["doc"].waiting, 0);

            let letting = let_everyone_in(&host);
            let who = Guest {
                engine: "new".into(),
                ..person("Lee")
            };
            assert!(join_as(invite(&host, "doc", "key"), who).await.is_ok());
            letting.abort();
        });
    }

    /// Nobody answering isn't a refusal.
    #[test]
    fn no_answer_isnt_a_no() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let server = Server::start(Policy::Registered, &[0]).unwrap();
            server.register("doc", "tok", "hk");
            let host = host(&server, Arc::new(Events::default())).await;
            add(&host, "doc", "tok", "key");
            let err = join_as(invite(&host, "doc", "key"), person("Rita")).await;
            assert!(err.err().unwrap().contains("didn't answer"));
            assert_eq!(host.inner.lock().unwrap().sessions["doc"].waiting, 0);
        });
    }

    /// What the directory and the network's lookup give out names the host's engine, and an entry
    /// from Writan before it had one still reads.
    #[test]
    fn an_invite_names_the_hosts_engine() {
        let mut found = crate::collab::codes::test_found("doc");
        found.build = Build {
            engine: "0123456789abcdef".into(),
            version: "1.2.0".into(),
        };
        let uri = found.clone().invite(Ipv4Addr::LOCALHOST).unwrap();
        assert_eq!(parse_invite(&uri).unwrap().build, found.build);
        let json = serde_json::to_value(parse_invite(&uri).unwrap()).unwrap();
        assert_eq!(json["engine"], "0123456789abcdef");
        assert_eq!(json["version"], "1.2.0");
        let mut old = json;
        old.as_object_mut()
            .unwrap()
            .retain(|k, _| k != "engine" && k != "version");
        let old: DirectoryEntry = serde_json::from_value(old).unwrap();
        assert_eq!(old.build, Build::default());
    }

    /// Joins as `who` and says what words the guest saw, whether or not they got in.
    async fn words_seen(
        invite: DirectoryEntry,
        who: Guest,
    ) -> (Option<String>, Result<String, String>) {
        let endpoint = Endpoint::bind(presets::Minimal).await.unwrap();
        let mut seen = None;
        let joined = connect_with(
            endpoint,
            invite,
            who,
            |words| seen = Some(words),
            |_| {},
            |_| {},
            std::future::pending(),
        )
        .await;
        (seen, joined.map(|(_, _, seat)| seat))
    }

    async fn sharing(events: Arc<Events>) -> (Server, Arc<P2pHost>) {
        let server = Server::start(Policy::Registered, &[0]).unwrap();
        server.register("doc", "tok", "hk");
        let host = Arc::new(host(&server, events).await);
        add(&host, "doc", "tok", "key");
        (server, host)
    }

    /// The host is asked with the words on the guest's screen. Coming back with a seat, and the
    /// guest's agents, need none: they dial the endpoint the words were compared for.
    #[test]
    fn both_people_see_the_same_two_words() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let events = Arc::new(Events::default());
            let (_server, host) = sharing(events.clone()).await;
            let _host_lets_in = let_everyone_in(&host);
            let (words, seat) = words_seen(invite(&host, "doc", "key"), person("Lee")).await;
            assert!(words.is_some());
            // Asked, then settled.
            assert_eq!(
                *events.words.lock().unwrap(),
                [words.clone(), words.clone()]
            );
            let seat = seat.unwrap();
            for (agent, resume) in [(None, true), (Some("claude".to_owned()), false)] {
                let who = Guest {
                    seat: seat.clone(),
                    agent,
                    resume,
                    ..person("Lee")
                };
                let (words, joined) = words_seen(invite(&host, "doc", "key"), who).await;
                assert!(words.is_none() && joined.is_ok());
            }
            // Only the agent was asked about, without words.
            assert_eq!(events.words.lock().unwrap()[2..], [None, None]);
        });
    }

    /// An endpoint that speaks to one guest or host frame by frame, for playing whoever is in
    /// between.
    struct Raw {
        endpoint: Endpoint,
        conn: Connection,
        send: SendStream,
        recv: RecvStream,
    }

    impl Raw {
        async fn dial(addr: EndpointAddr) -> Self {
            let endpoint = Endpoint::bind(presets::Minimal).await.unwrap();
            let conn = endpoint.connect(addr, ALPN).await.unwrap();
            let (send, recv) = conn.open_bi().await.unwrap();
            Self {
                endpoint,
                conn,
                send,
                recv,
            }
        }

        async fn accept(endpoint: Endpoint) -> Self {
            let conn = endpoint.accept().await.unwrap().await.unwrap();
            let (send, recv) = conn.accept_bi().await.unwrap();
            Self {
                endpoint,
                conn,
                send,
                recv,
            }
        }

        async fn say(&mut self, text: &str) {
            let _ = write_frame(&mut self.send, text.as_bytes()).await;
        }

        async fn hear(&mut self) -> Option<String> {
            read_frame(&mut self.recv, MAX_JOIN_FRAME)
                .await
                .ok()
                .flatten()
        }
    }

    async fn listening() -> Endpoint {
        Endpoint::builder(presets::Minimal)
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .unwrap()
    }

    fn named(endpoint: &Endpoint) -> DirectoryEntry {
        DirectoryEntry {
            addr: endpoint.addr(),
            session: "doc".into(),
            key: "key".into(),
            build: Build::default(),
        }
    }

    const JOIN: &str = r#"{"session":"doc","key":"key","name":"Lee"}"#;

    /// Someone who answered the guest's lookup and passes everything on, unchanged: the host's
    /// commitment is for another guest, so the guest stops before there are words.
    #[test]
    fn whoever_passes_everything_on_is_noticed() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let (_server, host) = sharing(Arc::default()).await;
            let _host_lets_in = let_everyone_in(&host);
            let middle = listening().await;
            let (to_middle, to_host) = (named(&middle), host.endpoint.addr());
            tokio::spawn(async move {
                let mut guest = Raw::accept(middle).await;
                let mut host = Raw::dial(to_host).await;
                loop {
                    let Some(text) = guest.hear().await else {
                        return;
                    };
                    host.say(&text).await;
                    let Some(text) = host.hear().await else {
                        return;
                    };
                    guest.say(&text).await;
                }
            });
            let (words, joined) = words_seen(to_middle, person("Lee")).await;
            assert_eq!((words, joined), (None, Err(UNEXPECTED.into())));
        });
    }

    /// Someone who answered the lookup and runs both halves properly: the two people see
    /// different words. Twice, since they match by chance once in 65,536.
    #[test]
    fn whoever_is_in_between_shows_in_the_words() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let events = Arc::new(Events::default());
            let (_server, host) = sharing(events.clone()).await;
            let _host_lets_in = let_everyone_in(&host);
            let mut matched = 0;
            for _ in 0..2 {
                events.words.lock().unwrap().clear();
                let middle = listening().await;
                let (to_middle, to_host) = (named(&middle), named(&host.endpoint));
                tokio::spawn(async move {
                    let me = middle.id();
                    let mut guest = Raw::accept(middle).await;
                    guest.hear().await.unwrap();
                    let side =
                        HostSide::new(guest.conn.remote_id().as_bytes(), me.as_bytes(), "doc")
                            .unwrap();
                    let commit = Answer {
                        commit: Some(side.commitment()),
                        ..Answer::default()
                    };
                    guest.say(&serde_json::to_string(&commit).unwrap()).await;
                    let reveal: Reveal =
                        serde_json::from_str(&guest.hear().await.unwrap()).unwrap();
                    let (_, value) = side.open(&reveal.value);
                    // Now the host, as that guest, who lets them in.
                    let (words, joined) = words_seen(to_host, person("Lee")).await;
                    assert!(words.is_some() && joined.is_ok());
                    let waiting = Answer {
                        waiting: true,
                        value: Some(value),
                        ..Answer::default()
                    };
                    guest.say(&serde_json::to_string(&waiting).unwrap()).await;
                    guest.say(r#"{"ok":true,"token":"tok","seat":"s"}"#).await;
                    guest.conn.closed().await;
                });
                let (at_guest, joined) = words_seen(to_middle, person("Lee")).await;
                assert!(at_guest.is_some() && joined.is_ok());
                matched += usize::from(events.words.lock().unwrap()[0] == at_guest);
            }
            assert!(matched < 2);
        });
    }

    /// A host that leaves the words out, or sends anything but them in order, gets nobody to join,
    /// and none of what it writes reaches the guest's screen.
    #[test]
    fn a_guest_stops_without_the_words() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let ok = r#"{"ok":true,"token":"tok","seat":"s"}"#;
            let waiting = r#"{"waiting":true}"#;
            let json = |a: &Answer| serde_json::to_string(a).unwrap();
            let commit = |value| {
                json(&Answer {
                    commit: Some(value),
                    ..Answer::default()
                })
            };
            let value = |waiting, value| {
                json(&Answer {
                    waiting,
                    value: Some(value),
                    ..Answer::default()
                })
            };
            let said = r#"{"error":"x","message":"Your words are lemon tiger"}"#.to_owned();
            // `None` stands for the right commitment or value. The host sends its first frame
            // when the guest has asked, and the rest when the guest has revealed its value.
            let cases: Vec<(&str, Vec<Option<String>>, &str)> = vec![
                ("let in straight away", vec![Some(ok.into())], NO_WORDS),
                (
                    "waiting as before the words",
                    vec![Some(waiting.into()), Some(ok.into())],
                    NO_WORDS,
                ),
                (
                    "the value before the commitment",
                    vec![Some(value(true, [7; 32])), None],
                    NO_WORDS,
                ),
                (
                    "no value",
                    vec![None, Some(waiting.into()), Some(ok.into())],
                    UNEXPECTED,
                ),
                (
                    "let in without a value",
                    vec![None, Some(ok.into())],
                    UNEXPECTED,
                ),
                (
                    "another value",
                    vec![None, Some(value(true, [7; 32])), Some(ok.into())],
                    UNEXPECTED,
                ),
                (
                    "the commitment again",
                    vec![None, Some(commit([7; 32]))],
                    UNEXPECTED,
                ),
                (
                    "a value without being asked about",
                    vec![None, Some(value(false, [7; 32]))],
                    UNEXPECTED,
                ),
                (
                    "a commitment for nothing",
                    vec![Some(commit([7; 32])), None],
                    UNEXPECTED,
                ),
                (
                    "a short commitment",
                    vec![Some(r#"{"commit":[1,2,3]}"#.into())],
                    UNEXPECTED,
                ),
                (
                    "waiting twice",
                    vec![None, None, Some(waiting.into()), Some(ok.into())],
                    UNEXPECTED,
                ),
                (
                    "words in an error",
                    vec![Some(said.clone())],
                    "Couldn't join.",
                ),
                (
                    "words in an error, once it knows them",
                    vec![None, None, Some(said)],
                    "Couldn't join.",
                ),
            ];
            for (what, frames, why) in cases {
                let endpoint = listening().await;
                let to = named(&endpoint);
                let sees_words = frames.len() > 2 && frames[..2] == [None, None];
                tokio::spawn(async move {
                    let me = endpoint.id();
                    let mut guest = Raw::accept(endpoint).await;
                    guest.hear().await.unwrap();
                    let side =
                        HostSide::new(guest.conn.remote_id().as_bytes(), me.as_bytes(), "doc")
                            .unwrap();
                    let mut frames = frames.into_iter();
                    let first = frames.next().unwrap();
                    guest
                        .say(&first.unwrap_or_else(|| {
                            serde_json::to_string(&Answer {
                                commit: Some(side.commitment()),
                                ..Answer::default()
                            })
                            .unwrap()
                        }))
                        .await;
                    let Some(text) = guest.hear().await else {
                        return;
                    };
                    let reveal: Reveal = serde_json::from_str(&text).unwrap();
                    let (_, right) = side.open(&reveal.value);
                    for frame in frames {
                        guest
                            .say(&frame.unwrap_or_else(|| {
                                serde_json::to_string(&Answer {
                                    waiting: true,
                                    value: Some(right),
                                    ..Answer::default()
                                })
                                .unwrap()
                            }))
                            .await;
                    }
                    guest.conn.closed().await;
                });
                let (words, joined) = words_seen(to, person("Lee")).await;
                assert_eq!(joined, Err(why.to_owned()), "{what}");
                assert_eq!(words.is_some(), sees_words, "{what}");
            }
            // Nor does the reason it closes the connection with.
            let endpoint = listening().await;
            let to = named(&endpoint);
            tokio::spawn(async move {
                let mut guest = Raw::accept(endpoint).await;
                guest.hear().await.unwrap();
                guest.conn.close(1u32.into(), b"Your words are lemon tiger");
                guest.endpoint.close().await;
            });
            let (_, joined) = words_seen(to, person("Lee")).await;
            assert_eq!(joined, Err(HUNG_UP.into()));
            // Nor when it closes before the guest is through dialing.
            let closed = iroh::endpoint::ConnectionError::ApplicationClosed(
                iroh::endpoint::ApplicationClose {
                    error_code: 1u32.into(),
                    reason: b"Your words are lemon tiger"[..].into(),
                },
            )
            .to_string();
            assert!(closed.contains("lemon"));
            assert_eq!(dial_error(&closed), "closed by peer");
            assert_eq!(dial_error("no route to host"), "no route to host");
        });
    }

    /// The host isn't asked about a guest who leaves the words out or gets them wrong, says they're
    /// an agent, or says they've been here before.
    #[test]
    fn the_host_isnt_asked_without_the_words() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let events = Arc::new(Events::default());
            let (_server, host) = sharing(events.clone()).await;
            let _host_lets_in = let_everyone_in(&host);
            let value = serde_json::to_string(&Reveal { value: [7; 32] }).unwrap();
            for (what, frames) in [
                ("nothing more", vec![JOIN]),
                ("the request again", vec![JOIN, JOIN]),
                ("a hello, as if let in", vec![JOIN, GUEST_HELLO]),
                ("a short value", vec![JOIN, r#"{"value":[1,2,3]}"#]),
                ("the value first", vec![&value, JOIN]),
                (
                    "an agent without a seat",
                    vec![r#"{"session":"doc","key":"key","name":"Lee","agent":"claude"}"#],
                ),
                (
                    "back without a seat",
                    vec![r#"{"session":"doc","key":"key","name":"Lee","resume":true}"#],
                ),
            ] {
                let mut raw = Raw::dial(host.endpoint.addr()).await;
                for frame in frames {
                    raw.say(frame).await;
                }
                let _ = raw.send.finish();
                while let Some(text) = raw.hear().await {
                    let a: Answer = serde_json::from_str(&text).unwrap();
                    assert!(!a.ok && !a.waiting && a.value.is_none(), "{what}: {text}");
                }
            }
            assert!(events.requests.lock().unwrap().is_empty());
            assert_eq!(host.inner.lock().unwrap().sessions["doc"].waiting, 0);
        });
    }

    /// Someone in between who hangs up whenever the words are wrong is counted each time, and runs
    /// out of tries. People who are let in don't count.
    #[test]
    fn the_host_is_asked_about_only_so_many() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let events = Arc::new(Events::default());
            let (_server, host) = sharing(events.clone()).await;
            let lets_in = let_everyone_in(&host);
            for _ in 0..MAX_TRIES + 2 {
                let (_, joined) = words_seen(invite(&host, "doc", "key"), person("Lee")).await;
                assert!(joined.is_ok());
            }
            lets_in.abort();
            assert!(lets_in.await.is_err());
            events.requests.lock().unwrap().clear();
            let asked = || {
                let requests = events.requests.lock().unwrap();
                requests.iter().filter(|r| r.2).count()
            };
            for n in 1..=MAX_TRIES + 3 {
                let mut raw = Raw::dial(host.endpoint.addr()).await;
                raw.say(JOIN).await;
                raw.hear().await.unwrap();
                raw.say(&serde_json::to_string(&Reveal { value: [7; 32] }).unwrap())
                    .await;
                let a: Answer = serde_json::from_str(&raw.hear().await.unwrap()).unwrap();
                // Whoever learns the host's value has been asked about.
                assert_eq!(asked(), n.min(MAX_TRIES));
                if n <= MAX_TRIES {
                    assert!(a.value.is_some());
                } else {
                    assert!(a.value.is_none() && a.error == "tries");
                }
                raw.conn.close(0u32.into(), b"");
                while host.inner.lock().unwrap().sessions["doc"].waiting > 0 {
                    tokio::time::sleep(Duration::from_millis(5)).await;
                }
            }
            // Later there are tries again.
            let mut inner = host.inner.lock().unwrap();
            let s = inner.sessions.get_mut("doc").unwrap();
            let now = Instant::now();
            assert!(!s.may_ask(now));
            assert!(s.may_ask(now + TRY_WINDOW));
        });
    }

    /// A host whose computer sleeps says nothing, not even that it's going.
    #[test]
    fn a_host_that_goes_silent_is_noticed() {
        let (tx, rx) = std::sync::mpsc::channel();
        let (sleep, slept) = std::sync::mpsc::channel::<()>();
        std::thread::spawn(move || {
            let server = Server::start(Policy::Registered, &[0]).unwrap();
            server.register("doc", "tok", "hk");
            // Everything of iroh's is on this one thread, which then stops.
            let runtime = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .unwrap();
            runtime.block_on(async {
                let host = Arc::new(host(&server, Arc::default()).await);
                add(&host, "doc", "tok", "key");
                let _host_lets_in = let_everyone_in(&host);
                tx.send(invite(&host, "doc", "key")).unwrap();
                while slept.try_recv().is_err() {
                    tokio::time::sleep(Duration::from_millis(10)).await;
                }
                std::thread::sleep(SILENCE * 3);
            });
        });
        let invite = rx.recv().unwrap();
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let (_client, _, mut rx) = guest(invite, "Alex").await.unwrap();
            sleep.send(()).unwrap();
            let began = std::time::Instant::now();
            let closed = tokio::time::timeout(SILENCE * 3, rx.recv()).await.unwrap();
            assert_eq!(closed.as_deref(), Some("<closed>"));
            assert!(began.elapsed() < SILENCE + Duration::from_secs(6));
        });
    }

    fn hello_from(client: &str, name: &str) -> String {
        serde_json::json!({ "t": "hello", "v": 1, "token": "tok", "client": client, "clientKey": client, "name": name })
            .to_string()
    }

    fn coming_back(name: &str, seat: &str) -> Guest {
        Guest {
            seat: seat.into(),
            resume: true,
            ..person(name)
        }
    }

    const REMOVED: &str = "The person sharing removed you from this document.";

    /// Two people called Lee, over real connections. One is removed while typing with an agent of
    /// theirs waiting to join, and the other isn't touched. Then the other, while away.
    #[test]
    fn someone_removed_is_told_and_cant_come_back() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let events = Arc::new(Events::default());
            let (server, host) = sharing(events.clone()).await;
            let (h, _hrx) = server.bridge().connect_async("doc");
            server.bridge().handle(h, HOST_HELLO);
            let lets_in = let_everyone_in(&host);
            let to = || invite(&host, "doc", "key");
            let (lee, _, seat, mut rx) = join_as(to(), person("Lee")).await.unwrap();
            let (other, _, others_seat, mut others) = join_as(to(), person("Lee")).await.unwrap();
            lets_in.abort();
            assert!(lets_in.await.is_err());
            for (client, id) in [(&lee, "lee"), (&other, "other")] {
                assert!(client.send(hello_from(id, "Lee")));
            }
            assert!(next(&mut rx).await.contains("welcome"));
            assert!(next(&mut others).await.contains("welcome"));

            // An agent of theirs that the host hasn't answered yet.
            events.requests.lock().unwrap().clear();
            let agent = || Guest {
                name: "Claude".into(),
                seat: seat.clone(),
                agent: Some("claude".into()),
                resume: false,
                engine: String::new(),
            };
            let asking = tokio::spawn(join_as(to(), agent()));
            while events.requests.lock().unwrap().is_empty() {
                tokio::time::sleep(Duration::from_millis(5)).await;
            }
            // Typing all the while.
            let typing = tokio::spawn(async move {
                for n in 1.. {
                    let op = format!(r#"{{"t":"op","id":"lee:{n}","base":0,"steps":[{n}]}}"#);
                    if !lee.send(op) {
                        return;
                    }
                    tokio::time::sleep(Duration::from_millis(1)).await;
                }
            });
            tokio::time::sleep(Duration::from_millis(50)).await;
            let gone = server.seat_of("doc", "lee").unwrap();
            assert_eq!(gone, hashed(&seat));
            for _ in 0..2 {
                server.remove("doc", &gone);
                host.turn_away("doc", &gone);
            }
            // At once, not when the host would have taken too long to answer (`APPROVAL`).
            let soon = Duration::from_secs(2);
            let asked = tokio::time::timeout(soon, asking).await.unwrap();
            assert_eq!(asked.unwrap().err().unwrap(), REMOVED);
            let ending = async {
                let mut heard = Vec::new();
                while heard.last().map(String::as_str) != Some("<closed>") {
                    heard.push(next(&mut rx).await);
                }
                heard
            };
            let heard = tokio::time::timeout(Duration::from_secs(5), ending)
                .await
                .unwrap();
            let end = r#"{"reason":"removed","t":"end"}"#;
            assert_eq!(heard[heard.len() - 2], end);
            tokio::time::timeout(Duration::from_secs(5), typing)
                .await
                .unwrap()
                .unwrap();
            // The request leaves the host's screen too.
            assert!(!events.requests.lock().unwrap().last().unwrap().2);

            for who in [coming_back("Lee", &seat), agent()] {
                assert_eq!(join_as(to(), who).await.err().unwrap(), REMOVED);
            }
            assert!(other.send(r#"{"t":"op","id":"other:1","base":0,"steps":[1]}"#.into()));
            while !next(&mut others).await.contains(r#""id":"other:1""#) {}

            // The code they knew doesn't even let them ask.
            let key = host.change_key("doc").unwrap().unwrap();
            events.requests.lock().unwrap().clear();
            assert!(guest(to(), "Lee").await.err().unwrap().contains("expired"));
            assert!(events.requests.lock().unwrap().is_empty());

            // The other Lee drops, comes back, drops, and is removed while away.
            other.close();
            let back = || join_as(to(), coming_back("Lee", &others_seat));
            back().await.unwrap().0.close();
            let theirs = server.seat_of("doc", "other").unwrap();
            server.remove("doc", &theirs);
            assert_eq!(back().await.err().unwrap(), REMOVED);

            // With the new code, they ask like anyone.
            let _lets_in = let_everyone_in(&host);
            let again = join_as(invite(&host, "doc", &key), person("Lee")).await;
            assert_ne!(again.unwrap().2, seat);
        });
    }
}
