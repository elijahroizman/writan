//! Sharing over the internet, and on the local network.
//!
//! While something is shared over the internet, the app runs one `iroh` endpoint: QUIC, direct
//! when hole punching works and through n0's public relays when it doesn't, encrypted end to end
//! either way. The code directory (`directory.rs`) maps each session's six-digit code to the
//! endpoint's address, the session id and a key that's new with each code. A guest dials that
//! address, sends the key and a name, waits for the host to let them in, always, and gets the
//! session's token and a seat: a secret of their own that their AI agents join with later, after the
//! code has stopped working too. An agent asks to be let in like a person, and the host sees it as
//! theirs ("Yoav's Claude").
//! From then on the stream carries the relay's messages (`relay.rs`), one per length-prefixed
//! frame, into the host's relay as if they came over a WebSocket.
//!
//! The directory knows every code, so it's trusted to give out the right address, and iroh checks
//! that the endpoint dialed is the one at that address. The key is 128 random bits, so only someone
//! who looked the current code up has it: guessing is the directory's to limit, and an invite from
//! an earlier code stops working when the host makes a new one. A code works for as long as its
//! document is shared: the host renews it in the directory every couple of minutes, so it also
//! stops soon after the app does, crashed or not.
//!
//! The endpoint keeps its identity (`identity`), so guests who were let in find it again after
//! Writan restarted, with their seat and without a code (`P2pHost::let_back`).
//!
//! Without the internet, the app runs a second endpoint that has no relays and asks no servers
//! (`P2pHost::local`), and the relay's code lookup on the network (`codes.rs`) answers with that
//! endpoint, the session and a key, in place of the directory. Everything after that is the same:
//! QUIC between the two computers, and the host lets each guest in or not.

use std::collections::hash_map::Entry::{Occupied, Vacant};
use std::collections::HashMap;
use std::future::Future;
use std::io::{self, Read, Write};
use std::net::{Ipv4Addr, SocketAddr};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;
use iroh::endpoint::{
    presets, Connection, Incoming, PortmapperConfig, QuicTransportConfig, RecvStream, SendStream,
};
use iroh::{Endpoint, EndpointAddr, EndpointId, SecretKey};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use tokio::sync::{mpsc, oneshot, OwnedSemaphorePermit, Semaphore};

use super::client::MAX_INCOMING;
use super::directory;
use super::errands::{Errand, Whereabouts};
use super::lost;
use super::relay::{hashed, Bytes, Seat, Ways, BINARY_MAGIC, MAX_FRAME};
use super::server::RelayBridge;
use super::socket::{Cmd, WRITE_TIMEOUT};
use super::store::{create_private, create_root, open_private, publish};
use super::turns::{Keys, Place};
use refusals::{dial_error, refusal, HUNG_UP, UNEXPECTED};

/// The browser's guest compiles this file too, and formats it.
#[rustfmt::skip]
#[path = "../../../crates/collab-wasm/src/refusals.rs"]
pub(crate) mod refusals;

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

/// A guest's first frame, before they're let in, is at most this long. Most of it can be who passed a session on
/// to where (`Place::signed`): that's room for some 200 of them, since its owner last had it.
const MAX_JOIN_FRAME: usize = 256 << 10;
/// Dialing, opening the stream and sending the code take at most this long.
const HANDSHAKE: Duration = Duration::from_secs(15);
/// How long a guest waits for the host to let them in.
const APPROVAL: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 60 });
/// After being let in, a guest says hello to the relay within this long.
const HELLO: Duration = Duration::from_secs(10);
/// Sharing waits this long for the endpoint to reach n0's relays, so its address has one.
const ONLINE: Duration = Duration::from_secs(5);
/// Why it doesn't share over the internet when that fails.
pub const OFFLINE: &str = "Couldn't reach the internet relays.";
/// A side that says nothing for this long is gone: asleep, off the network, or crashed. iroh asks
/// every 5 seconds, so that's two misses. A guest that was only out of reach comes back by itself.
/// It's also QUIC's own limit, of which the shorter of the two sides' counts, so the host's holds
/// for guests in a browser too. iroh's is 30.
const SILENCE: Duration = Duration::from_secs(12);
/// The longest anyone waits for someone who may not be there either ([`P2pHost::ask`]).
const ASKS: Duration = Duration::from_secs(5);
/// What's still being sent when a stream ends gets this long to arrive.
const DRAIN: Duration = Duration::from_secs(2);
/// Guests that haven't said hello to the relay yet, at once, across sessions.
const MAX_HANDSHAKES: usize = 16;
/// Guests waiting for the host to let them in, per session.
const MAX_WAITING: usize = 5;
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

impl DirectoryEntry {
    /// Whether it's to a computer on the local network, which nothing on the internet knows.
    pub fn is_nearby(&self) -> bool {
        self.addr.relay_urls().next().is_none()
    }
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

/// The keys of this computer's two endpoints, for the internet and the local network, from the
/// secret in `root`, which is made the first time. Whoever has that file can pose as this host to
/// the guests who come back.
pub fn identity(root: &Path) -> io::Result<(SecretKey, SecretKey)> {
    // Both endpoints can ask for it at once, the first time.
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap();
    let path = root.join("endpoint.key");
    let secret = match read_secret(&path) {
        Err(e) if e.kind() == io::ErrorKind::NotFound => {
            create_root(root)?;
            let mut secret = [0; 32];
            getrandom::fill(&mut secret).map_err(io::Error::other)?;
            let new = root.join("endpoint.key.new");
            // One left by a crash.
            let _ = std::fs::remove_file(&new);
            // Closed before it's renamed.
            let mut file = create_private(&new)?;
            file.write_all(&secret)?;
            file.sync_all()?;
            drop(file);
            publish(&new, &path)?;
            secret
        }
        read => read?,
    };
    // One each: a guest finds an endpoint by its key alone.
    let key = |which: &str| {
        let digest = Sha256::new().chain_update(which).chain_update(secret);
        SecretKey::from_bytes(&digest.finalize().into())
    };
    Ok((key("writan internet"), key("writan nearby")))
}

/// This computer's address for a session others have these ways into, with nothing but its key: who it is, not where.
pub fn address((internet, nearby): &(SecretKey, SecretKey), ways: Ways, session: &str) -> String {
    let key = if ways.internet { internet } else { nearby };
    let entry = DirectoryEntry {
        addr: key.public().into(),
        session: session.to_owned(),
        key: String::new(),
        build: Build::default(),
    };
    encode_invite(&entry).unwrap_or_default()
}

/// The address an invite is to.
pub fn id_of(invite: &str) -> Option<EndpointId> {
    Some(parse_invite(invite).ok()?.addr.id)
}

/// What signs for the addresses that [`identity`] gives.
pub fn signs_with((internet, nearby): (SecretKey, SecretKey)) -> Keys {
    Keys::new([internet, nearby], id_of)
}

fn read_secret(path: &Path) -> io::Result<[u8; 32]> {
    let mut secret = [0; 32];
    open_private(path, false)?.read_exact(&mut secret)?;
    Ok(secret)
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
#[derive(Serialize, Deserialize, Default)]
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
    /// Where the session is as far as they know, when it went from one computer to another (`turns.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    at: Option<Place>,
    /// Their computer could have it.
    #[serde(default, skip_serializing_if = "is_false")]
    can_host: bool,
    /// It's only an errand (`errands.rs`): nobody wants to come in.
    #[serde(default, skip_serializing_if = "is_false")]
    tells: bool,
    /// They lost whoever has the session, and ask whether they can go on (`lost.rs`). Nothing else then.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lost: Option<lost::Ask>,
}

fn is_false(v: &bool) -> bool {
    !*v
}

/// The host's answers to it: `waiting` while the host decides, then `ok` with the token (and for a
/// person, their seat). Or `error` (`no-session`, `expired`, `no-seat`, `version`, `busy`, `denied`,
/// `timeout`, `bad-message`), which guests have their own text for (`refusal`), and `message`, which
/// guests from before Writan 1.2 show as it is.
#[derive(Serialize, Deserialize, Default)]
struct Answer {
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    waiting: bool,
    #[serde(default)]
    token: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    seat: String,
    #[serde(default)]
    error: String,
    #[serde(default)]
    message: String,
    /// Where the session is now (`moved`), with their seat there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    at: Option<Place>,
    /// What this computer knows of it, for an errand.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    knows: Option<Whereabouts>,
    /// The same for someone who lost whoever had it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    lost: Option<lost::Answer>,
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
    /// stopped waiting: let in, turned away, gave up, or ran out of time.
    fn join_request(
        &self,
        request: &str,
        session: &str,
        name: &str,
        agent: Option<&str>,
        waiting: bool,
    );

    /// Something new is known of where `session` is, which can be here (`Paused::hear`).
    fn heard(&self, _session: &str) {}
}

/// The directory's room for a session, which only its secret changes.
struct Room {
    url: String,
    secret: String,
}

struct Entry {
    token: String,
    code: String,
    key: String,
    /// Goes up when `key` changes because someone was removed. A person who asked before that did it
    /// with a code that doesn't work any more.
    removals: u64,
    waiting: usize,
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
    /// One without a code, whose key nobody knows yet.
    fn new(token: &str) -> Result<Entry, String> {
        Ok(Entry {
            token: token.to_owned(),
            code: String::new(),
            key: super::random_text(16)?,
            removals: 0,
            waiting: 0,
            room: None,
        })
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
    /// Someone connected to it, whatever for.
    came: bool,
    closed: bool,
}

type Shared = Arc<Mutex<Inner>>;

/// One of the app's endpoints: for the internet while something is shared there, or for the local
/// network while something is shared only there.
pub struct P2pHost {
    endpoint: Endpoint,
    nearby: bool,
    bridge: RelayBridge,
    inner: Shared,
    accept: tokio::task::JoinHandle<()>,
    renew: tokio::task::JoinHandle<()>,
    /// One code change at a time.
    rotating: tokio::sync::Mutex<()>,
}

impl P2pHost {
    /// The internet's endpoint, with the identity `key`. It may not have reached the internet yet
    /// ([`P2pHost::is_online`]). Guests can come once it has.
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
        Ok(Self::with(endpoint, bridge, events, build))
    }

    /// Who it is, for whoever dials it.
    pub fn id(&self) -> EndpointId {
        self.endpoint.id()
    }

    /// Whether it's the local network's.
    pub fn is_nearby(&self) -> bool {
        self.nearby
    }

    /// Whether it reaches n0's relays, after a moment. Without one, guests behind another router
    /// couldn't reach this computer, so a code would be no use.
    pub async fn is_online(&self) -> bool {
        let online = tokio::time::timeout(ONLINE, self.endpoint.online());
        online.await.is_ok()
    }

    /// The local network's endpoint: no relays, nothing asked of servers or the router, on
    /// `LOCAL_PORT` when it's free. Guests find it through the relay's code lookup (`codes.rs`).
    pub async fn local(
        bridge: RelayBridge,
        events: Arc<dyn HostEvents>,
        build: Build,
        key: SecretKey,
    ) -> Result<Self, String> {
        let bind = |port: u16| {
            let key = key.clone();
            async move {
                local_builder()
                    .secret_key(key)
                    .alpns(vec![ALPN.to_vec()])
                    .clear_ip_transports()
                    .bind_addr(SocketAddr::from((Ipv4Addr::UNSPECIFIED, port)))
                    .map_err(|e| e.to_string())?
                    .bind()
                    .await
                    .map_err(|e| e.to_string())
            }
        };
        let endpoint = match bind(LOCAL_PORT).await {
            Ok(endpoint) => endpoint,
            Err(_) => bind(0)
                .await
                .map_err(|e| format!("Couldn't start sharing: {e}"))?,
        };
        let host = Self::with(endpoint, bridge, events, build);
        Ok(Self {
            nearby: true,
            ..host
        })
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

    /// Lets guests who found `session` on the network ask to join it with the key this returns.
    pub fn add_local(&self, session: &str, token: &str) -> Result<String, String> {
        let entry = Entry::new(token)?;
        let key = entry.key.clone();
        let mut inner = self.inner.lock().unwrap();
        // Whoever is asking already still counts.
        let there = inner.sessions.entry(session.to_owned()).or_insert(entry);
        there.key.clone_from(&key);
        Ok(key)
    }

    /// An invite to `session` for someone who has a seat there: its key lets nobody in.
    pub fn invite(&self, session: &str) -> Result<String, String> {
        invite(&self.endpoint, self.build(), session)
    }

    /// Tells someone something about a session (`errands.rs`), and gives what they know of it, and where it is if that's a
    /// later turn.
    pub async fn tell(&self, errand: Errand) -> Result<(Whereabouts, Option<Place>), String> {
        let mut place = errand.place;
        if id_of(&place.to) == Some(self.id()) {
            // As it's reached now.
            place.to = self.invite(&errand.session)?;
        }
        let join = Join {
            session: errand.session,
            at: Some(place),
            tells: true,
            seat: errand.seat,
            ..Join::default()
        };
        let answer = self.say(&errand.to, &join, HANDSHAKE).await?;
        let later = answer.at;
        answer.knows.map(|knows| (knows, later)).ok_or(answer.error)
    }

    /// Asks someone in a session, as they lost whoever has it too, or as they're the one who had it.
    pub async fn ask(&self, to: &str, ask: lost::Ask) -> Result<lost::Answer, String> {
        let join = Join {
            session: ask.session.clone(),
            lost: Some(ask),
            ..Join::default()
        };
        let answer = self.say(to, &join, ASKS).await?;
        answer.lost.ok_or(answer.error)
    }

    /// Dials an invite to say one thing and hear one.
    async fn say(&self, to: &str, join: &Join, wait: Duration) -> Result<Answer, String> {
        let to = parse_invite(to)?;
        let asked = async {
            let conn = self.endpoint.connect(to.addr, ALPN).await;
            let conn = conn.map_err(|e| e.to_string())?;
            let (mut send, mut recv) = conn.open_bi().await.map_err(|e| e.to_string())?;
            let join = serde_json::to_string(&join).map_err(|e| e.to_string())?;
            write_frame(&mut send, join.as_bytes()).await?;
            let text = read_frame(&mut recv, MAX_JOIN_FRAME).await?;
            conn.close(0u32.into(), b"");
            serde_json::from_str(&text.ok_or(HUNG_UP)?).map_err(|e| e.to_string())
        };
        let asked = tokio::time::timeout(wait, asked).await;
        asked.unwrap_or_else(|_| Err("They didn't answer.".into()))
    }

    /// Lets go of what isn't open any more, though nobody said so here: a session that went on for whoever came to it
    /// (`RelayBridge::wake`).
    pub fn tidy(&self) {
        let gone: Vec<String> = {
            let inner = self.inner.lock().unwrap();
            let sessions = inner.sessions.keys();
            sessions
                .filter(|s| !self.bridge.has_session(s))
                .cloned()
                .collect()
        };
        gone.iter().for_each(|session| self.unregister(session));
    }

    /// Lets those back into `session` who have a seat, before it has a code or without one. Nothing
    /// changes for a session that's shared here already.
    pub fn let_back(&self, session: &str, token: &str) -> Result<(), String> {
        let entry = Entry::new(token)?;
        let mut inner = self.inner.lock().unwrap();
        inner.sessions.entry(session.to_owned()).or_insert(entry);
        Ok(())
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
        let (ep, shared) = (endpoint.clone(), inner.clone());
        let theirs = bridge.clone();
        let accept = tokio::spawn(async move {
            let handshakes = Arc::new(Semaphore::new(MAX_HANDSHAKES));
            while let Some(incoming) = ep.accept().await {
                let Ok(permit) = handshakes.clone().try_acquire_owned() else {
                    incoming.refuse();
                    continue;
                };
                let (inner, bridge, events) = (shared.clone(), theirs.clone(), events.clone());
                inner.lock().unwrap().came = true;
                tokio::spawn(peer(ep.clone(), incoming, permit, inner, bridge, events));
            }
        });
        let renew = tokio::spawn(renew_codes(inner.clone(), every));
        Self {
            endpoint,
            nearby: false,
            bridge,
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
        // Someone with a seat may be on their way in already.
        let entry = match inner.sessions.entry(session.to_owned()) {
            Occupied(entry) => entry.into_mut(),
            Vacant(place) => place.insert(Entry::new(token)?),
        };
        let had = entry.room.replace(Room {
            url,
            secret: room.host_secret,
        });
        entry.key = key;
        let old = std::mem::replace(&mut entry.code, room.code.clone());
        if let Some(had) = had {
            delete_room(had, old);
        }
        Ok(room.code)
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
    /// People who wait go with the code (`change_key`).
    pub fn turn_away(&self, session: &str, seat: &str) {
        let mut inner = self.inner.lock().unwrap();
        inner
            .approvals
            .retain(|_, a| a.session != session || a.seat.as_deref() != Some(seat));
    }

    /// Gives `session` another key, because someone is removed: they know the code there was. Nobody
    /// can ask to join with it from here on, and whoever asked before and still waits is turned away,
    /// since it can be the same person asking twice. Seats don't need the key. `None` when the
    /// session isn't shared here.
    pub fn change_key(&self, session: &str) -> Result<Option<String>, String> {
        let key = super::random_text(16)?;
        let mut inner = self.inner.lock().unwrap();
        let Some(s) = inner.sessions.get_mut(session) else {
            return Ok(None);
        };
        s.key.clone_from(&key);
        s.removals += 1;
        inner
            .approvals
            .retain(|_, a| a.session != session || a.seat.is_some());
        Ok(Some(key))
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

    /// Whether `session` has a code here.
    pub fn has_code(&self, session: &str) -> bool {
        let inner = self.inner.lock().unwrap();
        inner
            .sessions
            .get(session)
            .is_some_and(|s| s.room.is_some())
    }

    /// Whether it lets people into this relay. The app starts another once nothing was shared.
    pub fn is_for(&self, bridge: &RelayBridge) -> bool {
        self.bridge.is(bridge)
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
        // A guest's is there in case they get the document, and mostly nobody ever comes.
        let came = self.inner.lock().unwrap().came;
        if came {
            tokio::time::sleep(DRAIN).await;
            let _ = tokio::time::timeout(DRAIN, self.endpoint.close()).await;
        }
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
/// For an agent joining with a guest's seat, that guest's name. And the session's `removals`.
/// `why_not` is what to say of a session that isn't shared here (`RelayBridge::why_not`).
fn check(
    inner: &mut Inner,
    join: &Join,
    seat: Option<Seat>,
    why_not: &'static str,
) -> Result<(Option<String>, u64), (&'static str, &'static str)> {
    let no = |why| Err((why, refusal(why)));
    let Some(s) = inner.sessions.get_mut(&join.session) else {
        return no(why_not);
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
    Ok((owner, s.removals))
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

/// [`P2pHost::invite`].
fn invite(endpoint: &Endpoint, build: Build, session: &str) -> Result<String, String> {
    encode_invite(&DirectoryEntry {
        addr: endpoint.addr(),
        session: session.to_owned(),
        key: String::new(),
        build,
    })
}

/// One guest: the code, the host's approval, then the relay.
async fn peer(
    endpoint: Endpoint,
    incoming: Incoming,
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
    let Ok(Some((conn, mut send, recv, text))) = opened else {
        return;
    };
    let admitted = admit(
        &endpoint, &conn, &mut send, &text, &inner, &bridge, &*events,
    )
    .await;
    match admitted {
        Some((session, seat)) => relay(&conn, send, recv, &session, seat, &bridge, permit).await,
        None => finish(&mut send).await,
    }
    conn.close(0u32.into(), b"");
}

/// Answers a guest's `Join`. The session they're let into and the hash of their seat, if they are.
async fn admit(
    endpoint: &Endpoint,
    conn: &Connection,
    send: &mut SendStream,
    text: &str,
    inner: &Shared,
    bridge: &RelayBridge,
    events: &dyn HostEvents,
) -> Option<(String, String)> {
    let Ok(join) = serde_json::from_str::<Join>(text) else {
        let _ = answer(send, &refuse("bad-message")).await;
        return None;
    };
    if let Some(ask) = join.lost {
        let (theirs, from) = (bridge.clone(), conn.remote_id());
        let answered =
            tokio::task::spawn_blocking(move || theirs.is_asked(&ask, from, lost::now()));
        let told = Answer {
            lost: Some(answered.await.unwrap_or(lost::Answer::No)),
            ..Answer::default()
        };
        let _ = answer(send, &told).await;
        return None;
    }
    if join.at.is_some() || join.can_host {
        let (theirs, session, at) = (bridge.clone(), join.session.clone(), join.at.clone());
        let seat = hashed(&join.seat);
        let from = conn.remote_id();
        let (wakes, tells) = (join.can_host && !join.tells, join.tells);
        let build = inner.lock().unwrap().build.clone();
        let me = invite(endpoint, build, &session).ok();
        // These read and write files.
        let done = tokio::task::spawn_blocking(move || {
            let known = at.as_ref().map(|at| {
                let by_holder = parse_invite(&at.to).is_ok_and(|to| to.addr.id == from);
                theirs.hear(&session, at, tells && by_holder)
            });
            let later = at
                .filter(|_| tells)
                .and_then(|at| theirs.later(&session, &at, from, &seat));
            let token = wakes.then(|| theirs.wake(&session, &seat, me)).flatten();
            (known, token, later)
        });
        let (known, token, later) = done.await.unwrap_or_default();
        if known.as_ref().is_some_and(|(_, news)| *news) {
            events.heard(&join.session);
        }
        if join.tells {
            let told = Answer {
                knows: Some(known.map_or(Whereabouts::Unclear, |(known, _)| known)),
                at: later,
                ..Answer::default()
            };
            let _ = answer(send, &told).await;
            return None;
        }
        if let Some(entry) = token.and_then(|token| Entry::new(&token).ok()) {
            let mut inner = inner.lock().unwrap();
            inner.sessions.entry(join.session.clone()).or_insert(entry);
        }
    }
    // Someone who wasn't here when it went to someone else (`handover.rs`).
    if let Some(at) = bridge.moved_to(&join.session, &hashed(&join.seat)) {
        let moved = Answer {
            at: Some(at),
            ..refuse("moved")
        };
        let _ = answer(send, &moved).await;
        return None;
    }
    if !join.seat.is_empty() && bridge.refuses(&join.session, &hashed(&join.seat)) {
        let _ = answer(send, &refuse("no-seat")).await;
        return None;
    }
    // Its host closed it a moment ago, so nobody's seat is known, though it still is.
    if bridge.is_paused(&join.session) {
        let _ = answer(send, &refuse("paused")).await;
        return None;
    }
    let theirs = (!join.seat.is_empty()).then(|| hashed(&join.seat));
    let seat = theirs.as_ref().and_then(|s| bridge.seat(&join.session, s));
    let why_not = bridge.why_not(&join.session);
    let checked = check(&mut inner.lock().unwrap(), &join, seat, why_not);
    let (owner, removals) = match checked {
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
    let name = clean_name(&join.name);
    // A guest's agent shows as theirs.
    let shown = match &owner {
        Some(owner) => format!("{owner}'s {name}"),
        None => name.clone(),
    };
    let agent = owner.as_ref().and(join.agent.as_deref());
    let resuming = join.resume && join.agent.is_none() && !join.seat.is_empty();
    let (tx, rx) = oneshot::channel();
    let request = format!("join-{}", REQUESTS.fetch_add(1, Ordering::Relaxed) + 1);
    let asks = {
        let mut inner = inner.lock().unwrap();
        let asks = match inner.sessions.get_mut(&join.session) {
            None => Err(bridge.why_not(&join.session)),
            Some(s) if theirs.is_none() && s.removals != removals => {
                s.waiting = s.waiting.saturating_sub(1);
                Err("expired")
            }
            Some(_) => Ok(()),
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
        ..Answer::default()
    };
    // `None` when the host said neither yes nor no.
    let decision = if resuming {
        Some(true)
    } else {
        events.join_request(&request, &join.session, &shown, agent, true);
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
    let mut late = false;
    let token = {
        let mut inner = inner.lock().unwrap();
        inner.approvals.remove(&request);
        inner.sessions.get_mut(&join.session).map(|s| {
            late = theirs.is_none() && s.removals != removals;
            s.waiting = s.waiting.saturating_sub(1);
            s.token.clone()
        })
    };
    if !resuming {
        events.join_request(&request, &join.session, &shown, agent, false);
    }
    // Removed meanwhile, the guest's agent that was waiting too.
    let ended = |s: &String| {
        let seat = bridge.seat(&join.session, s);
        seat.is_none_or(|s| s.removed)
    };
    if token.is_some() && theirs.as_ref().is_some_and(ended) {
        let paused = bridge.is_paused(&join.session);
        let why = if paused { "paused" } else { "removed" };
        let _ = answer(send, &refuse(why)).await;
        return None;
    }
    if late {
        let _ = answer(send, &refuse("expired")).await;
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
            let _ = answer(send, &refuse(bridge.why_not(&join.session))).await;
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
            // With the lock, so that no removal comes between this check and the seat.
            let refused = {
                let inner = inner.lock().unwrap();
                match inner.sessions.get(&join.session) {
                    Some(s) if s.removals != removals => Some("expired"),
                    Some(_) if bridge.let_in(&join.session, &theirs, &name) => None,
                    _ => Some(bridge.why_not(&join.session)),
                }
            };
            if let Some(why) = refused {
                let _ = answer(send, &refuse(why)).await;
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
    /// Where it knows the session is, and whether this computer could have it (`turns.rs`).
    pub at: Option<Place>,
    pub can_host: bool,
}

/// What joining gives: the connection, the session's token for the hello, and for a person the
/// seat their agents join with (empty from a host that has none).
pub type Joined = (P2pClient, String, String);

/// Joins a session found in the directory, or on the network. `on_frame` gets each relay message
/// (text or binary), and `on_closed` why the connection ended. When `cancel` finishes first, the
/// join is given up, and the host hears that. An invite without a relay, from the network, is
/// dialed without asking any server, so it works with no internet. `on_waiting` hears once the host
/// is asked, unless the guest has a seat already.
pub async fn connect(
    invite: DirectoryEntry,
    guest: Guest,
    on_waiting: impl FnOnce() + Send,
    on_frame: impl FnMut(Frame<'_>) + Send + 'static,
    on_closed: impl FnOnce(String) + Send + 'static,
    cancel: impl Future<Output = ()>,
) -> Result<Joined, String> {
    let endpoint = if invite.is_nearby() {
        local_builder().bind().await
    } else {
        Endpoint::builder(presets::N0)
            .transport_config(transport())
            .bind()
            .await
    }
    .map_err(|e| format!("Couldn't connect: {e}"))?;
    connect_with(
        endpoint, invite, guest, on_waiting, on_frame, on_closed, cancel,
    )
    .await
}

async fn connect_with(
    endpoint: Endpoint,
    invite: DirectoryEntry,
    guest: Guest,
    on_waiting: impl FnOnce() + Send,
    mut on_frame: impl FnMut(Frame<'_>) + Send + 'static,
    on_closed: impl FnOnce(String) + Send + 'static,
    cancel: impl Future<Output = ()>,
) -> Result<Joined, String> {
    let joined = tokio::select! {
        r = join(&endpoint, invite, guest, on_waiting) => r,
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
                    // The host hung up, or takes nothing any more. What it said last, such as that
                    // sharing stopped, may still be unread, and `reader` ends once it isn't.
                    tokio::time::sleep(DRAIN).await;
                    return "closed".to_owned();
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

/// How the error starts that says where a session is now, before that as JSON.
const MOVED: &str = "moved: ";

/// Where a session is now and this person's seat there, when that's what an error of [`connect`] says.
pub fn moved_to(error: &str) -> Option<Place> {
    serde_json::from_str(error.strip_prefix(MOVED)?).ok()
}

/// The host's next answer, within `wait`. What the host wrote or closed the connection with isn't
/// repeated, since that could say anything.
async fn next_answer(recv: &mut RecvStream, wait: Duration) -> Result<Answer, String> {
    let text = tokio::time::timeout(wait, read_frame(recv, MAX_JOIN_FRAME))
        .await
        .map_err(|_| "The person sharing didn't answer.".to_owned())?
        .ok()
        .flatten()
        .ok_or(HUNG_UP)?;
    let a: Answer = serde_json::from_str(&text).map_err(|_| UNEXPECTED.to_owned())?;
    if a.error.is_empty() {
        return Ok(a);
    }
    let at =
        a.at.filter(|at| a.error == "moved" && parse_invite(&at.to).is_ok());
    let at = at.and_then(|at| serde_json::to_string(&at).ok());
    Err(at.map_or_else(|| refusal(&a.error).to_owned(), |at| format!("{MOVED}{at}")))
}

async fn join(
    endpoint: &Endpoint,
    invite: DirectoryEntry,
    guest: Guest,
    on_waiting: impl FnOnce(),
) -> Result<(Connection, SendStream, RecvStream, String, String), String> {
    let unreachable = |e: String| format!("Couldn't reach the person sharing: {e}");
    let is_new = guest.seat.is_empty();
    let (conn, send, mut recv) = tokio::time::timeout(HANDSHAKE, async {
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
            at: guest.at,
            can_host: guest.can_host,
            tells: false,
            lost: None,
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
    if a.waiting {
        if is_new {
            on_waiting();
        }
        a = next_answer(&mut recv, APPROVAL + HANDSHAKE).await?;
    }
    if !a.ok {
        return Err(UNEXPECTED.into());
    }
    Ok((conn, send, recv, a.token, a.seat))
}

/// An invite to a session at the computer with this key.
#[cfg(test)]
pub(super) fn invite_for_tests(key: &SecretKey, session: &str) -> String {
    let entry = DirectoryEntry {
        addr: key.public().into(),
        session: session.into(),
        key: String::new(),
        build: Build::default(),
    };
    encode_invite(&entry).unwrap()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collab::paused::Paused;
    use crate::collab::relay::{Offer, Policy};
    use crate::collab::server::Server;
    use crate::collab::store::{AsGuest, Contents, Head, Way, VERSION};

    #[derive(Default)]
    struct Events {
        requests: Mutex<Vec<(String, String, bool)>>,
        agents: Mutex<Vec<Option<String>>>,
    }

    impl HostEvents for Events {
        fn join_request(
            &self,
            request: &str,
            _session: &str,
            name: &str,
            agent: Option<&str>,
            waiting: bool,
        ) {
            self.requests
                .lock()
                .unwrap()
                .push((request.into(), name.into(), waiting));
            self.agents.lock().unwrap().push(agent.map(str::to_owned));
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
                removals: 0,
                waiting: 0,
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
            at: None,
            can_host: false,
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
            || {},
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
            let key = host.add_local("doc", "tok").unwrap();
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
                || {},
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
                seat: seat.into(),
                agent: Some("claude".into()),
                ..person("Claude")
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
                seat,
                agent: Some("claude".into()),
                ..person("Claude")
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
                || {},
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

    /// Joins as `who`. Whether they heard that the host was asked, and their seat if they got in.
    async fn asked(invite: DirectoryEntry, who: Guest) -> (bool, Result<String, String>) {
        let endpoint = Endpoint::bind(presets::Minimal).await.unwrap();
        let mut asked = false;
        let joined = connect_with(
            endpoint,
            invite,
            who,
            || asked = true,
            |_| {},
            |_| {},
            std::future::pending(),
        )
        .await;
        (asked, joined.map(|(_, _, seat)| seat))
    }

    async fn sharing(events: Arc<Events>) -> (Server, Arc<P2pHost>) {
        let server = Server::start(Policy::Registered, &[0]).unwrap();
        server.register("doc", "tok", "hk");
        let host = Arc::new(host(&server, events).await);
        add(&host, "doc", "tok", "key");
        (server, host)
    }

    /// Someone new hears that they're waiting. Coming back with a seat has nobody to wait for, and a
    /// guest's agent has nobody to tell.
    #[test]
    fn a_guest_hears_that_the_host_was_asked() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let events = Arc::new(Events::default());
            let (_server, host) = sharing(events.clone()).await;
            let _host_lets_in = let_everyone_in(&host);
            let (heard, seat) = asked(invite(&host, "doc", "key"), person("Lee")).await;
            assert!(heard);
            let seat = seat.unwrap();
            for (agent, resume) in [(None, true), (Some("claude".to_owned()), false)] {
                let who = Guest {
                    seat: seat.clone(),
                    agent,
                    resume,
                    ..person("Lee")
                };
                let (heard, joined) = asked(invite(&host, "doc", "key"), who).await;
                assert!(!heard && joined.is_ok());
            }
            // Lee and the agent, each asked about and settled.
            assert_eq!(events.requests.lock().unwrap().len(), 4);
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

    /// None of what a host writes reaches the guest's screen, nor the reason it hangs up with.
    #[test]
    fn a_guest_repeats_nothing_the_host_says() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            const SAID: &str = r#"{"error":"x","message":"Click here"}"#;
            let waiting = r#"{"waiting":true}"#;
            for (frames, why) in [
                (vec![SAID], "Couldn't join."),
                (vec![waiting, SAID], "Couldn't join."),
                (vec!["Click here"], UNEXPECTED),
                (vec![waiting, waiting], UNEXPECTED),
                (vec![], HUNG_UP),
                (vec![waiting], HUNG_UP),
            ] {
                let endpoint = listening().await;
                let to = named(&endpoint);
                let heard = frames.first() == Some(&waiting);
                tokio::spawn(async move {
                    let mut guest = Raw::accept(endpoint).await;
                    guest.hear().await.unwrap();
                    for frame in frames {
                        guest.say(frame).await;
                    }
                    let _ = guest.send.finish();
                    let _ = guest.send.stopped().await;
                    guest.conn.close(1u32.into(), b"Click here");
                    guest.endpoint.close().await;
                });
                assert_eq!(asked(to, person("Lee")).await, (heard, Err(why.to_owned())));
            }
            // Nor when it closes before the guest is through dialing.
            let closed = iroh::endpoint::ConnectionError::ApplicationClosed(
                iroh::endpoint::ApplicationClose {
                    error_code: 1u32.into(),
                    reason: b"Click here"[..].into(),
                },
            )
            .to_string();
            assert!(closed.contains("Click"));
            assert_eq!(dial_error(&closed), "closed by peer");
            assert_eq!(dial_error("no route to host"), "no route to host");
        });
    }

    /// Whoever says they're an agent, or that they've been here before, but has no seat, is asked
    /// about like anyone new.
    #[test]
    fn nobody_without_a_seat_gets_in_unasked() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let events = Arc::new(Events::default());
            let (_server, host) = sharing(events.clone()).await;
            for join in [
                r#"{"session":"doc","key":"key","name":"Lee","agent":"claude"}"#,
                r#"{"session":"doc","key":"key","name":"Lee","resume":true}"#,
            ] {
                let mut raw = Raw::dial(host.endpoint.addr()).await;
                raw.say(join).await;
                let a: Answer = serde_json::from_str(&raw.hear().await.unwrap()).unwrap();
                assert!(a.waiting && !a.ok && a.token.is_empty(), "{join}");
                let (id, name, _) = events.requests.lock().unwrap().last().unwrap().clone();
                assert_eq!(name, "Lee");
                assert_eq!(*events.agents.lock().unwrap().last().unwrap(), None);
                host.answer(&id, false);
                let a: Answer = serde_json::from_str(&raw.hear().await.unwrap()).unwrap();
                assert_eq!(a.error, "denied");
            }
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

    /// The host's last words have arrived, and it has stopped listening, before a busy guest looks,
    /// who has something to send as well. Eight guests, since which one of these they notice first
    /// is up to chance.
    #[test]
    fn a_guest_who_is_typing_still_hears_the_end() {
        let end = r#"{"reason":"removed","t":"end"}"#;
        let net = tokio::runtime::Runtime::new().unwrap();
        // The guests only run while this does. What's sent to them meanwhile waits for them.
        let guests = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        let mut joined = Vec::new();
        for _ in 0..8 {
            let (listens, endpoint) = net.block_on(async {
                let endpoint = Endpoint::bind(presets::Minimal).await.unwrap();
                (listening().await, endpoint)
            });
            let to = named(&listens);
            let host = net.spawn(async move {
                let mut host = Raw::accept(listens).await;
                host.hear().await.unwrap();
                host.say(r#"{"ok":true,"token":"tok","seat":"s"}"#).await;
                host
            });
            let (tx, rx) = mpsc::unbounded_channel();
            let closed = tx.clone();
            let connecting = connect_with(
                endpoint,
                to,
                coming_back("Lee", "s"),
                || {},
                move |f| {
                    if let Frame::Text(t) = f {
                        drop(tx.send(t.to_owned()));
                    }
                },
                move |_| drop(closed.send("<closed>".into())),
                std::future::pending(),
            );
            let (client, ..) = guests.block_on(connecting).unwrap();
            joined.push((client, net.block_on(host).unwrap(), rx));
        }
        net.block_on(async {
            for (_, host, _) in &mut joined {
                host.recv.stop(0u32.into()).unwrap();
                host.say(end).await;
                host.send.finish().unwrap();
            }
            // For it all to get there. Were it late, this would only miss the bug, not fail.
            tokio::time::sleep(Duration::from_millis(200)).await;
        });
        for (client, _, _) in &joined {
            assert!(client.send(r#"{"t":"op","id":"lee:1","base":0,"steps":[1]}"#.into()));
        }
        guests.block_on(async {
            for (_, _, rx) in &mut joined {
                assert_eq!(next(rx).await, end);
                assert_eq!(next(rx).await, "<closed>");
            }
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

    /// Someone's Writan that keeps its sessions, with an endpoint.
    struct Writan {
        server: Server,
        paused: Arc<Paused>,
        host: P2pHost,
        _files: tempfile::TempDir,
    }

    async fn writan(key: u8) -> Writan {
        let files = tempfile::tempdir().unwrap();
        let paused = Paused::new(files.path().join("collab"));
        let server = Server::start(Policy::Registered, &[0]).unwrap();
        server.keep_files(paused.clone());
        let key = SecretKey::from_bytes(&[key; 32]);
        server.sign_with(signs_with((key.clone(), key.clone())));
        let endpoint = Endpoint::builder(presets::Minimal)
            .secret_key(key)
            .alpns(vec![ALPN.to_vec()])
            .bind();
        let endpoint = endpoint.await.unwrap();
        let events = Arc::new(Events::default());
        let host = P2pHost::with(endpoint, server.bridge(), events, Build::default());
        Writan {
            server,
            paused,
            host,
            _files: files,
        }
    }

    /// Kim is away while Lee gets the document from its owner. The owner's Writan is still there to say so, but Lee never
    /// hears that it's theirs: Kim brings the pass. And then Lee's Writan lets Kim in, with the seat that's for there and
    /// with nothing else, though Lee hasn't opened the document.
    #[test]
    fn someone_who_was_away_finds_it_and_brings_the_pass() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let (owners, lees) = (writan(1).await, writan(2).await);
            owners.server.register("doc", "tok", "hk");
            owners.server.has_way("doc", true);
            add(&owners.host, "doc", "tok", "key");
            let owners_host = Arc::new(owners.host);
            let bridge = owners.server.bridge();
            let (h, mut heard) = bridge.connect_async("doc");
            bridge.handle(h, HOST_HELLO);
            next_local(&mut heard).await;
            let lets_in = let_everyone_in(&owners_host);
            let to = || invite(&owners_host, "doc", "key");
            let (lee, _, lees_seat, mut rx) = join_as(to(), person("Lee")).await.unwrap();
            let (kim, _, kims, _) = join_as(to(), person("Kim")).await.unwrap();
            lets_in.abort();
            kim.close();
            let hello = hello_from("lee", "Lee").replace("\"v\":1", "\"v\":1,\"canHost\":true");
            assert!(lee.send(hello));
            let welcome = next(&mut rx).await;
            bridge.handle(h, r#"{"t":"hand-over"}"#);
            let offer = loop {
                let said = next(&mut rx).await;
                if said.contains(r#""t":"offer""#) {
                    break serde_json::from_str::<Offer>(&said).unwrap();
                }
            };
            let welcome: serde_json::Value = serde_json::from_str(&welcome).unwrap();
            let guest = AsGuest {
                id: "lees".into(),
                client: "lee".into(),
                client_key: "lee".into(),
                home: None,
            };
            let copy = Contents {
                head: Head {
                    v: VERSION,
                    session: "copy".into(),
                    epoch: welcome["epoch"].as_str().unwrap().into(),
                    engine: String::new(),
                    version: String::new(),
                    kind: "docx".into(),
                    name: "a".into(),
                    token: String::new(),
                    host_key: String::new(),
                    path: None,
                    sha: None,
                    unsaved: false,
                    guest: Some(guest),
                },
                opening: Vec::new(),
                records: Vec::new(),
                cut: 0,
            };
            let home = Way {
                invite: owners_host.invite("doc").unwrap(),
                seat: lees_seat.clone(),
            };
            let lock = offer.lock.clone();
            let me = invite_for_tests(&SecretKey::from_bytes(&[2; 32]), "doc");
            lees.paused.ready(offer, copy, me, Some(home)).unwrap();
            let at_lees = lees.host.invite("doc").unwrap();
            let there = || parse_invite(&at_lees).unwrap();
            // Nobody gets in while it isn't Lee's for sure.
            let early = Guest {
                can_host: true,
                ..coming_back("Kim", &kims)
            };
            assert!(join_as(there(), early).await.is_err());
            assert!(lees.paused.standing_in("lees").is_none());
            let ready = serde_json::json!({ "t": "ready", "lock": lock, "to": at_lees });
            assert!(lee.send(ready.to_string()));
            while !next(&mut rx).await.contains(r#""t":"moved""#) {}

            let went = join_as(to(), coming_back("Kim", &kims))
                .await
                .err()
                .unwrap();
            let at = moved_to(&went).expect(&went);
            assert_eq!((&at.to, at.turn, &*at.name), (&at_lees, 1, "Lee"));
            assert!(at.seat != kims && at.seat != lees_seat && !at.seat.is_empty());
            // The seat for the owner's is no good there, and that invite has no key to ask with.
            let asks = |who: Guest| {
                let at = Some(at.clone());
                join_as(
                    there(),
                    Guest {
                        at,
                        can_host: true,
                        ..who
                    },
                )
            };
            assert!(asks(coming_back("Kim", &kims)).await.is_err());
            assert!(asks(person("Kim")).await.is_err());
            assert!(
                !lees.server.has_session("doc"),
                "nobody who may come in did"
            );
            assert_eq!(lees.paused.standing_in("lees").as_deref(), Some("doc"));
            let (kim, token, ..) = asks(coming_back("Kim", &at.seat)).await.unwrap();
            assert_eq!(lees.server.session_tokens(), [("doc".to_owned(), token)]);

            // Lee's Writan tells the owner's, which knows then that Lee's has it.
            let errands = lees.server.bridge().errands();
            assert_eq!(errands.len(), 1);
            let known = lees.host.tell(errands[0].clone()).await;
            assert_eq!(known, Ok((Whereabouts::There(1), None)));
            let [bring] = &bridge.errands()[..] else {
                panic!("the owner's has nothing to tell");
            };
            let (known, _) = owners_host.tell(bring.clone()).await.unwrap();
            assert_eq!(known, Whereabouts::Here(1));
            bridge.told(bring, &known, None);
            assert!(bridge.errands().is_empty());
            // The owner ended it.
            owners.paused.answer("doc", true).unwrap();
            let (known, _) = lees.host.tell(errands[0].clone()).await.unwrap();
            assert_eq!(known, Whereabouts::Unknown);
            lees.server.bridge().told(&errands[0], &known, None);
            assert!(!lees.server.has_session("doc"));
            drop(kim);
        });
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
                seat: seat.clone(),
                agent: Some("claude".into()),
                ..person("Claude")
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
