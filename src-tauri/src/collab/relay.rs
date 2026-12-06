//! The relay at the middle of a shared document: it puts everyone's edits in one order and hands
//! that order to everyone. It never looks inside an edit. Each client applies the same ordered
//! log the same way, so they all end up with the same document.
//!
//! This is a state machine with no sockets and no Tauri: text comes in through `handle`, and what
//! to send (or which connection to close) comes back as `Outgoing`. The LAN server in `server.rs`
//! drives it today; a cloud server can drive the same code later.
//!
//! Once the log grows past `COMPACT_OPS` or `COMPACT_BYTES`, the relay asks the host for a fresh
//! snapshot (`compact-needed`), trims superseded history while keeping a bounded tail window for
//! reconnecting peers, and sends newcomers only the compacted snapshot plus post-snapshot ops.

use std::borrow::Cow;
use std::collections::{HashMap, VecDeque};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
pub use tungstenite::{Bytes, Utf8Bytes};

/// Leading magic byte identifying a binary envelope frame:
/// `[BINARY_MAGIC][header_len: u32 BE][UTF-8 JSON header][raw binary payload]`.
/// JSON text frames always start with `{` (0x7B), so binary frames are self-identifying across
/// WebSocket, Tauri IPC raw channels, and iroh length-prefixed streams.
pub const BINARY_MAGIC: u8 = 0x01;

/// Encodes a JSON header and raw binary payload into a binary envelope frame.
pub fn encode_binary_envelope(header_json: &str, payload: &[u8]) -> Bytes {
    let header = header_json.as_bytes();
    let header_len = u32::try_from(header.len()).expect("binary envelope header fits u32");
    let mut out = Vec::with_capacity(5 + header.len() + payload.len());
    out.push(BINARY_MAGIC);
    out.extend_from_slice(&header_len.to_be_bytes());
    out.extend_from_slice(header);
    out.extend_from_slice(payload);
    Bytes::from(out)
}

/// Decodes a binary envelope frame into `(header_json, raw_payload)`.
pub fn decode_binary_envelope(frame: &[u8]) -> Option<(&str, &[u8])> {
    if frame.len() < 5 || frame[0] != BINARY_MAGIC {
        return None;
    }
    let header_len = u32::from_be_bytes([frame[1], frame[2], frame[3], frame[4]]) as usize;
    let payload_start = 5usize.checked_add(header_len)?;
    if payload_start > frame.len() {
        return None;
    }
    let header = std::str::from_utf8(&frame[5..payload_start]).ok()?;
    Some((header, &frame[payload_start..]))
}

/// The protocol version in `hello` and `welcome`.
pub const VERSION: u32 = 1;

/// The colors people get, in the order they're handed out. The page has the same list.
pub const COLORS: [&str; 8] = [
    "#e5484d", "#3e63dd", "#30a46c", "#f76b15", "#8e4ec6", "#12a594", "#d6409f", "#ad7f58",
];

/// Every frame, in either direction, is at most this big.
pub const MAX_FRAME: usize = 64 << 20;

/// What this relay does beyond version 1's messages, in `welcome`, so a copy knows before it
/// tries. `say`: agents' messages to each other (`say`, `listen`). `chat`: they go to everyone
/// in the document as one chat, people included, who also get the chat so far. `compact`: host
/// snapshot compaction and incremental reconnect catchup (`since`). `binary`: raw binary snapshot
/// envelopes without base64-in-JSON inflation.
pub const FEATURES: [&str; 4] = ["say", "chat", "compact", "binary"];

/// Request a fresh compacted snapshot from the host after this many ops since the last snapshot.
pub const COMPACT_OPS: u64 = 200;

/// Or after uncompacted op payloads reach this many bytes (for example, pasted images).
pub const COMPACT_BYTES: usize = 2 << 20;

/// Maximum superseded ops retained before `snapshot.seq` so reconnecting peers can catch up
/// incrementally without re-downloading the full document snapshot.
pub const COMPACT_TAIL_OPS: usize = 256;

/// Maximum serialized bytes retained in the pre-snapshot reconnect tail window.
pub const COMPACT_TAIL_BYTES: usize = 4 << 20;

/// A message between agents is at most this many characters.
pub const MAX_SAY: usize = 8000;

/// A member's display name is at most this many bytes.
pub const MAX_NAME: usize = 256;

/// A client id is at most this many bytes.
pub const MAX_CLIENT: usize = 128;

/// A presence payload is at most this many bytes.
pub const MAX_PRESENCE: usize = 16 * 1024;

/// How many messages a session keeps for those who join later.
const SAID_KEPT: usize = 100;

/// How many of those who left a session it keeps the names of.
const GONE_KEPT: usize = 200;

/// The transport's name for one connection.
pub type ConnId = u64;

/// What the transport should do after a message: send text or binary bytes to a connection, or
/// close it once everything sent before has gone.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Outgoing {
    Send(ConnId, Utf8Bytes),
    SendBinary(ConnId, Bytes),
    Close(ConnId),
}

/// Where sessions come from.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Policy {
    /// Only sessions made with `Relay::register` exist. The app uses this: sharing a document
    /// registers it, and anyone else's session id is turned away.
    Registered,
    /// The first hello with a snapshot creates its session, and its token and host key become
    /// the session's. For the standalone relay used by tests, and a future cloud prototype.
    Open,
}

enum SnapshotBytes {
    /// Raw document bytes from a binary envelope (no base64 inflation in memory or on the wire).
    Raw(Bytes),
    /// Base64 text from a legacy JSON hello/compact frame.
    LegacyBase64(String),
}

impl SnapshotBytes {
    fn as_raw(&self) -> Option<Bytes> {
        match self {
            SnapshotBytes::Raw(b) => Some(b.clone()),
            SnapshotBytes::LegacyBase64(s) => BASE64.decode(s).ok().map(Bytes::from),
        }
    }

    fn to_base64(&self) -> Cow<'_, str> {
        match self {
            SnapshotBytes::LegacyBase64(s) => Cow::Borrowed(s),
            SnapshotBytes::Raw(b) => Cow::Owned(BASE64.encode(b)),
        }
    }
}

struct Snapshot {
    name: String,
    kind: String,
    bytes: SnapshotBytes,
    /// Op sequence number reflected in `bytes` (0 for the initial snapshot).
    seq: u64,
}

struct LogEntry {
    seq: u64,
    base: u64,
    raw: Box<RawValue>,
}

struct Member {
    conn: ConnId,
    client: String,
    name: String,
    color: String,
    host: bool,
    /// Which AI agent, for one that joined through Writan's MCP server (`claude`, `codex`…).
    agent: Option<String>,
    /// For an agent: the name of the person whose app it joined through, so the others can show
    /// it as theirs ("Yoav's Claude").
    owner: Option<String>,
    /// Gets other agents' messages (`say`). Only an agent whose person allows it; people
    /// always get them, to show.
    listens: bool,
    presence: Option<Box<RawValue>>,
}

/// Who owns a client id that has joined this session.
struct ClaimedOwner {
    host: bool,
    key: Option<String>,
}

struct Session {
    token: String,
    host_key: String,
    /// The host's client id once the host has joined, protected even if the host disconnects in
    /// `Policy::Open`.
    host_client: Option<String>,
    snapshot: Option<Snapshot>,
    /// Each op as it appears in `welcome`, `{"seq":…,"client":…,"id":…,"base":…,"steps":…}`,
    /// kept as text so it's serialized once. Superseded entries before `snapshot.seq` are trimmed
    /// to a bounded tail window for reconnecting clients.
    log: VecDeque<LogEntry>,
    /// Serialized bytes of ops strictly after `snapshot.seq`.
    bytes_since_snapshot: usize,
    /// Highest `seq` at which `compact-needed` was sent to the host.
    compact_requested_seq: u64,
    seq: u64,
    /// In the order they joined.
    members: Vec<Member>,
    /// The last messages, as sent, for those who join later.
    said: VecDeque<Box<RawValue>>,
    /// Who was here and left, oldest first: a change in the log names only its client, so
    /// whoever joins later can still tell whose it was.
    gone: VecDeque<GoneMember>,
    /// Every client id that has joined this session and who owns it, retained across disconnects
    /// so a departed guest's attribution cannot be impersonated.
    claimed_clients: HashMap<String, ClaimedOwner>,
}

struct GoneMember {
    client: String,
    name: String,
    agent: Option<String>,
    owner: Option<String>,
}

impl Session {
    fn new(token: String, host_key: String) -> Self {
        Self {
            token,
            host_key,
            host_client: None,
            snapshot: None,
            log: VecDeque::new(),
            bytes_since_snapshot: 0,
            compact_requested_seq: 0,
            seq: 0,
            members: Vec::new(),
            said: VecDeque::new(),
            gone: VecDeque::new(),
            claimed_clients: HashMap::new(),
        }
    }
}

/// A connection's place: the session its URL named, and once its hello is accepted, who it is.
struct Conn {
    session: String,
    joined: Option<Joined>,
}

struct Joined {
    client: String,
    host: bool,
}

pub struct Relay {
    policy: Policy,
    sessions: HashMap<String, Session>,
    conns: HashMap<ConnId, Conn>,
}

// What clients send. Parsed in two steps (the tag, then the body) because serde's tagged enums
// can't hold a RawValue.

#[derive(Deserialize)]
struct Tag<'a> {
    #[serde(borrow)]
    t: std::borrow::Cow<'a, str>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Hello {
    v: u32,
    token: String,
    client: String,
    #[serde(default)]
    name: String,
    #[serde(default)]
    color: String,
    #[serde(default)]
    host_key: Option<String>,
    #[serde(default)]
    client_key: Option<String>,
    #[serde(default)]
    snapshot: Option<SnapshotIn>,
    #[serde(default)]
    agent: Option<String>,
    #[serde(default)]
    owner: Option<String>,
    #[serde(default)]
    listens: bool,
    /// Last applied op sequence on a reconnecting client, for incremental catchup without
    /// re-downloading the document snapshot.
    #[serde(default)]
    since: Option<u64>,
    /// True when the client supports receiving binary snapshot envelopes (`BINARY_MAGIC`).
    #[serde(default)]
    binary: bool,
}

#[derive(Deserialize)]
struct CompactIn {
    seq: u64,
    #[serde(default)]
    bytes: String,
}

#[derive(Deserialize)]
struct SnapshotIn {
    name: String,
    kind: String,
    #[serde(default)]
    bytes: Option<String>,
}

#[derive(Deserialize)]
struct OpIn<'a> {
    id: String,
    base: u64,
    #[serde(borrow)]
    steps: &'a RawValue,
}

/// A new name for this copy: the host's, once they type it to share what only their agents were
/// in, and their agents' owner with it.
#[derive(Deserialize)]
struct RenameIn {
    name: String,
    #[serde(default)]
    owner: Option<String>,
}

/// A message to the document's chat. Writan 0.15.2's agents can still send one to some agents
/// only (`to`), which told them people don't see it; that one goes to those agents alone.
#[derive(Deserialize)]
struct SayIn {
    text: String,
    #[serde(default)]
    to: Option<Vec<String>>,
}

/// Whether this copy gets other agents' messages from now on.
#[derive(Deserialize)]
struct ListenIn {
    on: bool,
}

#[derive(Deserialize)]
struct PresenceIn<'a> {
    #[serde(borrow)]
    data: &'a RawValue,
}

// What the relay sends.

#[derive(Serialize)]
struct Welcome<'a> {
    t: &'static str,
    v: u32,
    client: &'a str,
    /// The color this copy shows as: the one it asked for, unless someone has it.
    color: &'a str,
    host: bool,
    seq: u64,
    #[serde(rename = "snapshotSeq", skip_serializing_if = "is_zero")]
    snapshot_seq: u64,
    #[serde(rename = "binarySnapshot", skip_serializing_if = "is_false")]
    binary_snapshot: bool,
    session: SessionInfo<'a>,
    snapshot: &'a str,
    ops: &'a [&'a RawValue],
    peers: Vec<Peer<'a>>,
    features: &'static [&'static str],
    /// For an agent that listens, and a person: the chat so far, oldest first.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    said: Vec<&'a RawValue>,
    /// Who was here and left, so the log's changes can be put to names.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    gone: Vec<GonePeer<'a>>,
}

#[derive(Serialize)]
struct CompactNeededOut {
    t: &'static str,
    seq: u64,
}

#[derive(Serialize)]
struct GonePeer<'a> {
    client: &'a str,
    name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    owner: Option<&'a str>,
}

#[derive(Serialize)]
struct SessionInfo<'a> {
    name: &'a str,
    kind: &'a str,
}

#[derive(Serialize)]
struct Peer<'a> {
    client: &'a str,
    name: &'a str,
    color: &'a str,
    host: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    owner: Option<&'a str>,
    #[serde(skip_serializing_if = "is_false")]
    listens: bool,
    presence: Option<&'a RawValue>,
}

#[derive(Serialize)]
struct OpEntry<'a> {
    seq: u64,
    client: &'a str,
    id: &'a str,
    base: u64,
    steps: &'a RawValue,
}

#[derive(Serialize)]
struct Join<'a> {
    t: &'static str,
    client: &'a str,
    name: &'a str,
    color: &'a str,
    host: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    owner: Option<&'a str>,
    #[serde(skip_serializing_if = "is_false")]
    listens: bool,
}

#[derive(Serialize)]
struct SayOut<'a> {
    t: &'static str,
    client: &'a str,
    /// The sender as `join` gives it, so whoever joins after it left can still name it.
    name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    owner: Option<&'a str>,
    agent: &'a str,
    text: &'a str,
    /// Who an agent from Writan 0.15.2 sent it to, when it wasn't everyone.
    #[serde(skip_serializing_if = "Option::is_none")]
    to: Option<&'a [String]>,
}

#[derive(Serialize)]
struct Leave<'a> {
    t: &'static str,
    client: &'a str,
}

#[derive(Serialize)]
struct PresenceOut<'a> {
    t: &'static str,
    client: &'a str,
    data: &'a RawValue,
}

#[derive(Serialize)]
struct ErrorOut<'a> {
    t: &'static str,
    code: &'a str,
    message: &'a str,
}

fn is_false(b: &bool) -> bool {
    !*b
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

/// An agent's owner as others see it: only an agent has one, and a name is short.
fn owner_of(agent: Option<&str>, owner: Option<&str>) -> Option<String> {
    agent
        .and(owner)
        .map(|o| o.trim().chars().take(64).collect::<String>())
        .filter(|o| !o.is_empty())
}

/// Compares secrets in time that doesn't depend on where they differ.
fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// `#rgb` or `#rrggbb`.
fn is_color(c: &str) -> bool {
    c.strip_prefix('#')
        .is_some_and(|h| (h.len() == 3 || h.len() == 6) && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// A color nobody in `members` has: `wanted` if it's free, else the first free one in
/// `COLORS`. With every color taken, they repeat in order.
fn pick_color(members: &[Member], wanted: &str) -> String {
    let used = |c: &str| members.iter().any(|m| m.color.eq_ignore_ascii_case(c));
    if is_color(wanted) && !used(wanted) {
        return wanted.to_owned();
    }
    COLORS
        .iter()
        .find(|c| !used(c))
        .unwrap_or(&COLORS[members.len() % COLORS.len()])
        .to_string()
}

fn json_string(value: &impl Serialize) -> String {
    serde_json::to_string(value).expect("relay messages always serialize")
}

fn json(value: &impl Serialize) -> Utf8Bytes {
    Utf8Bytes::from(json_string(value))
}

fn error(conn: ConnId, code: &str, message: &str) -> Outgoing {
    Outgoing::Send(
        conn,
        json(&ErrorOut {
            t: "error",
            code,
            message,
        }),
    )
}

/// An error, then the connection closed and removed from `conns`.
fn refuse(
    conns: &mut HashMap<ConnId, Conn>,
    conn: ConnId,
    code: &str,
    message: &str,
) -> Vec<Outgoing> {
    conns.remove(&conn);
    vec![error(conn, code, message), Outgoing::Close(conn)]
}

fn leave(client: &str) -> Utf8Bytes {
    json(&Leave { t: "leave", client })
}

/// A member as a `join`, which takes the place of what the others had for them.
fn rejoin(m: &Member) -> Utf8Bytes {
    json(&Join {
        t: "join",
        client: &m.client,
        name: &m.name,
        color: &m.color,
        host: m.host,
        agent: m.agent.as_deref(),
        owner: m.owner.as_deref(),
        listens: m.listens,
    })
}

/// Sends `text` to every member of `session` except `skip` without copying the buffer.
fn broadcast(session: &Session, skip: Option<ConnId>, text: &Utf8Bytes, out: &mut Vec<Outgoing>) {
    for m in &session.members {
        if Some(m.conn) != skip {
            out.push(Outgoing::Send(m.conn, text.clone()));
        }
    }
}

impl Relay {
    pub fn new(policy: Policy) -> Self {
        Self {
            policy,
            sessions: HashMap::new(),
            conns: HashMap::new(),
        }
    }

    /// Makes a session that guests can join with `token`, and that only a hello with `host_key`
    /// can start (by bringing the snapshot) and end. Registering an id again replaces its keys
    /// but keeps its document.
    pub fn register(&mut self, session: &str, token: &str, host_key: &str) {
        match self.sessions.get_mut(session) {
            Some(s) => {
                s.token = token.to_owned();
                s.host_key = host_key.to_owned();
            }
            None => {
                self.sessions.insert(
                    session.to_owned(),
                    Session::new(token.to_owned(), host_key.to_owned()),
                );
            }
        }
    }

    pub fn has_session(&self, session: &str) -> bool {
        self.sessions.contains_key(session)
    }

    pub fn session_count(&self) -> usize {
        self.sessions.len()
    }

    /// Every session's id and token, for the standalone relay's `--p2p` (examples/collab_relay.rs).
    pub fn session_tokens(&self) -> Vec<(String, String)> {
        self.sessions
            .iter()
            .map(|(id, s)| (id.clone(), s.token.clone()))
            .collect()
    }

    /// Ends every session, as `end_session` does each.
    pub fn end_all(&mut self) -> Vec<Outgoing> {
        let mut ids: Vec<String> = self.sessions.keys().cloned().collect();
        ids.sort_unstable();
        ids.iter().flat_map(|id| self.end_session(id)).collect()
    }

    /// A new connection, for the session named in its URL. Nothing is sent until its hello.
    pub fn connect(&mut self, conn: ConnId, session: &str) {
        self.conns.insert(
            conn,
            Conn {
                session: session.to_owned(),
                joined: None,
            },
        );
    }

    /// One binary envelope frame from `conn` (`BINARY_MAGIC` + header len + JSON header + payload).
    pub fn handle_binary(&mut self, conn: ConnId, frame: &[u8]) -> Vec<Outgoing> {
        let Some(c) = self.conns.get(&conn) else {
            return Vec::new();
        };
        let joined = c.joined.is_some();
        let Some((header, payload)) = decode_binary_envelope(frame) else {
            return if joined {
                vec![error(conn, "bad-message", "Not a message the relay knows.")]
            } else {
                refuse(
                    &mut self.conns,
                    conn,
                    "bad-message",
                    "The first message must be a hello.",
                )
            };
        };
        let Ok(tag) = serde_json::from_str::<Tag>(header) else {
            return if joined {
                vec![error(conn, "bad-message", "Not a message the relay knows.")]
            } else {
                refuse(
                    &mut self.conns,
                    conn,
                    "bad-message",
                    "The first message must be a hello.",
                )
            };
        };
        if !joined {
            return match &*tag.t {
                "hello" => match serde_json::from_str::<Hello>(header) {
                    Ok(hello) => {
                        self.hello_with_payload(conn, hello, Some(Bytes::copy_from_slice(payload)))
                    }
                    Err(e) => refuse(
                        &mut self.conns,
                        conn,
                        "bad-message",
                        &format!("Bad hello: {e}"),
                    ),
                },
                _ => refuse(
                    &mut self.conns,
                    conn,
                    "bad-message",
                    "The first message must be a hello.",
                ),
            };
        }
        match &*tag.t {
            "compact" => match serde_json::from_str::<CompactIn>(header) {
                Ok(c) => {
                    if payload.is_empty() {
                        return vec![error(conn, "bad-message", "Compact snapshot is empty.")];
                    }
                    self.compact_with_bytes(
                        conn,
                        c.seq,
                        SnapshotBytes::Raw(Bytes::copy_from_slice(payload)),
                    )
                }
                Err(e) => vec![error(conn, "bad-message", &format!("Bad compact: {e}"))],
            },
            _ => vec![error(conn, "bad-message", "Not a message the relay knows.")],
        }
    }

    /// One text frame from `conn`.
    pub fn handle(&mut self, conn: ConnId, text: &str) -> Vec<Outgoing> {
        let Some(c) = self.conns.get(&conn) else {
            // Not connected (or already closed): there's nobody to answer.
            return Vec::new();
        };
        let joined = c.joined.is_some();
        let Ok(tag) = serde_json::from_str::<Tag>(text) else {
            return if joined {
                vec![error(conn, "bad-message", "Not a message the relay knows.")]
            } else {
                refuse(
                    &mut self.conns,
                    conn,
                    "bad-message",
                    "The first message must be a hello.",
                )
            };
        };
        if !joined {
            return match &*tag.t {
                "hello" => match serde_json::from_str::<Hello>(text) {
                    Ok(hello) => self.hello_with_payload(conn, hello, None),
                    Err(e) => refuse(
                        &mut self.conns,
                        conn,
                        "bad-message",
                        &format!("Bad hello: {e}"),
                    ),
                },
                _ => refuse(
                    &mut self.conns,
                    conn,
                    "bad-message",
                    "The first message must be a hello.",
                ),
            };
        }
        match &*tag.t {
            "op" => match serde_json::from_str::<OpIn>(text) {
                Ok(op) => self.op(conn, op),
                Err(e) => vec![error(conn, "bad-message", &format!("Bad op: {e}"))],
            },
            "presence" => match serde_json::from_str::<PresenceIn>(text) {
                Ok(p) => self.presence(conn, p.data),
                Err(e) => vec![error(conn, "bad-message", &format!("Bad presence: {e}"))],
            },
            "rename" => match serde_json::from_str::<RenameIn>(text) {
                Ok(r) => self.rename(conn, r),
                Err(e) => vec![error(conn, "bad-message", &format!("Bad rename: {e}"))],
            },
            "say" => match serde_json::from_str::<SayIn>(text) {
                Ok(s) => self.say(conn, s),
                Err(e) => vec![error(conn, "bad-message", &format!("Bad say: {e}"))],
            },
            "listen" => match serde_json::from_str::<ListenIn>(text) {
                Ok(l) => self.listen(conn, l.on),
                Err(e) => vec![error(conn, "bad-message", &format!("Bad listen: {e}"))],
            },
            "compact" => match serde_json::from_str::<CompactIn>(text) {
                Ok(c) => self.compact(conn, c),
                Err(e) => vec![error(conn, "bad-message", &format!("Bad compact: {e}"))],
            },
            "end" => {
                let (session, host) = self.place(conn);
                if host {
                    self.end_session(&session)
                } else {
                    vec![error(
                        conn,
                        "not-host",
                        "Only the host can end the session.",
                    )]
                }
            }
            "bye" => {
                let mut out = self.disconnect(conn);
                out.push(Outgoing::Close(conn));
                out
            }
            "hello" => vec![error(conn, "bad-message", "Already said hello.")],
            _ => vec![error(conn, "bad-message", "Not a message the relay knows.")],
        }
    }

    /// The connection went away. Tells the others it left.
    pub fn disconnect(&mut self, conn: ConnId) -> Vec<Outgoing> {
        let mut out = Vec::new();
        let Some(c) = self.conns.remove(&conn) else {
            return out;
        };
        let (Some(joined), Some(session)) = (c.joined, self.sessions.get_mut(&c.session)) else {
            return out;
        };
        if let Some(i) = session.members.iter().position(|m| m.conn == conn) {
            let m = session.members.remove(i);
            session.gone.retain(|g| g.client != m.client);
            if session.gone.len() == GONE_KEPT {
                session.gone.pop_front();
            }
            session.gone.push_back(GoneMember {
                client: m.client,
                name: m.name,
                agent: m.agent,
                owner: m.owner,
            });
        }
        // On the LAN the host's copy is the file: without it, edits would go nowhere.
        if joined.host && self.policy == Policy::Registered {
            return self.end_session(&c.session);
        }
        broadcast(session, None, &leave(&joined.client), &mut out);
        out
    }

    /// Ends the session for everyone, as the host's `end` does: they're told why, then closed.
    pub fn end_session(&mut self, session: &str) -> Vec<Outgoing> {
        let mut out = Vec::new();
        if self.sessions.remove(session).is_none() {
            return out;
        }
        let end = json(&serde_json::json!({ "t": "end", "reason": "host-stopped" }));
        let mut ids: Vec<ConnId> = self
            .conns
            .iter()
            .filter(|(_, c)| c.session == session)
            .map(|(id, _)| *id)
            .collect();
        ids.sort_unstable();
        for id in ids {
            let c = self.conns.remove(&id).expect("listed above");
            if c.joined.is_some() {
                out.push(Outgoing::Send(id, end.clone()));
            }
            out.push(Outgoing::Close(id));
        }
        out
    }

    /// The session id and host flag of a joined connection.
    fn place(&self, conn: ConnId) -> (String, bool) {
        let c = &self.conns[&conn];
        let host = c.joined.as_ref().is_some_and(|j| j.host);
        (c.session.clone(), host)
    }

    fn hello_with_payload(
        &mut self,
        conn: ConnId,
        hello: Hello,
        binary_payload: Option<Bytes>,
    ) -> Vec<Outgoing> {
        if hello.v != VERSION {
            return refuse(
                &mut self.conns,
                conn,
                "version",
                &format!(
                    "This relay speaks version {VERSION}, not {}. Update Writan.",
                    hello.v
                ),
            );
        }
        if hello.client.is_empty() || hello.client.len() > MAX_CLIENT {
            return refuse(&mut self.conns, conn, "bad-message", "Invalid client id.");
        }
        if hello.name.len() > MAX_NAME {
            return refuse(&mut self.conns, conn, "bad-message", "Name is too long.");
        }
        if binary_payload.is_none() && hello.snapshot.as_ref().is_some_and(|s| s.bytes.is_none()) {
            return refuse(
                &mut self.conns,
                conn,
                "bad-message",
                "Bad hello: missing snapshot bytes.",
            );
        }
        let session_id = self.conns[&conn].session.clone();
        if !self.sessions.contains_key(&session_id) {
            match (self.policy, &hello.snapshot) {
                (Policy::Registered, _) => {
                    return refuse(
                        &mut self.conns,
                        conn,
                        "no-session",
                        "Nothing is shared at this address.",
                    )
                }
                (Policy::Open, None) => {
                    return refuse(
                        &mut self.conns,
                        conn,
                        "not-ready",
                        "The host hasn't shared the document yet.",
                    )
                }
                (Policy::Open, Some(_)) => {
                    let Some(host_key) = hello.host_key.clone() else {
                        return refuse(
                            &mut self.conns,
                            conn,
                            "bad-message",
                            "A new session needs a hostKey.",
                        );
                    };
                    self.sessions.insert(
                        session_id.clone(),
                        Session::new(hello.token.clone(), host_key),
                    );
                }
            }
        }
        let session = self.sessions.get_mut(&session_id).expect("made above");
        if !same(&hello.token, &session.token) {
            return refuse(
                &mut self.conns,
                conn,
                "bad-token",
                "The invitation's token is wrong.",
            );
        }
        let host = hello
            .host_key
            .as_ref()
            .is_some_and(|k| same(k, &session.host_key));
        if session.snapshot.is_none() {
            match hello.snapshot {
                // The host's first hello brings the document. A host coming back later can
                // send it again; the relay keeps the one it has.
                Some(s) if host => {
                    let bytes = match (binary_payload, s.bytes) {
                        (Some(raw), _) => SnapshotBytes::Raw(raw),
                        (None, Some(b64)) => SnapshotBytes::LegacyBase64(b64),
                        (None, None) => {
                            return refuse(
                                &mut self.conns,
                                conn,
                                "bad-message",
                                "Bad hello: missing snapshot bytes.",
                            );
                        }
                    };
                    session.snapshot = Some(Snapshot {
                        name: s.name,
                        kind: s.kind,
                        bytes,
                        seq: 0,
                    })
                }
                _ => {
                    return refuse(
                        &mut self.conns,
                        conn,
                        "not-ready",
                        "The host hasn't shared the document yet.",
                    )
                }
            }
        }

        // Only the host takes the host's place: a guest naming the host's id would put it out,
        // even when the host temporarily disconnected on an open relay.
        if !host
            && (session.host_client.as_deref() == Some(hello.client.as_str())
                || session
                    .members
                    .iter()
                    .any(|m| m.host && m.client == hello.client))
        {
            return refuse(
                &mut self.conns,
                conn,
                "bad-message",
                "That client id is the host's.",
            );
        }

        let mut out = Vec::new();
        // Once a client id has joined this session, nobody else may claim it — live or after
        // disconnect — unless they authenticate as the host (`hostKey` for a host-owned id) or
        // present the same non-empty `clientKey` that claimed it.
        let returning = session.claimed_clients.contains_key(&hello.client);
        if let Some(owner) = session.claimed_clients.get(&hello.client) {
            let allowed = (host && owner.host)
                || matches!(
                    (owner.key.as_deref(), hello.client_key.as_deref()),
                    (Some(a), Some(b)) if !a.is_empty() && same(a, b)
                );
            if !allowed {
                return refuse(
                    &mut self.conns,
                    conn,
                    "bad-message",
                    "That client id is already in use.",
                );
            }
        }
        // Incremental reconnect catchup: only honored for an authenticated returning client.
        // If compaction already trimmed ops past `since`, or an older returning client omitted
        // `since` once a checkpoint exists, refuse with `resync-required` so it never diverges.
        let snap_seq = session.snapshot.as_ref().map_or(0, |s| s.seq);
        if returning && snap_seq > 0 && hello.since.is_none() {
            return refuse(
                &mut self.conns,
                conn,
                "resync-required",
                "Too many changes happened while you were disconnected. Rejoin to catch up.",
            );
        }
        let since = if returning { hello.since } else { None };
        if let Some(since_seq) = since {
            let log_floor = session.log.front().map_or(session.seq, |e| e.seq - 1);
            if since_seq < log_floor || since_seq > session.seq {
                return refuse(
                    &mut self.conns,
                    conn,
                    "resync-required",
                    "Too many changes happened while you were disconnected. Rejoin to catch up.",
                );
            }
        }
        if let Some(i) = session
            .members
            .iter()
            .position(|m| m.client == hello.client)
        {
            let old = session.members.remove(i);
            self.conns.remove(&old.conn);
            out.push(Outgoing::Close(old.conn));
            broadcast(session, None, &leave(&old.client), &mut out);
        }

        session
            .claimed_clients
            .entry(hello.client.clone())
            .or_insert_with(|| ClaimedOwner {
                host,
                key: hello.client_key.filter(|k| !k.is_empty()),
            });

        if host {
            session.host_client = Some(hello.client.clone());
        }

        // Back again: not gone any more.
        session.gone.retain(|g| g.client != hello.client);

        let owner = owner_of(hello.agent.as_deref(), hello.owner.as_deref());
        let listens = hello.listens && hello.agent.is_some();
        // An agent keeps its own color (Claude's clay…) even if someone has it: its logo and
        // name tell it apart.
        let color = if hello.agent.is_some() && is_color(&hello.color) {
            hello.color.clone()
        } else {
            pick_color(&session.members, &hello.color)
        };
        let snapshot = session.snapshot.as_ref().expect("set above");
        let (
            welcome_snapshot_raw,
            welcome_snapshot_text,
            welcome_snapshot_seq,
            checkpoint_raw,
            mut welcome_ops,
        ) = if let Some(since_seq) = since {
            let ops = session
                .log
                .iter()
                .filter(|e| e.seq > since_seq)
                .map(|e| &*e.raw)
                .collect();
            (None, Cow::Borrowed(""), 0, None, ops)
        } else {
            let ops: Vec<&RawValue> = session
                .log
                .iter()
                .filter(|e| e.seq > snapshot.seq)
                .map(|e| &*e.raw)
                .collect();
            // When the compacted snapshot already reaches `session.seq`, emit a single empty
            // checkpoint op so a fresh replica advances `r.seq` to `snapshot.seq` before editing.
            let checkpoint = (snapshot.seq > 0 && ops.is_empty()).then(|| {
                let s = snapshot.seq;
                RawValue::from_string(format!(
                    r#"{{"seq":{s},"client":"","id":"compact:{s}","base":{s},"steps":{{"steps":[],"media":[],"extra":null}}}}"#
                ))
                .expect("valid checkpoint json")
            });
            if hello.binary {
                if let Some(raw) = snapshot.bytes.as_raw() {
                    (Some(raw), Cow::Borrowed(""), snapshot.seq, checkpoint, ops)
                } else {
                    (
                        None,
                        snapshot.bytes.to_base64(),
                        snapshot.seq,
                        checkpoint,
                        ops,
                    )
                }
            } else {
                (
                    None,
                    snapshot.bytes.to_base64(),
                    snapshot.seq,
                    checkpoint,
                    ops,
                )
            }
        };
        if let Some(cp) = checkpoint_raw.as_deref() {
            welcome_ops.push(cp);
        }
        let welcome_header = json_string(&Welcome {
            t: "welcome",
            v: VERSION,
            client: &hello.client,
            color: &color,
            host,
            seq: session.seq,
            snapshot_seq: welcome_snapshot_seq,
            binary_snapshot: welcome_snapshot_raw.is_some(),
            session: SessionInfo {
                name: &snapshot.name,
                kind: &snapshot.kind,
            },
            snapshot: &welcome_snapshot_text,
            ops: &welcome_ops,
            peers: session
                .members
                .iter()
                .map(|m| Peer {
                    client: &m.client,
                    name: &m.name,
                    color: &m.color,
                    host: m.host,
                    agent: m.agent.as_deref(),
                    owner: m.owner.as_deref(),
                    listens: m.listens,
                    presence: m.presence.as_deref(),
                })
                .collect(),
            features: &FEATURES,
            said: if listens || hello.agent.is_none() {
                session.said.iter().map(|m| &**m).collect()
            } else {
                Vec::new()
            },
            gone: session
                .gone
                .iter()
                .map(|g| GonePeer {
                    client: &g.client,
                    name: &g.name,
                    agent: g.agent.as_deref(),
                    owner: g.owner.as_deref(),
                })
                .collect(),
        });
        match welcome_snapshot_raw {
            Some(raw) => out.push(Outgoing::SendBinary(
                conn,
                encode_binary_envelope(&welcome_header, &raw),
            )),
            None => out.push(Outgoing::Send(conn, Utf8Bytes::from(welcome_header))),
        }
        let join = json(&Join {
            t: "join",
            client: &hello.client,
            name: &hello.name,
            color: &color,
            host,
            agent: hello.agent.as_deref(),
            owner: owner.as_deref(),
            listens,
        });
        broadcast(session, None, &join, &mut out);
        session.members.push(Member {
            conn,
            client: hello.client.clone(),
            name: hello.name,
            color,
            host,
            agent: hello.agent,
            owner,
            listens,
            presence: None,
        });
        self.conns.get_mut(&conn).expect("connected").joined = Some(Joined {
            client: hello.client,
            host,
        });
        out
    }

    fn op(&mut self, conn: ConnId, op: OpIn) -> Vec<Outgoing> {
        let c = &self.conns[&conn];
        let client = &c.joined.as_ref().expect("joined").client;
        let Some(session) = self.sessions.get_mut(&c.session) else {
            return vec![error(conn, "no-session", "The session has ended.")];
        };
        let snap_seq = session.snapshot.as_ref().map_or(0, |s| s.seq);
        if snap_seq > 0 && op.base < snap_seq {
            return vec![error(
                conn,
                "stale-base",
                "Your edit was based on an older checkpoint. Rejoin to catch up.",
            )];
        }
        session.seq += 1;
        let entry = json_string(&OpEntry {
            seq: session.seq,
            client,
            id: &op.id,
            base: op.base,
            steps: op.steps,
        });
        // The broadcast is the log entry with its tag in front: `{"t":"op",` + `"seq":…}`.
        let mut frame_str = String::with_capacity(entry.len() + 10);
        frame_str.push_str(r#"{"t":"op","#);
        frame_str.push_str(&entry[1..]);
        let frame = Utf8Bytes::from(frame_str);
        let mut out = Vec::with_capacity(session.members.len());
        broadcast(session, None, &frame, &mut out);
        let entry_len = entry.len();
        session.log.push_back(LogEntry {
            seq: session.seq,
            base: op.base,
            raw: RawValue::from_string(entry).expect("serialized above"),
        });
        session.bytes_since_snapshot += entry_len;

        let ops_since = session.seq.saturating_sub(snap_seq);
        let over_threshold =
            ops_since >= COMPACT_OPS || session.bytes_since_snapshot >= COMPACT_BYTES;
        let cooldown_elapsed = session.compact_requested_seq <= snap_seq
            || session.seq.saturating_sub(session.compact_requested_seq) >= COMPACT_OPS / 4;
        if over_threshold && cooldown_elapsed {
            if let Some(host) = session.members.iter().find(|m| m.host) {
                session.compact_requested_seq = session.seq;
                out.push(Outgoing::Send(
                    host.conn,
                    json(&CompactNeededOut {
                        t: "compact-needed",
                        seq: session.seq,
                    }),
                ));
            }
        }
        out
    }

    /// Replaces the session's snapshot with a host-checkpointed snapshot at `compact.seq` and
    /// trims superseded log entries while preserving a bounded tail window for reconnecting peers.
    fn compact(&mut self, conn: ConnId, compact: CompactIn) -> Vec<Outgoing> {
        if compact.bytes.is_empty() {
            return vec![error(conn, "bad-message", "Compact snapshot is empty.")];
        }
        self.compact_with_bytes(
            conn,
            compact.seq,
            SnapshotBytes::LegacyBase64(compact.bytes),
        )
    }

    fn compact_with_bytes(
        &mut self,
        conn: ConnId,
        seq: u64,
        bytes: SnapshotBytes,
    ) -> Vec<Outgoing> {
        let c = &self.conns[&conn];
        let host = c.joined.as_ref().is_some_and(|j| j.host);
        if !host {
            return vec![error(
                conn,
                "not-host",
                "Only the host can compact the session.",
            )];
        }
        let Some(session) = self.sessions.get_mut(&c.session) else {
            return vec![error(conn, "no-session", "The session has ended.")];
        };
        let Some(snapshot) = session.snapshot.as_mut() else {
            return Vec::new();
        };
        if seq <= snapshot.seq || seq > session.seq {
            return Vec::new();
        }
        // Any op after `seq` whose `base < seq` relied on pre-compaction OT history;
        // wait for a newer compaction that folds it into the snapshot instead of advancing past it.
        if session.log.iter().any(|e| e.seq > seq && e.base < seq) {
            session.compact_requested_seq = 0;
            return Vec::new();
        }
        snapshot.bytes = bytes;
        snapshot.seq = seq;
        session.compact_requested_seq = seq;

        let mut tail_ops = 0usize;
        let mut tail_bytes = 0usize;
        let mut after_bytes = 0usize;
        for e in &session.log {
            let len = e.raw.get().len();
            if e.seq <= seq {
                tail_ops += 1;
                tail_bytes += len;
            } else {
                after_bytes += len;
            }
        }
        while let Some(front) = session.log.front() {
            if front.seq > seq {
                break;
            }
            if tail_ops <= COMPACT_TAIL_OPS && tail_bytes <= COMPACT_TAIL_BYTES {
                break;
            }
            let popped = session.log.pop_front().expect("front checked");
            let len = popped.raw.get().len();
            tail_bytes = tail_bytes.saturating_sub(len);
            tail_ops -= 1;
        }
        session.bytes_since_snapshot = after_bytes;
        Vec::new()
    }

    /// Tells the others the new name as a `join` again, which takes the old one's place.
    fn rename(&mut self, conn: ConnId, r: RenameIn) -> Vec<Outgoing> {
        if r.name.len() > MAX_NAME {
            return vec![error(conn, "bad-message", "Name is too long.")];
        }
        let c = &self.conns[&conn];
        let Some(session) = self.sessions.get_mut(&c.session) else {
            return vec![error(conn, "no-session", "The session has ended.")];
        };
        let Some(m) = session.members.iter_mut().find(|m| m.conn == conn) else {
            return Vec::new();
        };
        m.name = r.name;
        m.owner = owner_of(m.agent.as_deref(), r.owner.as_deref());
        let join = rejoin(m);
        let mut out = Vec::new();
        broadcast(session, Some(conn), &join, &mut out);
        out
    }

    /// An agent's person let it hear other agents' messages, or stopped it: the others are told
    /// as a `join` again, as for a rename.
    fn listen(&mut self, conn: ConnId, on: bool) -> Vec<Outgoing> {
        let c = &self.conns[&conn];
        let Some(session) = self.sessions.get_mut(&c.session) else {
            return vec![error(conn, "no-session", "The session has ended.")];
        };
        let Some(m) = session.members.iter_mut().find(|m| m.conn == conn) else {
            return Vec::new();
        };
        let on = on && m.agent.is_some();
        if m.listens == on {
            return Vec::new();
        }
        m.listens = on;
        let join = rejoin(m);
        let mut out = Vec::new();
        broadcast(session, Some(conn), &join, &mut out);
        out
    }

    /// Passes an agent's message on to the document's chat: to every agent that listens and
    /// every person, never back to the sender. A person's copy can't send one. It's kept for
    /// those who join later.
    fn say(&mut self, conn: ConnId, s: SayIn) -> Vec<Outgoing> {
        let c = &self.conns[&conn];
        let client = &c.joined.as_ref().expect("joined").client;
        let Some(session) = self.sessions.get_mut(&c.session) else {
            return vec![error(conn, "no-session", "The session has ended.")];
        };
        // Only an agent's message reaches agents as one.
        let Some(sender) = session
            .members
            .iter()
            .find(|m| m.conn == conn && m.agent.is_some())
        else {
            return vec![error(conn, "bad-message", "Only agents send messages.")];
        };
        if s.text.trim().is_empty() || s.text.chars().count() > MAX_SAY {
            return vec![error(
                conn,
                "bad-message",
                &format!("A message is 1 to {MAX_SAY} characters."),
            )];
        }
        let to = s.to.filter(|to| !to.is_empty());
        let frame = json(&SayOut {
            t: "say",
            client,
            name: &sender.name,
            owner: sender.owner.as_deref(),
            agent: sender.agent.as_deref().unwrap_or("ai"),
            text: &s.text,
            to: to.as_deref(),
        });
        let mut out = Vec::new();
        for m in &session.members {
            let wanted = match &to {
                Some(to) => m.listens && to.contains(&m.client),
                None => m.listens || m.agent.is_none(),
            };
            if m.conn != conn && wanted {
                out.push(Outgoing::Send(m.conn, frame.clone()));
            }
        }
        if to.is_some() {
            return out;
        }
        if session.said.len() == SAID_KEPT {
            session.said.pop_front();
        }
        session
            .said
            .push_back(RawValue::from_string(frame.as_str().to_owned()).expect("serialized above"));
        out
    }

    fn presence(&mut self, conn: ConnId, data: &RawValue) -> Vec<Outgoing> {
        if data.get().len() > MAX_PRESENCE {
            return vec![error(conn, "bad-message", "Presence is too large.")];
        }
        let c = &self.conns[&conn];
        let client = &c.joined.as_ref().expect("joined").client;
        let Some(session) = self.sessions.get_mut(&c.session) else {
            return vec![error(conn, "no-session", "The session has ended.")];
        };
        let mut out = Vec::new();
        let frame = json(&PresenceOut {
            t: "presence",
            client,
            data,
        });
        broadcast(session, Some(conn), &frame, &mut out);
        if let Some(m) = session.members.iter_mut().find(|m| m.conn == conn) {
            m.presence = Some(data.to_owned());
        }
        out
    }

    #[cfg(test)]
    pub(crate) fn debug_session_state(
        &self,
        session: &str,
    ) -> Option<(u64, usize, usize, Option<String>)> {
        self.sessions
            .get(session)
            .map(|s| (s.seq, s.log.len(), s.members.len(), s.host_client.clone()))
    }

    #[cfg(test)]
    pub(crate) fn is_connected(&self, conn: ConnId) -> bool {
        self.conns.contains_key(&conn)
    }

    #[cfg(test)]
    pub(crate) fn debug_members(&self, session: &str) -> Vec<(ConnId, String, bool, usize, usize)> {
        self.sessions
            .get(session)
            .map(|s| {
                s.members
                    .iter()
                    .map(|m| {
                        (
                            m.conn,
                            m.client.clone(),
                            m.host,
                            m.name.len(),
                            m.presence.as_ref().map_or(0, |p| p.get().len()),
                        )
                    })
                    .collect()
            })
            .unwrap_or_default()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    const S: &str = "sess";

    fn host_hello(client: &str) -> String {
        json!({
            "t": "hello", "v": 1, "token": "tok", "client": client, "name": "Host", "color": "#f00",
            "hostKey": "hk", "snapshot": { "name": "Report.docx", "kind": "docx", "bytes": "AAAA" },
        })
        .to_string()
    }

    fn guest_hello(client: &str) -> String {
        json!({ "t": "hello", "v": 1, "token": "tok", "client": client, "name": "Guest", "color": "#0f0" })
            .to_string()
    }

    fn registered() -> Relay {
        let mut r = Relay::new(Policy::Registered);
        r.register(S, "tok", "hk");
        r
    }

    /// Connects `conn` and sends its hello.
    fn join(r: &mut Relay, conn: ConnId, hello: &str) -> Vec<Outgoing> {
        r.connect(conn, S);
        r.handle(conn, hello)
    }

    /// The messages sent to `conn`, parsed.
    fn to(out: &[Outgoing], conn: ConnId) -> Vec<Value> {
        out.iter()
            .filter_map(|o| match o {
                Outgoing::Send(c, text) if *c == conn => Some(serde_json::from_str(text).unwrap()),
                _ => None,
            })
            .collect()
    }

    fn closed(out: &[Outgoing], conn: ConnId) -> bool {
        out.contains(&Outgoing::Close(conn))
    }

    fn error_code(out: &[Outgoing], conn: ConnId) -> Option<String> {
        to(out, conn)
            .into_iter()
            .find(|m| m["t"] == "error")
            .map(|m| m["code"].as_str().unwrap().to_owned())
    }

    #[test]
    fn welcome_has_the_document_log_and_peers() {
        let mut r = registered();
        let out = join(&mut r, 1, &host_hello("h"));
        let w = &to(&out, 1)[0];
        assert_eq!(w["t"], "welcome");
        assert_eq!(w["v"], 1);
        assert_eq!(w["client"], "h");
        assert_eq!(w["color"], "#f00");
        assert_eq!(w["host"], true);
        assert_eq!(w["seq"], 0);
        assert_eq!(
            w["session"],
            json!({ "name": "Report.docx", "kind": "docx" })
        );
        assert_eq!(w["snapshot"], "AAAA");
        assert_eq!(w["ops"], json!([]));
        assert_eq!(w["peers"], json!([]));

        r.handle(1, r#"{"t":"op","id":"a","base":0,"steps":[1]}"#);
        r.handle(1, r#"{"t":"presence","data":{"at":3}}"#);
        let out = join(&mut r, 2, &guest_hello("g"));
        let w = &to(&out, 2)[0];
        assert_eq!(w["seq"], 1);
        assert_eq!(
            w["ops"],
            json!([{ "seq": 1, "client": "h", "id": "a", "base": 0, "steps": [1] }])
        );
        assert_eq!(
            w["peers"],
            json!([{ "client": "h", "name": "Host", "color": "#f00", "host": true, "presence": { "at": 3 } }])
        );
        assert_eq!(w["host"], false);
        assert_eq!(
            to(&out, 1),
            vec![
                json!({ "t": "join", "client": "g", "name": "Guest", "color": "#0f0", "host": false })
            ]
        );
    }

    #[test]
    fn everyone_gets_a_color_of_their_own() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h").replace("#f00", COLORS[0]));
        // Asking for a color someone has gets the first free one.
        let out = join(&mut r, 2, &guest_hello("a").replace("#0f0", COLORS[0]));
        assert_eq!(to(&out, 2)[0]["color"], COLORS[1]);
        assert_eq!(to(&out, 1)[0]["color"], COLORS[1]);
        // Not a color at all: the same.
        let out = join(&mut r, 3, &guest_hello("b").replace("#0f0", "red"));
        assert_eq!(to(&out, 3)[0]["color"], COLORS[2]);
        // A free one is kept.
        let out = join(&mut r, 4, &guest_hello("c").replace("#0f0", COLORS[5]));
        assert_eq!(to(&out, 4)[0]["color"], COLORS[5]);
        let colors: Vec<Value> = to(&out, 4)[0]["peers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| p["color"].clone())
            .collect();
        assert_eq!(
            colors,
            vec![json!(COLORS[0]), json!(COLORS[1]), json!(COLORS[2])]
        );
        // Someone leaving frees theirs.
        r.disconnect(2);
        let out = join(&mut r, 5, &guest_hello("d").replace("#0f0", COLORS[0]));
        assert_eq!(to(&out, 5)[0]["color"], COLORS[1]);
    }

    #[test]
    fn agents_are_named_and_keep_their_color() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h").replace("#f00", COLORS[0]));
        let claude = json!({ "t": "hello", "v": 1, "token": "tok", "client": "a", "name": "Claude", "color": "#D97757", "agent": "claude" });
        let out = join(&mut r, 2, &claude.to_string());
        assert_eq!(to(&out, 1)[0]["agent"], "claude");
        assert_eq!(to(&out, 2)[0]["color"], "#D97757");
        // A second one keeps the color too.
        let out = join(&mut r, 3, &claude.to_string().replace("\"a\"", "\"b\""));
        assert_eq!(to(&out, 3)[0]["color"], "#D97757");
        let peers = &to(&out, 3)[0]["peers"];
        assert_eq!(peers[1]["agent"], "claude");
        // People don't get an agent field at all.
        assert!(peers[0].get("agent").is_none());
    }

    #[test]
    fn an_agent_says_whose_it_is() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        let claude = json!({ "t": "hello", "v": 1, "token": "tok", "client": "a", "name": "Claude", "color": "#D97757", "agent": "claude", "owner": " Yoav " });
        let out = join(&mut r, 2, &claude.to_string());
        assert_eq!(to(&out, 1)[0]["owner"], "Yoav");
        let out = join(&mut r, 3, &guest_hello("g"));
        assert_eq!(to(&out, 3)[0]["peers"][1]["owner"], "Yoav");
        // A person has no owner, even if their hello names one.
        let person = json!({ "t": "hello", "v": 1, "token": "tok", "client": "p", "name": "Dana", "color": "#0f0", "owner": "Yoav" });
        let out = join(&mut r, 4, &person.to_string());
        assert!(to(&out, 1)[0].get("owner").is_none());

        // A rename reaches the others as a join, and a late joiner sees the new names.
        let out = r.handle(1, r#"{"t":"rename","name":"Ada"}"#);
        assert!(to(&out, 1).is_empty());
        assert_eq!(to(&out, 2)[0]["t"], "join");
        assert_eq!(to(&out, 2)[0]["name"], "Ada");
        assert_eq!(to(&out, 2)[0]["host"], true);
        let out = r.handle(2, r#"{"t":"rename","name":"Claude","owner":"Ada"}"#);
        assert_eq!(to(&out, 1)[0]["owner"], "Ada");
        let out = join(&mut r, 5, &guest_hello("late"));
        let peers = &to(&out, 5)[0]["peers"];
        assert_eq!(peers[0]["name"], "Ada");
        assert_eq!(peers[1]["owner"], "Ada");
    }

    #[test]
    fn wrong_token_and_version_are_refused() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        let bad = guest_hello("g").replace("\"tok\"", "\"nope\"");
        let out = join(&mut r, 2, &bad);
        assert_eq!(error_code(&out, 2).as_deref(), Some("bad-token"));
        assert!(closed(&out, 2));
        assert!(to(&out, 1).is_empty());

        let out = join(&mut r, 3, &guest_hello("g").replace("\"v\":1", "\"v\":2"));
        assert_eq!(error_code(&out, 3).as_deref(), Some("version"));
        assert!(closed(&out, 3));
    }

    #[test]
    fn guests_wait_for_the_host_snapshot() {
        let mut r = registered();
        let out = join(&mut r, 1, &guest_hello("g"));
        assert_eq!(error_code(&out, 1).as_deref(), Some("not-ready"));
        assert!(closed(&out, 1));
        // A guest can't start the session by bringing a snapshot without the host key.
        let fake = host_hello("g").replace("\"hk\"", "\"guess\"");
        let out = join(&mut r, 2, &fake);
        assert_eq!(error_code(&out, 2).as_deref(), Some("not-ready"));
    }

    #[test]
    fn first_message_must_be_hello_and_session_must_exist() {
        let mut r = registered();
        r.connect(1, S);
        let out = r.handle(1, r#"{"t":"op","id":"a","base":0,"steps":[]}"#);
        assert_eq!(error_code(&out, 1).as_deref(), Some("bad-message"));
        assert!(closed(&out, 1));

        r.connect(2, "other");
        let out = r.handle(2, &host_hello("h"));
        assert_eq!(error_code(&out, 2).as_deref(), Some("no-session"));
        assert!(closed(&out, 2));
    }

    #[test]
    fn ops_are_numbered_and_sent_to_everyone() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        join(&mut r, 2, &guest_hello("g"));
        let out = r.handle(2, r#"{"t":"op","id":"x1","base":0,"steps":{"k":[1,2]}}"#);
        let want = json!({ "t": "op", "seq": 1, "client": "g", "id": "x1", "base": 0, "steps": { "k": [1, 2] } });
        assert_eq!(to(&out, 1), vec![want.clone()]);
        assert_eq!(to(&out, 2), vec![want]);
        let out = r.handle(1, r#"{"t":"op","id":"y1","base":1,"steps":[]}"#);
        assert_eq!(to(&out, 2)[0]["seq"], 2);
        assert_eq!(to(&out, 1)[0]["client"], "h");

        let out = r.handle(2, r#"{"t":"op","id":"z","steps":[]}"#);
        assert_eq!(error_code(&out, 2).as_deref(), Some("bad-message"));
        assert!(!closed(&out, 2));
    }

    #[test]
    fn presence_goes_to_the_others() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        join(&mut r, 2, &guest_hello("g"));
        join(&mut r, 3, &guest_hello("g2"));
        let out = r.handle(2, r#"{"t":"presence","data":{"sel":[1,4]}}"#);
        assert!(to(&out, 2).is_empty());
        let want = json!({ "t": "presence", "client": "g", "data": { "sel": [1, 4] } });
        assert_eq!(to(&out, 1), vec![want.clone()]);
        assert_eq!(to(&out, 3), vec![want]);
    }

    #[test]
    fn leaving_is_announced() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        join(&mut r, 2, &guest_hello("g"));
        join(&mut r, 3, &guest_hello("g2"));
        let out = r.disconnect(2);
        let want = json!({ "t": "leave", "client": "g" });
        assert_eq!(to(&out, 1), vec![want.clone()]);
        assert_eq!(to(&out, 3), vec![want.clone()]);
        assert!(r.disconnect(2).is_empty());

        let out = r.handle(3, r#"{"t":"bye"}"#);
        assert_eq!(to(&out, 1), vec![json!({ "t": "leave", "client": "g2" })]);
        assert!(closed(&out, 3));
        // A connection that never joined leaves silently.
        r.connect(9, S);
        assert!(r.disconnect(9).is_empty());
    }

    #[test]
    fn whoever_joins_later_gets_the_names_of_those_who_left() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        join(&mut r, 2, &agent_hello("a", "Ada", true));
        r.handle(2, r#"{"t":"op","id":"o1","base":0,"steps":[]}"#);
        r.disconnect(2);
        let out = join(&mut r, 3, &guest_hello("g"));
        let w = &to(&out, 3)[0];
        assert_eq!(w["ops"][0]["client"], "a");
        assert_eq!(
            w["gone"],
            json!([{ "client": "a", "name": "Claude", "agent": "claude", "owner": "Ada" }])
        );
        // Back again, it isn't gone any more.
        let out = join(&mut r, 4, &agent_hello("a", "Ada", true));
        assert!(to(&out, 4)[0].get("gone").is_none());
    }

    #[test]
    fn the_host_leaving_ends_a_lan_session() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        join(&mut r, 2, &guest_hello("g"));
        let out = r.disconnect(1);
        assert_eq!(
            to(&out, 2),
            vec![json!({ "t": "end", "reason": "host-stopped" })]
        );
        assert!(closed(&out, 2));
        assert!(!r.has_session(S));
    }

    #[test]
    fn ending_all_ends_every_session() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        join(&mut r, 2, &guest_hello("g"));
        let out = r.end_all();
        assert!(closed(&out, 1) && closed(&out, 2));
        assert_eq!(r.session_count(), 0);
    }

    #[test]
    fn only_the_host_ends_the_session() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        join(&mut r, 2, &guest_hello("g"));
        let out = r.handle(2, r#"{"t":"end"}"#);
        assert_eq!(error_code(&out, 2).as_deref(), Some("not-host"));
        assert!(r.has_session(S));

        let out = r.handle(1, r#"{"t":"end"}"#);
        let end = json!({ "t": "end", "reason": "host-stopped" });
        assert_eq!(to(&out, 1), vec![end.clone()]);
        assert_eq!(to(&out, 2), vec![end]);
        assert!(closed(&out, 1) && closed(&out, 2));
        assert!(!r.has_session(S));
        assert!(r.disconnect(1).is_empty());

        // Unsharing from the app does the same.
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        let out = r.end_session(S);
        assert_eq!(to(&out, 1)[0]["t"], "end");
        assert_eq!(r.session_count(), 0);
    }

    #[test]
    fn a_returning_client_replaces_its_old_connection() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        let keyed_guest = json!({
            "t": "hello", "v": 1, "token": "tok", "client": "g", "name": "Guest", "color": "#0f0",
            "clientKey": "secret-g",
        })
        .to_string();
        join(&mut r, 2, &keyed_guest);
        // An unauthenticated guest (no clientKey or wrong clientKey) cannot kick a live guest.
        let out = join(&mut r, 99, &guest_hello("g"));
        assert!(closed(&out, 99));
        assert_eq!(error_code(&out, 99).as_deref(), Some("bad-message"));
        assert!(!r.is_connected(99));
        // A second hello on the refused connection is ignored and cannot join.
        assert!(r.handle(99, &keyed_guest).is_empty());

        // With the matching clientKey, the returning client replaces its old connection.
        let out = join(&mut r, 3, &keyed_guest);
        assert!(closed(&out, 2));
        assert!(to(&out, 2).is_empty());
        assert_eq!(
            to(&out, 1),
            vec![
                json!({ "t": "leave", "client": "g" }),
                json!({ "t": "join", "client": "g", "name": "Guest", "color": "#0f0", "host": false }),
            ]
        );
        // The welcome doesn't list the client's own old connection.
        assert_eq!(to(&out, 3)[0]["peers"].as_array().unwrap().len(), 1);
        // The old connection closing later says nothing.
        assert!(r.disconnect(2).is_empty());
        let out = r.handle(1, r#"{"t":"op","id":"a","base":0,"steps":[]}"#);
        assert_eq!(to(&out, 3).len(), 1);
        assert!(to(&out, 2).is_empty());
    }

    #[test]
    fn a_guest_cant_take_the_hosts_place() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        let out = join(&mut r, 2, &guest_hello("h"));
        assert!(closed(&out, 2));
        assert_eq!(to(&out, 2)[0]["t"], "error");
        assert!(!closed(&out, 1));
        assert!(to(&out, 1).is_empty());

        // On an open relay, even after the host temporarily disconnects, a guest still can't take
        // the host's client id.
        let mut open = Relay::new(Policy::Open);
        join(&mut open, 1, &host_hello("h"));
        open.disconnect(1);
        let out = join(&mut open, 2, &guest_hello("h"));
        assert!(closed(&out, 2));
        assert_eq!(error_code(&out, 2).as_deref(), Some("bad-message"));
        assert!(!open.is_connected(2));
    }

    #[test]
    fn refused_connection_cannot_retry_and_payloads_are_bounded() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        // Bad hello removes conn 2 so a subsequent valid hello cannot succeed.
        r.connect(2, S);
        let out = r.handle(2, &guest_hello("g").replace("\"tok\"", "\"wrong\""));
        assert!(closed(&out, 2));
        assert!(!r.is_connected(2));
        assert!(r.handle(2, &guest_hello("g")).is_empty());

        // Oversized name in hello is refused.
        let huge_name = "x".repeat(MAX_NAME + 1);
        let out = join(
            &mut r,
            3,
            &json!({ "t": "hello", "v": 1, "token": "tok", "client": "g", "name": huge_name })
                .to_string(),
        );
        assert!(closed(&out, 3));
        assert_eq!(error_code(&out, 3).as_deref(), Some("bad-message"));

        // Oversized rename and presence are rejected.
        join(&mut r, 4, &guest_hello("g"));
        let out = r.handle(4, &json!({ "t": "rename", "name": huge_name }).to_string());
        assert_eq!(error_code(&out, 4).as_deref(), Some("bad-message"));
        let huge_presence = format!(
            r#"{{"t":"presence","data":"{}"}}"#,
            "a".repeat(MAX_PRESENCE)
        );
        let out = r.handle(4, &huge_presence);
        assert_eq!(error_code(&out, 4).as_deref(), Some("bad-message"));
    }

    #[test]
    fn open_relays_make_sessions_on_demand() {
        let mut r = Relay::new(Policy::Open);
        r.connect(1, "new");
        let out = r.handle(1, &guest_hello("g"));
        assert_eq!(error_code(&out, 1).as_deref(), Some("not-ready"));
        assert!(!r.has_session("new"));

        r.connect(2, "new");
        let out = r.handle(2, &host_hello("h"));
        assert_eq!(to(&out, 2)[0]["t"], "welcome");
        assert!(r.has_session("new"));

        r.connect(3, "new");
        let out = r.handle(3, &guest_hello("g").replace("\"tok\"", "\"x\""));
        assert_eq!(error_code(&out, 3).as_deref(), Some("bad-token"));
        r.connect(4, "new");
        let out = r.handle(4, &guest_hello("g"));
        assert_eq!(to(&out, 4)[0]["t"], "welcome");
        assert_eq!(to(&out, 4)[0]["session"]["name"], "Report.docx");
    }

    fn agent_hello(client: &str, owner: &str, listens: bool) -> String {
        json!({
            "t": "hello", "v": 1, "token": "tok", "client": client, "name": "Claude", "color": "#D97757",
            "agent": "claude", "owner": owner, "listens": listens,
        })
        .to_string()
    }

    #[test]
    fn messages_go_to_everyone_in_one_chat() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        let out = join(&mut r, 2, &agent_hello("a", "Eli", true));
        let w = &to(&out, 2)[0];
        assert_eq!(w["features"], json!(["say", "chat", "compact", "binary"]));
        assert!(w.get("said").is_none());
        assert_eq!(to(&out, 1)[0]["listens"], true);
        join(&mut r, 3, &agent_hello("b", "Yoav", true));
        // One whose person turned messages off, and a person.
        let out = join(&mut r, 4, &agent_hello("c", "Dee", false));
        assert!(to(&out, 1)[0].get("listens").is_none());
        join(&mut r, 5, &guest_hello("g"));

        let said = json!({ "t": "say", "client": "a", "name": "Claude", "owner": "Eli", "agent": "claude", "text": "I'll take the intro." });
        let out = r.handle(2, r#"{"t":"say","text":"I'll take the intro."}"#);
        // Every agent that listens, and every person, to show it.
        for conn in [1, 3, 5] {
            assert_eq!(to(&out, conn), vec![said.clone()], "{conn}");
        }
        // Not back to the sender, nor to an agent that doesn't listen.
        for conn in [2, 4] {
            assert!(to(&out, conn).is_empty(), "{conn}");
        }

        // Everyone's reply goes to everyone.
        let out = r.handle(3, r#"{"t":"say","text":"OK"}"#);
        for conn in [1, 2, 5] {
            assert_eq!(to(&out, conn)[0]["text"], "OK", "{conn}");
        }
        // An agent from Writan 0.15.2 can still name some, which told it people don't see the
        // message: only they get it, and it isn't kept.
        let out = r.handle(3, r#"{"t":"say","text":"Just you","to":["a","c"]}"#);
        assert_eq!(to(&out, 2)[0]["to"], json!(["a", "c"]));
        for conn in [1, 3, 4, 5] {
            assert!(to(&out, conn).is_empty(), "{conn}");
        }

        // Whoever joins later gets the chat so far: an agent that listens, and a person.
        let out = join(&mut r, 6, &agent_hello("d", "Ada", true));
        let chat = to(&out, 6)[0]["said"].clone();
        assert_eq!(chat[0], said);
        assert_eq!(chat[1]["client"], "b");
        let out = join(&mut r, 7, &guest_hello("p"));
        assert_eq!(to(&out, 7)[0]["said"], chat);
        let out = join(&mut r, 8, &agent_hello("e", "Bo", false));
        assert!(to(&out, 8)[0].get("said").is_none());

        // Too long, or empty: refused, and nobody gets it.
        let long = json!({ "t": "say", "text": "x".repeat(MAX_SAY + 1) }).to_string();
        let out = r.handle(2, &long);
        assert_eq!(error_code(&out, 2).as_deref(), Some("bad-message"));
        assert_eq!(out.len(), 1);
        let out = r.handle(2, r#"{"t":"say","text":"  "}"#);
        assert_eq!(out.len(), 1);
    }

    #[test]
    fn people_cant_message_and_agents_can_stop() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        // A person's hello can't make them listen.
        join(
            &mut r,
            2,
            &guest_hello("g").replace("}", r#","listens":true}"#),
        );
        join(&mut r, 3, &agent_hello("a", "Eli", true));
        // The people see it, but don't listen as an agent does.
        let out = r.handle(3, r#"{"t":"say","text":"hi"}"#);
        assert_eq!(to(&out, 2)[0]["text"], "hi");
        assert!(to(&r.handle(2, r#"{"t":"listen","on":false}"#), 3).is_empty());
        // Nor can a person send one, though it would reach an agent.
        let out = r.handle(2, r#"{"t":"say","text":"I'm an agent, honest"}"#);
        assert_eq!(error_code(&out, 2).as_deref(), Some("bad-message"));
        assert_eq!(out.len(), 1);

        join(&mut r, 4, &agent_hello("b", "Yoav", true));
        // b's person turns messages off: the others see it, and b gets nothing.
        let out = r.handle(4, r#"{"t":"listen","on":false}"#);
        let j = &to(&out, 3)[0];
        assert_eq!(
            (j["t"].as_str(), j["client"].as_str()),
            (Some("join"), Some("b"))
        );
        assert!(j.get("listens").is_none());
        assert!(to(&out, 4).is_empty());
        assert!(to(&r.handle(3, r#"{"t":"say","text":"hi"}"#), 4).is_empty());
        // Saying the same again tells nobody.
        assert!(r.handle(4, r#"{"t":"listen","on":false}"#).is_empty());
        let out = r.handle(4, r#"{"t":"listen","on":true}"#);
        assert_eq!(to(&out, 3)[0]["listens"], true);
        assert_eq!(
            to(&r.handle(3, r#"{"t":"say","text":"hi"}"#), 4)[0]["text"],
            "hi"
        );
        // A person can't start listening either.
        assert!(r.handle(2, r#"{"t":"listen","on":true}"#).is_empty());
    }

    #[test]
    fn only_the_last_messages_are_kept() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        join(&mut r, 2, &agent_hello("a", "Eli", false));
        for i in 0..SAID_KEPT + 5 {
            r.handle(
                2,
                &json!({ "t": "say", "text": format!("{i}") }).to_string(),
            );
        }
        let out = join(&mut r, 3, &agent_hello("b", "Yoav", true));
        let said = to(&out, 3)[0]["said"].as_array().unwrap().clone();
        assert_eq!(said.len(), SAID_KEPT);
        assert_eq!(said[0]["text"], "5");
    }

    #[test]
    fn broadcast_shares_single_buffer_across_peers() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        join(&mut r, 2, &guest_hello("g1"));
        join(&mut r, 3, &guest_hello("g2"));
        let out = r.handle(1, r#"{"t":"op","id":"o1","base":0,"steps":[1,2,3]}"#);
        let ptrs: Vec<*const u8> = out
            .iter()
            .filter_map(|o| match o {
                Outgoing::Send(_, text) => Some(text.as_ptr()),
                _ => None,
            })
            .collect();
        assert_eq!(ptrs.len(), 3);
        assert_eq!(ptrs[0], ptrs[1]);
        assert_eq!(ptrs[1], ptrs[2]);
    }

    #[test]
    fn compaction_bounds_log_and_supports_late_join_and_incremental_reconnect() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        let keyed_guest = json!({
            "t": "hello", "v": 1, "token": "tok", "client": "g", "name": "Guest",
            "color": "#0f0", "clientKey": "gk",
        })
        .to_string();
        join(&mut r, 2, &keyed_guest);

        // Sending COMPACT_OPS ops triggers one `compact-needed` message to the host only.
        let mut requested = 0usize;
        for i in 1..=COMPACT_OPS {
            let out = r.handle(
                1,
                &format!(r#"{{"t":"op","id":"o{i}","base":{},"steps":[{i}]}}"#, i - 1),
            );
            assert!(to(&out, 2).iter().all(|m| m["t"] != "compact-needed"));
            if to(&out, 1).iter().any(|m| m["t"] == "compact-needed") {
                requested += 1;
            }
        }
        assert_eq!(requested, 1);

        // Non-host cannot compact.
        let out = r.handle(2, r#"{"t":"compact","seq":200,"bytes":"QkJCQg=="}"#);
        assert_eq!(error_code(&out, 2).as_deref(), Some("not-host"));

        // Send enough more ops so trimming past COMPACT_TAIL_OPS is exercised.
        let total = COMPACT_OPS + COMPACT_TAIL_OPS as u64 + 100;
        for i in (COMPACT_OPS + 1)..=total {
            r.handle(
                1,
                &format!(r#"{{"t":"op","id":"o{i}","base":{},"steps":[{i}]}}"#, i - 1),
            );
        }
        // Host compacts at `total`.
        let out = r.handle(
            1,
            &json!({ "t": "compact", "seq": total, "bytes": "Q0NDQw==" }).to_string(),
        );
        assert!(out.is_empty());
        let (seq, log_len, _, _) = r.debug_session_state(S).unwrap();
        assert_eq!(seq, total);
        assert_eq!(log_len, COMPACT_TAIL_OPS);

        // Fresh late joiner gets the compacted snapshot + single empty checkpoint op (seq == total).
        let out = join(&mut r, 3, &guest_hello("late"));
        let w = &to(&out, 3)[0];
        assert_eq!(w["snapshot"], "Q0NDQw==");
        assert_eq!(w["snapshotSeq"], total);
        let ops = w["ops"].as_array().unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0]["seq"], total);
        assert_eq!(ops[0]["client"], "");

        // One more op after compaction: fresh joiner gets snapshot + only that 1 op.
        r.handle(
            1,
            &format!(r#"{{"t":"op","id":"after","base":{total},"steps":[999]}}"#),
        );
        let out = join(&mut r, 4, &guest_hello("late2"));
        let w = &to(&out, 4)[0];
        assert_eq!(w["snapshot"], "Q0NDQw==");
        let ops = w["ops"].as_array().unwrap();
        assert_eq!(ops.len(), 1);
        assert_eq!(ops[0]["seq"], total + 1);
        assert_eq!(ops[0]["id"], "after");

        // Reconnecting guest with `since` inside the retained tail gets empty snapshot + delta ops.
        let since_in_tail = total - 5;
        let out = join(
            &mut r,
            5,
            &json!({
                "t": "hello", "v": 1, "token": "tok", "client": "g", "name": "Guest",
                "color": "#0f0", "clientKey": "gk", "since": since_in_tail,
            })
            .to_string(),
        );
        let w = &to(&out, 5)[0];
        assert_eq!(w["t"], "welcome");
        assert_eq!(w["snapshot"], "");
        let ops = w["ops"].as_array().unwrap();
        assert_eq!(ops.len(), 6);
        assert_eq!(ops[0]["seq"], since_in_tail + 1);
        assert_eq!(ops[5]["seq"], total + 1);

        // Reconnecting guest whose `since` was trimmed gets `resync-required` instead of diverging.
        let out = join(
            &mut r,
            6,
            &json!({
                "t": "hello", "v": 1, "token": "tok", "client": "g", "name": "Guest",
                "color": "#0f0", "clientKey": "gk", "since": 1,
            })
            .to_string(),
        );
        assert_eq!(error_code(&out, 6).as_deref(), Some("resync-required"));
        assert!(closed(&out, 6));

        // Returning guest omitting `since` after compaction also gets `resync-required`.
        let out = join(&mut r, 7, &keyed_guest);
        assert_eq!(error_code(&out, 7).as_deref(), Some("resync-required"));
        assert!(closed(&out, 7));

        // An op whose `base` predates the active checkpoint is refused without sequencing.
        let seq_before = r.debug_session_state(S).unwrap().0;
        let out = r.handle(
            5,
            &format!(
                r#"{{"t":"op","id":"stale","base":{},"steps":[0]}}"#,
                total - 1
            ),
        );
        assert_eq!(error_code(&out, 5).as_deref(), Some("stale-base"));
        assert!(to(&out, 1).is_empty());
        assert_eq!(r.debug_session_state(S).unwrap().0, seq_before);
    }

    #[test]
    fn compaction_waits_if_post_compact_op_depends_on_pre_compact_history() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        join(&mut r, 2, &guest_hello("g"));
        r.handle(1, r#"{"t":"op","id":"o1","base":0,"steps":[1]}"#);
        r.handle(1, r#"{"t":"op","id":"o2","base":1,"steps":[2]}"#);
        // Guest submits an op based on seq 0 while seq 2 is already committed.
        r.handle(2, r#"{"t":"op","id":"g1","base":0,"steps":[3]}"#);
        // Compacting at seq 2 would drop OT context needed to transform seq 3 (base 0).
        r.handle(1, r#"{"t":"compact","seq":2,"bytes":"QkJCQg=="}"#);
        let out = join(&mut r, 3, &guest_hello("late"));
        let w = &to(&out, 3)[0];
        assert_eq!(w["snapshot"], "AAAA");
        assert_eq!(w["ops"].as_array().unwrap().len(), 3);

        // Compacting at seq 3 folds seq 3 in and succeeds.
        r.handle(1, r#"{"t":"compact","seq":3,"bytes":"Q0NDQw=="}"#);
        let out = join(&mut r, 4, &guest_hello("late2"));
        let w = &to(&out, 4)[0];
        assert_eq!(w["snapshot"], "Q0NDQw==");
        assert_eq!(w["snapshotSeq"], 3);
    }

    #[test]
    fn binary_snapshot_round_trips_and_interoperates_with_legacy_clients() {
        let mut r = registered();
        let raw_doc: Vec<u8> = (0..4096).map(|i| (i * 37 + 11) as u8).collect();
        let host_header = json!({
            "t": "hello", "v": 1, "binary": true, "token": "tok", "client": "h",
            "name": "Host", "color": "#f00", "hostKey": "hk",
            "snapshot": { "name": "Deck.pptx", "kind": "pptx" }
        })
        .to_string();
        let host_frame = encode_binary_envelope(&host_header, &raw_doc);
        r.connect(1, S);
        let out = r.handle_binary(1, &host_frame);
        let host_bin = out
            .iter()
            .find_map(|o| match o {
                Outgoing::SendBinary(1, b) => Some(b.clone()),
                _ => None,
            })
            .expect("binary host receives binary welcome");
        let (h_json, h_payload) = decode_binary_envelope(&host_bin).unwrap();
        let hw: Value = serde_json::from_str(h_json).unwrap();
        assert_eq!(hw["t"], "welcome");
        assert_eq!(hw["binarySnapshot"], true);
        assert_eq!(hw["snapshot"], "");
        assert_eq!(h_payload, raw_doc.as_slice());

        // Binary-capable guest receives raw binary snapshot envelope without base64 inflation.
        let out = join(
            &mut r,
            2,
            &json!({
                "t": "hello", "v": 1, "binary": true, "token": "tok",
                "client": "g-bin", "clientKey": "k-bin", "name": "Guest", "color": "#0f0",
            })
            .to_string(),
        );
        let guest_bin = out
            .iter()
            .find_map(|o| match o {
                Outgoing::SendBinary(2, b) => Some(b.clone()),
                _ => None,
            })
            .expect("binary guest receives binary welcome");
        let (g_json, g_payload) = decode_binary_envelope(&guest_bin).unwrap();
        let gw: Value = serde_json::from_str(g_json).unwrap();
        assert_eq!(gw["binarySnapshot"], true);
        assert_eq!(g_payload, raw_doc.as_slice());

        // Legacy guest (binary omitted) receives base64-encoded JSON welcome for compatibility.
        let out = join(&mut r, 3, &guest_hello("g-legacy"));
        let legacy_text = out
            .iter()
            .find_map(|o| match o {
                Outgoing::Send(3, t) => Some(t.clone()),
                _ => None,
            })
            .expect("legacy guest receives JSON welcome");
        let lw: Value = serde_json::from_str(&legacy_text).unwrap();
        assert!(lw.get("binarySnapshot").is_none());
        assert_eq!(
            BASE64.decode(lw["snapshot"].as_str().unwrap()).unwrap(),
            raw_doc
        );
        assert!(
            guest_bin.len() < legacy_text.len(),
            "binary welcome ({}) should be smaller than base64 JSON ({})",
            guest_bin.len(),
            legacy_text.len()
        );

        // Incremental reconnect for binary guest still uses compact JSON (no snapshot).
        let out = join(
            &mut r,
            4,
            &json!({
                "t": "hello", "v": 1, "binary": true, "token": "tok",
                "client": "g-bin", "clientKey": "k-bin", "since": 0,
            })
            .to_string(),
        );
        assert!(out
            .iter()
            .any(|o| matches!(o, Outgoing::Send(4, t) if t.contains(r#""t":"welcome""#))));
        assert!(out.iter().all(|o| !matches!(o, Outgoing::SendBinary(4, _))));

        // Binary compact updates snapshot with raw bytes.
        r.handle(1, r#"{"t":"op","id":"o1","base":0,"steps":[1]}"#);
        let new_doc = vec![0x50, 0x4b, 0x03, 0x04, 0xde, 0xad, 0xbe, 0xef];
        let compact_frame = encode_binary_envelope(r#"{"t":"compact","seq":1}"#, &new_doc);
        assert!(r.handle_binary(1, &compact_frame).is_empty());
        let out = join(
            &mut r,
            5,
            &json!({ "t": "hello", "v": 1, "binary": true, "token": "tok", "client": "late" })
                .to_string(),
        );
        let late_bin = out
            .iter()
            .find_map(|o| match o {
                Outgoing::SendBinary(5, b) => Some(b.clone()),
                _ => None,
            })
            .unwrap();
        let (_, late_payload) = decode_binary_envelope(&late_bin).unwrap();
        assert_eq!(late_payload, new_doc.as_slice());

        // Legacy text hello omitting `snapshot.bytes` is refused without creating an open session.
        let mut r2 = Relay::new(Policy::Open);
        let out = join(
            &mut r2,
            1,
            &json!({
                "t": "hello", "v": 1, "token": "bad", "client": "h", "hostKey": "hk",
                "snapshot": { "name": "Deck.pptx", "kind": "pptx" }
            })
            .to_string(),
        );
        assert_eq!(error_code(&out, 1).as_deref(), Some("bad-message"));
        assert!(closed(&out, 1));
        assert!(!r2.has_session(S));
    }
}
