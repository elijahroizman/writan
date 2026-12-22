//! The relay at the middle of a shared document: it puts everyone's edits in one order and hands
//! that order to everyone. It never looks inside an edit. Each client applies the same ordered
//! log the same way, so they all end up with the same document.
//!
//! This is a state machine with no sockets and no Tauri: text comes in through `handle`, and what
//! to send (or which connection to close) comes back as `Outgoing`. The LAN server in `server.rs`
//! drives it today; a cloud server can drive the same code later.
//!
//! The whole log stays in memory for as long as the session lasts, and every newcomer gets all of
//! it. A returning client that sends `since` gets only the ops after it. Compacting the log into a
//! fresh snapshot is a later step.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet, VecDeque};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use serde::{Deserialize, Serialize};
use serde_json::value::RawValue;
use sha2::{Digest, Sha256};
pub use tungstenite::{Bytes, Utf8Bytes};

use super::random::new_epoch;
use super::store::{self, Contents, Head, History, Note, Op, Record};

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
/// tries. `binary`: raw binary snapshot envelopes without base64-in-JSON inflation.
pub const FEATURES: [&str; 1] = ["binary"];

/// A member's display name is at most this many bytes.
pub const MAX_NAME: usize = 256;

/// A client id is at most this many bytes.
pub const MAX_CLIENT: usize = 128;

/// A presence payload is at most this many bytes.
pub const MAX_PRESENCE: usize = 16 * 1024;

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
    /// Something for the session's file (`store.rs`), before what comes after it here goes out.
    /// The changes aren't in here: they're in `Relay::entries`.
    Note(Note),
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
    /// Base64 text from a legacy JSON hello frame.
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
    file: FileIn,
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
    presence: Option<Box<RawValue>>,
}

/// Someone the host let in. The seat itself, which they and their agents come back with, is a
/// secret: only its hash is kept ([`hashed`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seat {
    pub name: String,
    /// The host removed them. The seat stays here, so that they're told so when they try to come
    /// back.
    pub removed: bool,
}

/// What a secret (a seat, a client key) is kept as.
pub fn hashed(secret: &str) -> String {
    let digest = Sha256::digest(secret.as_bytes());
    digest.iter().map(|b| format!("{b:02x}")).collect()
}

/// Who owns a client id that has joined this session.
struct ClaimedOwner {
    host: bool,
    /// The client key's hash.
    key: Option<String>,
    /// The hash of the seat it joined with. `None` for a copy on the host's computer.
    seat: Option<String>,
    /// The id of the last change it made, and that change's `seq`. A copy has one change out at a
    /// time, so this is the only one it can send again.
    last: Option<(String, u64)>,
}

struct Session {
    token: String,
    host_key: String,
    /// The host's client id once the host has joined, protected even if the host disconnects in
    /// `Policy::Open`.
    host_client: Option<String>,
    /// The host's client key, which its file needs as it is.
    host_client_key: String,
    snapshot: Option<Snapshot>,
    /// Each op as it appears in `welcome`, `{"seq":…,"client":…,"id":…,"base":…,"steps":…}`,
    /// kept as text so it's serialized once. Entry `i` has `seq` `i + 1`.
    log: Vec<Box<RawValue>>,
    /// What `seq` the log is at, and a name for the changes up to each, so that a copy that comes
    /// back can tell whether it followed this history or another with the same numbers.
    history: History,
    /// In the order they joined.
    members: Vec<Member>,
    /// Who was here and left, oldest first: a change in the log names only its client, so
    /// whoever joins later can still tell whose it was.
    gone: VecDeque<GoneMember>,
    /// Every client id that has joined this session and who owns it, retained across disconnects
    /// so a departed guest's attribution cannot be impersonated.
    claimed_clients: HashMap<String, ClaimedOwner>,
    /// Everyone let in, by their seat's hash.
    seats: HashMap<String, Seat>,
    /// Whether it's kept in a file, which it can go on from after the host is gone for now.
    kept: bool,
    /// How people join it, once they can: not only agents on this computer.
    code: Option<Note>,
    /// The last save of the document's file, as begun and as done.
    saved: Option<(Note, Note)>,
    /// While the host is stopping: everyone else's changes, in the order they came, to be taken
    /// if it goes on sharing after all. Each copy has one change out, so there are few.
    held: Option<Vec<(ConnId, String)>>,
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
            host_client_key: String::new(),
            snapshot: None,
            log: Vec::new(),
            history: History::new(&new_epoch(), 0),
            members: Vec::new(),
            gone: VecDeque::new(),
            claimed_clients: HashMap::new(),
            seats: HashMap::new(),
            kept: false,
            code: None,
            saved: None,
            held: None,
        }
    }

    /// Notes who has a seat, for the session's file too.
    fn let_in(&mut self, seat: &str, name: &str) -> Outgoing {
        let new = Seat {
            name: name.to_owned(),
            removed: false,
        };
        self.seats.insert(seat.to_owned(), new);
        Outgoing::Note(Note::Guest {
            seat: seat.to_owned(),
            name: name.to_owned(),
            removed: false,
        })
    }

    /// Who was let in, isn't here and can come back.
    fn away(&self) -> Vec<GonePeer<'_>> {
        let seat_of = |client: &str| self.claimed_clients.get(client)?.seat.as_ref();
        let here: Vec<&String> = self
            .members
            .iter()
            .filter_map(|m| seat_of(&m.client))
            .collect();
        let away = self.seats.iter().filter_map(|(seat, who)| {
            if who.removed || here.contains(&seat) {
                return None;
            }
            let mut theirs = self.claimed_clients.iter();
            let (client, _) = theirs.find(|(_, o)| o.seat.as_ref() == Some(seat))?;
            Some(GonePeer {
                client,
                name: &who.name,
                agent: None,
                owner: None,
            })
        });
        let mut away: Vec<_> = away.collect();
        away.sort_unstable_by_key(|p| (p.name, p.client));
        away
    }

    /// Takes in a record of its file again ([`Relay::restore`]).
    fn note(&mut self, note: &Note) {
        match note {
            Note::Guest {
                seat,
                name,
                removed,
            } => {
                let (name, removed) = (name.clone(), *removed);
                self.seats.insert(seat.clone(), Seat { name, removed });
            }
            Note::Claim { client, key, seat } => {
                let claimed = ClaimedOwner {
                    host: false,
                    key: Some(key.clone()).filter(|k| !k.is_empty()),
                    seat: Some(seat.clone()).filter(|s| !s.is_empty()),
                    last: None,
                };
                self.claimed_clients.insert(client.clone(), claimed);
            }
            Note::Code { .. } => self.code = Some(note.clone()),
            Note::Save { .. } | Note::Saved { .. } | Note::End => {}
        }
    }

    /// Forgets what a connection that's gone still had held back.
    fn let_go(&mut self, conn: ConnId) {
        if let Some(held) = &mut self.held {
            held.retain(|(c, _)| *c != conn);
        }
    }
}

/// A connection's place: the session its URL named, and once its hello is accepted, who it is.
struct Conn {
    session: String,
    /// The hash of the seat a guest was let in with.
    seat: Option<String>,
    joined: Option<Joined>,
}

struct Joined {
    client: String,
    host: bool,
}

pub struct Relay {
    policy: Policy,
    sessions: HashMap<String, Session>,
    /// Who had a seat in the sessions that paused, to tell them that when they try to come back.
    paused: HashMap<String, HashMap<String, Seat>>,
    /// Sessions paused before this relay started, which it only knows by name.
    earlier: HashSet<String>,
    conns: HashMap<ConnId, Conn>,
}

// What clients send. Parsed in two steps (the tag, then the body) because serde's tagged enums
// can't hold a RawValue.

/// Whose a change in the log is.
#[derive(Deserialize)]
struct Change {
    client: String,
    id: String,
}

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
    /// Last applied op sequence on a reconnecting client, for incremental catchup without
    /// re-downloading the document snapshot.
    #[serde(default)]
    since: Option<u64>,
    /// And which history that was: the epoch, and the name of change `since` in it.
    #[serde(default)]
    epoch: Option<String>,
    #[serde(default)]
    h: Option<String>,
    /// True when the client supports receiving binary snapshot envelopes (`BINARY_MAGIC`).
    #[serde(default)]
    binary: bool,
}

#[derive(Deserialize)]
struct SnapshotIn {
    name: String,
    kind: String,
    #[serde(default)]
    bytes: Option<String>,
    /// For the session's file only. Nobody else is told.
    #[serde(default)]
    file: FileIn,
}

/// The document's file on the host's computer, and what the host's copy runs: see `store::Head`.
#[derive(Deserialize, Default)]
struct FileIn {
    #[serde(default)]
    path: Option<String>,
    #[serde(default)]
    sha: Option<String>,
    #[serde(default)]
    engine: String,
    #[serde(default)]
    version: String,
}

/// The host is about to replace the document's file (`save`), or has (`saved`).
#[derive(Deserialize)]
struct SaveIn {
    /// Which save it is, for `noted`.
    #[serde(default)]
    id: u64,
    seq: u64,
    sha: String,
    #[serde(default)]
    old: Option<String>,
    path: String,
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

/// Whether the host's session takes no more changes from the others.
#[derive(Deserialize)]
struct HoldIn {
    on: bool,
}

/// The host removes whoever this client is, and their agents.
#[derive(Deserialize)]
struct RemoveIn {
    client: String,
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
    /// What to say on coming back, with the `h` of the last change heard since.
    epoch: &'a str,
    h: &'a str,
    #[serde(rename = "binarySnapshot", skip_serializing_if = "is_false")]
    binary_snapshot: bool,
    session: SessionInfo<'a>,
    snapshot: &'a str,
    ops: &'a [Box<RawValue>],
    peers: Vec<Peer<'a>>,
    features: &'static [&'static str],
    /// Who was here and left, so the log's changes can be put to names.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    gone: Vec<GonePeer<'a>>,
    /// For the host: everyone who was let in and isn't here, each by one of their clients.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    away: Vec<GonePeer<'a>>,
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

/// A change as the copies hear it: the log entry with its tag and its name in front.
fn op_frame(op: &Op) -> Utf8Bytes {
    let rest = &op.entry()[1..];
    let mut frame = String::with_capacity(rest.len() + 34);
    frame.push_str(r#"{"t":"op","h":""#);
    frame.push_str(op.h());
    frame.push_str("\",");
    frame.push_str(rest);
    Utf8Bytes::from(frame)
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
            paused: HashMap::new(),
            earlier: HashSet::new(),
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

    /// Every session's id and token, for the standalone relay's `--p2p` (src-tauri/relay).
    pub fn session_tokens(&self) -> Vec<(String, String)> {
        self.sessions
            .iter()
            .map(|(id, s)| (id.clone(), s.token.clone()))
            .collect()
    }

    /// Whether a session has a file it can be resumed from.
    pub fn set_kept(&mut self, session: &str, kept: bool) {
        if let Some(s) = self.sessions.get_mut(session) {
            s.kept = kept;
        }
    }

    /// People can join a session with a code from now on, which its file has.
    pub fn publish(&mut self, session: &str, code: Note) -> Vec<Outgoing> {
        let Some(s) = self.sessions.get_mut(session) else {
            return Vec::new();
        };
        s.code = Some(code.clone());
        vec![Outgoing::Note(code)]
    }

    /// How people join a session, as its file has it.
    pub fn code(&self, session: &str) -> Option<Note> {
        self.sessions.get(session)?.code.clone()
    }

    /// What a session's file has beside its head and its changes, for one that's made later than
    /// the session. The claims come before the changes, so that [`Relay::restore`] knows whose
    /// those are.
    pub fn notes(&self, session: &str) -> Vec<Note> {
        let Some(s) = self.sessions.get(session) else {
            return Vec::new();
        };
        let guests = s.seats.iter().map(|(seat, who)| Note::Guest {
            seat: seat.clone(),
            name: who.name.clone(),
            removed: who.removed,
        });
        // The host's is in the head.
        let own = |client: &String| s.host_client.as_ref() == Some(client);
        let claimed = s.claimed_clients.iter().filter(|(c, _)| !own(c));
        let claims = claimed.map(|(client, owner)| Note::Claim {
            client: client.clone(),
            key: owner.key.clone().unwrap_or_default(),
            seat: owner.seat.clone().unwrap_or_default(),
        });
        let saved = s.saved.iter().flat_map(|(begun, done)| [begun, done]);
        let rest = s.code.iter().chain(saved).cloned();
        guests.chain(claims).chain(rest).collect()
    }

    /// Makes a session again from its file, for its host to join. False when it's there already.
    pub fn restore(&mut self, contents: &Contents) -> bool {
        let head = &contents.head;
        if self.sessions.contains_key(&head.session) {
            return false;
        }
        let key = head.host_key.clone().unwrap_or_default();
        let mut s = Session::new(head.token.clone(), key);
        s.snapshot = Some(Snapshot {
            name: head.name.clone(),
            kind: head.kind.clone(),
            bytes: SnapshotBytes::Raw(Bytes::from(contents.opening.clone())),
            file: FileIn {
                path: head.path.clone(),
                sha: head.sha.clone(),
                engine: head.engine.clone(),
                version: head.version.clone(),
            },
        });
        s.history = History::new(&head.epoch, head.seq);
        s.host_client = Some(head.client.clone());
        s.host_client_key.clone_from(&head.client_key);
        s.kept = true;
        s.saved = contents.last_save();
        let host = ClaimedOwner {
            host: true,
            key: Some(hashed(&head.client_key)),
            seat: None,
            last: None,
        };
        s.claimed_clients.insert(head.client.clone(), host);
        for record in &contents.records {
            match record {
                Record::Op(op) => {
                    let (Some(_), Ok(change), Ok(entry)) = (
                        s.history.next(op.entry()),
                        serde_json::from_str::<Change>(op.entry()),
                        RawValue::from_string(op.entry().to_owned()),
                    ) else {
                        break;
                    };
                    if let Some(owner) = s.claimed_clients.get_mut(&change.client) {
                        owner.last = Some((change.id, op.seq()));
                    }
                    s.log.push(entry);
                }
                Record::Note(note) => s.note(note),
            }
        }
        // Who made the changes so far, for whoever joins next.
        for (client, owner) in &s.claimed_clients {
            let seat = owner.seat.as_ref().and_then(|seat| s.seats.get(seat));
            if let Some(seat) = seat.filter(|_| s.gone.len() < GONE_KEPT) {
                s.gone.push_back(GoneMember {
                    client: client.clone(),
                    name: seat.name.clone(),
                    agent: None,
                    owner: None,
                });
            }
        }
        self.forget(&head.session);
        self.sessions.insert(head.session.clone(), s);
        true
    }

    /// The session a connection is for, joined or not.
    pub fn session_of(&self, conn: ConnId) -> Option<&str> {
        self.conns.get(&conn).map(|c| c.session.as_str())
    }

    /// How a session's file starts, with the document as it opened, once the host brought that.
    pub fn head(&self, session: &str) -> Option<(Head, Bytes)> {
        let s = self.sessions.get(session)?;
        let snapshot = s.snapshot.as_ref()?;
        let client = s.host_client.clone()?;
        let head = Head {
            v: store::VERSION,
            session: session.to_owned(),
            epoch: s.history.epoch().to_owned(),
            seq: 0,
            engine: snapshot.file.engine.clone(),
            version: snapshot.file.version.clone(),
            kind: snapshot.kind.clone(),
            name: snapshot.name.clone(),
            token: s.token.clone(),
            client,
            client_key: s.host_client_key.clone(),
            path: snapshot.file.path.clone(),
            sha: snapshot.file.sha.clone(),
            host_key: Some(s.host_key.clone()),
        };
        Some((head, snapshot.bytes.as_raw()?))
    }

    /// A session's changes after the first `from`.
    pub fn changes(&self, session: &str, from: usize) -> impl Iterator<Item = Op> + '_ {
        let changes = self.sessions.get(session).map(|s| {
            let log = s.log.iter().zip(1..).skip(from);
            log.filter_map(|(entry, seq)| s.history.op(seq, entry.get()))
        });
        changes.into_iter().flatten()
    }

    /// The host's connection to a session.
    pub fn host_conn(&self, session: &str) -> Option<ConnId> {
        let s = self.sessions.get(session)?;
        s.members.iter().find(|m| m.host).map(|m| m.conn)
    }

    /// A new connection, for the session named in its URL. Nothing is sent until its hello.
    pub fn connect(&mut self, conn: ConnId, session: &str) {
        self.connect_guest(conn, session, None);
    }

    /// `connect` for a guest the host let in, by their seat's hash. Whether it still works is
    /// checked with their hello, so nobody who's removed meanwhile slips through.
    pub fn connect_guest(&mut self, conn: ConnId, session: &str, seat: Option<String>) {
        self.conns.insert(
            conn,
            Conn {
                session: session.to_owned(),
                seat,
                joined: None,
            },
        );
    }

    /// The host let someone in, who comes back with the seat this is the hash of.
    pub fn let_in(&mut self, session: &str, seat: &str, name: &str) -> Vec<Outgoing> {
        let Some(s) = self.sessions.get_mut(session) else {
            return Vec::new();
        };
        vec![s.let_in(seat, name)]
    }

    /// Who has a seat, by its hash.
    pub fn seat(&self, session: &str, seat: &str) -> Option<&Seat> {
        let seats = self.sessions.get(session).map(|s| &s.seats);
        seats.or_else(|| self.paused.get(session))?.get(seat)
    }

    /// The hash of the seat a client joined with, whether or not it's here now.
    pub fn seat_of(&self, session: &str, client: &str) -> Option<&str> {
        let owner = self.sessions.get(session)?.claimed_clients.get(client)?;
        owner.seat.as_deref()
    }

    /// Ends a seat: whoever has it, and their agents, are told and disconnected, and it doesn't let
    /// anyone in again. The host hears which clients they were. Nothing happens for a seat that
    /// nobody has or that has ended already.
    pub fn remove(&mut self, session: &str, seat: &str) -> Vec<Outgoing> {
        let Some(s) = self.sessions.get_mut(session) else {
            return Vec::new();
        };
        let Some(who) = s.seats.get_mut(seat) else {
            return Vec::new();
        };
        if std::mem::replace(&mut who.removed, true) {
            return Vec::new();
        }
        // First, so that it's on disk before anyone hears of it.
        let mut out = vec![Outgoing::Note(Note::Guest {
            seat: seat.to_owned(),
            name: who.name.clone(),
            removed: true,
        })];
        let theirs = |client: &str| {
            let owner = s.claimed_clients.get(client);
            owner.is_some_and(|o| o.seat.as_deref() == Some(seat))
        };
        let clients: Vec<&String> = s.claimed_clients.keys().filter(|c| theirs(c)).collect();
        let removed = json(&serde_json::json!({ "t": "removed", "clients": clients }));
        let here = s.members.iter().filter(|m| theirs(&m.client));
        let conns: Vec<ConnId> = here.map(|m| m.conn).collect();
        let host = s.members.iter().find(|m| m.host).map(|m| m.conn);
        let end = json(&serde_json::json!({ "t": "end", "reason": "removed" }));
        out.extend(conns.iter().map(|&c| Outgoing::Send(c, end.clone())));
        for conn in conns {
            out.extend(self.disconnect(conn));
            out.push(Outgoing::Close(conn));
        }
        out.extend(host.map(|h| Outgoing::Send(h, removed)));
        out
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
        // After the hello, every message is text.
        vec![error(conn, "bad-message", "Not a message the relay knows.")]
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
                Ok(op) => match self.hold_back(conn, text) {
                    Some(out) => out,
                    None => self.op(conn, op),
                },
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
            // Agents' messages to each other, which an older Writan still sends.
            "say" | "listen" => Vec::new(),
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
            // The host is about to stop: everyone else sends what they have, then says so.
            "closing" => {
                let (id, host) = self.place(conn);
                let mut out = Vec::new();
                if let Some(session) = self.sessions.get(&id).filter(|_| host) {
                    let closing = Utf8Bytes::from_static(r#"{"t":"closing"}"#);
                    broadcast(session, Some(conn), &closing, &mut out);
                }
                out
            }
            // The host closes the document, and goes on sharing it later.
            "pause" => {
                let (session, host) = self.place(conn);
                if host {
                    self.pause_session(&session)
                } else {
                    vec![error(conn, "not-host", "Only the host can pause.")]
                }
            }
            "settled" => self.settled(conn),
            // The app removes people through `Server::remove`, since its endpoints have to know too.
            "remove" => match serde_json::from_str::<RemoveIn>(text) {
                Ok(r) => {
                    let (id, host) = self.place(conn);
                    let seat = self.seat_of(&id, &r.client).filter(|_| host);
                    match seat.map(str::to_owned) {
                        Some(seat) => self.remove(&id, &seat),
                        None => Vec::new(),
                    }
                }
                Err(e) => vec![error(conn, "bad-message", &format!("Bad remove: {e}"))],
            },
            "save" | "saved" => match serde_json::from_str::<SaveIn>(text) {
                Ok(s) if s.sha.len() <= 64 => self.save(conn, s, tag.t == "saved"),
                Ok(_) => vec![error(conn, "bad-message", "Bad save.")],
                Err(e) => vec![error(conn, "bad-message", &format!("Bad save: {e}"))],
            },
            "hold" => match serde_json::from_str::<HoldIn>(text) {
                Ok(h) => self.hold(conn, h.on),
                Err(e) => vec![error(conn, "bad-message", &format!("Bad hold: {e}"))],
            },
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
        // If that copy comes back, it sends its change again.
        session.let_go(conn);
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
            return self.pause_session(&c.session);
        }
        broadcast(session, None, &leave(&joined.client), &mut out);
        out
    }

    /// Ends the session for everyone, as the host's `end` does: they're told why, then closed.
    pub fn end_session(&mut self, session: &str) -> Vec<Outgoing> {
        if !self.sessions.contains_key(session) {
            return Vec::new();
        }
        let mut out = vec![Outgoing::Note(Note::End)];
        out.extend(self.close_session(session, "end"));
        out
    }

    /// The host is gone for now: everyone is told, and closed. Its file stays, and the session goes
    /// on from it later. One that has none, or that only agents were in, ends.
    pub fn pause_session(&mut self, session: &str) -> Vec<Outgoing> {
        match self.sessions.get(session) {
            Some(s) if s.kept && s.code.is_some() => {
                self.paused.insert(session.to_owned(), s.seats.clone());
                self.close_session(session, "pause")
            }
            _ => self.end_session(session),
        }
    }

    /// Whether a session is paused, and hasn't gone on.
    pub fn is_paused(&self, session: &str) -> bool {
        self.paused.contains_key(session) || self.earlier.contains(session)
    }

    /// A session was paused before this relay started.
    pub fn expect(&mut self, session: String) {
        self.earlier.insert(session);
    }

    /// A paused session goes on, or won't after all.
    pub fn forget(&mut self, session: &str) {
        self.paused.remove(session);
        self.earlier.remove(session);
    }

    /// Whether nothing is shared, nor paused since this relay started.
    pub fn is_idle(&self) -> bool {
        self.sessions.is_empty() && self.paused.is_empty()
    }

    pub fn session_ids(&self) -> Vec<String> {
        let mut ids: Vec<String> = self.sessions.keys().cloned().collect();
        ids.sort_unstable();
        ids
    }

    fn close_session(&mut self, session: &str, how: &str) -> Vec<Outgoing> {
        let mut out = Vec::new();
        self.sessions.remove(session);
        let end = match how {
            "end" => json(&serde_json::json!({ "t": "end", "reason": "host-stopped" })),
            how => json(&serde_json::json!({ "t": how })),
        };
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
                (Policy::Registered, _) if self.is_paused(&session_id) => {
                    return refuse(
                        &mut self.conns,
                        conn,
                        "paused",
                        "The person sharing doesn't have this document open right now.",
                    )
                }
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
                        file: s.file,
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
        let client_key = hello.client_key.filter(|k| !k.is_empty());
        let key = client_key.as_deref().map(hashed);
        let mut seat = self.conns[&conn].seat.clone();
        // Nobody asks to be let in here, so a copy's own key stands for its seat.
        if self.policy == Policy::Open && !host && seat.is_none() {
            seat.clone_from(&key);
            if let Some(key) = key.as_ref().filter(|k| !session.seats.contains_key(*k)) {
                out.push(session.let_in(key, &hello.name));
            }
        }
        if let Some(seat) = &seat {
            if session.seats.get(seat).is_none_or(|s| s.removed) {
                return refuse(
                    &mut self.conns,
                    conn,
                    "removed",
                    "The person sharing removed you from this document.",
                );
            }
        }
        // Once a client id has joined this session, nobody else may claim it — live or after
        // disconnect — unless they authenticate as the host (`hostKey` for a host-owned id) or
        // present the same non-empty `clientKey` that claimed it.
        let returning = session.claimed_clients.contains_key(&hello.client);
        if let Some(owner) = session.claimed_clients.get(&hello.client) {
            let allowed = (host && owner.host)
                || matches!(
                    (&owner.key, &key),
                    (Some(a), Some(b)) if same(a, b)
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
        // A copy that comes back gets only what it missed, if it followed this history: the same
        // epoch, and the same change with that number, whose name covers all those before it.
        // From another history, or past the end of this one, it can't go on (`startOver` in
        // session.ts). One from before there were names has only the number.
        let seq = session.history.last();
        let followed = match (hello.since, &hello.epoch) {
            (Some(since), Some(epoch)) => {
                epoch == session.history.epoch()
                    && hello.h.is_some()
                    && session.history.name(since) == hello.h
            }
            (Some(since), None) => !returning || since <= seq,
            (None, _) => true,
        };
        if !followed {
            return refuse(
                &mut self.conns,
                conn,
                "resync-required",
                "Too many changes happened while you were disconnected. Rejoin to catch up.",
            );
        }
        let since = hello.since.filter(|_| returning || hello.epoch.is_some());
        if let Some(i) = session
            .members
            .iter()
            .position(|m| m.client == hello.client)
        {
            let old = session.members.remove(i);
            session.let_go(old.conn);
            self.conns.remove(&old.conn);
            out.push(Outgoing::Close(old.conn));
            broadcast(session, None, &leave(&old.client), &mut out);
        }

        // The host's first copy is in the head.
        let claimed = session.claimed_clients.get(&hello.client);
        let claims =
            claimed.is_none_or(|c| c.seat != seat) && !(host && session.host_client.is_none());
        if claims {
            out.push(Outgoing::Note(Note::Claim {
                client: hello.client.clone(),
                key: key.clone().unwrap_or_default(),
                seat: seat.clone().unwrap_or_default(),
            }));
        }
        session
            .claimed_clients
            .entry(hello.client.clone())
            .and_modify(|c| c.seat.clone_from(&seat))
            .or_insert(ClaimedOwner {
                host,
                key,
                seat,
                last: None,
            });

        if host {
            session.host_client = Some(hello.client.clone());
            session.host_client_key = client_key.unwrap_or_default();
        }

        // Back again: not gone any more.
        session.gone.retain(|g| g.client != hello.client);

        let owner = owner_of(hello.agent.as_deref(), hello.owner.as_deref());
        // An agent keeps its own color (Claude's clay…) even if someone has it: its logo and
        // name tell it apart.
        let color = if hello.agent.is_some() && is_color(&hello.color) {
            hello.color.clone()
        } else {
            pick_color(&session.members, &hello.color)
        };
        let snapshot = session.snapshot.as_ref().expect("set above");
        // `since` is at most the log's length (checked above).
        let (welcome_snapshot_raw, welcome_snapshot_text, welcome_ops) = match since {
            Some(since_seq) => (None, Cow::Borrowed(""), &session.log[since_seq as usize..]),
            None => match hello.binary.then(|| snapshot.bytes.as_raw()).flatten() {
                Some(raw) => (Some(raw), Cow::Borrowed(""), &session.log[..]),
                None => (None, snapshot.bytes.to_base64(), &session.log[..]),
            },
        };
        let welcome_header = json_string(&Welcome {
            t: "welcome",
            v: VERSION,
            client: &hello.client,
            color: &color,
            host,
            seq,
            epoch: session.history.epoch(),
            h: &session.history.name(seq).unwrap_or_default(),
            binary_snapshot: welcome_snapshot_raw.is_some(),
            session: SessionInfo {
                name: &snapshot.name,
                kind: &snapshot.kind,
            },
            snapshot: &welcome_snapshot_text,
            ops: welcome_ops,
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
                    presence: m.presence.as_deref(),
                })
                .collect(),
            features: &FEATURES,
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
            away: host.then(|| session.away()).unwrap_or_default(),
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
        // A copy that lost its connection before it heard its change back sends it again. Applied
        // twice, a new paragraph would be there twice, so it only hears where the change went.
        let last = session.claimed_clients.get_mut(client).map(|c| &mut c.last);
        if let Some(Some((id, seq))) = &last {
            if *id == op.id {
                let entry = session.log[*seq as usize - 1].get();
                let op = session.history.op(*seq, entry);
                return op
                    .map(|op| Outgoing::Send(conn, op_frame(&op)))
                    .into_iter()
                    .collect();
            }
        }
        let seq = session.history.last() + 1;
        if let Some(last) = last {
            *last = Some((op.id.clone(), seq));
        }
        let entry = json_string(&OpEntry {
            seq,
            client,
            id: &op.id,
            base: op.base,
            steps: op.steps,
        });
        let named = session.history.next(&entry);
        let frame = op_frame(&named.expect("the entry just made is the next"));
        let mut out = Vec::with_capacity(session.members.len());
        broadcast(session, None, &frame, &mut out);
        session
            .log
            .push(RawValue::from_string(entry).expect("serialized above"));
        out
    }

    /// Keeps a change for later while the host is stopping, unless it's the host's own: `None`
    /// when it counts now. A copy has one change out at a time, so one that sends another isn't
    /// Writan's, and is let go before it can fill the memory.
    fn hold_back(&mut self, conn: ConnId, text: &str) -> Option<Vec<Outgoing>> {
        let (id, host) = self.place(conn);
        let session = self.sessions.get_mut(&id).filter(|_| !host)?;
        let held = session.held.as_mut()?;
        if held.iter().any(|(c, _)| *c == conn) {
            let mut out = self.disconnect(conn);
            out.push(Outgoing::Close(conn));
            return Some(out);
        }
        held.push((conn, text.to_owned()));
        Some(Vec::new())
    }

    /// Tells the host that a copy has nothing left to send.
    fn settled(&self, conn: ConnId) -> Vec<Outgoing> {
        let c = &self.conns[&conn];
        let client = &c.joined.as_ref().expect("joined").client;
        let host = self
            .sessions
            .get(&c.session)
            .and_then(|s| s.members.iter().find(|m| m.host));
        let text = json(&serde_json::json!({ "t": "settled", "client": client }));
        host.map(|h| Outgoing::Send(h.conn, text))
            .into_iter()
            .collect()
    }

    /// The host has what it will save, so nobody else's change may count from here on (`on`): it
    /// would look taken and not be in the file. Or it goes on sharing after all, and the changes
    /// that came meanwhile count now. The answer to `on` comes after every change before it.
    fn hold(&mut self, conn: ConnId, on: bool) -> Vec<Outgoing> {
        let (id, host) = self.place(conn);
        let Some(session) = self.sessions.get_mut(&id).filter(|_| host) else {
            return Vec::new();
        };
        if on {
            session.held.get_or_insert_default();
            return vec![Outgoing::Send(
                conn,
                Utf8Bytes::from_static(r#"{"t":"held"}"#),
            )];
        }
        let held = session.held.take().unwrap_or_default();
        held.iter()
            .flat_map(|(conn, text)| self.handle(*conn, text))
            .collect()
    }

    /// The host's file is about to be replaced, which it may do once it hears `noted`, or was.
    fn save(&mut self, conn: ConnId, s: SaveIn, done: bool) -> Vec<Outgoing> {
        if !self.place(conn).1 {
            return vec![error(conn, "not-host", "Only the host saves.")];
        }
        let SaveIn {
            id,
            seq,
            sha,
            old,
            path,
        } = s;
        if done {
            let saved = Note::Saved { seq, sha, path };
            let id = self.place(conn).0;
            if let Some(s) = self.sessions.get_mut(&id) {
                s.saved = Some((saved.begun(), saved.clone()));
            }
            return vec![Outgoing::Note(saved)];
        }
        let noted = json(&serde_json::json!({ "t": "noted", "id": id }));
        vec![
            Outgoing::Note(Note::Save {
                seq,
                sha,
                old,
                path,
            }),
            Outgoing::Send(conn, noted),
        ]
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
        self.sessions.get(session).map(|s| {
            (
                s.history.last(),
                s.log.len(),
                s.members.len(),
                s.host_client.clone(),
            )
        })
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
        let name = r.changes(S, 0).next().unwrap().h().to_owned();
        let want = json!({ "t": "op", "h": name, "seq": 1, "client": "g", "id": "x1", "base": 0, "steps": { "k": [1, 2] } });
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
        join(&mut r, 2, &agent_hello("a", "Ada"));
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
        let out = join(&mut r, 4, &agent_hello("a", "Ada"));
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
        let out: Vec<_> = r
            .session_ids()
            .iter()
            .flat_map(|id| r.end_session(id))
            .collect();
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

    fn agent_hello(client: &str, owner: &str) -> String {
        json!({
            "t": "hello", "v": 1, "token": "tok", "client": client, "name": "Claude", "color": "#D97757",
            "agent": "claude", "owner": owner,
        })
        .to_string()
    }

    /// An older Writan's agent says it listens, sends messages and turns them off, and its person's
    /// copy may too. None of it reaches anyone or costs the connection.
    #[test]
    fn an_older_copys_chat_is_ignored() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        let agent = agent_hello("a", "Eli").replace("}", r#","listens":true}"#);
        let out = join(&mut r, 2, &agent);
        // Not offered, so its agents are told that messages don't work here.
        assert_eq!(to(&out, 2)[0]["features"], json!(["binary"]));
        assert!(to(&out, 1)[0].get("listens").is_none());

        for conn in [1, 2] {
            for frame in [
                r#"{"t":"say","text":"I'll take the intro."}"#,
                r#"{"t":"say","text":"Just you","to":["h"]}"#,
                r#"{"t":"say"}"#,
                r#"{"t":"listen","on":false}"#,
            ] {
                assert_eq!(r.handle(conn, frame), Vec::new(), "{frame}");
                assert!(r.is_connected(conn));
            }
        }
        // Whoever joins later gets none of it, and the older copy's changes still arrive.
        let out = join(&mut r, 3, &guest_hello("g"));
        assert!(to(&out, 3)[0].get("said").is_none());
        let out = r.handle(2, r#"{"t":"op","id":"o1","base":0,"steps":[1]}"#);
        assert_eq!(to(&out, 3)[0]["client"], "a");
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
    fn a_host_that_stops_hears_when_everyone_is_done() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        join(&mut r, 2, &guest_hello("g"));
        let out = r.handle(1, r#"{"t":"closing"}"#);
        assert_eq!(to(&out, 2), vec![json!({ "t": "closing" })]);
        assert!(to(&out, 1).is_empty());
        let out = r.handle(2, r#"{"t":"settled"}"#);
        assert_eq!(to(&out, 1), vec![json!({ "t": "settled", "client": "g" })]);
        // Only the host can ask, or hold changes back.
        assert!(r.handle(2, r#"{"t":"closing"}"#).is_empty());
        assert!(r.handle(2, r#"{"t":"hold","on":true}"#).is_empty());
        let op = |id: &str| format!(r#"{{"t":"op","id":"{id}","base":0,"steps":[]}}"#);
        assert_eq!(to(&r.handle(2, &op("g:1")), 1)[0]["seq"], 1);
    }

    #[test]
    fn changes_made_while_the_host_stops_wait_for_its_decision() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        join(&mut r, 2, &guest_hello("a"));
        join(&mut r, 3, &guest_hello("b"));
        let op = |id: &str| format!(r#"{{"t":"op","id":"{id}","base":0,"steps":[]}}"#);
        let held = r.handle(1, r#"{"t":"hold","on":true}"#);
        assert_eq!(to(&held, 1), vec![json!({ "t": "held" })]);
        assert!(r.handle(2, &op("a:1")).is_empty());
        assert!(r.handle(3, &op("b:1")).is_empty());
        // The host's own still count.
        assert_eq!(to(&r.handle(1, &op("h:1")), 2)[0]["seq"], 1);
        // One of them goes meanwhile: it sends its change again if it comes back.
        r.disconnect(3);
        // It goes on sharing.
        let out = r.handle(1, r#"{"t":"hold","on":false}"#);
        let seen = to(&out, 1);
        assert_eq!(seen.len(), 1);
        assert_eq!(
            (&seen[0]["id"], &seen[0]["seq"]),
            (&json!("a:1"), &json!(2))
        );
        assert_eq!(to(&r.handle(2, &op("a:2")), 1)[0]["seq"], 3);
    }

    #[test]
    fn a_change_held_back_goes_with_its_connection() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        let hello = |client: &str| {
            let mut m: Value = serde_json::from_str(&guest_hello(client)).unwrap();
            m["clientKey"] = json!("k");
            m.to_string()
        };
        let op = |id: &str| format!(r#"{{"t":"op","id":"{id}","base":0,"steps":[]}}"#);
        let held = |r: &Relay| r.sessions[S].held.as_ref().unwrap().len();
        join(&mut r, 2, &hello("g"));
        r.handle(1, r#"{"t":"hold","on":true}"#);
        r.handle(2, &op("g:1"));
        // A bad connection: it comes back again and again, and sends the same change each time.
        for conn in 3..20 {
            if conn % 2 == 0 {
                r.disconnect(conn - 1);
            }
            join(&mut r, conn, &hello("g"));
            r.handle(conn, &op("g:1"));
            assert_eq!(held(&r), 1);
        }
        // Nor can one connection pile them up.
        let out = r.handle(19, &op("g:2"));
        assert!(closed(&out, 19));
        assert_eq!(held(&r), 0);
        assert!(r.handle(1, r#"{"t":"hold","on":false}"#).is_empty());
    }

    #[test]
    fn a_change_sent_again_counts_once() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        join(&mut r, 2, &guest_hello("g"));
        let change = r#"{"t":"op","id":"g:1","base":0,"steps":["new paragraph"]}"#;
        let first = r.handle(2, change);
        // The host's own, with the same id: another client's isn't the same change.
        r.handle(1, r#"{"t":"op","id":"g:1","base":1,"steps":[]}"#);
        // Only its sender hears it again, exactly as before.
        let again = r.handle(2, change);
        assert_eq!(to(&again, 2), to(&first, 2));
        assert!(to(&again, 1).is_empty());
        assert_eq!(r.debug_session_state(S).unwrap().0, 2);
        // The next is new.
        let next = r.handle(2, r#"{"t":"op","id":"g:2","base":1,"steps":[]}"#);
        assert_eq!(to(&next, 1)[0]["seq"], 3);
    }

    #[test]
    fn a_change_sent_again_after_coming_back_counts_once() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        let hello = |since: Option<u64>| {
            let mut m: Value = serde_json::from_str(&guest_hello("g")).unwrap();
            m["clientKey"] = json!("k");
            m["since"] = json!(since);
            m.to_string()
        };
        join(&mut r, 2, &hello(None));
        let change = r#"{"t":"op","id":"g:1","base":0,"steps":["new paragraph"]}"#;
        r.handle(2, change);
        r.disconnect(2);
        join(&mut r, 3, &hello(Some(0)));
        let again = r.handle(3, change);
        assert_eq!(to(&again, 3)[0]["seq"], 1);
        assert_eq!(r.debug_session_state(S).unwrap().0, 1);
    }

    #[test]
    fn only_a_copy_of_this_history_can_go_on() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        let guest =
            json!({ "t": "hello", "v": 1, "token": "tok", "client": "g", "clientKey": "gk" });
        let out = join(&mut r, 2, &guest.to_string());
        let first = &to(&out, 2)[0];
        // Before any change, the name is the epoch.
        assert_eq!(first["h"], first["epoch"]);
        let epoch = first["epoch"].as_str().unwrap().to_owned();
        let mut names = vec![epoch.clone()];
        for i in 1..=3 {
            let op = format!(r#"{{"t":"op","id":"o{i}","base":0,"steps":[{i}]}}"#);
            let heard = to(&r.handle(1, &op), 2).remove(0);
            assert_eq!(heard["seq"], i);
            names.push(heard["h"].as_str().unwrap().to_owned());
        }
        // The same ones the session's file has.
        let kept: Vec<_> = r.changes(S, 0).map(|op| op.h().to_owned()).collect();
        assert_eq!(kept, names[1..]);

        let mut conn = 2;
        let mut back = |r: &mut Relay, since: u64, epoch: &str, h: Option<&str>| {
            conn += 1;
            let mut hello = guest.clone();
            hello["since"] = json!(since);
            hello["epoch"] = json!(epoch);
            hello["h"] = json!(h);
            let out = join(r, conn, &hello.to_string());
            (closed(&out, conn), to(&out, conn).remove(0))
        };
        for (since, name) in (0..).zip(&names) {
            let (gone, w) = back(&mut r, since, &epoch, Some(name));
            assert!(!gone, "{since}");
            assert_eq!(
                (w["snapshot"].as_str(), &w["h"]),
                (Some(""), &json!(names[3]))
            );
            let ops = w["ops"].as_array().unwrap();
            assert_eq!(ops.len() as u64, 3 - since);
        }
        for (since, epoch, h) in [
            // Another epoch, though the change has the same name.
            (3, "0123456789abcdef", Some(names[3].as_str())),
            // The same number, but another change; a number that hasn't come; and no name.
            (2, &epoch, Some(names[3].as_str())),
            (4, &epoch, Some(names[3].as_str())),
            (2, &epoch, None),
        ] {
            let (gone, w) = back(&mut r, since, epoch, h);
            assert!(gone);
            assert_eq!(w["code"], "resync-required", "{since} {epoch} {h:?}");
        }
        // The names say enough: whose copy it was may be lost.
        let mut stranger = guest.clone();
        (stranger["client"], stranger["since"]) = ("new".into(), 2.into());
        (stranger["epoch"], stranger["h"]) = (names[0].as_str().into(), names[2].as_str().into());
        let out = join(&mut r, 90, &stranger.to_string());
        let w = to(&out, 90).remove(0);
        assert_eq!(
            (w["snapshot"].as_str(), w["ops"].as_array().unwrap().len()),
            (Some(""), 1)
        );
    }

    #[test]
    fn a_change_sent_again_is_heard_with_its_name() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        let change = r#"{"t":"op","id":"h:1","base":0,"steps":[1]}"#;
        let first = to(&r.handle(1, change), 1);
        r.handle(1, r#"{"t":"presence","data":1}"#);
        assert_eq!(to(&r.handle(1, change), 1), first);
        assert_eq!(first[0]["h"].as_str().unwrap().len(), 16);
    }

    #[test]
    fn returning_client_with_since_gets_only_newer_ops() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        let keyed_guest = json!({
            "t": "hello", "v": 1, "token": "tok", "client": "g", "name": "Guest",
            "color": "#0f0", "clientKey": "gk",
        });
        join(&mut r, 2, &keyed_guest.to_string());
        for i in 1..=5u64 {
            r.handle(
                1,
                &format!(r#"{{"t":"op","id":"o{i}","base":{},"steps":[{i}]}}"#, i - 1),
            );
        }

        // Reconnecting with `since` inside the log: no snapshot, only the ops after it.
        let mut back = keyed_guest.clone();
        back["since"] = json!(3);
        let out = join(&mut r, 3, &back.to_string());
        let w = &to(&out, 3)[0];
        assert_eq!(w["t"], "welcome");
        assert_eq!(w["snapshot"], "");
        let ops = w["ops"].as_array().unwrap();
        assert_eq!(ops.len(), 2);
        assert_eq!(ops[0]["seq"], 4);
        assert_eq!(ops[1]["seq"], 5);

        // `since` at the end of the log: nothing to catch up on.
        back["since"] = json!(5);
        let out = join(&mut r, 4, &back.to_string());
        assert!(to(&out, 4)[0]["ops"].as_array().unwrap().is_empty());

        // `since` past the log is refused instead of diverging.
        back["since"] = json!(6);
        let out = join(&mut r, 5, &back.to_string());
        assert_eq!(error_code(&out, 5).as_deref(), Some("resync-required"));
        assert!(closed(&out, 5));

        // A newcomer's `since` is ignored: it gets the snapshot and the whole log.
        let out = join(
            &mut r,
            6,
            &json!({ "t": "hello", "v": 1, "token": "tok", "client": "new", "since": 4 })
                .to_string(),
        );
        let w = &to(&out, 6)[0];
        assert_eq!(w["snapshot"], "AAAA");
        assert_eq!(w["ops"].as_array().unwrap().len(), 5);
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

        // After the hello, a binary frame is refused.
        let frame = encode_binary_envelope(r#"{"t":"compact","seq":1}"#, &[1, 2, 3]);
        let out = r.handle_binary(1, &frame);
        assert_eq!(error_code(&out, 1).as_deref(), Some("bad-message"));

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

    fn hello_as(client: &str, name: &str, agent: Option<&str>) -> String {
        json!({
            "t": "hello", "v": 1, "token": "tok", "client": client, "clientKey": format!("key-{client}"),
            "name": name, "color": "#0f0", "agent": agent, "owner": agent.map(|_| name),
        })
        .to_string()
    }

    /// Ada shares with two people called Lee, one with an agent.
    fn two_lees(policy: Policy) -> Relay {
        let mut r = Relay::new(policy);
        r.register(S, "tok", "hk");
        join(&mut r, 1, &host_hello("host"));
        for (seat, conn, client, agent) in [
            ("s1", 2, "lee", None),
            ("s1", 3, "lees", Some("claude")),
            ("s2", 4, "other", None),
        ] {
            if agent.is_none() {
                r.let_in(S, seat, "Lee");
            }
            r.connect_guest(conn, S, Some(seat.into()));
            let out = r.handle(conn, &hello_as(client, "Lee", agent));
            assert_eq!(to(&out, conn)[0]["t"], "welcome");
        }
        r
    }

    fn remove(client: &str) -> String {
        json!({ "t": "remove", "client": client }).to_string()
    }

    #[test]
    fn someone_removed_goes_with_their_agents_and_stays_away() {
        for policy in [Policy::Registered, Policy::Open] {
            let mut r = two_lees(policy);
            // Only the host removes people.
            assert!(r.handle(4, &remove("lee")).is_empty());
            let out = r.handle(1, &remove("lee"));
            let first = Outgoing::Note(Note::Guest {
                seat: "s1".into(),
                name: "Lee".into(),
                removed: true,
            });
            assert_eq!(out[0], first);
            let end = json!({ "t": "end", "reason": "removed" });
            for conn in [2, 3] {
                assert_eq!(to(&out, conn)[0], end);
                assert!(out.contains(&Outgoing::Close(conn)) && !r.is_connected(conn));
            }
            // The other Lee only sees them go, and the host hears who it was.
            let left = |m: &Value| m["t"] == "leave" && m["client"] != "other";
            assert!(to(&out, 4).iter().all(left) && to(&out, 4).len() == 2);
            let mut clients = to(&out, 1).pop().unwrap()["clients"].clone();
            clients
                .as_array_mut()
                .unwrap()
                .sort_by_key(Value::to_string);
            assert_eq!(clients, json!(["lee", "lees"]));
            // Nothing more of theirs counts, and removing them again does nothing.
            let op = r#"{"t":"op","id":"a:1","base":0,"steps":[1]}"#;
            assert!(r.handle(2, op).is_empty());
            assert!(r.handle(1, &remove("lee")).is_empty());
            assert!(r.remove(S, "nobody's").is_empty());
            assert_eq!(to(&r.handle(4, op), 1)[0]["seq"], 1);

            // Neither they nor an agent of theirs comes back with the seat, even when it was let
            // through just before, nor after the host was away.
            if policy == Policy::Open {
                r.disconnect(1);
                join(&mut r, 5, &host_hello("host"));
            }
            for (conn, client, agent) in [(6, "lee", None), (7, "new", Some("claude"))] {
                r.connect_guest(conn, S, Some("s1".into()));
                let out = r.handle(conn, &hello_as(client, "Lee", agent));
                assert_eq!(to(&out, conn)[0]["code"], "removed");
                assert_eq!(out.last(), Some(&Outgoing::Close(conn)));
            }
            // With a new one they're anyone else.
            r.let_in(S, "s3", "Lee");
            r.connect_guest(8, S, Some("s3".into()));
            let out = r.handle(8, &hello_as("lee", "Lee", None));
            assert_eq!(to(&out, 8)[0]["t"], "welcome");
            assert_eq!(r.seat_of(S, "lee"), Some("s3"));
        }
    }

    #[test]
    fn someone_away_is_removed_too() {
        let mut r = two_lees(Policy::Registered);
        r.disconnect(2);
        r.disconnect(3);
        let out = r.handle(1, &remove("lee"));
        assert_eq!(out.len(), 2, "{out:?}");
        assert_eq!(to(&out, 1)[0]["t"], "removed");
        r.connect_guest(6, S, Some("s1".into()));
        let out = r.handle(6, &hello_as("lee", "Lee", None));
        assert_eq!(to(&out, 6)[0]["code"], "removed");
    }

    #[test]
    fn a_change_held_back_goes_with_whoever_is_removed() {
        let mut r = two_lees(Policy::Registered);
        r.handle(1, r#"{"t":"hold","on":true}"#);
        for conn in [2, 4] {
            let op = json!({ "t": "op", "id": format!("{conn}:1"), "base": 0, "steps": [1] });
            r.handle(conn, &op.to_string());
        }
        r.handle(1, &remove("lee"));
        let out = r.handle(1, r#"{"t":"hold","on":false}"#);
        let taken: Vec<Value> = to(&out, 1).into_iter().filter(|m| m["t"] == "op").collect();
        assert_eq!(taken.len(), 1);
        assert_eq!(taken[0]["client"], "other");
    }

    /// On a relay where nobody asks to be let in, a copy's own key is its seat.
    #[test]
    fn an_open_relays_guests_can_be_removed() {
        let mut r = Relay::new(Policy::Open);
        join(&mut r, 1, &host_hello("host"));
        join(&mut r, 2, &hello_as("lee", "Lee", None));
        let out = r.handle(1, &remove("lee"));
        assert_eq!(to(&out, 2)[0]["reason"], "removed");
        let out = join(&mut r, 3, &hello_as("lee", "Lee", None));
        assert_eq!(to(&out, 3)[0]["code"], "removed");
    }
}
