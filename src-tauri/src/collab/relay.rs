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

use super::names::{Name, Names};
use super::store::{self, AsGuest, Contents, Head, History, Note};
use super::turns::{Keys, Place, Step, Voter};
pub use handover::{Offer, Passed};
pub use roster::{known, passed_from, Next, AWAY, NEXT};

#[path = "handover.rs"]
mod handover;
#[path = "roster.rs"]
mod roster;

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
    /// The changes aren't in here: they're in `Relay::changes`.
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

/// Where a session got a code, so people elsewhere may know the way in.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Ways {
    pub internet: bool,
    pub nearby: bool,
}

/// Whether someone may come in with a seat, by its hash, once a session with these notes in its file is open.
pub fn lets_in(notes: &[Note], seat: &str) -> bool {
    let mut session = Session::new(String::new(), String::new());
    for note in notes {
        session.take_note(note.clone());
    }
    session.seats.get(seat).is_some_and(|who| !who.removed)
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
    /// Its Writan can have the session when the host leaves (`handover.rs`): an app, that keeps a copy.
    can_host: bool,
    /// Where that can be reached, once it said so (`roster.rs`).
    at: Option<Voter>,
    /// The last it was told of who counts.
    told: u64,
}

/// Someone the host let in. The seat itself, which they and their agents come back with, is a
/// secret: only its hash is kept ([`hashed`]).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Seat {
    pub name: String,
    /// The host removed them. The seat stays here, so that they're told so when they try to come
    /// back.
    pub removed: bool,
    /// The hash of the seat the document's owner gave them, where someone else has the session.
    pub first: Option<String>,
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
    /// For a person: the color they had last, which stays theirs while they're away.
    color: Option<String>,
    /// The id of the last change it made, and that change's `seq`. A copy has one change out at a
    /// time, so this is the only one it can send again.
    last: Option<(String, u64)>,
    /// How many were here before it: who joined first has the session next.
    nth: u64,
}

struct Session {
    token: String,
    host_key: String,
    /// The host's client id once the host has joined, protected even if the host disconnects in
    /// `Policy::Open`.
    host_client: Option<String>,
    snapshot: Option<Snapshot>,
    /// Each op as it appears in `welcome`, `{"seq":…,"client":…,"id":…,"base":…,"steps":…}`,
    /// kept as text so it's serialized once. Entry `i` has `seq` `i + 1`.
    log: Vec<Box<RawValue>>,
    seq: u64,
    /// The name of the history up to each change in the log, which its copies hear with it.
    history: History,
    /// What the changes in the log are called: none is taken twice.
    names: Names,
    /// It went on after its host's Writan closed the document, or stopped.
    resumed: bool,
    /// It's in a file, so it can go on after a pause. `server.rs` says so.
    kept: bool,
    ways: Ways,
    /// Whether whoever has it lets AI agents in, once their page said.
    agents: Option<bool>,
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
    /// While the host is stopping: everyone else's changes, in the order they came, to be taken
    /// if it goes on sharing after all. Each copy has one change out, so there are few.
    held: Option<Vec<(ConnId, String)>>,
    /// The host's page asked for that. It's so too while someone is asked to have the session (`handing`).
    holds: bool,
    /// The last save of the document's file, and those begun since.
    saves: Vec<Note>,
    /// The seat of whoever shared the document, when they left and someone else has the session.
    owner: Option<String>,
    /// Then the host's `Seat::first`: they were let in like anyone.
    host_first: Option<String>,
    /// Someone was asked to have it.
    handing: Option<handover::Handing>,
    /// Someone proved a later turn to the owner while others were here (`Relay::is_elsewhere`).
    claimed: bool,
    /// It went on for whoever came to it, and nobody here has asked for it yet.
    alone: bool,
    /// Someone was removed since the turn it's in ([`Session::turn_after_removal`]).
    is_due: bool,
    /// Someone else has it, as soon as the file here says so.
    leaving: Option<Passed>,
    /// Where it is in the turn it has here, for others.
    at: Place,
    /// For someone who has it for its owner: their own copy, and the way to the owner.
    guest: Option<AsGuest>,
    /// Where this computer can be reached for it.
    to: Option<String>,
    /// Who counts if it's lost, as everyone heard it last, and when this began: the numbers go up from there, so that they
    /// also do when Writan starts again.
    said: Option<roster::Said>,
    started: u64,
    /// Whose connection was lost a moment ago.
    missing: Vec<roster::Missing>,
}

struct GoneMember {
    client: String,
    name: String,
    agent: Option<String>,
    owner: Option<String>,
    host: bool,
}

impl Session {
    fn new(token: String, host_key: String) -> Self {
        Self {
            token,
            host_key,
            host_client: None,
            snapshot: None,
            log: Vec::new(),
            seq: 0,
            history: History::new(store::new_epoch()),
            names: Names::default(),
            resumed: false,
            kept: false,
            ways: Ways::default(),
            agents: None,
            members: Vec::new(),
            gone: VecDeque::new(),
            claimed_clients: HashMap::new(),
            seats: HashMap::new(),
            held: None,
            holds: false,
            saves: Vec::new(),
            owner: None,
            host_first: None,
            handing: None,
            leaving: None,
            claimed: false,
            alone: false,
            is_due: false,
            at: Place::default(),
            guest: None,
            to: None,
            said: None,
            started: std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map_or(0, |t| t.as_millis() as u64),
            missing: Vec::new(),
        }
    }

    /// Notes who has a seat, for the session's file too.
    fn let_in(&mut self, seat: &str, name: &str) -> Outgoing {
        let new = Seat {
            name: name.to_owned(),
            removed: false,
            first: None,
        };
        self.seats.insert(seat.to_owned(), new);
        Outgoing::Note(Note::Guest {
            seat: seat.to_owned(),
            name: name.to_owned(),
            removed: false,
            first: None,
        })
    }

    /// Takes a change from the session's file.
    fn take_kept(&mut self, entry: String) {
        self.seq += 1;
        self.history.push(&entry);
        let entry = RawValue::from_string(entry).expect("read as JSON");
        self.log.push(entry);
    }

    /// Finds the last change of each client in the log, and what they're all called. Without this, one that's sent again
    /// because its answer was lost would be taken twice.
    fn know_changes(&mut self) {
        #[derive(Deserialize)]
        struct Whose<'a> {
            client: String,
            id: String,
            #[serde(borrow)]
            steps: &'a RawValue,
            #[serde(borrow, default)]
            was: Option<&'a RawValue>,
        }
        for (i, entry) in self.log.iter().enumerate() {
            if let Ok(w) = serde_json::from_str::<Whose>(entry.get()) {
                if let Some(name) = Name::new(&w.client, w.was, w.steps) {
                    self.names.add(name);
                }
                if let Some(owner) = self.claimed_clients.get_mut(&w.client) {
                    owner.last = Some((w.id, i as u64 + 1));
                }
            }
        }
    }

    /// Takes one of the file's notes: who may come back, who may not, and what the changes' client
    /// ids are called.
    fn take_note(&mut self, note: Note) {
        match note {
            Note::Guest {
                seat,
                name,
                removed,
                first,
            } => {
                let who = Seat {
                    name,
                    removed,
                    first,
                };
                self.seats.insert(seat, who);
                self.is_due |= removed;
            }
            Note::Claim {
                client,
                key,
                seat,
                name,
                agent,
                host,
            } => {
                let seat = Some(seat).filter(|s| !s.is_empty());
                let whose = seat.as_ref().and_then(|s| self.seats.get(s));
                let owner = agent.as_ref().and(whose).map(|s| s.name.clone());
                self.was_here(GoneMember {
                    client: client.clone(),
                    name,
                    agent,
                    owner,
                    host,
                });
                // It may be claimed again with another seat, and then its last change is still its.
                let before = self.claimed_clients.remove(&client);
                let nth = before
                    .as_ref()
                    .map_or(self.claimed_clients.len() as u64, |c| c.nth);
                let last = before.and_then(|c| c.last);
                let client_id = client.clone();
                self.claimed_clients.insert(
                    client,
                    ClaimedOwner {
                        host,
                        key: Some(key).filter(|k| !k.is_empty()),
                        seat,
                        color: None,
                        last,
                        nth,
                    },
                );
                if host {
                    self.host_client = Some(client_id);
                }
            }
            Note::Owner { seat } => self.owner = Some(seat),
            Note::Way { internet: true } => self.ways.internet = true,
            Note::Way { internet: false } => self.ways.nearby = true,
            Note::Save { .. } | Note::Saved { .. } => self.saving(&note),
            // It says who was let in, except to the owner: nobody comes in or is removed while someone else
            // has it, whatever they say.
            Note::Offer(offer) => {
                (self.token, self.host_key) = (offer.token, offer.host_key);
                let back = !offer.notes.iter().any(|n| matches!(n, Note::Owner { .. }));
                let own = std::mem::take(&mut self.seats);
                self.claimed_clients.clear();
                (self.owner, self.host_client) = (None, None);
                self.host_first = offer.to;
                offer.notes.into_iter().for_each(|n| self.take_note(n));
                if back && !own.is_empty() {
                    self.seats = own;
                } else {
                    self.know_again(own);
                }
                self.know_owner();
            }
            Note::Turn(Step::Held(place)) => (self.at, self.is_due) = (place, false),
            // (It isn't here any more then, and comes back with a turn that's held.)
            Note::Passed(_) | Note::Turn(_) => {}
            Note::Back { .. } | Note::End => {}
        }
    }

    /// The document's file is about to be saved, or was. Only a save to another file says which, and the ones
    /// after it are to that.
    fn saving(&mut self, note: &Note) {
        let Note::Saved { seq, sha, path } = note else {
            return self.saves.push(note.clone());
        };
        let before = self.saves.iter().find_map(|n| match n {
            Note::Saved { path, .. } => path.clone(),
            _ => None,
        });
        let (seq, sha, path) = (*seq, sha.clone(), path.clone().or(before));
        let begun = Note::Save {
            seq,
            sha: sha.clone(),
            old: None,
            path: path.clone(),
        };
        self.saves = vec![begun, Note::Saved { seq, sha, path }];
    }

    /// Whether the host removed whoever `client` was.
    fn is_removed(&self, client: &str) -> bool {
        let claim = self.claimed_clients.get(client);
        let seat = claim.and_then(|c| self.seats.get(c.seat.as_ref()?));
        seat.is_some_and(|s| s.removed)
    }

    /// Lists someone among those who left, as the last.
    fn was_here(&mut self, who: GoneMember) {
        self.gone.retain(|g| g.client != who.client);
        if self.gone.len() == GONE_KEPT {
            self.gone.pop_front();
        }
        self.gone.push_back(who);
    }

    /// The client id of the person an agent joined through: whoever has the seat it came with, here
    /// or, while they reconnect, gone. The others get this and never the seat, which is a secret.
    fn person_of(&self, agent: &str) -> Option<&str> {
        let Some(seat) = &self.claimed_clients.get(agent)?.seat else {
            // From the host's computer.
            return self.host_client.as_deref();
        };
        let here = self.members.iter().map(|m| (&m.client, &m.agent));
        let gone = self.gone.iter().map(|g| (&g.client, &g.agent));
        // The latest, in case they came back as a new copy.
        here.rev()
            .chain(gone.rev())
            .filter(|(_, agent)| agent.is_none())
            .map(|(client, _)| client.as_str())
            .find(|c| {
                let claim = self.claimed_clients.get(*c);
                claim.is_some_and(|c| c.seat.as_ref() == Some(seat))
            })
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
    /// They said that they're leaving.
    bye: bool,
}

pub struct Relay {
    policy: Policy,
    sessions: HashMap<String, Session>,
    /// The sessions that wait for their host to open the document again.
    paused: HashSet<String>,
    /// Where sessions went that this computer passed on, for those who come here for them.
    passed: HashMap<String, Passed>,
    /// What this computer signs with, as the address that `Place::to` of the turn here names.
    keys: Option<Keys>,
    /// What was handled last was only a change or a caret.
    only_typed: bool,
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
    /// Last applied op sequence on a reconnecting client, for incremental catchup without
    /// re-downloading the document snapshot.
    #[serde(default)]
    since: Option<u64>,
    /// What that op was named (`History`), so a copy never goes on from another history.
    #[serde(default)]
    h: Option<String>,
    /// True when the client supports receiving binary snapshot envelopes (`BINARY_MAGIC`).
    #[serde(default)]
    binary: bool,
    /// See `Member::can_host`.
    #[serde(default)]
    can_host: bool,
    /// The latest turn this copy was in the session in (`turns.rs`).
    #[serde(default)]
    turn: u64,
    /// What it was let in with, where there's no `p2p.rs` to say so (`Policy::Open`).
    #[serde(default)]
    seat: Option<String>,
    /// The host's: see `Session::agents`.
    #[serde(default)]
    agents: Option<bool>,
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
    unsaved: bool,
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
    /// The file, when it's another than the document had.
    #[serde(default)]
    path: Option<String>,
}

#[derive(Deserialize)]
struct OpIn<'a> {
    id: String,
    base: u64,
    #[serde(borrow)]
    steps: &'a RawValue,
    /// What it's called, when someone else made it (`names.rs`).
    #[serde(borrow, default)]
    was: Option<&'a RawValue>,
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

/// Whether the host lets AI agents in.
#[derive(Deserialize)]
struct AgentsIn {
    on: bool,
}

/// The host stops sharing, maybe before the last of its own changes went out.
#[derive(Deserialize)]
struct EndIn {
    #[serde(default)]
    missing: bool,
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
    /// Whose turn it is to have the session, as a number that only goes up (`turns.rs`).
    #[serde(skip_serializing_if = "is_zero")]
    turn: u64,
    /// The name of the last change, `seq`, and of none (`History`).
    h: &'a str,
    epoch: &'a str,
    #[serde(rename = "binarySnapshot", skip_serializing_if = "is_false")]
    binary_snapshot: bool,
    session: SessionInfo<'a>,
    snapshot: &'a str,
    ops: &'a [Box<RawValue>],
    peers: Vec<Peer<'a>>,
    features: &'static [&'static str],
    /// See `Session::agents`.
    #[serde(skip_serializing_if = "Option::is_none")]
    agents: Option<bool>,
    /// Who was here and left, so the log's changes can be put to names.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    gone: Vec<GonePeer<'a>>,
}

#[derive(Serialize)]
struct GonePeer<'a> {
    client: &'a str,
    name: &'a str,
    /// A copy the host had before it closed the document.
    #[serde(skip_serializing_if = "is_false")]
    host: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    owner: Option<&'a str>,
    /// The host removed them, so they don't come back.
    #[serde(skip_serializing_if = "is_false")]
    removed: bool,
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
    /// For an agent: its person's client id, as the relay knows it (`Session::person_of`).
    #[serde(skip_serializing_if = "Option::is_none")]
    person: Option<&'a str>,
    presence: Option<&'a RawValue>,
}

#[derive(Serialize)]
struct OpEntry<'a> {
    seq: u64,
    client: &'a str,
    id: &'a str,
    base: u64,
    steps: &'a RawValue,
    #[serde(skip_serializing_if = "Option::is_none")]
    was: Option<&'a RawValue>,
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
    /// As in `Peer`.
    #[serde(skip_serializing_if = "Option::is_none")]
    person: Option<&'a str>,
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

/// `wanted` if nobody in `all` has it, else the first color in `COLORS` nobody has. When everyone
/// together has them all, the same among those who are `here`, and then they repeat in order.
fn pick_color(all: &[&str], here: &[&str], wanted: &str) -> String {
    let free = |c: &str, used: &[&str]| !used.iter().any(|u| u.eq_ignore_ascii_case(c));
    for used in [all, here] {
        if is_color(wanted) && free(wanted, used) {
            return wanted.to_owned();
        }
        if let Some(c) = COLORS.iter().find(|c| free(c, used)) {
            return (*c).to_owned();
        }
    }
    COLORS[here.len() % COLORS.len()].to_owned()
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

/// A change as everyone hears it: its log entry with its tag and its name in front.
fn op_frame(h: &str, entry: &str) -> Utf8Bytes {
    Utf8Bytes::from(format!(r#"{{"t":"op","h":"{h}",{}"#, &entry[1..]))
}

fn leave(client: &str) -> Utf8Bytes {
    json(&Leave { t: "leave", client })
}

/// A member as a `join`, which takes the place of anything the others had for them.
fn join_of(session: &Session, m: &Member) -> Utf8Bytes {
    json(&Join {
        t: "join",
        client: &m.client,
        name: &m.name,
        color: &m.color,
        host: m.host,
        agent: m.agent.as_deref(),
        owner: m.owner.as_deref(),
        person: m.agent.as_ref().and_then(|_| session.person_of(&m.client)),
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
            paused: HashSet::new(),
            passed: HashMap::new(),
            keys: None,
            only_typed: false,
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

    /// Pauses every session, as `pause` does each.
    pub fn pause_all(&mut self) -> Vec<Outgoing> {
        let mut ids: Vec<String> = self.sessions.keys().cloned().collect();
        ids.sort_unstable();
        ids.iter().flat_map(|id| self.pause(id)).collect()
    }

    /// Whether a session waits for its host to open the document again.
    pub fn is_paused(&self, session: &str) -> bool {
        self.paused.contains(session)
    }

    /// Sessions that were paused before this relay started.
    pub fn were_paused(&mut self, sessions: impl IntoIterator<Item = String>) {
        self.paused.extend(sessions);
    }

    /// Whether a session is in a file, so that it can go on after a pause.
    pub fn set_kept(&mut self, session: &str, kept: bool) {
        if let Some(s) = self.sessions.get_mut(session) {
            s.kept = kept;
        }
    }

    /// Notes that a session has a code for the internet, or else for the local network.
    pub fn has_way(&mut self, session: &str, internet: bool) -> Vec<Outgoing> {
        let Some(s) = self.sessions.get_mut(session) else {
            return Vec::new();
        };
        let way = match internet {
            true => &mut s.ways.internet,
            false => &mut s.ways.nearby,
        };
        if std::mem::replace(way, true) {
            return Vec::new();
        }
        vec![Outgoing::Note(Note::Way { internet })]
    }

    pub fn ways(&self, session: &str) -> Ways {
        self.sessions
            .get(session)
            .map_or_else(Ways::default, |s| s.ways)
    }

    /// Goes on with a session as its file has it: the document, every change, and who was let in
    /// or removed. The host joins it as a new copy, and guests as they would after a dropped
    /// connection.
    pub fn resume(&mut self, kept: Contents) {
        let Contents {
            head,
            opening,
            records,
            ..
        } = kept;
        let mut s = Session::new(head.token, head.host_key);
        s.history = History::new(head.epoch);
        s.guest = head.guest;
        (s.resumed, s.kept) = (true, true);
        s.snapshot = Some(Snapshot {
            name: head.name,
            kind: head.kind,
            bytes: SnapshotBytes::Raw(Bytes::from(opening)),
            file: FileIn {
                path: head.path,
                sha: head.sha,
                unsaved: head.unsaved,
                engine: head.engine,
                version: head.version,
            },
        });
        for record in records {
            match record {
                store::Record::Op(op) => s.take_kept(op.into_entry()),
                store::Record::Note(note) => s.take_note(note),
            }
        }
        s.know_changes();
        self.paused.remove(&head.session);
        self.passed.remove(&head.session);
        self.sessions.insert(head.session, s);
    }

    /// The session a connection is for, joined or not.
    pub fn session_of(&self, conn: ConnId) -> Option<&str> {
        self.conns.get(&conn).map(|c| c.session.as_str())
    }

    /// How a session's file starts, with the document as it opened, once the host brought that.
    pub fn head(&self, session: &str) -> Option<(Head, Bytes)> {
        let s = self.sessions.get(session)?;
        let snapshot = s.snapshot.as_ref()?;
        let head = Head {
            v: store::VERSION,
            session: session.to_owned(),
            epoch: s.history.epoch().to_owned(),
            engine: snapshot.file.engine.clone(),
            version: snapshot.file.version.clone(),
            kind: snapshot.kind.clone(),
            name: snapshot.name.clone(),
            token: s.token.clone(),
            host_key: s.host_key.clone(),
            path: snapshot.file.path.clone(),
            sha: snapshot.file.sha.clone(),
            unsaved: snapshot.file.unsaved,
            guest: s.guest.clone(),
        };
        Some((head, snapshot.bytes.as_raw()?))
    }

    /// A session's changes after the first `from`, each with its name and as in `welcome`.
    pub fn changes(
        &self,
        session: &str,
        from: usize,
    ) -> impl Iterator<Item = (String, &RawValue)> + '_ {
        let s = self.sessions.get(session);
        s.into_iter().flat_map(move |s| {
            let after = s.log.iter().enumerate().skip(from);
            after.map(|(i, entry)| {
                let h = s.history.name(i as u64 + 1);
                (h.expect("every change has a name"), &**entry)
            })
        })
    }

    /// What a session's file says besides the changes, for one that's made later than the session: who was let
    /// in and removed, whose the changes are, and the last save.
    pub fn notes(&self, session: &str) -> Vec<Note> {
        let Some(s) = self.sessions.get(session) else {
            return Vec::new();
        };
        let guests = s.seats.iter().map(|(seat, who)| Note::Guest {
            seat: seat.clone(),
            name: who.name.clone(),
            removed: who.removed,
            first: who.first.clone(),
        });
        let gone = s.gone.iter().map(|g| (&g.client, &g.name, &g.agent));
        let here = s.members.iter().map(|m| (&m.client, &m.name, &m.agent));
        let claims = gone.chain(here).filter_map(|(client, name, agent)| {
            let claim = s.claimed_clients.get(client)?;
            Some(Note::Claim {
                client: client.clone(),
                key: claim.key.clone().unwrap_or_default(),
                seat: claim.seat.clone().unwrap_or_default(),
                name: name.clone(),
                agent: agent.clone(),
                host: claim.host,
            })
        });
        if s.at.turn == 0 {
            return guests
                .chain(claims)
                .chain(s.saves.iter().cloned())
                .collect();
        }
        // It came from someone else, and that says whose it is and with which keys.
        let owner = s.owner.clone().map(|seat| Note::Owner { seat });
        let offer = Offer {
            session: session.to_owned(),
            turn: s.at.turn,
            lock: hashed(&s.at.pass),
            seq: 0,
            h: String::new(),
            token: s.token.clone(),
            host_key: s.host_key.clone(),
            from: None,
            signed: Vec::new(),
            name: s.at.name.clone(),
            me: s.at.to.clone(),
            to: s.host_first.clone(),
            notes: guests.chain(claims).chain(owner).collect(),
        };
        let mut notes = vec![
            Note::Offer(Box::new(offer)),
            Note::Turn(Step::Held(s.at.clone())),
        ];
        notes.extend(s.saves.iter().cloned());
        notes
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
        self.sessions.get(session)?.seats.get(seat)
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
            first: who.first.clone(),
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
        let clients: Vec<String> = clients.into_iter().cloned().collect();
        for conn in conns {
            out.extend(self.disconnect(conn));
            out.push(Outgoing::Close(conn));
        }
        out.extend(host.map(|h| Outgoing::Send(h, removed)));
        let (keys, s) = (self.keys.as_ref(), self.sessions.get_mut(session));
        if let Some((keys, s)) = keys.zip(s) {
            s.missing.retain(|m| !clients.iter().any(|c| m.is(c)));
            // Before anyone hears of it as well.
            let held = s.turn_after_removal(session, keys);
            out.splice(1..1, held.into_iter().flatten());
            // Whoever is asked to have it was asked for the turn before, with that person in it.
            out.extend(self.asked_anew(session));
        }
        out
    }

    /// The host, or the document's owner while someone else has it, lets AI agents into the session or doesn't. Everyone hears it, since their own Writan can show
    /// one the document too. Agents that are in it go.
    fn let_agents_in(&mut self, session: &str, on: bool) -> Vec<Outgoing> {
        let Some(s) = self.sessions.get_mut(session) else {
            return Vec::new();
        };
        s.agents = Some(on);
        let mut out = Vec::new();
        let said = json(&serde_json::json!({ "t": "agents", "on": on }));
        broadcast(s, None, &said, &mut out);
        if on {
            return out;
        }
        let end = json(&serde_json::json!({ "t": "end", "reason": "no-agents" }));
        let agents = s.members.iter().filter(|m| m.agent.is_some());
        for conn in agents.map(|m| m.conn).collect::<Vec<_>>() {
            out.push(Outgoing::Send(conn, end.clone()));
            out.extend(self.disconnect(conn));
            out.push(Outgoing::Close(conn));
        }
        out
    }

    /// One binary envelope frame from `conn` (`BINARY_MAGIC` + header len + JSON header + payload).
    pub fn handle_binary(&mut self, conn: ConnId, frame: &[u8]) -> Vec<Outgoing> {
        let Some(c) = self.conns.get(&conn) else {
            return Vec::new();
        };
        let joined = c.joined.is_some();
        if self.is_leaving(&c.session) {
            return Vec::new();
        }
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
        if self.is_leaving(&c.session) {
            // Whoever comes now is told where to go when they ask again.
            return if joined {
                Vec::new()
            } else {
                refuse(&mut self.conns, conn, "paused", "")
            };
        }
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
        self.only_typed = matches!(&*tag.t, "op" | "presence");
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
            "pause" => {
                let (session, host) = self.place(conn);
                if host {
                    self.pause(&session)
                } else {
                    vec![error(conn, "not-host", "Only the host pauses.")]
                }
            }
            "end" => {
                let (session, host) = self.place(conn);
                if host && self.is_others(&session) {
                    self.pause(&session)
                } else if host {
                    let missing = serde_json::from_str::<EndIn>(text).is_ok_and(|e| e.missing);
                    self.end(&session, missing)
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
            "settled" => self.settled(conn),
            "hand-over" => self.hand_over(conn),
            "ready" | "cannot" => self.answered(conn, text),
            "at" => self.says_where(conn, text),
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
            "agents" => match serde_json::from_str::<AgentsIn>(text) {
                Ok(a) => {
                    let (id, host) = self.place(conn);
                    let owner = self.sessions.get(&id).is_some_and(|s| {
                        let m = s.members.iter().find(|m| m.conn == conn);
                        m.is_some_and(|m| m.agent.is_none() && s.is_owner(m))
                    });
                    if host || owner {
                        self.let_agents_in(&id, a.on)
                    } else {
                        vec![error(conn, "not-host", "Only the host lets agents in.")]
                    }
                }
                Err(e) => vec![error(conn, "bad-message", &format!("Bad agents: {e}"))],
            },
            "bye" => {
                let joined = self.conns.get_mut(&conn).and_then(|c| c.joined.as_mut());
                joined.into_iter().for_each(|j| j.bye = true);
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
        if self.is_leaving(&c.session) {
            return out;
        }
        let (Some(joined), Some(session)) = (c.joined, self.sessions.get_mut(&c.session)) else {
            return out;
        };
        // If that copy comes back, it sends its change again.
        session.let_go(conn);
        if let Some(i) = session.members.iter().position(|m| m.conn == conn) {
            let m = session.members.remove(i);
            if !joined.bye {
                Self::is_missing(session, &m);
            }
            session.was_here(GoneMember {
                client: m.client,
                name: m.name,
                agent: m.agent,
                owner: m.owner,
                host: m.host,
            });
        }
        // The host's copy is the file: without it, edits would go nowhere.
        if joined.host && self.policy == Policy::Registered {
            return self.pause(&c.session);
        }
        broadcast(session, None, &leave(&joined.client), &mut out);
        out.extend(self.left_while_asked(&c.session, conn));
        out
    }

    /// Ends the session for everyone, as the host's `end` does: they're told why, then closed.
    pub fn end_session(&mut self, session: &str) -> Vec<Outgoing> {
        self.end(session, false)
    }

    /// `end_session`, which also says whether the host's last changes are `missing` from the
    /// others' copies.
    fn end(&mut self, session: &str, missing: bool) -> Vec<Outgoing> {
        self.paused.remove(session);
        let mut end = serde_json::json!({ "t": "end", "reason": "host-stopped" });
        if missing {
            end["missing"] = true.into();
        }
        self.close(session, &json(&end))
    }

    /// The host closed the document, or its Writan stops: everyone's told that, then closed, and
    /// can come back once it's open again. A session only this computer's agents are in ends
    /// instead, and so does one that isn't in a file, since there'd be nothing to go on from.
    pub fn pause(&mut self, session: &str) -> Vec<Outgoing> {
        let Some(s) = self.sessions.get(session) else {
            return Vec::new();
        };
        if !s.kept || s.ways == Ways::default() {
            return self.end_session(session);
        }
        self.paused.insert(session.to_owned());
        self.close(session, &Utf8Bytes::from_static(r#"{"t":"paused"}"#))
    }

    /// [`Self::close`] for those who heard why.
    fn close_quietly(&mut self, session: &str) -> Vec<Outgoing> {
        let mut out = self.close(session, &Utf8Bytes::from_static(""));
        out.retain(|o| !matches!(o, Outgoing::Send(..)));
        out
    }

    /// Forgets a session. Everyone in it hears `why`, and is closed.
    fn close(&mut self, session: &str, why: &Utf8Bytes) -> Vec<Outgoing> {
        let mut out = Vec::new();
        if self.sessions.remove(session).is_none() {
            return out;
        }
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
                out.push(Outgoing::Send(id, why.clone()));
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
        if self.paused.contains(&session_id) {
            return refuse(
                &mut self.conns,
                conn,
                "paused",
                "The person sharing doesn't have this document open right now.",
            );
        }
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
        // Whoever came in with a seat is a guest, whatever they know.
        let host = self.conns[&conn].seat.is_none()
            && hello
                .host_key
                .as_ref()
                .is_some_and(|k| same(k, &session.host_key));
        if hello.agent.is_some() && session.agents == Some(false) {
            return refuse(
                &mut self.conns,
                conn,
                "no-agents",
                "The person sharing doesn't let agents into this document.",
            );
        }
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
        // Nobody gives it a code here: anyone with the token joins.
        if self.policy == Policy::Open && !session.ways.nearby {
            session.ways.nearby = true;
            out.push(Outgoing::Note(Note::Way { internet: false }));
        }
        let client_key = hello.client_key.filter(|k| !k.is_empty());
        let key = client_key.as_deref().map(hashed);
        let mut seat = self.conns[&conn].seat.clone();
        // Nobody asks to be let in here, so a copy's own key stands for its seat.
        if self.policy == Policy::Open && !host && seat.is_none() {
            seat = hello.seat.as_deref().map(hashed).or_else(|| key.clone());
            if let Some(new) = seat.clone().filter(|k| !session.seats.contains_key(k)) {
                out.push(session.let_in(&new, &hello.name));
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
        // A copy that comes back gets only what came after the last change it has, and only when
        // that change is in this history. The host can have lost some, as when an older copy of its
        // files was put back, and then what that copy has isn't what the others have.
        let since = match (hello.since, &hello.h) {
            (Some(seq), Some(h)) if session.history.name(seq).as_ref() == Some(h) => Some(seq),
            // From before changes had names, it can only have seen this one run of the session.
            (Some(seq), None) if returning && !session.resumed && seq <= session.seq => Some(seq),
            (Some(_), None) if !returning => None,
            (Some(since), _) => {
                // It goes back to the last change both have, so it hears some of what they're called here.
                let there = since.min(session.seq);
                let back = (0..64).map_while(|n| there.checked_sub((1u64 << n) - 1));
                let names: Vec<(u64, String)> = back
                    .filter(|seq| *seq > 0)
                    .chain([0])
                    .filter_map(|seq| Some((seq, session.history.name(seq)?)))
                    .collect();
                self.conns.remove(&conn);
                let refused = serde_json::json!({
                    "t": "error",
                    "code": "resync-required",
                    "message": "The person sharing no longer has everything that's in this copy.",
                    "names": names,
                });
                return vec![Outgoing::Send(conn, json(&refused)), Outgoing::Close(conn)];
            }
            (None, _) => None,
        };
        // It's further on than here: an older copy of this computer's files was put back.
        if hello.turn > session.at.turn {
            return refuse(
                &mut self.conns,
                conn,
                "paused",
                "The person sharing doesn't have this document open right now.",
            );
        }
        let mut was_asked = false;
        if let Some(i) = session
            .members
            .iter()
            .position(|m| m.client == hello.client)
        {
            let old = session.members.remove(i);
            was_asked = session
                .handing
                .as_ref()
                .is_some_and(|h| h.is_asking(old.conn));
            session.let_go(old.conn);
            self.conns.remove(&old.conn);
            out.push(Outgoing::Close(old.conn));
            broadcast(session, None, &leave(&old.client), &mut out);
        }

        let claim = session.claimed_clients.get(&hello.client);
        if claim.is_none_or(|c| c.seat != seat) {
            out.push(Outgoing::Note(Note::Claim {
                client: hello.client.clone(),
                key: key.clone().unwrap_or_default(),
                seat: seat.clone().unwrap_or_default(),
                name: hello.name.clone(),
                agent: hello.agent.clone(),
                host,
            }));
        }
        let nth = session.claimed_clients.len() as u64;
        session
            .claimed_clients
            .entry(hello.client.clone())
            .and_modify(|c| c.seat.clone_from(&seat))
            .or_insert(ClaimedOwner {
                host,
                key,
                seat,
                color: None,
                last: None,
                nth,
            });

        if host {
            session.host_client = Some(hello.client.clone());
        }

        // Back again: not gone any more.
        session.gone.retain(|g| g.client != hello.client);

        let owner = owner_of(hello.agent.as_deref(), hello.owner.as_deref());
        // An agent keeps its own color (Claude's clay…) even if someone has it: its logo and
        // name tell it apart.
        let color = if hello.agent.is_some() && is_color(&hello.color) {
            hello.color.clone()
        } else {
            let claims = &session.claimed_clients;
            let theirs = claims.get(&hello.client).and_then(|c| c.color.as_deref());
            let here: Vec<&str> = session.members.iter().map(|m| m.color.as_str()).collect();
            // Whoever could come back keeps theirs, so the host's list can tell people apart.
            let away = claims.iter().filter(|(client, c)| {
                let seat = c.seat.as_ref().and_then(|s| session.seats.get(s));
                **client != hello.client && seat.is_some_and(|s| !s.removed)
            });
            let mut all = here.clone();
            all.extend(away.filter_map(|(_, c)| c.color.as_deref()));
            pick_color(&all, &here, theirs.unwrap_or(&hello.color))
        };
        if hello.agent.is_none() {
            let claim = session.claimed_clients.get_mut(&hello.client);
            claim.expect("claimed above").color = Some(color.clone());
        }
        let snapshot = session.snapshot.as_ref().expect("set above");
        // `since` is at most `session.seq`, the log's length (checked above).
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
            seq: session.seq,
            turn: session.at.turn,
            epoch: session.history.epoch(),
            h: &session
                .history
                .name(session.seq)
                .expect("the last change's"),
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
                    person: m.agent.as_ref().and_then(|_| session.person_of(&m.client)),
                    presence: m.presence.as_deref(),
                })
                .collect(),
            features: &FEATURES,
            agents: session.agents,
            gone: session
                .gone
                .iter()
                .map(|g| GonePeer {
                    client: &g.client,
                    name: &g.name,
                    host: g.host,
                    agent: g.agent.as_deref(),
                    owner: g.owner.as_deref(),
                    removed: session.is_removed(&g.client),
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
        let member = Member {
            conn,
            client: hello.client.clone(),
            name: hello.name,
            color,
            host,
            agent: hello.agent,
            owner,
            presence: None,
            can_host: hello.can_host,
            at: None,
            told: 0,
        };
        session.missing.retain(|m| !m.is(&member.client));
        broadcast(session, None, &join_of(session, &member), &mut out);
        session.members.push(member);
        self.conns.get_mut(&conn).expect("connected").joined = Some(Joined {
            client: hello.client,
            host,
            bye: false,
        });
        if was_asked {
            out.extend(self.asked_anew(&session_id));
        }
        if let Some(on) = hello.agents.filter(|_| host) {
            out.extend(self.let_agents_in(&session_id, on));
        }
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
                let h = session.history.name(*seq).expect("it's in the log");
                let frame = op_frame(&h, session.log[*seq as usize - 1].get());
                return vec![Outgoing::Send(conn, frame)];
            }
        }
        // Or someone else brought it first, or a part of it. Whoever sends this has heard that, or will before this
        // answer, and doesn't have it to send any more then.
        let name = Name::new(client, op.was, op.steps);
        if name.as_ref().is_some_and(|n| session.names.have(n)) {
            let known = serde_json::json!({ "t": "known", "id": op.id });
            return vec![Outgoing::Send(conn, json(&known))];
        }
        if let Some(name) = name {
            session.names.add(name);
        }
        session.seq += 1;
        if let Some(last) = last {
            *last = Some((op.id.clone(), session.seq));
        }
        let entry = json_string(&OpEntry {
            seq: session.seq,
            client,
            id: &op.id,
            base: op.base,
            steps: op.steps,
            was: op.was,
        });
        let frame = op_frame(&session.history.push(&entry), &entry);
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
        let session = self.sessions.get_mut(&id)?;
        // While someone else is asked to have it that goes for the host too: it's a stand-in, who goes on typing
        // when the owner asks for it back.
        if host && session.handing.is_none() {
            return None;
        }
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
        session.holds = on;
        if on {
            session.held.get_or_insert_default();
            return vec![Outgoing::Send(
                conn,
                Utf8Bytes::from_static(r#"{"t":"held"}"#),
            )];
        }
        self.release(&id)
    }

    /// Takes what was held back, unless there's still a reason to.
    fn release(&mut self, id: &str) -> Vec<Outgoing> {
        let session = self.sessions.get_mut(id);
        let session = session.filter(|s| !s.holds && s.handing.is_none());
        let held = session.and_then(|s| s.held.take()).unwrap_or_default();
        held.iter()
            .flat_map(|(conn, text)| self.handle(*conn, text))
            .collect()
    }

    /// The host's file is about to be replaced, which it may do once it hears `noted`, or was.
    fn save(&mut self, conn: ConnId, s: SaveIn, done: bool) -> Vec<Outgoing> {
        let (session, host) = self.place(conn);
        if !host {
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
            let note = Note::Saved { seq, sha, path };
            if let Some(session) = self.sessions.get_mut(&session) {
                session.saving(&note);
            }
            return vec![Outgoing::Note(note)];
        }
        let noted = json(&serde_json::json!({ "t": "noted", "id": id }));
        let note = Note::Save {
            seq,
            sha,
            old,
            path,
        };
        if let Some(session) = self.sessions.get_mut(&session) {
            session.saving(&note);
        }
        vec![Outgoing::Note(note), Outgoing::Send(conn, noted)]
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
        let Some(i) = session.members.iter().position(|m| m.conn == conn) else {
            return Vec::new();
        };
        let m = &mut session.members[i];
        m.name = r.name;
        m.owner = owner_of(m.agent.as_deref(), r.owner.as_deref());
        let join = join_of(session, &session.members[i]);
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
    fn guests_hear_that_the_hosts_last_changes_are_missing() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        join(&mut r, 2, &guest_hello("g"));
        let out = r.handle(1, r#"{"t":"end","missing":true}"#);
        let end = json!({ "t": "end", "reason": "host-stopped", "missing": true });
        assert_eq!(to(&out, 2), vec![end]);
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

    /// None is taken twice, by its own name or by whoever brings it, and whoever sends it hears that. Also after the session
    /// went on from its file.
    #[test]
    fn a_change_someone_brought_already_counts_once() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        join(&mut r, 2, &guest_hello("g"));
        let own = |id: &str, own: [u64; 2]| {
            json!({ "t": "op", "id": id, "base": 0, "steps": { "own": own } }).to_string()
        };
        let brings = |id: &str, client: &str, own: [u64; 2]| {
            let was = json!({ "client": client, "own": own });
            json!({ "t": "op", "id": id, "base": 0, "steps": { "own": [90, 90] }, "was": was })
                .to_string()
        };
        let took = |out: &[Outgoing]| to(out, 2).iter().any(|m| m["t"] == "op");
        assert!(took(&r.handle(2, &own("g:1", [1, 2]))));
        assert!(took(&r.handle(2, &brings("g:2", "lost", [5, 6]))));
        // The same numbers of someone else's are another change.
        assert!(took(&r.handle(2, &brings("g:3", "other", [5, 6]))));
        let known = |r: &mut Relay, conn: ConnId, text: &str| {
            let out = r.handle(conn, text);
            assert_eq!(out.len(), 1, "{text}");
            assert_eq!(to(&out, conn)[0]["t"], "known");
        };
        known(&mut r, 1, &brings("h:1", "lost", [5, 6]));
        // Also only a part of one, either way.
        known(&mut r, 1, &brings("h:2", "lost", [6, 8]));
        known(&mut r, 1, &brings("h:3", "g", [2, 2]));
        assert_eq!(r.debug_session_state(S).unwrap().0, 3);

        let (head, _) = r.head(S).unwrap();
        let ops = r.sessions[S]
            .log
            .iter()
            .scan(History::new(head.epoch.clone()), |h, e| {
                let name = h.push(e.get());
                Some(store::Record::Op(store::Op::named(&name, e.get()).unwrap()))
            });
        let kept = Contents {
            opening: b"doc".to_vec(),
            records: ops.collect(),
            cut: 0,
            head,
        };
        let mut r = Relay::new(Policy::Open);
        r.resume(kept);
        join(&mut r, 1, &host_hello("h"));
        known(&mut r, 1, &brings("h:9", "lost", [5, 5]));
    }

    /// Whoever comes with another history hears what this one's changes are called: the last at their number, and then
    /// fewer and fewer, down to none.
    #[test]
    fn a_copy_with_another_history_hears_names_to_go_back_to() {
        let mut r = registered();
        join(&mut r, 1, &host_hello("h"));
        for i in 1..=12 {
            r.handle(
                1,
                &format!(r#"{{"t":"op","id":"h:{i}","base":0,"steps":[]}}"#),
            );
        }
        let mut hello: Value = serde_json::from_str(&guest_hello("g")).unwrap();
        (hello["since"], hello["h"]) = (json!(10), json!("0123456789abcdef"));
        let out = join(&mut r, 2, &hello.to_string());
        let history = &r.sessions[S].history;
        let names = [10, 9, 7, 3, 0].map(|seq| json!([seq, history.name(seq)]));
        assert_eq!(to(&out, 2)[0]["names"], json!(names));
        hello["since"] = json!(40);
        let out = join(&mut r, 3, &hello.to_string());
        assert_eq!(to(&out, 3)[0]["names"][0][0], 12);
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

    #[test]
    fn an_agent_comes_with_its_persons_client_and_never_their_seat() {
        let mut r = two_lees(Policy::Registered);
        // One of the host's own, which has no seat.
        let out = join(&mut r, 5, &hello_as("hosts", "Host", Some("claude")));
        assert_eq!(to(&out, 4)[0]["person"], "host");
        // The other Lee's says it's the first's: only the name is its own to choose.
        r.connect_guest(6, S, Some("s2".into()));
        let out = r.handle(6, &hello_as("others", "Lee", Some("claude")));
        assert_eq!(to(&out, 1)[0]["person"], "other");
        let out = r.handle(6, r#"{"t":"rename","name":"Claude","owner":"Ada"}"#);
        assert_eq!(to(&out, 1)[0]["person"], "other");
        // Its person's connection drops, and someone joins meanwhile.
        r.disconnect(4);
        r.let_in(S, "s3", "Dana");
        r.connect_guest(7, S, Some("s3".into()));
        let out = r.handle(7, &hello_as("dana", "Dana", None));
        let people: Vec<(Value, Value)> = to(&out, 7)[0]["peers"]
            .as_array()
            .unwrap()
            .iter()
            .map(|p| (p["client"].clone(), p["person"].clone()))
            .collect();
        let expected = [
            (json!("host"), Value::Null),
            (json!("lee"), Value::Null),
            (json!("lees"), json!("lee")),
            (json!("hosts"), json!("host")),
            (json!("others"), json!("other")),
        ];
        assert_eq!(people, expected);
        for o in &out {
            if let Outgoing::Send(_, text) = o {
                assert!(!["\"s1\"", "\"s2\"", "\"s3\""]
                    .iter()
                    .any(|s| text.contains(s)));
            }
        }
    }

    #[test]
    fn a_host_keeps_agents_out() {
        for policy in [Policy::Registered, Policy::Open] {
            let mut r = two_lees(policy);
            let off = r#"{"t":"agents","on":false}"#;
            // Only the host says so.
            assert_eq!(to(&r.handle(4, off), 4)[0]["code"], "not-host");
            assert!(r.is_connected(3));
            let out = r.handle(1, off);
            // The agent in it goes, and its person stays and hears why.
            let end = json!({ "t": "end", "reason": "no-agents" });
            assert!(to(&out, 3).contains(&end) && out.contains(&Outgoing::Close(3)));
            assert!(!r.is_connected(3) && r.is_connected(2) && r.is_connected(4));
            for conn in [2, 4] {
                assert_eq!(to(&out, conn)[0], json!({ "t": "agents", "on": false }));
            }
            // So does the document's owner, where someone else has it, but not their agent.
            r.sessions.get_mut(S).unwrap().owner = Some("s1".into());
            let on = r#"{"t":"agents","on":true}"#;
            assert_eq!(
                to(&r.handle(2, on), 4)[0],
                json!({ "t": "agents", "on": true })
            );
            r.connect_guest(9, S, Some("s1".into()));
            r.handle(9, &hello_as("theirs", "Lee", Some("claude")));
            assert_eq!(to(&r.handle(9, off), 9)[0]["code"], "not-host");
            r.handle(2, off);
            assert!(!r.is_connected(9));
            // None comes in, the host's own neither, and whoever joins hears it.
            r.connect_guest(5, S, Some("s2".into()));
            let out = r.handle(5, &hello_as("others", "Lee", Some("codex")));
            assert_eq!(to(&out, 5)[0]["code"], "no-agents");
            assert_eq!(out.last(), Some(&Outgoing::Close(5)));
            let out = join(&mut r, 6, &hello_as("hosts", "Host", Some("claude")));
            assert_eq!(to(&out, 6)[0]["code"], "no-agents");
            r.let_in(S, "s3", "Dana");
            r.connect_guest(7, S, Some("s3".into()));
            let out = r.handle(7, &hello_as("dana", "Dana", None));
            assert_eq!(to(&out, 7)[0]["agents"], false);
            // Until they're let in again.
            let out = r.handle(1, r#"{"t":"agents","on":true}"#);
            assert_eq!(to(&out, 2)[0], json!({ "t": "agents", "on": true }));
            r.connect_guest(8, S, Some("s2".into()));
            let out = r.handle(8, &hello_as("again", "Lee", Some("codex")));
            assert_eq!(to(&out, 8)[0]["t"], "welcome");
        }
    }

    #[test]
    fn a_host_says_in_its_hello_whether_agents_come_in() {
        let mut r = Relay::new(Policy::Registered);
        r.register(S, "tok", "hk");
        let mut hello: Value = serde_json::from_str(&host_hello("host")).unwrap();
        hello["agents"] = false.into();
        join(&mut r, 1, &hello.to_string());
        let out = join(&mut r, 2, &hello_as("hosts", "Host", Some("claude")));
        assert_eq!(to(&out, 2)[0]["code"], "no-agents");
        // A guest's says nothing.
        r.let_in(S, "s1", "Lee");
        r.connect_guest(3, S, Some("s1".into()));
        let mut lee: Value = serde_json::from_str(&hello_as("lee", "Lee", None)).unwrap();
        lee["agents"] = true.into();
        let out = r.handle(3, &lee.to_string());
        assert_eq!(to(&out, 3)[0]["agents"], false);
        r.connect_guest(4, S, Some("s1".into()));
        let out = r.handle(4, &hello_as("lees", "Lee", Some("claude")));
        assert_eq!(to(&out, 4)[0]["code"], "no-agents");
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
                first: None,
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
}
