//! Sharing a Word document, presentation or workbook so others can edit it at the same time, as
//! main's `src/collab/session.ts` does. The person who shares hosts the session: their copy stays
//! the file on disk, and everyone else's tab holds a copy that follows it. Every copy sends its
//! changes to the relay, which puts them in one order; the engines apply that order.
//!
//! A connection belongs to its file. Tab switches and reordering cannot redirect outstanding
//! operations to the active document. The Share panel, the Join dialog and the notes in the
//! corner are in `share_ui.rs`; AI agents' copies of shared documents are in `agents.rs`.
use super::*;
use anyhow::{Result, bail, ensure};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::time::{Duration, Instant};
use tokio::sync::mpsc::{UnboundedReceiver, unbounded_channel};
use writan_services::{
    Services,
    collab::{self, Frame, relay},
    remote::client,
};

#[path = "agents.rs"]
pub mod agents;
#[path = "share_ui.rs"]
pub mod share_ui;

/// The relay hands these out so no two people match (`relay.rs` `COLORS`, main's `state.ts`).
pub const COLORS: [u32; 8] = [
    0xe5484d, 0x3e63dd, 0x30a46c, 0xf76b15, 0x8e4ec6, 0x12a594, 0xd6409f, 0xad7f58,
];

/// main's `colorFor`: a color from a name, so a person tends to keep theirs.
pub fn color_for(text: &str) -> u32 {
    let mut h: i32 = 0;
    let mut unit = [0u16; 2];
    for c in text.chars() {
        h = h
            .wrapping_mul(31)
            .wrapping_add(c.encode_utf16(&mut unit)[0] as i32);
    }
    COLORS[((h as i64).abs() % COLORS.len() as i64) as usize]
}

pub fn hex(color: u32) -> String {
    format!("#{color:06x}")
}

fn parse_color(v: &Value) -> Option<u32> {
    u32::from_str_radix(v.as_str()?.trim_start_matches('#'), 16).ok()
}

/// Milliseconds since 1970, for when chat messages arrived.
pub fn now_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_millis() as i64)
        .unwrap_or_default()
}

/// Someone in a shared document, as main's `Peer`.
#[derive(Clone, Debug, PartialEq)]
pub struct Peer {
    pub client: String,
    pub name: String,
    pub color: u32,
    /// The person sharing, who keeps the file.
    pub host: bool,
    /// For an AI agent: which (`claude`, `codex`…), or `ai` for another.
    pub agent: Option<String>,
    /// For an AI agent: the person whose app it joined through.
    pub owner: Option<String>,
    /// For an AI agent: whether it gets other agents' messages.
    pub listens: bool,
}

impl Peer {
    /// main's `peerOf`. This app's own agents show by their own name ("Claude"); everyone
    /// else's as their person's ("Eli’s Claude").
    pub fn parse(p: &Value, own: &HashSet<String>) -> Option<Peer> {
        let client = p["client"].as_str()?.to_owned();
        let agent = p["agent"].as_str().map(str::to_owned);
        let owner = agent
            .as_ref()
            .and(p["owner"].as_str())
            .filter(|o| !o.is_empty())
            .map(str::to_owned);
        let name = p["name"].as_str().unwrap_or_default();
        let name = match &owner {
            Some(owner) if !own.contains(&client) => format!("{owner}\u{2019}s {name}"),
            _ => name.to_owned(),
        };
        Some(Peer {
            color: parse_color(&p["color"]).unwrap_or_else(|| color_for(&name)),
            host: p["host"] == true,
            listens: agent.is_some() && p["listens"] == true,
            client,
            name,
            agent,
            owner,
        })
    }
    pub fn shown_name(&self) -> &str {
        if self.name.is_empty() {
            "Someone"
        } else {
            &self.name
        }
    }
}

/// A message in a document's chat, from an agent, as main's `Said`.
#[derive(Clone, Debug)]
pub struct Said {
    pub client: String,
    pub name: String,
    pub agent: String,
    pub text: String,
    pub at: i64,
    /// Said before this copy joined.
    pub earlier: bool,
    /// Said by this agent's copy itself.
    pub mine: bool,
}

/// A tab's chat keeps at most this many messages, as on main.
const CHAT_KEPT: usize = 200;

/// Someone with the code waiting to be let in.
#[derive(Clone, Debug, PartialEq)]
pub struct Request {
    pub request: String,
    pub session: String,
    pub name: String,
    pub agent: Option<String>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Status {
    Connecting,
    Live,
    Ended,
    Disconnected,
}

/// Where a copy connects, so an agent can join the same document.
#[derive(Clone, Debug)]
pub enum Invite {
    /// The host's own relay on this computer.
    Local { url: String, token: String },
    /// Someone else's document, through iroh, with the seat the host gave this app.
    P2p { url: String, seat: String },
}

#[derive(Default)]
pub(crate) struct Connection {
    id: Option<u32>,
    session: Option<String>,
    code: Option<String>,
    internet: bool,
    internet_error: Option<String>,
    invite: Option<Invite>,
    #[cfg(test)]
    local_credentials: Option<(String, String)>,
}
impl Drop for Connection {
    fn drop(&mut self) {
        if let Some(id) = self.id.take() {
            collab::collab_close(id)
        }
        if let Some(session) = self.session.take() {
            client::end_share(session)
        }
    }
}

/// One shared tab's sharing, as main's `Share` and `Link` together.
pub struct Live {
    pub client: String,
    /// The name this copy goes by.
    name: String,
    pub host: bool,
    /// Shared with this computer's AI agents only, with no code yet (main's `openToAgents`).
    pub private: bool,
    pub status: Status,
    /// Why it ended or what went wrong.
    pub message: Option<String>,
    connection: Option<Connection>,
    /// This copy as the others see it, once the relay welcomed it.
    pub you: Option<Peer>,
    /// The others, in the order they came.
    pub peers: Vec<Peer>,
    /// Where each of the others is, and how often they moved.
    places: BTreeMap<String, (Value, u32)>,
    /// What the agents in the document said, oldest first, and how many the person has seen.
    pub chat: Vec<Said>,
    pub seen: usize,
    /// For the host: who is waiting to be let in.
    pub waiting: Vec<Request>,
    /// Who was here and left, for the changes they made.
    pub gone: HashMap<String, Peer>,
    snapshot: Option<crate::recovery::Revision>,
    /// The presence last sent, and when, so moving the caret sends at most every 50 ms.
    presence: Option<(String, Instant)>,
    /// What the relay does beyond version 1 (`say`, `chat`).
    pub features: Vec<String>,
    /// The engine's lost changes as last read.
    pub lost: Vec<Value>,
    /// The relay's number of the last change applied here.
    pub seq: u64,
    /// Getting a code for a session only agents were in.
    publishing: bool,
}

/// Someone else's place in a shared document: their name, color and presence.
pub struct Place<'a> {
    pub name: &'a str,
    pub color: u32,
    pub at: &'a Value,
}

/// Someone arriving in or leaving a shared tab, for the note in the corner (main's `Arrivals`).
#[derive(Clone)]
pub struct Arrival {
    pub id: u64,
    pub title: String,
    pub peer: Peer,
    pub joined: bool,
}

/// What happened to a shared tab that the workspace shows: someone came or went.
#[derive(Default)]
pub struct Heard {
    pub arrivals: Vec<(Peer, bool)>,
}

/// Moving the caret sends where it is at most this often, as on main.
const PRESENCE_EVERY: Duration = Duration::from_millis(50);

/// Main's messages for the relay's error codes.
fn error_text(msg: &Value) -> String {
    match msg["code"].as_str().unwrap_or_default() {
        "bad-token" => "This invite isn’t valid any more. Ask for a new code.".into(),
        "no-session" | "not-ready" => "This document isn’t being shared any more.".into(),
        "resync-required" => {
            "Too many changes happened while you were disconnected. Rejoin to catch up.".into()
        }
        "version" => "The person sharing has a different version of Writan.".into(),
        _ => msg["message"]
            .as_str()
            .unwrap_or("Something went wrong with sharing.")
            .into(),
    }
}

/// The relay connections the workspace keeps, its notes and the agents' side of sharing.
#[derive(Default)]
pub struct Collab {
    pub approvals: Option<Services>,
    pub arrivals: Vec<Arrival>,
    next_arrival: u64,
    /// The Share panel, while it's open for the tab in front.
    pub panel: Option<share_ui::Panel>,
    /// The Join dialog, while it's open.
    pub join: Option<share_ui::JoinDialog>,
    /// Join attempts so far, for `collab_cancel_joins`.
    attempts: u32,
    /// The tab, by its sharing client, whose agents view takes the inspector's place.
    pub chat_shown: Option<String>,
    /// This app's agents' copies, by client: they show by their own name here.
    pub own_agents: HashSet<String>,
    pub agents: agents::Agents,
    /// Settings › AI agents' checks and buttons.
    pub ai_page: crate::ui::settings_ai::AiPage,
    /// The Convert or Bundle PDF dialog, while it's open, and what has the keys then.
    pub convert: Option<crate::convert_dialog::ConvertDialog>,
    pub convert_focus: Option<FocusHandle>,
    /// Version history for kinds other than Word, while it's open.
    pub versions: Option<crate::version_panel::Panel>,
    /// One range of cells' history, in place of a workbook's inspector.
    pub range_history: Option<crate::range_history::RangeHistory>,
    pub report: Option<crate::render_report::ReportDialog>,
    pub sets: crate::image_set::Sets,
    /// Settings › Other computers, and its pairing dialog.
    pub computers_page: crate::ui::settings_computers::ComputersPage,
    /// Each live shared tab, by client, for the usage events (main's followCollab).
    sessions: HashMap<String, Session>,
}

/// A shared tab while it's live, for `collab_started` and `collab_ended`.
struct Session {
    kind: &'static str,
    role: &'static str,
    agents_only: bool,
    started: Instant,
    peak: usize,
}

/// main's minutesBucket.
fn minutes_bucket(minutes: f64) -> &'static str {
    match minutes {
        m if m < 5. => "<5",
        m if m < 15. => "5-15",
        m if m < 60. => "15-60",
        m if m < 180. => "60-180",
        _ => "180+",
    }
}

pub fn supported(kind: &str) -> bool {
    matches!(kind, "docx" | "pptx" | "xlsx")
}

pub(crate) struct Start {
    services: Services,
    file: String,
    bytes: Vec<u8>,
    private: bool,
    internet: bool,
    name: String,
}
pub(crate) struct Welcome {
    connection: Connection,
    events: UnboundedReceiver<Frame>,
    payload: Vec<u8>,
    message: Value,
}
pub(crate) fn message(frame: Frame) -> Result<(Value, Vec<u8>), String> {
    match frame {
        Frame::Closed(reason) => Err(reason),
        Frame::Text(text) => Ok((
            serde_json::from_str(&text).map_err(|e| e.to_string())?,
            vec![],
        )),
        Frame::Binary(data) => {
            let (header, payload) =
                relay::decode_binary_envelope(&data).ok_or("Invalid shared document")?;
            Ok((
                serde_json::from_str(header).map_err(|e| e.to_string())?,
                payload.to_vec(),
            ))
        }
    }
}

/// How a copy joins: as the host with the document, as a person with a code, or as an agent.
pub(crate) enum Way {
    Host(Start),
    Code {
        code: String,
        attempt: u32,
    },
    Agent {
        invite: Invite,
        agent: String,
        owner: String,
        listens: bool,
    },
}

pub(crate) async fn handshake(
    client_id: String,
    name: String,
    color: u32,
    way: Way,
) -> Result<Welcome, String> {
    let (send, mut events) = unbounded_channel();
    let mut connection = Connection::default();
    let mut hello = json!({"t":"hello","v":1,"binary":true,"client":client_id,"clientKey":collab::random_text(24)?,"name":name,"color":hex(color)});
    let (id, bytes) = match way {
        Way::Host(start) => {
            let kind = file::extension(&start.file);
            let info = collab::collab_share(
                start.services,
                start.file.clone(),
                kind.clone(),
                Some(start.internet),
                Some(start.private),
            )
            .await?;
            connection.session = Some(info.session);
            if let Some(p) = info.published {
                connection.code = Some(p.code);
                connection.internet = p.internet;
                connection.internet_error = p.internet_error;
            }
            connection.invite = Some(Invite::Local {
                url: info.local_url.clone(),
                token: info.token.clone(),
            });
            #[cfg(test)]
            {
                connection.local_credentials = Some((info.local_url.clone(), info.token.clone()));
            }
            let id = collab::collab_connect(info.local_url, send).await?;
            hello["token"] = info.token.into();
            hello["hostKey"] = info.host_key.into();
            hello["snapshot"] = json!({"name":start.file,"kind":kind});
            let _ = start.name;
            (
                id,
                relay::encode_binary_envelope(&hello.to_string(), &start.bytes).to_vec(),
            )
        }
        Way::Code { code, attempt } => {
            let url = collab::collab_find(code).await?;
            let info = collab::collab_connect_p2p(
                url.clone(),
                name,
                Some(attempt),
                None,
                None,
                None,
                send,
            )
            .await?;
            hello["token"] = info.token.into();
            connection.invite = Some(Invite::P2p {
                url,
                seat: info.seat,
            });
            (info.conn, hello.to_string().into_bytes())
        }
        Way::Agent {
            invite,
            agent,
            owner,
            listens,
        } => {
            hello["agent"] = agent.clone().into();
            hello["owner"] = owner.into();
            hello["listens"] = listens.into();
            match invite {
                Invite::Local { url, token } => {
                    let id = collab::collab_connect(url, send).await?;
                    hello["token"] = token.into();
                    (id, hello.to_string().into_bytes())
                }
                Invite::P2p { url, seat } => {
                    let info = collab::collab_connect_p2p(
                        url,
                        name,
                        None,
                        Some(seat),
                        Some(agent),
                        None,
                        send,
                    )
                    .await?;
                    hello["token"] = info.token.into();
                    (info.conn, hello.to_string().into_bytes())
                }
            }
        }
    };
    connection.id = Some(id);
    collab::collab_send(id, bytes)?;
    let frame = tokio::time::timeout(Duration::from_secs(30), events.recv())
        .await
        .map_err(|_| "Timed out opening the shared document")?
        .ok_or("The host disconnected")?;
    let (message, payload) = message(frame)?;
    if message["t"] == "error" {
        return Err(error_text(&message));
    }
    if message["t"] != "welcome" || message["client"] != client_id {
        return Err(message["message"]
            .as_str()
            .unwrap_or("The shared document was declined")
            .into());
    }
    Ok(Welcome {
        connection,
        events,
        message,
        payload,
    })
}

/// What sharing needs from a document's engine: the three editing engines expose the same
/// ordered operation protocol (main's `CollabDoc`).
pub trait Replica {
    fn collab_start(&mut self, client: &str);
    fn collab_stop(&mut self);
    fn collab_take(&mut self) -> Option<Value>;
    fn collab_receive(&mut self, op: &Value) -> bool;
    fn collab_pending(&self) -> bool;
    fn collab_lost(&self) -> Value;
    fn collab_restore(&mut self, id: u64) -> bool;
    fn collab_dismiss(&mut self, id: u64);
}
macro_rules! replica {
    ($t:ty) => {
        impl Replica for $t {
            fn collab_start(&mut self, client: &str) {
                <$t>::collab_start(self, client)
            }
            fn collab_stop(&mut self) {
                <$t>::collab_stop(self)
            }
            fn collab_take(&mut self) -> Option<Value> {
                <$t>::collab_take(self)
            }
            fn collab_receive(&mut self, op: &Value) -> bool {
                <$t>::collab_receive(self, op)
            }
            fn collab_pending(&self) -> bool {
                <$t>::collab_pending(self)
            }
            fn collab_lost(&self) -> Value {
                <$t>::collab_lost(self)
            }
            fn collab_restore(&mut self, id: u64) -> bool {
                <$t>::collab_restore(self, id)
            }
            fn collab_dismiss(&mut self, id: u64) {
                <$t>::collab_dismiss(self, id)
            }
        }
    };
}
replica!(office_word::view::WordView);
replica!(office_sheets::view::SheetsView);
replica!(office_slides::view::SlidesView);

impl File {
    /// The tab's engine as sharing sees it.
    pub fn replica(&mut self) -> Option<&mut dyn Replica> {
        match self {
            File::Word(tab) => Some(&mut tab.doc),
            File::Other(n) => match &mut n.model {
                Model::Sheet(s) => Some(&mut s.view),
                Model::Slides(v) => Some(&mut **v),
                _ => None,
            },
        }
    }
}

impl Live {
    pub fn new(client: String, name: String, host: bool, private: bool) -> Self {
        Self {
            client,
            name,
            host,
            private,
            status: Status::Connecting,
            message: None,
            connection: None,
            you: None,
            peers: vec![],
            places: Default::default(),
            chat: vec![],
            seen: 0,
            waiting: vec![],
            gone: Default::default(),
            snapshot: None,
            presence: None,
            features: vec![],
            lost: vec![],
            seq: 0,
            publishing: false,
        }
    }
    /// Shared now, or getting there.
    pub fn on(&self) -> bool {
        matches!(self.status, Status::Connecting | Status::Live)
    }
    pub fn code(&self) -> Option<&str> {
        self.connection.as_ref()?.code.as_deref()
    }
    pub fn internet(&self) -> bool {
        self.connection.as_ref().is_some_and(|c| c.internet)
    }
    pub fn internet_error(&self) -> Option<&str> {
        self.connection.as_ref()?.internet_error.as_deref()
    }
    pub fn session(&self) -> Option<&str> {
        self.connection.as_ref()?.session.as_deref()
    }
    pub fn invite(&self) -> Option<&Invite> {
        self.connection.as_ref()?.invite.as_ref()
    }
    pub fn conn(&self) -> Option<u32> {
        self.connection.as_ref()?.id
    }
    pub fn name(&self) -> &str {
        &self.name
    }
    /// Unseen chat messages.
    pub fn unread(&self) -> usize {
        self.chat.len().saturating_sub(self.seen)
    }
    /// Whether the agents view can show: something to read, while shared.
    pub fn has_chat(&self) -> bool {
        !self.chat.is_empty() && self.status == Status::Live
    }
    pub fn peer(&self, client: &str) -> Option<&Peer> {
        self.peers.iter().find(|p| p.client == client)
    }
    /// The name of whoever has `client`, here or gone.
    pub fn name_of(&self, client: &str) -> Option<&str> {
        self.peer(client)
            .or_else(|| self.gone.get(client))
            .map(|p| p.name.as_str())
    }
    fn hear_peer(&mut self, peer: Peer, presence: &Value) {
        if !presence.is_null() {
            self.places
                .insert(peer.client.clone(), (presence.clone(), 1));
        }
        match self.peers.iter_mut().find(|p| p.client == peer.client) {
            Some(known) => *known = peer,
            None => self.peers.push(peer),
        }
    }
    /// Everyone else's places.
    pub fn places(&self) -> Vec<Place<'_>> {
        self.places
            .iter()
            .filter(|(id, _)| **id != self.client)
            .filter_map(|(id, (at, _))| {
                let peer = self.peer(id)?;
                Some(Place {
                    name: peer.shown_name(),
                    color: peer.color,
                    at,
                })
            })
            .collect()
    }
    /// main's `heard`: a chat message for a person's tab.
    fn hear_chat(&mut self, msg: &Value, earlier: bool, own: &HashSet<String>) {
        let (Some(text), Some(client)) = (msg["text"].as_str(), msg["client"].as_str()) else {
            return;
        };
        if client == self.client {
            return;
        }
        let from = self.peer(client).cloned();
        let sender = msg["name"].as_str().and_then(|_| {
            let mut m = msg.clone();
            if !m["agent"].is_string() {
                m["agent"] = "ai".into();
            }
            Peer::parse(&m, own)
        });
        let said = Said {
            client: client.into(),
            name: from
                .as_ref()
                .or(sender.as_ref())
                .map(|p| p.name.clone())
                .unwrap_or_else(|| "An agent that has left".into()),
            agent: from
                .as_ref()
                .and_then(|p| p.agent.clone())
                .or_else(|| sender.and_then(|p| p.agent))
                .unwrap_or_else(|| "ai".into()),
            text: text.into(),
            at: now_ms(),
            earlier,
            mine: false,
        };
        self.chat.push(said);
        if self.chat.len() > CHAT_KEPT {
            let drop = self.chat.len() - CHAT_KEPT;
            self.chat.drain(..drop);
            self.seen = self.seen.saturating_sub(drop);
        }
    }
    /// Applies the relay's welcome: who's here, the chat so far and who left.
    fn welcome(&mut self, message: &Value, own: &HashSet<String>) {
        self.you = Some(Peer {
            client: self.client.clone(),
            name: self.name.clone(),
            color: parse_color(&message["color"]).unwrap_or_else(|| {
                color_for(if self.name.is_empty() {
                    &self.client
                } else {
                    &self.name
                })
            }),
            host: self.host,
            agent: None,
            owner: None,
            listens: false,
        });
        for p in message["peers"].as_array().into_iter().flatten() {
            if let Some(peer) = Peer::parse(p, own) {
                self.hear_peer(peer, &p["presence"]);
            }
        }
        self.features = message["features"]
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(|f| f.as_str().map(str::to_owned))
            .collect();
        self.chat.clear();
        for line in message["said"].as_array().into_iter().flatten() {
            self.hear_chat(line, true, own);
        }
        self.seen = self.chat.len();
        for g in message["gone"].as_array().into_iter().flatten() {
            if g["name"].is_string() {
                let mut g = g.clone();
                g["color"] = "".into();
                if let Some(peer) = Peer::parse(&g, own) {
                    self.gone.insert(peer.client.clone(), peer);
                }
            }
        }
    }
}

impl File {
    /// The tab's sharing, shared now or ended.
    pub fn live(&self) -> Option<&Live> {
        match self {
            Self::Word(t) => t.sharing.as_ref(),
            Self::Other(n) => n.sharing.as_ref(),
        }
    }
    pub fn live_mut(&mut self) -> Option<&mut Live> {
        self.slot().as_mut()
    }
    /// The tab's sharing while it's on.
    pub fn shared(&self) -> Option<&Live> {
        self.live().filter(|l| l.on())
    }
    fn slot(&mut self) -> &mut Option<Live> {
        match self {
            Self::Word(t) => &mut t.sharing,
            Self::Other(n) => &mut n.sharing,
        }
    }
    /// Whether this kind of tab can be shared.
    pub fn shareable(&self) -> bool {
        supported(&file::extension(self.name())) && self.replica_kind()
    }
    fn replica_kind(&self) -> bool {
        match self {
            File::Word(_) => true,
            File::Other(n) => matches!(n.model, Model::Sheet(_) | Model::Slides(_)),
        }
    }
    fn attach(&mut self, live: Live) {
        *self.slot() = Some(live);
    }
    /// Where the other copies are, as their editors report it.
    pub fn places(&self) -> Vec<Place<'_>> {
        self.shared().map(Live::places).unwrap_or_default()
    }
    /// Tells the others where this copy is, as main's sendPresence does, when it moved.
    /// Word and slides send from `flush_share`; sheets call this.
    pub fn send_place(&mut self, at: String) -> Result<(), String> {
        let Some(live) = self.slot().as_mut() else {
            return Ok(());
        };
        if live.status != Status::Live {
            return Ok(());
        }
        let Some(conn) = live.conn() else {
            return Ok(());
        };
        if live.presence.as_ref().is_some_and(|(was, _)| *was == at) {
            return Ok(());
        }
        let frame = format!(r#"{{"t":"presence","data":{at}}}"#);
        live.presence = Some((at, Instant::now()));
        collab::collab_send(conn, frame.into_bytes())
    }
    /// Stops following: the tab goes on as an ordinary document, and the panel says why.
    pub fn finish_share(&mut self, status: Status, message: Option<String>) {
        let was_on = self.shared().is_some();
        if let Some(live) = self.slot().as_mut() {
            live.status = status;
            live.message = message;
            live.connection = None;
            live.places.clear();
            live.waiting.clear();
            live.peers.clear();
            live.lost.clear();
        }
        if was_on && let Some(r) = self.replica() {
            r.collab_stop()
        }
    }
    /// Stops sharing (the host) or leaves (a guest), and forgets it. The tab stays open.
    pub fn detach_share(&mut self) {
        if let Some(live) = self.live()
            && let Some(conn) = live.conn()
        {
            let bye = if live.host { "end" } else { "bye" };
            let _ = collab::collab_send(conn, format!(r#"{{"t":"{bye}"}}"#).into_bytes());
        }
        self.finish_share(Status::Ended, None);
        *self.slot() = None;
    }
    /// Sends what changed here, then where the caret is if that changed.
    pub fn flush_share(&mut self) -> Result<(), String> {
        let Some(conn) = self
            .shared()
            .filter(|l| l.status == Status::Live)
            .and_then(Live::conn)
        else {
            return Ok(());
        };
        let mut sent = false;
        if let Some(r) = self.replica() {
            while let Some(mut op) = r.collab_take() {
                op["t"] = json!("op");
                collab::collab_send(conn, op.to_string().into_bytes())?;
                sent = true;
            }
        }
        self.note_lost();
        // Then where the caret is, if it changed, so the others can draw it.
        let at = match self {
            File::Word(t) => Some(t.doc.collab_presence()),
            File::Other(n) => match &n.model {
                Model::Slides(v) => Some(v.collab_presence()),
                _ => None,
            },
        };
        if let Some(at) = at.map(|a| a.to_string())
            && let Some(live) = self.slot().as_mut()
        {
            let due = live
                .presence
                .as_ref()
                .is_none_or(|(was, when)| *was != at && (sent || when.elapsed() >= PRESENCE_EVERY));
            if due {
                collab::collab_send(
                    conn,
                    format!(r#"{{"t":"presence","data":{at}}}"#).into_bytes(),
                )?;
                live.presence = Some((at, Instant::now()));
            }
        }
        Ok(())
    }
    /// Reads the engine's lost changes again (main's `noteLost`).
    fn note_lost(&mut self) {
        let lost = self.replica().map(|r| r.collab_lost());
        if let (Some(lost), Some(live)) = (lost, self.slot().as_mut()) {
            live.lost = lost.as_array().cloned().unwrap_or_default();
        }
    }
    /// Puts a lost change back, as a new change of this copy's.
    pub fn restore_lost(&mut self, id: u64) -> bool {
        let done = self.replica().is_some_and(|r| r.collab_restore(id));
        self.note_lost();
        done
    }
    pub fn dismiss_lost(&mut self, id: u64) {
        if let Some(r) = self.replica() {
            r.collab_dismiss(id)
        }
        self.note_lost();
    }
    pub(crate) fn apply_shared(
        &mut self,
        msg: &Value,
        own: &HashSet<String>,
        heard: &mut Heard,
    ) -> Result<(), String> {
        match msg["t"].as_str() {
            Some("op") => {
                if let (Some(live), Some(seq)) = (self.slot().as_mut(), msg["seq"].as_u64()) {
                    live.seq = seq;
                }
                // Who changed which paragraph, for its last-change tip, as main's followSharedEdits.
                let from = msg["client"].as_str().unwrap_or_default().to_owned();
                if let File::Word(t) = self
                    && let Some(live) = t.sharing.as_ref()
                    && !from.is_empty()
                    && from != live.client
                {
                    let who = crate::ui::word_history::Who::Peer(
                        live.name_of(&from).unwrap_or("Someone").to_owned(),
                    );
                    let before = t.doc.paragraph_states();
                    t.doc.collab_receive(msg);
                    let after = t.doc.paragraph_states();
                    t.history.seen.note(&before, &after, who);
                } else if let Some(r) = self.replica() {
                    r.collab_receive(msg);
                }
                self.flush_share()?;
            }
            Some("join") => {
                if let Some(live) = self.slot()
                    && let Some(peer) = Peer::parse(msg, own)
                {
                    let known = live.peer(&peer.client).is_some();
                    if !known {
                        live.gone.remove(&peer.client);
                        heard.arrivals.push((peer.clone(), true));
                    }
                    live.hear_peer(peer, &Value::Null);
                    // Someone new hasn't seen where this copy is.
                    live.presence = None;
                }
            }
            Some("presence") => {
                if let Some(live) = self.slot()
                    && let Some(id) = msg["client"].as_str()
                    && live.peer(id).is_some()
                {
                    let moves = live.places.get(id).map_or(0, |p| p.1) + 1;
                    live.places.insert(id.into(), (msg["data"].clone(), moves));
                }
            }
            Some("leave") => {
                if let Some(live) = self.slot() {
                    let id = msg["client"].as_str().unwrap_or_default();
                    if let Some(i) = live.peers.iter().position(|p| p.client == id) {
                        let gone = live.peers.remove(i);
                        heard.arrivals.push((gone.clone(), false));
                        live.gone.insert(gone.client.clone(), gone);
                    }
                    live.places.remove(id);
                }
            }
            Some("say") => {
                if let Some(live) = self.slot() {
                    live.hear_chat(msg, false, own);
                }
            }
            Some("end") => {
                return Err(
                    "Sharing has stopped. This copy is yours now; save a copy to keep it.".into(),
                );
            }
            Some("error") => {
                if msg["code"] == "bad-message" {
                    return Ok(());
                }
                return Err(error_text(msg));
            }
            _ => {}
        }
        Ok(())
    }
}

impl Workspace {
    /// Shared documents: started or joined once live, ended when they stop, with how many took
    /// part (main's followCollab).
    pub fn track_collab(&mut self) {
        let mut live: HashMap<String, (&'static str, bool, bool, usize)> = HashMap::new();
        for f in &self.tabs {
            if let Some(l) = f.live().filter(|l| l.status == Status::Live) {
                live.insert(
                    l.client.clone(),
                    (
                        crate::analytics::kind(f.name()),
                        l.host,
                        l.private,
                        l.peers.len() + 1,
                    ),
                );
            }
        }
        let mut events = vec![];
        for (client, (kind, host, private, people)) in &live {
            match self.collab.sessions.get_mut(client) {
                Some(s) => {
                    s.peak = s.peak.max(*people);
                    if !private {
                        s.agents_only = false;
                    }
                }
                None => {
                    let role = if *host { "host" } else { "guest" };
                    self.collab.sessions.insert(
                        client.clone(),
                        Session {
                            kind,
                            role,
                            agents_only: *private,
                            started: Instant::now(),
                            peak: *people,
                        },
                    );
                    events.push((
                        "collab_started",
                        json!({ "kind": kind, "role": role, "agents_only": private }),
                    ));
                }
            }
        }
        let ended: Vec<String> = self
            .collab
            .sessions
            .keys()
            .filter(|k| !live.contains_key(*k))
            .cloned()
            .collect();
        for client in ended {
            let s = self.collab.sessions.remove(&client).unwrap();
            events.push((
                "collab_ended",
                json!({
                    "kind": s.kind,
                    "role": s.role,
                    "agents_only": s.agents_only,
                    "peak_participants": s.peak,
                    "minutes_bucket": minutes_bucket(s.started.elapsed().as_secs_f64() / 60.),
                }),
            ));
        }
        for (event, properties) in events {
            self.track(event, properties);
        }
    }
    /// The name others see, as last typed (main's `displayName`).
    pub fn display_name(&self) -> String {
        self.prefs.collab_name.clone()
    }
    // The LAN and internet endpoints are each shared across all hosted files.
    // Route a join request by the relay's session, even when another tab has focus.
    fn approvals(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Services {
        if let Some(services) = &self.collab.approvals {
            return services.clone();
        }
        let (send, mut requests) = unbounded_channel();
        let services = Services::new(move |event, data| {
            if event == "collab-join-request" {
                let _ = send.send(data);
            }
        });
        cx.spawn_in(w, async move |this, cx| {
            while let Some(req) = requests.recv().await {
                let (Some(request), Some(session)) =
                    (req["request"].as_str(), req["session"].as_str())
                else {
                    continue;
                };
                let request = Request {
                    request: request.into(),
                    session: session.into(),
                    name: req["name"].as_str().unwrap_or("Someone").into(),
                    agent: req["agent"].as_str().map(str::to_owned),
                };
                let waiting = req["waiting"] == true;
                let _ = this.update(cx, |app, cx| {
                    app.heard_request(request, waiting);
                    cx.notify()
                });
            }
        })
        .detach();
        self.collab.approvals = Some(services.clone());
        services
    }
    /// Someone asked to join a document shared from here, or stopped waiting.
    fn heard_request(&mut self, request: Request, waiting: bool) {
        let Some(live) = self.tabs.iter_mut().find_map(|f| {
            f.live_mut()
                .filter(|l| l.host && l.on() && l.session() == Some(request.session.as_str()))
        }) else {
            return;
        };
        live.waiting.retain(|r| r.request != request.request);
        if waiting {
            live.waiting.push(request);
        }
    }
    /// Lets someone waiting in, or doesn't.
    pub fn let_in(&mut self, request: &str, allow: bool, cx: &mut Context<Self>) {
        for f in &mut self.tabs {
            if let Some(live) = f.live_mut() {
                live.waiting.retain(|r| r.request != request);
            }
        }
        let request = request.to_owned();
        cx.background_executor()
            .spawn(async move {
                // They may have stopped waiting already; then there's nothing to answer.
                let _ = client::run(collab::collab_approve_join(request, allow)).await;
            })
            .detach();
        cx.notify();
    }
    /// Gives the shared tab in front a new code; the old one stops working.
    pub fn new_code(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(live) = self.tabs.get(self.active).and_then(File::shared) else {
            return;
        };
        let (Some(session), client_id) = (live.session().map(str::to_owned), live.client.clone())
        else {
            return;
        };
        cx.spawn_in(w, async move |this, cx| {
            let result = client::run(collab::collab_rotate_code(session)).await;
            let _ = this.update(cx, |app, cx| {
                if let Some(panel) = app.collab.panel.as_mut() {
                    panel.renewing = false;
                }
                match result {
                    Ok(update) => {
                        if let Some(c) = app
                            .tabs
                            .iter_mut()
                            .find_map(|f| f.live_mut().filter(|l| l.client == client_id))
                            .and_then(|l| l.connection.as_mut())
                        {
                            c.code = Some(update.code)
                        }
                    }
                    Err(e) => {
                        if let Some(panel) = app.collab.panel.as_mut() {
                            panel.error = Some(e)
                        }
                    }
                }
                cx.notify()
            });
        })
        .detach();
    }
    /// Shares the tab in front with the name typed in the panel: with anyone who has the code,
    /// who waits to be let in. A document this computer's agents are in already gets a code, and
    /// they stay.
    pub fn share_tab(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        let tab = self
            .tabs
            .get(self.active)
            .ok_or_else(|| anyhow::anyhow!("Open a document to share"))?;
        ensure!(
            tab.shareable(),
            "Save as DOCX, PPTX or XLSX to share this document"
        );
        if let Some(live) = tab.shared() {
            ensure!(live.host && live.private, "Already sharing this document");
            return self.publish_private(w, cx);
        }
        let id = collab::random_text(9).map_err(anyhow::Error::msg)?;
        let name = self.display_name();
        self.host_tab(self.active, id, name, false, w, cx)
    }
    /// Lets this computer's agents into a tab's document that isn't shared: a session with no
    /// code, which only they join, until Share gives it one (main's `openToAgents`).
    pub fn open_to_agents(
        &mut self,
        index: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if self.tabs.get(index).and_then(File::shared).is_some() {
            return Ok(());
        }
        let id = collab::random_text(9).map_err(anyhow::Error::msg)?;
        let name = Some(self.display_name())
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "The person sharing".into());
        self.host_tab(index, id, name, true, w, cx)
    }
    fn host_tab(
        &mut self,
        index: usize,
        id: String,
        name: String,
        private: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let services = self.approvals(w, cx);
        let tab = &mut self.tabs[index];
        ensure!(
            tab.shareable(),
            "Writan can’t open this document to agents."
        );
        let bytes = tab.bytes(cx)?;
        let file = tab.name().to_owned();
        let mut live = Live::new(id.clone(), name.clone(), true, private);
        live.snapshot = Some(tab.revision(cx));
        tab.attach(live);
        let color = color_for(if name.is_empty() { &id } else { &name });
        let start = Start {
            services,
            file,
            bytes,
            private,
            internet: true,
            name: name.clone(),
        };
        self.run_session(id, name, color, Way::Host(start), w, cx);
        Ok(())
    }
    /// Gives a session only agents were in a code, so people can join it too.
    fn publish_private(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        let name = self.display_name();
        let live = self.tabs[self.active]
            .live_mut()
            .ok_or_else(|| anyhow::anyhow!("Not shared"))?;
        if live.publishing {
            return Ok(());
        }
        let (Some(session), Some(Invite::Local { token, .. })) =
            (live.session().map(str::to_owned), live.invite().cloned())
        else {
            bail!("Opening the document took too long.");
        };
        live.publishing = true;
        let client_id = live.client.clone();
        let services = self.approvals(w, cx);
        cx.spawn_in(w, async move |this, cx| {
            let result =
                client::run(collab::collab_publish(services, session.clone(), token)).await;
            let _ = this.update(cx, |app, cx| {
                let Some(index) = app
                    .tabs
                    .iter()
                    .position(|f| f.live().is_some_and(|l| l.client == client_id))
                else {
                    client::end_share(session);
                    return;
                };
                if let Some(panel) = app.collab.panel.as_mut() {
                    panel.busy = false;
                }
                let live = app.tabs[index].live_mut().unwrap();
                live.publishing = false;
                match result {
                    Ok(p) if live.on() => {
                        let c = live.connection.as_mut().unwrap();
                        c.code = Some(p.code);
                        c.internet = p.internet;
                        c.internet_error = p.internet_error;
                        live.private = false;
                        live.waiting.clear();
                        live.message = None;
                        if live.name != name {
                            live.name = name.clone();
                            if let Some(you) = live.you.as_mut() {
                                you.name = name.clone();
                            }
                            if let Some(conn) = live.conn() {
                                let _ = collab::collab_send(
                                    conn,
                                    json!({"t":"rename","name":name}).to_string().into_bytes(),
                                );
                            }
                            app.rename_agents(&client_id, &name);
                        }
                    }
                    Ok(_) => client::end_share(session),
                    Err(e) => {
                        if let Some(panel) = app.collab.panel.as_mut() {
                            panel.error = Some(e)
                        }
                    }
                }
                app.close_if_no_agents(index);
                cx.notify()
            });
        })
        .detach();
        Ok(())
    }
    /// Joins a document someone shared, from its six-digit code: opens it in a new tab once it
    /// arrives. Returns the attempt, which closing the dialog gives up.
    pub fn join_shared(
        &mut self,
        code: String,
        name: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> u32 {
        self.collab.attempts += 1;
        let attempt = self.collab.attempts;
        let id = collab::random_text(9).unwrap_or_else(|_| attempt.to_string());
        let color = color_for(&name);
        let way = Way::Code { code, attempt };
        self.run_session(id, name, color, way, w, cx);
        attempt
    }
    /// Gives up the joins still under way (the Join dialog closed).
    pub fn cancel_joins(&mut self) {
        collab::collab_cancel_joins(self.collab.attempts);
    }
    fn run_session(
        &mut self,
        id: String,
        name: String,
        color: u32,
        way: Way,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let hosting = matches!(way, Way::Host(_));
        let attempt = match &way {
            Way::Code { attempt, .. } => Some(*attempt),
            _ => None,
        };
        cx.notify();
        let guest_name = name.clone();
        cx.spawn_in(w, async move |this, cx| {
            let result = client::run(handshake(id.clone(), name, color, way)).await;
            let mut events = match this.update_in(cx, |app, w, cx| {
                // Given up on (the dialog closed) while connecting: leave without opening anything.
                if attempt.is_some() && app.collab.join.as_ref().map(|j| j.attempt) != attempt {
                    return None;
                }
                match result.map_err(anyhow::Error::msg).and_then(|welcome| {
                    app.accept_session(&id, &guest_name, hosting, welcome, w, cx)
                }) {
                    Ok(events) => {
                        if attempt.is_some() {
                            app.collab.join = None;
                        }
                        app.track_collab();
                        cx.notify();
                        Some(events)
                    }
                    Err(e) => {
                        if attempt.is_some() {
                            if let Some(join) = app.collab.join.as_mut() {
                                join.busy = false;
                                join.error = Some(e.to_string());
                            }
                        } else if let Some(file) = app
                            .tabs
                            .iter_mut()
                            .find(|t| t.live().is_some_and(|l| l.client == id))
                        {
                            file.finish_share(Status::Disconnected, Some(e.to_string()));
                            if let Some(panel) = app.collab.panel.as_mut() {
                                panel.busy = false;
                                panel.error = Some(e.to_string());
                            }
                        } else {
                            app.status = format!("Cannot connect · {e}");
                        }
                        cx.notify();
                        None
                    }
                }
            }) {
                Ok(Some(events)) => events,
                _ => return,
            };
            loop {
                let input = events
                    .recv()
                    .await
                    .ok_or_else(|| "Connection closed".to_string())
                    .and_then(message);
                let keep = this.update_in(cx, |app, _, cx| {
                    let own = app.collab.own_agents.clone();
                    let Some(index) = app
                        .tabs
                        .iter()
                        .position(|t| t.shared().is_some_and(|l| l.client == id))
                    else {
                        return false;
                    };
                    let mut heard = Heard::default();
                    let file = &mut app.tabs[index];
                    let result =
                        input.and_then(|(msg, _)| file.apply_shared(&msg, &own, &mut heard));
                    let title = file.title();
                    if let Err(e) = &result {
                        let host = file.live().is_some_and(|l| l.host);
                        let message = if e.starts_with("Sharing has stopped") || !host {
                            if e.starts_with("Sharing has stopped") {
                                e.clone()
                            } else {
                                format!(
                                    "{e} Your copy is still here; save a copy to keep your changes."
                                )
                            }
                        } else {
                            format!("Sharing stopped: {e}")
                        };
                        let status = if e.starts_with("Sharing has stopped") {
                            Status::Ended
                        } else {
                            Status::Disconnected
                        };
                        file.finish_share(status, Some(message));
                        app.agents_follow_ended(&id);
                    }
                    for (peer, joined) in heard.arrivals {
                        app.arrive(title.clone(), peer, joined, cx);
                    }
                    app.agents_tidy();
                    app.chat_seen();
                    app.track_collab();
                    cx.notify();
                    result.is_ok()
                });
                if !matches!(keep, Ok(true)) {
                    break;
                }
            }
        })
        .detach();
    }
    /// Shows that someone came or went, for a few seconds. Not for an agent's own copies.
    fn arrive(&mut self, title: String, peer: Peer, joined: bool, cx: &mut Context<Self>) {
        self.collab.next_arrival += 1;
        let id = self.collab.next_arrival;
        let arrivals = &mut self.collab.arrivals;
        if arrivals.len() > 3 {
            arrivals.remove(0);
        }
        arrivals.push(Arrival {
            id,
            title,
            peer,
            joined,
        });
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(6500))
                .await;
            let _ = this.update(cx, |app, cx| {
                app.collab.arrivals.retain(|a| a.id != id);
                cx.notify()
            });
        })
        .detach();
    }
    fn accept_session(
        &mut self,
        id: &str,
        name: &str,
        hosting: bool,
        welcome: Welcome,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<UnboundedReceiver<Frame>> {
        let Welcome {
            connection,
            events,
            message,
            payload,
        } = welcome;
        let own = self.collab.own_agents.clone();
        let file = if hosting {
            self.tabs
                .iter_mut()
                .find(|t| t.live().is_some_and(|l| l.client == id))
                .ok_or_else(|| anyhow::anyhow!("The tab closed before sharing started."))?
        } else {
            let kind = message["session"]["kind"].as_str().unwrap_or_default();
            ensure!(
                supported(kind) && !payload.is_empty(),
                "Writan can’t open this kind of document."
            );
            let name = message["session"]["name"]
                .as_str()
                .unwrap_or("Shared")
                .rsplit(['/', '\\'])
                .next()
                .unwrap_or("Shared");
            let stem = std::path::Path::new(name)
                .file_stem()
                .and_then(|s| s.to_str())
                .filter(|s| !s.is_empty())
                .unwrap_or("Shared");
            let file_name = format!("{}.{}", stem.replace([':', '\0'], "_"), kind);
            let mut file = File::from_bytes(None, &file_name, Some(payload.into()), w, cx)?;
            file.require_save_as();
            self.show(file, w, cx);
            let file = &mut self.tabs[self.active];
            file.attach(Live::new(id.into(), String::new(), false, false));
            file
        };
        let live = file.slot().as_mut().unwrap();
        if !hosting {
            live.name = name.into();
        }
        // A failed handshake must leave the original undo history intact. Do
        // not start a replica on edits made *after* its snapshot was sent.
        if let Some(snapshot) = live.snapshot.take() {
            ensure!(
                file.revision(cx) == snapshot,
                "The file changed while connecting. Share again to include those changes."
            );
        }
        let r = file.replica().unwrap();
        r.collab_start(id);
        for op in message["ops"].as_array().into_iter().flatten() {
            r.collab_receive(op);
        }
        let live = file.slot().as_mut().unwrap();
        live.connection = Some(connection);
        live.welcome(&message, &own);
        live.seq = message["seq"].as_u64().unwrap_or(0);
        live.status = Status::Live;
        file.note_lost();
        Ok(events)
    }
    /// Stops sharing the tab at `index` (the host) or leaves it (a guest). The agents that
    /// joined through it leave with it.
    pub fn stop_sharing(&mut self, index: usize) {
        let Some(file) = self.tabs.get_mut(index) else {
            return;
        };
        let Some(client_id) = file.live().map(|l| l.client.clone()) else {
            return;
        };
        file.detach_share();
        self.track_collab();
        if self.collab.chat_shown.as_deref() == Some(&client_id) {
            self.collab.chat_shown = None;
        }
        self.agents_follow_ended(&client_id);
    }
    /// A tab shared with this computer's agents only ends when the last of them leaves.
    pub fn close_if_no_agents(&mut self, index: usize) {
        let Some(live) = self.tabs.get(index).and_then(File::shared) else {
            return;
        };
        if !live.private || live.publishing {
            return;
        }
        if self.collab.agents.follows(&live.client) {
            return;
        }
        self.stop_sharing(index);
    }
    /// The tab sharing whose client is `client`.
    pub fn shared_index(&self, client: &str) -> Option<usize> {
        self.tabs
            .iter()
            .position(|f| f.shared().is_some_and(|l| l.client == client))
    }
    /// Sharing state for the panels and commands, with the menu commands main.rs routes here.
    pub fn share_action(
        &mut self,
        cmd: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        match cmd {
            "Join shared file…" => self.open_join(w, cx),
            "Share" | "Share…" => self.toggle_share_panel(w, cx),
            "Copy join code" => {
                if let Some(code) = self
                    .tabs
                    .get(self.active)
                    .and_then(File::shared)
                    .and_then(Live::code)
                {
                    cx.write_to_clipboard(ClipboardItem::new_string(code.to_owned()));
                    self.status = "Join code copied".into()
                }
            }
            "Stop sharing" | "Leave session" => self.stop_sharing(self.active),
            _ if cmd.starts_with("Restore change ") || cmd.starts_with("Dismiss change ") => {
                let id = cmd
                    .split_whitespace()
                    .last()
                    .unwrap_or_default()
                    .parse::<u64>()?;
                let tab = self
                    .tabs
                    .get_mut(self.active)
                    .ok_or_else(|| anyhow::anyhow!("Open a document"))?;
                if cmd.starts_with("Restore") {
                    ensure!(tab.restore_lost(id), "Can no longer restore this change")
                } else {
                    tab.dismiss_lost(id)
                }
            }
            _ => bail!("Unknown sharing command"),
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::{
        Connection, File, Heard, Live, Services, Start, Status, Tab, Way, collab, color_for,
        handshake, json, message, unbounded_channel,
    };
    use office_core::model::blocks_text;
    use std::collections::HashSet;
    use std::time::Duration;

    #[test]
    fn colors_follow_main() {
        // main's colorFor over the same names.
        assert_eq!(color_for(""), 0xe5484d);
        assert_eq!(color_for("a"), super::COLORS[97 % 8]);
        assert_eq!(color_for("ab"), super::COLORS[(97 * 31 + 98) % 8]);
    }

    #[test]
    fn peers_of_other_computers_show_as_their_persons() {
        let own: HashSet<String> = ["mine".to_owned()].into();
        let theirs = json!({"client":"x","name":"Claude","agent":"claude","owner":"Yoav","color":"#d97757","listens":true});
        let p = super::Peer::parse(&theirs, &own).unwrap();
        assert_eq!(p.name, "Yoav’s Claude");
        assert!(p.listens);
        let mut mine = theirs.clone();
        mine["client"] = "mine".into();
        assert_eq!(super::Peer::parse(&mine, &own).unwrap().name, "Claude");
        let person = json!({"client":"p","name":"Ada","owner":"Eli","listens":true,"color":"#30a46c","host":true});
        let p = super::Peer::parse(&person, &own).unwrap();
        assert_eq!(
            (p.name.as_str(), p.host, p.listens, p.color),
            ("Ada", true, false, 0x30a46c)
        );
    }

    #[test]
    fn private_session_syncs_an_unsaved_document_and_live_edits() {
        let rt = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .unwrap();
        rt.block_on(async {
            tokio::time::timeout(Duration::from_secs(10), round_trip())
                .await
                .expect("relay timed out")
                .unwrap()
        })
    }
    async fn round_trip() -> Result<(), String> {
        let own = HashSet::new();
        let mut tab = Tab::blank();
        tab.doc.insert_text("before");
        let bytes = tab.bytes().unwrap();
        let start = Start {
            services: Services::new(|_, _| {}),
            file: tab.name.clone(),
            bytes: bytes.clone(),
            private: true,
            internet: false,
            name: "Host".into(),
        };
        let mut host = handshake("host".into(), "Host".into(), 0x3e63dd, Way::Host(start)).await?;
        assert!(host.connection.code.is_none());
        let (url, token) = host.connection.local_credentials.take().unwrap();
        let (send, mut events) = unbounded_channel();
        let id = collab::collab_connect(url, send).await?;
        let mut guest_link = Connection::default();
        guest_link.id = Some(id);
        let hello = json!({"t":"hello","v":1,"binary":true,"client":"guest","clientKey":"second","name":"Guest","color":"#aa3377","token":token});
        collab::collab_send(id, hello.to_string().into_bytes())?;
        let (welcome, payload) = message(events.recv().await.unwrap())?;
        assert_eq!(welcome["t"], "welcome", "{welcome}");
        assert_eq!(payload, bytes);
        let mut guest =
            Tab::from_bytes(std::path::Path::new("guest.docx"), payload.into()).unwrap();
        tab.doc.collab_start("host");
        guest.doc.collab_start("guest");
        let mut a = File::Word(Box::new(tab));
        let mut b = File::Word(Box::new(guest));
        let mut live = Live::new("host".into(), "Host".into(), true, true);
        live.status = Status::Live;
        live.connection = Some(host.connection);
        a.attach(live);
        let mut live = Live::new("guest".into(), "Guest".into(), false, false);
        live.status = Status::Live;
        live.connection = Some(guest_link);
        live.welcome(&welcome, &own);
        b.attach(live);
        let (join, _) = message(host.events.recv().await.unwrap())?;
        assert_eq!(join["t"], "join");
        let mut heard = Heard::default();
        a.apply_shared(&join, &own, &mut heard)?;
        assert_eq!(heard.arrivals.len(), 1);
        assert!(heard.arrivals[0].1);
        for (sender, text) in [(true, " after"), (false, "guest ")] {
            let f = if sender { &mut a } else { &mut b };
            if let File::Word(t) = f {
                t.doc.insert_text(text);
            }
            f.flush_share()?;
            for (file, rx) in [(&mut a, &mut host.events), (&mut b, &mut events)] {
                // Each caret's place follows the op; apply both.
                loop {
                    let (msg, _) = message(rx.recv().await.unwrap())?;
                    file.apply_shared(&msg, &own, &mut Heard::default())?;
                    if msg["t"] == "op" {
                        break;
                    }
                    assert_eq!(msg["t"], "presence", "{msg}");
                }
            }
            let (File::Word(x), File::Word(y)) = (&a, &b) else {
                unreachable!()
            };
            assert_eq!(blocks_text(x.doc.body()), blocks_text(y.doc.body()));
            assert!(blocks_text(x.doc.body()).contains(text));
            assert!(!x.doc.collab_pending() && !y.doc.collab_pending());
        }
        // Each copy tells the others where it is, once per move.
        let here = r#"{"sheet":"Data","a":[1,2],"f":[3,4]}"#;
        b.send_place(here.into())?;
        b.send_place(here.into())?;
        b.send_place(r#"{"sheet":"Data","a":[5,5],"f":[5,5]}"#.into())?;
        for want in [[3, 4], [5, 5]] {
            // The shared file is a Word document, so its own caret presence
            // arrives too. Skip to the sheet places this test sends.
            let p = loop {
                let (p, _) = message(host.events.recv().await.unwrap())?;
                assert_eq!(p["t"], "presence", "{p}");
                if p["data"]["sheet"] == "Data" {
                    break p;
                }
            };
            a.apply_shared(&p, &own, &mut Heard::default())?;
            let places = a.places();
            assert_eq!((places.len(), places[0].name), (1, "Guest"));
            assert_eq!(places[0].color, 0xaa3377);
            assert_eq!(places[0].at["f"], json!(want));
        }
        // Only agents can originate chat. People can view it and get an
        // unread count on the file receiving it.
        b.apply_shared(
            &json!({"t":"say","client":"x","name":"Editor","agent":"assistant","text":"Ready"}),
            &own,
            &mut Heard::default(),
        )?;
        let live = b.live().unwrap();
        assert_eq!(live.chat.last().unwrap().text, "Ready");
        assert_eq!(
            (live.chat.last().unwrap().name.as_str(), live.unread()),
            ("Editor", 1)
        );
        b.detach_share();
        loop {
            let (msg, _) = message(host.events.recv().await.unwrap())?;
            let mut heard = Heard::default();
            a.apply_shared(&msg, &own, &mut heard)?;
            if msg["t"] == "leave" {
                assert_eq!(heard.arrivals[0].0.name, "Guest");
                assert!(!heard.arrivals[0].1);
                break;
            }
            assert_eq!(msg["t"], "presence", "{msg}");
            // The host draws the guest's caret where the guest left it.
            let File::Word(t) = &a else { unreachable!() };
            let places = t.sharing.as_ref().unwrap().places();
            assert_eq!(
                places.iter().map(|p| (p.name, p.color)).collect::<Vec<_>>(),
                [("Guest", 0xaa3377)]
            );
        }
        // The guest that left is still known by name, for the changes it made.
        assert_eq!(a.live().unwrap().name_of("guest"), Some("Guest"));
        a.detach_share();
        Ok(())
    }
}
