//! Editing a document together, on the local network or over the internet.
//!
//! Sharing starts a relay (`relay.rs`, run by `server.rs`) in this app. The relay only puts edits
//! in order; every copy of the document, the host's included, applies that order itself. The
//! host's page connects to its own relay over 127.0.0.1 like any guest, through `client.rs`,
//! because the web view isn't allowed to open WebSockets itself.
//!
//! In the app, sharing also puts the session's code in the code directory (`directory.rs`), and
//! guests anywhere reach the relay through an `iroh` connection to this app (`p2p.rs`). When that
//! can't start, the code works on the local network only (`codes.rs`), where guests reach the relay
//! through a second `iroh` endpoint with no relays. Either way the connection is encrypted and
//! the host lets each guest in. The relay itself takes WebSockets from this computer only.
//!
//! Each connection's messages reach the page on the channel it was opened with, as UTF-8 bytes,
//! and then its end as `{ closed }` (`Frames`). Not as events: Tauri delivers an event as a
//! script with the message inside, and the web view takes seconds to run one holding a picture
//! of a few megabytes, where a channel lets the page fetch the bytes. A relay says nothing until
//! it has the client's hello, so no message arrives before `collab_connect` has returned the conn
//! id.

pub mod background;
pub mod client;
pub mod codes;
pub mod directory;
pub mod errands;
mod going_on;
pub mod guests;
pub(crate) mod keep;
pub mod lost;
pub mod mcp;
mod names;
pub mod p2p;
pub mod paused;
mod random;
pub mod relay;
pub mod server;
pub mod shared;
#[cfg(test)]
mod simulation;
pub(crate) mod socket;
pub mod store;
pub mod tailnet;
pub mod turns;

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex, OnceLock};
use std::time::{Duration, Instant, SystemTime};

use serde::Serialize;
use tauri::ipc::{Channel, InvokeBody, InvokeResponseBody, Request};
use tauri::{AppHandle, Emitter, Manager, Runtime};

use errands::{Errand, Schedule, What, Whereabouts, NEWS};
use guests::{Guests, Heard, Unsent, Waiting, Who};
use iroh::SecretKey;
use p2p::{Build, DirectoryEntry, HostEvents, P2pClient, P2pHost};
use paused::{Found, Paused, Trouble};
pub(crate) use random::random_text;
use server::Server;
use turns::Place;

/// The relay's port when it's free. Guests looking for a join code ask this port.
const PORT: u16 = codes::DISCOVERY_PORT;

/// The relay, while anything is shared.
static SERVER: Mutex<Option<Server>> = Mutex::new(None);

/// The sessions that wait for their document to be opened again.
static PAUSED: OnceLock<Arc<Paused>> = OnceLock::new();

/// The copies this person has of documents others share.
static GUESTS: OnceLock<Arc<Guests>> = OnceLock::new();

/// This app's `iroh` endpoint, while something is shared over the internet.
static P2P_HOST: LazyLock<tokio::sync::Mutex<Option<Arc<P2pHost>>>> =
    LazyLock::new(|| tokio::sync::Mutex::new(None));

/// This app's `iroh` endpoint for the local network, while something is shared only there.
static LAN_HOST: LazyLock<tokio::sync::Mutex<Option<Arc<P2pHost>>>> =
    LazyLock::new(|| tokio::sync::Mutex::new(None));

enum Conn {
    Ws(client::Client),
    /// With the session it's into, if this computer could have that next (`handover.rs`).
    P2p(P2pClient, Option<String>),
}

impl Conn {
    fn send(&self, data: String) -> bool {
        match self {
            Conn::Ws(c) => c.send(data),
            Conn::P2p(c, _) => c.send(data),
        }
    }

    fn send_binary(&self, data: relay::Bytes) -> bool {
        match self {
            Conn::Ws(c) => c.send_binary(data),
            Conn::P2p(c, _) => c.send_binary(data),
        }
    }

    fn close(&self) {
        match self {
            Conn::Ws(c) => c.close(),
            Conn::P2p(c, _) => c.close(),
        }
    }
}

/// The page's open connections, by the id the page knows them by.
static CLIENTS: LazyLock<Mutex<HashMap<u32, Conn>>> = LazyLock::new(Default::default);
static NEXT_CONN: AtomicU32 = AtomicU32::new(1);
/// Joins still connecting or waiting to be let in, by the page's attempt number, for
/// `collab_cancel_joins`; and the attempts up to which joins are given up, which can come first.
static JOINING: LazyLock<Mutex<Joining>> = LazyLock::new(Default::default);

#[derive(Default)]
struct Joining {
    /// By connection id, which a page loaded later doesn't reuse: the attempt and its cancel.
    waiting: HashMap<u32, (u32, tokio::sync::oneshot::Sender<()>)>,
    given_up_to: u32,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ShareInfo {
    pub session: String,
    pub token: String,
    pub host_key: String,
    pub port: u16,
    /// For the host's own connection, and agents on this computer.
    pub local_url: String,
    /// How others find it. Absent for a document only agents on this computer are let into.
    #[serde(flatten)]
    pub published: Option<Published>,
}

/// How others join a session.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Published {
    /// This machine's addresses on the local network, the likeliest first.
    pub addresses: Vec<String>,
    /// The relay's link, `ws://<first address>:<port>/v1/<session>?token=<token>`. The app's relay
    /// takes it from this computer only; guests use the code.
    pub invite_url: String,
    /// Six digits a guest joins with: anywhere when `internet`, else on the network (`codes.rs`).
    /// Either way guests wait for the host to let them in, as do their agents. It works until
    /// sharing stops.
    pub code: String,
    /// Whether the code is in the directory, for guests anywhere.
    pub internet: bool,
    /// Why sharing over the internet didn't start, when it didn't.
    pub internet_error: Option<String>,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CodeUpdate {
    pub session: String,
    pub code: String,
}

/// `collab-join-request`: someone waits to be let in (`waiting`), or stopped waiting. `agent` is
/// set for a guest's AI agent, whose `name` already says whose it is.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
struct JoinRequestEvent<'a> {
    request: &'a str,
    session: &'a str,
    name: &'a str,
    #[serde(skip_serializing_if = "Option::is_none")]
    agent: Option<&'a str>,
    waiting: bool,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct P2pConnInfo {
    pub conn: u32,
    pub token: String,
    /// For a person: what their agents join the same session with. Empty for an agent.
    pub seat: String,
}

/// Why joining failed. The page shows `message`, or its own words for `code`, which is the host's
/// `error` (`Answer` in p2p.rs) when it gave one.
#[derive(Serialize, Clone, Debug)]
pub struct JoinFailed {
    code: Option<&'static str>,
    message: String,
    /// With the code `moved`: where the document is shared now, and this person's seat there.
    #[serde(skip_serializing_if = "Option::is_none")]
    at: Option<Box<Place>>,
}

impl From<String> for JoinFailed {
    fn from(message: String) -> Self {
        let at = p2p::moved_to(&message).map(Box::new);
        let code = match at {
            Some(_) => Some("moved"),
            None => p2p::refusals::error_of(&message),
        };
        Self { code, message, at }
    }
}

/// Where a connection's messages go in the page, in order, and then its end.
#[derive(Clone)]
struct Frames(Channel<InvokeResponseBody>);

impl Frames {
    fn message(&self, data: &str) {
        let _ = self
            .0
            .send(InvokeResponseBody::Raw(data.as_bytes().to_vec()));
    }

    fn binary(&self, data: &[u8]) {
        let _ = self.0.send(InvokeResponseBody::Raw(data.to_vec()));
    }

    /// The person sharing is asked, before anything else when joining with a code.
    fn waiting(&self) {
        let body = serde_json::json!({ "waiting": true }).to_string();
        let _ = self.0.send(InvokeResponseBody::Json(body));
    }

    fn closed(&self, reason: String) {
        let body = serde_json::json!({ "closed": reason }).to_string();
        let _ = self.0.send(InvokeResponseBody::Json(body));
    }
}

struct AppHostEvents<R: Runtime> {
    app: AppHandle<R>,
}

impl<R: Runtime> HostEvents for AppHostEvents<R> {
    fn join_request(
        &self,
        request: &str,
        session: &str,
        name: &str,
        agent: Option<&str>,
        waiting: bool,
    ) {
        let event = JoinRequestEvent {
            request,
            session,
            name,
            agent,
            waiting,
        };
        let _ = self.app.emit("collab-join-request", event);
    }

    fn heard(&self, session: &str) {
        let _ = self.app.emit("collab-heard", session);
    }
}

/// This machine's IPv4 addresses on the networks it's on. Connecting a UDP socket sends
/// nothing, but makes the system pick the interface it would route through. The public
/// address finds the main network; the private ones find others, like a second adapter.
fn lan_addresses() -> Vec<Ipv4Addr> {
    let targets = [
        "1.1.1.1:80",
        "10.254.254.254:80",
        "172.16.0.1:80",
        "192.168.0.1:80",
    ];
    let mut found = Vec::new();
    for target in targets {
        let Ok(socket) = UdpSocket::bind("0.0.0.0:0") else {
            continue;
        };
        if socket.connect(target).is_err() {
            continue;
        }
        if let Ok(addr) = socket.local_addr() {
            if let IpAddr::V4(ip) = addr.ip() {
                if !ip.is_loopback() && !ip.is_unspecified() && !found.contains(&ip) {
                    found.push(ip);
                }
            }
        }
    }
    found
}

/// Makes macOS ask whether Writan may reach the local network, if nobody has answered yet.
///
/// macOS 15 and later ask the first time an app does something on the local network that
/// macOS checks, and until the person allows it, connections to other machines there fail with
/// "no route to host". Connecting to the router isn't checked, but sending to the mDNS group is,
/// so sharing and joining start with an empty mDNS query (a header asking nothing, which
/// responders ignore). That way the question comes when the person has just pressed Share or
/// Join, with the reason from the app's Info.plist. macOS says nothing about the answer; a
/// guest's connection failing with "no route to host" is how the page finds out. Other
/// systems have no such permission.
#[tauri::command]
pub fn collab_local_network() {
    #[cfg(target_os = "macos")]
    if let Ok(socket) = UdpSocket::bind("0.0.0.0:0") {
        let _ = socket.send_to(&[0u8; 12], "224.0.0.251:5353");
    }
}

/// Opens System Settings at Privacy & Security › Local Network, where Writan can be allowed
/// after someone said no. Only on macOS.
#[tauri::command]
pub fn collab_network_settings() {
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("/usr/bin/open")
            .arg("x-apple.systempreferences:com.apple.preference.security?Privacy_LocalNetwork")
            .spawn();
    }
}

/// Shares a document: starts the relay if need be and makes a session for it. The page then
/// connects to `localUrl` and says hello with `hostKey` and the document. `name` and `kind` are
/// for the page's own records; guests see the ones in the host's hello. `build` is the page's
/// engine, which guests need the same of.
///
/// With `private`, only agents on this computer can join, through the MCP server, until
/// `collab_publish` gives it a code. Otherwise it gets one now (see `collab_publish`).
#[tauri::command]
pub async fn collab_share<R: Runtime>(
    app: AppHandle<R>,
    name: String,
    kind: String,
    internet: Option<bool>,
    private: Option<bool>,
    build: Build,
) -> Result<ShareInfo, String> {
    let _ = (name, kind);
    let own = own(&app).await;
    let (session, token, host_key, port) = {
        let mut slot = SERVER.lock().unwrap();
        let server =
            running(&mut slot, own, true).map_err(|e| format!("Couldn't start sharing: {e}"))?;
        let session = random_text(12)?;
        let token = random_text(24)?;
        let host_key = random_text(24)?;
        server.register(&session, &token, &host_key);
        (session, token, host_key, server.port())
    };
    let published = if private.unwrap_or(false) {
        None
    } else {
        Some(publish(&app, &session, &token, internet.unwrap_or(true), build).await?)
    };
    Ok(ShareInfo {
        local_url: format!("ws://127.0.0.1:{port}/v1/{session}"),
        session,
        token,
        host_key,
        port,
        published,
    })
}

/// A document whose sharing goes on.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase", tag = "state")]
pub enum GoneOn {
    /// It's shared again. The page connects as for `ShareInfo`, but brings no document: it gets
    /// that, with every change, in the relay's welcome. `collab_publish` then gives it a code.
    #[serde(rename_all = "camelCase")]
    Shared {
        session: String,
        token: String,
        host_key: String,
        local_url: String,
        name: String,
        kind: String,
        /// How many of the changes the document's file has.
        saved: Option<u64>,
        /// Whether it has ever had one.
        has_file: bool,
    },
    /// Something else changed the file, so its session stays paused.
    Changed { session: String },
    /// Someone else has it (`handover.rs`).
    Moved { session: String, at: Place },
}

/// Whether the document at `path` was shared from here, and its sharing is paused.
#[tauri::command]
pub async fn collab_paused<R: Runtime>(app: AppHandle<R>, path: String) -> bool {
    match paused(&app) {
        Some(paused) => blocking(move || paused.has(&path)).await.unwrap_or(false),
        None => false,
    }
}

/// Goes on sharing the document at `path`, whose bytes have the SHA-256 `sha`. `None` when its
/// sharing isn't paused.
#[tauri::command]
pub async fn collab_resume<R: Runtime>(
    app: AppHandle<R>,
    path: String,
    sha: String,
) -> Result<Option<GoneOn>, String> {
    let Some(paused) = paused(&app) else {
        return Ok(None);
    };
    let (at, now) = (path.clone(), sha.clone());
    let session = match blocking(move || paused.find(&at, &now)).await? {
        None => return Ok(None),
        Some(Found::Changed(session)) => return Ok(Some(GoneOn::Changed { session })),
        Some(Found::Moved(session, at)) => return Ok(Some(GoneOn::Moved { session, at })),
        Some(Found::Same(session)) => session,
    };
    go_on(&app, session, Some((path, sha))).await.map(Some)
}

/// Goes on with a session whatever its document's file is now, for a tab of its own.
#[tauri::command]
pub async fn collab_resume_apart<R: Runtime>(
    app: AppHandle<R>,
    session: String,
) -> Result<GoneOn, String> {
    if let Some(paused) = paused(&app) {
        let id = session.clone();
        if let Some(at) = blocking(move || paused.at(&id)).await? {
            return Ok(GoneOn::Moved { session, at });
        }
    }
    go_on(&app, session, None).await
}

async fn go_on<R: Runtime>(
    app: &AppHandle<R>,
    session: String,
    file: Option<(String, String)>,
) -> Result<GoneOn, String> {
    let own = own(app).await;
    blocking(move || {
        let mut slot = SERVER.lock().unwrap();
        let server =
            running(&mut slot, own, true).map_err(|e| format!("Couldn't start sharing: {e}"))?;
        let file = file
            .as_ref()
            .map(|(path, sha)| (path.as_str(), sha.as_str()));
        let resumed = server.resume(&session, file).map_err(|e| match e {
            store::OpenError::Busy => "Another copy of Writan shares it.".to_owned(),
            store::OpenError::Io(e) => format!("What Writan kept of it can't be read: {e}"),
            _ => "What Writan kept of it can't be read.".to_owned(),
        })?;
        Ok(GoneOn::Shared {
            local_url: format!("ws://127.0.0.1:{}/v1/{session}", server.port()),
            session,
            token: resumed.token,
            host_key: resumed.host_key,
            name: resumed.name,
            kind: resumed.kind,
            saved: resumed.saved,
            has_file: resumed.has_file,
        })
    })
    .await?
}

/// A session that went to this person (`handover.rs`), for their page to join as its host.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Held {
    session: String,
    token: String,
    host_key: String,
    local_url: String,
    /// How many of the changes the document's file has.
    saved: Option<u64>,
}

/// What this computer knows of where a session is.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub enum Known {
    Here(Held),
    There(Place),
}

/// Makes this computer ready to have a session it's offered (`turns.rs`), from this person's own copy, `id` in Shared
/// with me. Where it can be reached for it, which whoever offers it needs to know. `home`: the way to its owner,
/// for someone else's document.
#[tauri::command]
pub async fn collab_ready<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    offer: String,
    home: Option<store::Way>,
    build: Build,
) -> Result<String, String> {
    let offer: relay::Offer = serde_json::from_str(&offer).map_err(|e| e.to_string())?;
    let (session, lock) = (offer.session.clone(), offer.lock.clone());
    let ways = offer.ways();
    let guests = guests(&app).ok_or("Couldn't find Writan's data folder.")?;
    let paused = paused(&app).ok_or("Couldn't find Writan's data folder.")?;
    let me = p2p::address(&identity(&app).await, ways, &session);
    let theirs = paused.clone();
    blocking(move || {
        let copy = guests.contents(&id)?;
        let ready = theirs.ready(offer, copy, me, home);
        ready.map_err(|e| format!("{e:?}"))
    })
    .await??;
    let _ = BUILD.set(build);
    let to = reached(&app, &session, ways).await;
    if to.is_err() {
        let _ = blocking(move || paused.forget(&session, &lock)).await;
    }
    to
}

/// Where others reach a copy's computer, and its signature for that (`turns::is_at`).
#[derive(Serialize)]
pub struct Reached {
    to: String,
    by: iroh::Signature,
}

/// Where others reach this computer for a session it's in with a kept copy (`id` in Shared with me, as `client`), as it could
/// have that next. The others hear it from whoever has the session.
#[tauri::command]
pub async fn collab_reached<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    client: String,
) -> Result<Reached, String> {
    let (_, session) = going_on::session_in(&id).ok_or("That isn't a shared document.")?;
    let ways = going_on::ways_of(session).ok_or("It isn't open.")?;
    let to = reached(&app, session, ways).await?;
    let keys = p2p::signs_with(identity(&app).await);
    let by = keys.is_at(session, &client, &to);
    Ok(Reached {
        by: by.ok_or("Writan's own key can't be read.")?,
        to,
    })
}

/// Has this computer reachable for a session that isn't open here, and says where.
async fn reached<R: Runtime>(
    app: &AppHandle<R>,
    session: &str,
    ways: relay::Ways,
) -> Result<String, String> {
    listen(app).await?;
    let host = if ways.internet {
        &*P2P_HOST
    } else {
        &*LAN_HOST
    };
    let host = host.lock().await.clone();
    let host = host.ok_or("Sharing stopped before it started.")?;
    if ways.internet && !host.is_online().await {
        return Err(p2p::OFFLINE.to_owned());
    }
    let to = host.invite(session)?;
    // What it signs has to be by the address others know, and what it's asked is by its own key.
    let me = p2p::address(&identity(app).await, ways, session);
    if p2p::id_of(&to) != p2p::id_of(&me) {
        return Err("Writan's own key can't be read.".into());
    }
    Ok(to)
}

/// The offer with that lock never counted (`Paused::forget`).
#[tauri::command]
pub async fn collab_forget<R: Runtime>(app: AppHandle<R>, session: String, lock: String) {
    if let Some(paused) = paused(&app) {
        let _ = blocking(move || paused.forget(&session, &lock)).await;
    }
}

/// The page heard where a session is (`at`), or asks. When it's here it's opened, for the page to join as its host.
/// `own`: it's of this person's own document. `file` is that one's, as its path and the SHA-256 of what's there.
#[tauri::command]
pub async fn collab_known<R: Runtime>(
    app: AppHandle<R>,
    session: String,
    at: Option<Place>,
    own: bool,
    file: Option<(String, String)>,
) -> Result<Option<Known>, String> {
    let Some(paused) = paused(&app) else {
        return Ok(None);
    };
    if let Some(at) = at {
        going_on::is_moved(&session, &at);
        let bridge = bridge(&app).await?;
        let id = session.clone();
        blocking(move || bridge.hear(&id, &at, false)).await?;
    }
    let id = session.clone();
    let known = blocking(move || (paused.holds(&id, own), paused.at(&id), paused.ways(&id)));
    let (holds, at, ways) = known.await?;
    // The seat in its own file is the one it was told.
    let at = going_on::at(&session).into_iter().chain(at);
    let at = at.max_by_key(|at| (at.turn, !at.seat.is_empty()));
    if own && !holds && at.is_some() {
        // The owner doesn't wait for ever, also when nobody tells them of a seat where it is.
        let copy = format!("own/{session}");
        going_on::Watched::new(&app, &copy, ways).await;
    }
    // (Someone can be in their own session as a guest too.)
    let is_open = with_session(&session, |server| server.is_own(&session) == own);
    if holds || is_open == Ok(true) {
        return hold(&app, &session, own, file)
            .await
            .map(|h| Some(Known::Here(h)));
    }
    Ok(at.map(Known::There))
}

/// The session of someone else's document (`id` in Shared with me) when it's on this computer, opened if it wasn't.
#[tauri::command]
pub async fn collab_held<R: Runtime>(
    app: AppHandle<R>,
    id: String,
) -> Result<Option<Held>, String> {
    let Some(paused) = paused(&app) else {
        return Ok(None);
    };
    match blocking(move || paused.standing_in(&id)).await? {
        Some(session) => hold(&app, &session, false, None).await.map(Some),
        None => Ok(None),
    }
}

/// Follows a session of this person's that someone else has now, as a guest there: keeps a copy of it as
/// `who`, for the page to open like any other in Shared with me.
#[tauri::command]
pub async fn collab_follow<R: Runtime>(
    app: AppHandle<R>,
    session: String,
    who: Who,
) -> Result<(), String> {
    let guests = guests(&app).ok_or("Couldn't find Writan's data folder.")?;
    let paused = paused(&app).ok_or("Couldn't find Writan's data folder.")?;
    blocking(move || {
        let session = paused.read(&session).map_err(|e| format!("{e:?}"))?;
        guests.follow(who, session)
    })
    .await?
}

/// Opens a session that's on this computer, and lets those in who have a seat. `ours`: it's this person's own document,
/// which gets a code again.
async fn hold<R: Runtime>(
    app: &AppHandle<R>,
    session: &str,
    ours: bool,
    file: Option<(String, String)>,
) -> Result<Held, String> {
    let own = own(app).await;
    let id = session.to_owned();
    let (port, resumed) = blocking(move || {
        let mut slot = SERVER.lock().unwrap();
        let server =
            running(&mut slot, own, ours).map_err(|e| format!("Couldn't start sharing: {e}"))?;
        let file = file
            .as_ref()
            .map(|(path, sha)| (path.as_str(), sha.as_str()));
        let resumed = server.hold(&id, file).map_err(|e| format!("{e:?}"))?;
        Ok::<_, String>((server.port(), resumed))
    })
    .await??;
    let build = BUILD.get().cloned().unwrap_or_default();
    // Without a way in for the others this person still has the document.
    let host = if resumed.ways.internet {
        online(app, build).await
    } else {
        nearby(app, build).await
    };
    let reached = host.and_then(|host| {
        host.let_back(session, &resumed.token)?;
        let to = host.invite(session)?;
        with_session(session, |server| server.bridge().is_at(session, to))
    });
    if let Err(e) = reached {
        eprintln!("writan: {e}");
    }
    going_on::forget(session);
    Ok(Held {
        local_url: format!("ws://127.0.0.1:{port}/v1/{session}"),
        session: session.to_owned(),
        token: resumed.token,
        host_key: resumed.host_key,
        saved: resumed.saved,
    })
}

/// The page's engine, for those who come here for a session before its page is open.
static BUILD: OnceLock<Build> = OnceLock::new();

/// The relay's, started if it isn't running.
async fn bridge<R: Runtime>(app: &AppHandle<R>) -> Result<server::RelayBridge, String> {
    let own = own(app).await;
    blocking(move || {
        let mut slot = SERVER.lock().unwrap();
        let server =
            running(&mut slot, own, false).map_err(|e| format!("Couldn't start sharing: {e}"));
        server.map(Server::bridge)
    })
    .await?
}

/// How others have to be able to reach this computer though it shares nothing: for sessions that went from one computer
/// to another (`Paused::listens`), and for one it's in that could be its own next, also while it isn't connected. Getting online takes seconds, and
/// whoever leaves waits for it.
async fn listens() -> relay::Ways {
    let mut all = match PAUSED.get().cloned() {
        Some(paused) => blocking(move || paused.listens()).await.unwrap_or_default(),
        None => relay::Ways::default(),
    };
    let could = going_on::ways();
    all.internet |= could.internet;
    all.nearby |= could.nearby;
    all
}

/// Only one at a time opens or closes for that, so that nothing goes by how it was before the other.
static LISTENING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

/// Has them reach it, and closes what nothing needs any more. The relay's, when there's one.
async fn listen<R: Runtime>(app: &AppHandle<R>) -> Result<Option<server::RelayBridge>, String> {
    let _one = LISTENING.lock().await;
    let ways = listens().await;
    let build = BUILD.get().cloned().unwrap_or_default();
    if ways != relay::Ways::default() {
        bridge(app).await?;
    }
    if ways.internet {
        online(app, build.clone()).await?;
    }
    if ways.nearby {
        nearby(app, build).await?;
    }
    // A document may be about to be shared, whose endpoint has nothing yet.
    let open = |server: &Server| server.session_count() > 0;
    if !SERVER.lock().unwrap().as_ref().is_some_and(open) {
        close_unused(ways).await;
    }
    let server = SERVER.lock().unwrap();
    Ok(server.as_ref().map(Server::bridge))
}

/// Closes the endpoints that nobody needs, and the relay when it has nothing either.
async fn close_unused(ways: relay::Ways) {
    for (host, needed) in [(&*P2P_HOST, ways.internet), (&*LAN_HOST, ways.nearby)] {
        let mut slot = host.lock().await;
        if let Some(host) = slot.as_ref() {
            host.tidy();
            if host.is_empty() && !needed {
                slot.take().expect("checked").shutdown();
            }
        }
    }
    if ways == relay::Ways::default() {
        SERVER.lock().unwrap().take_if(|s| s.session_count() == 0);
    }
}

/// Tells others what they have to know of the sessions that went from one computer to another (`errands.rs`), for as
/// long as Writan runs.
async fn run_errands<R: Runtime>(app: AppHandle<R>) {
    let mut schedule = Schedule::default();
    let mut running = tokio::task::JoinSet::new();
    loop {
        let listening = listen(&app).await;
        if let Err(e) = &listening {
            eprintln!("writan: {e}");
        }
        let failed = listening.is_err();
        let bridge = listening.unwrap_or_default();
        if bridge.is_none() && !failed {
            // Nobody has to hear anything any more.
            schedule.due(Vec::new(), Instant::now());
        }
        if let Some(bridge) = bridge {
            let theirs = bridge.clone();
            let all = blocking(move || theirs.errands()).await.unwrap_or_default();
            for errand in schedule.due(all, Instant::now()) {
                // Not again while this one's at it.
                schedule.ran(&errand, false, Instant::now());
                running.spawn(run_errand(bridge.clone(), errand));
            }
        }
        let next = match schedule.next() {
            _ if failed => Duration::from_secs(20),
            Some(at) => {
                let wait = at.saturating_duration_since(Instant::now());
                wait.max(Duration::from_secs(1))
            }
            None => Duration::from_secs(300),
        };
        tokio::select! {
            () = NEWS.notified() => {}
            () = tokio::time::sleep(next) => {}
                        Some(Ok((errand, heard, news))) = running.join_next() => {
                schedule.ran(&errand, heard, Instant::now());
                if news {
                    let _ = app.emit("collab-heard", &errand.session);
                }
            }
        }
    }
}

/// Whether whoever an errand is to heard it, and whether they had news in return.
async fn run_errand(bridge: server::RelayBridge, errand: Errand) -> (Errand, bool, bool) {
    let hosts = [P2P_HOST.lock().await.clone(), LAN_HOST.lock().await.clone()];
    let hosts: Vec<_> = hosts.into_iter().flatten().collect();
    let to = |invite: &str| p2p::parse_invite(invite).ok();
    // Only the address that the proof names counts as whoever has it, however the other is reached.
    let here = to(&errand.place.to).map(|here| here.addr.id);
    let nearby = to(&errand.to).is_some_and(|to| to.is_nearby());
    let host = hosts.iter().find(|h| Some(h.id()) == here);
    let host = host.or_else(|| hosts.iter().find(|h| h.is_nearby() == nearby));
    let known = match host {
        Some(host) => host.tell(errand.clone()).await,
        None => Err("Nobody can be reached.".into()),
    };
    let Ok((known, later)) = known else {
        return (errand, false, false);
    };
    let news = later.is_some();
    let (told, theirs) = (errand.clone(), known.clone());
    let _ = blocking(move || bridge.told(&told, &theirs, later.as_ref())).await;
    // Whoever has it in an earlier turn still has to do something about it.
    let is_behind = matches!(known, Whereabouts::Here(turn) if turn < errand.place.turn);
    (errand, known != Whereabouts::Unclear && !is_behind, news)
}

/// At launch: deletes paused sessions whose time is up, and says what's to be said of the others
/// (`Paused::check`). From then on others can reach this computer for the sessions that went from one to another.
#[tauri::command]
pub async fn collab_check_paused<R: Runtime>(
    app: AppHandle<R>,
    build: Build,
) -> Result<Vec<Trouble>, String> {
    static ONCE: std::sync::Once = std::sync::Once::new();
    let _ = BUILD.set(build);
    let Some(paused) = paused(&app) else {
        return Ok(Vec::new());
    };
    let troubles = blocking(move || paused.check(SystemTime::now())).await;
    ONCE.call_once(|| {
        tauri::async_runtime::spawn(going_on::run(app.clone()));
        tauri::async_runtime::spawn(run_errands(app));
    });
    troubles
}

/// The person's answer about an old session (`Paused::answer`).
#[tauri::command]
pub async fn collab_answer_paused<R: Runtime>(
    app: AppHandle<R>,
    session: String,
    delete: bool,
) -> Result<(), String> {
    let paused = paused(&app).ok_or("Couldn't find Writan's data folder.")?;
    let id = session.clone();
    blocking(move || paused.answer(&id, delete)).await??;
    if delete {
        if let Some(server) = SERVER.lock().unwrap().as_ref() {
            // Whoever asks for it from now on hears that it's over.
            server.end_session(&session);
        }
    }
    Ok(())
}

/// Runs `job` where it may wait for the disk.
async fn blocking<T: Send + 'static>(
    job: impl FnOnce() -> T + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(job)
        .await
        .map_err(|e| e.to_string())
}

/// Gives a session shared with this computer's agents only (`collab_share` with `private`) a code,
/// so people can join it too. The same for one that goes on, and for one whose code works on the
/// local network only, which gets one for the internet if that works now.
#[tauri::command]
pub async fn collab_publish<R: Runtime>(
    app: AppHandle<R>,
    session: String,
    token: String,
    build: Build,
) -> Result<Published, String> {
    let published = publish(&app, &session, &token, true, build).await;
    if published.is_err() {
        // It was closed meanwhile, which can't take back what was still on its way.
        let gone = with_session(&session, |_| ()).is_err();
        if gone {
            leave_endpoints(&session).await;
        }
    }
    published
}

/// Gives `session` its code. Unless `internet` is false, the code goes in the directory, for
/// guests anywhere. When that fails (offline, say), the code is for the local network, as
/// `internetError` says. Guests wait for the host to let them in either way.
///
/// For a session that goes on, whoever was let in can come back the way they came, also when
/// that way has no code now, or can't be reached yet.
async fn publish<R: Runtime>(
    app: &AppHandle<R>,
    session: &str,
    token: &str,
    internet: bool,
    build: Build,
) -> Result<Published, String> {
    let (port, ways) = with_session(session, |server| {
        (server.network_port(), server.ways(session))
    })?;
    if ways.nearby {
        if let Ok(host) = nearby(app, build.clone()).await {
            host.let_back(session, token)?;
        }
    }
    let online = if internet {
        Some(share_online(app, session, token, build.clone(), ways.internet).await)
    } else {
        None
    };
    let (code, internet, internet_error) = match online {
        Some(Ok(code)) => {
            // One for the network from before would still work after this one is replaced.
            with_session(session, |server| server.drop_code(session))?;
            if let Some(host) = LAN_HOST.lock().await.as_ref() {
                host.change_key(session)?;
            }
            (code, true, None)
        }
        // An internet code is never answered on the local network, where it would still work
        // after it's been replaced.
        other => (
            share_nearby(app, session, token, build).await?,
            false,
            other.and_then(Result::err),
        ),
    };
    with_session(session, |server| server.has_way(session, internet))?;
    // The others have it from there, for when this computer is gone.
    let host = if internet { &*P2P_HOST } else { &*LAN_HOST };
    if let Some(to) = host
        .lock()
        .await
        .as_ref()
        .and_then(|h| h.invite(session).ok())
    {
        with_session(session, |server| server.bridge().is_at(session, to))?;
    }
    let addresses: Vec<String> = lan_addresses().iter().map(Ipv4Addr::to_string).collect();
    let first = addresses.first().map_or("127.0.0.1", String::as_str);
    Ok(Published {
        invite_url: format!("ws://{first}:{port}/v1/{session}?token={token}"),
        code,
        addresses,
        internet,
        internet_error,
    })
}

/// Runs `f` with the relay's server, unless `session` has ended.
fn with_session<T>(session: &str, f: impl FnOnce(&Server) -> T) -> Result<T, String> {
    let slot = SERVER.lock().unwrap();
    let server = slot.as_ref().filter(|s| s.has_session(session));
    server
        .map(f)
        .ok_or_else(|| "Sharing stopped before it started.".to_owned())
}

/// This computer's identities for the internet and the local network (`p2p::identity`). Without the
/// file they're in, sharing works all the same, and guests just can't come back after a restart.
async fn identity<R: Runtime>(app: &AppHandle<R>) -> (SecretKey, SecretKey) {
    let root = files_root(app);
    let kept = blocking(move || {
        p2p::identity(&root?)
            .inspect_err(|e| eprintln!("writan: {e}"))
            .ok()
    });
    let kept = kept.await.ok().flatten();
    kept.unwrap_or_else(|| (SecretKey::generate(), SecretKey::generate()))
}

/// Starts this app's endpoint if need be and puts `session` in the directory. With `back`, those who
/// were let in over the internet can come back as soon as it's reached, whatever comes of that.
async fn share_online<R: Runtime>(
    app: &AppHandle<R>,
    session: &str,
    token: &str,
    build: Build,
    back: bool,
) -> Result<String, String> {
    with_session(session, |_| ())?;
    let host = online(app, build).await?;
    if back {
        host.let_back(session, token)?;
    }
    let registered = if host.is_online().await {
        host.register(session, token, directory::directory_url())
            .await
    } else {
        Err(p2p::OFFLINE.to_owned())
    };
    if registered.is_err() {
        let mut slot = P2P_HOST.lock().await;
        if slot.as_ref().is_some_and(|h| h.is_empty()) {
            slot.take().expect("checked").shutdown();
        }
    }
    registered
}

/// The internet's endpoint, started if it isn't running.
async fn online<R: Runtime>(app: &AppHandle<R>, build: Build) -> Result<Arc<P2pHost>, String> {
    let mut slot = P2P_HOST.lock().await;
    let server = SERVER.lock().unwrap().as_ref().map(Server::bridge);
    let bridge = server.ok_or("Sharing stopped before it started.")?;
    drop_orphan(&mut slot, &bridge);
    if slot.is_none() {
        let events = Arc::new(AppHostEvents { app: app.clone() });
        let key = identity(app).await.0;
        *slot = Some(Arc::new(P2pHost::start(bridge, events, build, key).await?));
    }
    Ok(slot.clone().expect("set above"))
}

/// Lets go of an endpoint that lets people into an earlier relay. It can still be there when that
/// relay's last document closed while its code was on its way.
fn drop_orphan(slot: &mut Option<Arc<P2pHost>>, now: &server::RelayBridge) {
    if let Some(orphan) = slot.take_if(|host| !host.is_for(now)) {
        orphan.shutdown();
    }
}

/// Nobody can come into `session` any more, over the internet or the network. An endpoint with
/// nothing else to share closes.
async fn leave_endpoints(session: &str) {
    for host in [&*P2P_HOST, &*LAN_HOST] {
        if let Some(host) = host.lock().await.as_ref() {
            host.unregister(session);
        }
    }
    let _one = LISTENING.lock().await;
    close_unused(listens().await).await;
}

/// The local network's endpoint, started if it isn't running.
async fn nearby<R: Runtime>(app: &AppHandle<R>, build: Build) -> Result<Arc<P2pHost>, String> {
    let mut slot = LAN_HOST.lock().await;
    let server = SERVER.lock().unwrap().as_ref().map(Server::bridge);
    let bridge = server.ok_or("Sharing stopped before it started.")?;
    drop_orphan(&mut slot, &bridge);
    if slot.is_none() {
        let events = Arc::new(AppHostEvents { app: app.clone() });
        let key = identity(app).await.1;
        *slot = Some(Arc::new(P2pHost::local(bridge, events, build, key).await?));
    }
    Ok(slot.clone().expect("set above"))
}

/// Lets guests ask to join `session` on the local network, and gives it a code the relay answers
/// lookups for there.
async fn share_nearby<R: Runtime>(
    app: &AppHandle<R>,
    session: &str,
    token: &str,
    build: Build,
) -> Result<String, String> {
    let host = nearby(app, build.clone()).await?;
    let added = (|| {
        let key = host.add_local(session, token)?;
        let found = found(&host, session, key, build)?;
        with_session(session, |server| server.change_code(found))?
    })();
    if added.is_err() {
        host.unregister(session);
        let mut slot = LAN_HOST.lock().await;
        if slot.as_ref().is_some_and(|h| h.is_empty()) {
            slot.take().expect("checked").shutdown();
        }
    }
    added
}

async fn p2p_host() -> Result<Arc<P2pHost>, String> {
    P2P_HOST
        .lock()
        .await
        .clone()
        .ok_or_else(|| "Nothing is shared over the internet.".to_owned())
}

/// Gives an internet-shared session a new code; the old one stops working.
#[tauri::command]
pub async fn collab_rotate_code(session: String) -> Result<CodeUpdate, String> {
    let code = p2p_host().await?.rotate(&session).await?;
    Ok(CodeUpdate { session, code })
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Removed {
    /// The new code, or why there isn't one. The old one doesn't work either way.
    pub code: Option<String>,
    pub code_error: Option<String>,
}

/// Removes someone from a document this computer shares: whoever `client` is, here or not, and their
/// agents. The code changes, since they know it, so coming back takes the new one and being let in.
#[tauri::command]
pub async fn collab_remove(session: String, client: String) -> Result<Removed, String> {
    let seat = {
        let server = SERVER.lock().unwrap();
        let server = server
            .as_ref()
            .ok_or("This document isn't shared any more.")?;
        server.seat_of(&session, &client)
    };
    let seat = seat.ok_or("They didn't join from another computer.")?;
    // The key first: then nobody with the old code is let in after they're gone.
    let changed = change_keys(&session).await;
    end_seat(&session, &seat).await;
    let code = match changed {
        Ok(keys) => change_code(&session, keys).await,
        Err(e) => Err(e),
    };
    let (code, code_error) = match code {
        Ok(code) => (code, None),
        Err(e) => (None, Some(e)),
    };
    Ok(Removed { code, code_error })
}

/// Ends everything a seat allows, by its hash (`relay::hashed`), at once: whoever has it is told and
/// disconnected with their agents, agents that still wait are turned away, and it lets nobody in
/// again, also when they were away. The relay has the last word on a seat, under its lock, so nobody
/// slips in meanwhile. It does nothing for a seat that has ended.
async fn end_seat(session: &str, seat: &str) {
    if let Some(server) = SERVER.lock().unwrap().as_ref() {
        server.remove(session, seat);
    }
    for host in [&*P2P_HOST, &*LAN_HOST] {
        if let Some(host) = host.lock().await.as_ref() {
            host.turn_away(session, seat);
        }
    }
}

/// Where a session's key was changed, if it's shared there: with a local network code, the new key.
struct Changed {
    online: Option<Arc<P2pHost>>,
    nearby: Option<(Arc<P2pHost>, String)>,
}

/// Makes the code people join `session` with stop working (`P2pHost::change_key`).
async fn change_keys(session: &str) -> Result<Changed, String> {
    let mut changed = Changed {
        online: None,
        nearby: None,
    };
    if let Some(host) = P2P_HOST.lock().await.clone() {
        let has_code = host.has_code(session);
        if host.change_key(session)?.is_some() && has_code {
            changed.online = Some(host);
        }
    }
    if let Some(host) = LAN_HOST.lock().await.clone() {
        if let Some(key) = host.change_key(session)? {
            changed.nearby = Some((host, key));
        }
    }
    Ok(changed)
}

/// Gets `session` another code, after `change_keys`. `None` when it had none.
async fn change_code(session: &str, changed: Changed) -> Result<Option<String>, String> {
    if let Some(host) = changed.online {
        return host.rotate(session).await.map(Some);
    }
    let Some((host, key)) = changed.nearby else {
        return Ok(None);
    };
    let found = found(&host, session, key, host.build())?;
    let server = SERVER.lock().unwrap();
    let server = server
        .as_ref()
        .ok_or("This document isn't shared any more.")?;
    server.change_code(found).map(Some)
}

/// What a code for the local network finds.
fn found(host: &P2pHost, session: &str, key: String, build: Build) -> Result<codes::Found, String> {
    let (id, port) = host.local_addr()?;
    Ok(codes::Found {
        session: session.to_owned(),
        key,
        id,
        port,
        build,
    })
}

/// Lets someone in, or doesn't, after `collab-join-request`, from the internet or the network.
#[tauri::command]
pub async fn collab_approve_join(request: String, allow: bool) -> Result<(), String> {
    let hosts = [P2P_HOST.lock().await.clone(), LAN_HOST.lock().await.clone()];
    if hosts.iter().flatten().any(|h| h.answer(&request, allow)) {
        Ok(())
    } else {
        Err("They stopped waiting.".into())
    }
}

/// Finds who is sharing with a six-digit code and returns their invite. A code that starts with 0
/// is on the local network (`codes.rs`), found there and only there; any other is in the
/// directory, for a `writan-p2p://` invite. So a code shared over the internet is never
/// broadcast nearby, where anyone could hear it and answer, and a local one never leaves.
#[tauri::command]
pub async fn collab_find(code: String) -> Result<String, String> {
    let code: String = code.chars().filter(char::is_ascii_digit).collect();
    if !codes::is_code(&code) {
        return Err("A code is six digits.".into());
    }
    let local = codes::is_local(&code);
    tauri::async_runtime::spawn_blocking(move || {
        if local {
            return codes::find(&code, &lan_addresses());
        }
        find_online(&code)?.ok_or_else(|| {
            "Nobody is sharing with that code. Check it, or ask for a new one: a code works while its document is shared. If they have Writan 0.13 or older, ask for their link instead."
                .to_owned()
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

fn find_online(code: &str) -> Result<Option<String>, String> {
    let Some(found) = directory::lookup_room(&directory::directory_url(), code)? else {
        return Ok(None);
    };
    let entry: DirectoryEntry = serde_json::from_value(found.endpoint_addr)
        .map_err(|_| "The directory sent an address Writan can't read.".to_owned())?;
    p2p::encode_invite(&entry).map(Some)
}

/// Where shared documents' sessions are kept while they're shared (`store.rs`).
fn files_root<R: Runtime>(app: &AppHandle<R>) -> Option<PathBuf> {
    Some(app.path().app_data_dir().ok()?.join("collab"))
}

/// The sessions that are paused, or `None` without a data folder.
fn paused<R: Runtime>(app: &AppHandle<R>) -> Option<Arc<Paused>> {
    if let Some(paused) = PAUSED.get() {
        return Some(paused.clone());
    }
    let root = files_root(app)?;
    Some(PAUSED.get_or_init(|| Paused::new(root)).clone())
}

/// What this computer's relay needs: its paused sessions, and its keys.
struct Own {
    paused: Option<Arc<Paused>>,
    keys: (SecretKey, SecretKey),
}

/// Reads those, so that nothing waits for that with a lock held.
async fn own<R: Runtime>(app: &AppHandle<R>) -> Own {
    let paused = paused(app);
    if let Some(theirs) = paused.clone() {
        let _ = blocking(move || theirs.ids()).await;
    }
    let keys = identity(app).await;
    Own { paused, keys }
}

/// The relay's server, started if it isn't running. It keeps its sessions in files, and those that
/// are paused in `paused`.
/// `shares`: for a document of this person's, whose code others may look up on the network.
fn running(slot: &mut Option<Server>, own: Own, shares: bool) -> std::io::Result<&Server> {
    const PORTS: [u16; 2] = [PORT, 0];
    if let Some(server) = slot.as_mut().filter(|_| shares) {
        server.open_to_network(&PORTS)?;
    }
    if slot.is_none() {
        let server = match shares {
            true => Server::start_app(&PORTS)?,
            false => Server::start_here()?,
        };
        if let Some(paused) = own.paused {
            server.keep_files(paused);
        }
        server.watches(going_on::all(&own.keys));
        server.sign_with(p2p::signs_with(own.keys));
        *slot = Some(server);
    }
    Ok(slot.as_ref().expect("started above"))
}

/// Stops sharing, or with `pause` until the document is opened again: everyone in the session is told
/// and disconnected, and its code leaves the directory. When nothing else is shared, the relay stops listening, and when nothing is shared
/// over the internet or the network, so does that endpoint.
#[tauri::command]
pub async fn collab_unshare(session: String, pause: Option<bool>) {
    // The page has just sent its last changes and `end` or `pause`, and closed its connection. Those come
    // through a socket, which this call can overtake: the others would then miss them, and not
    // hear that some are missing. So the session ends by itself, unless that takes too long.
    for _ in 0..100 {
        let shared = {
            let slot = SERVER.lock().unwrap();
            slot.as_ref().is_some_and(|s| s.has_session(&session))
        };
        if !shared {
            break;
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    }
    // It's someone else's as soon as a slow disk says so, and only then does anyone hear that.
    for _ in 0..600 {
        let is_leaving = |server: &Server| server.is_leaving(&session);
        if !SERVER.lock().unwrap().as_ref().is_some_and(is_leaving) {
            break;
        }
        tokio::time::sleep(Duration::from_millis(100)).await;
    }
    // The relay first, so guests over the internet get its `end` before the endpoint closes.
    {
        let slot = SERVER.lock().unwrap();
        if let Some(server) = slot.as_ref() {
            if pause.unwrap_or(false) {
                server.pause_session(&session);
            } else {
                server.end_session(&session);
            }
        }
    }
    leave_endpoints(&session).await;
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct AgentsInfo {
    pub port: u16,
    /// The page's key to `/bridge/<key>`.
    pub bridge_key: String,
}

/// Lets AI agents in through Writan's MCP server, at `/mcp` on its own port, from a process that
/// can keep running after Writan quits (`background.rs`). With `background`, a call that
/// comes while Writan is closed opens it. The page then connects to `/bridge/<bridgeKey>` to
/// answer their tool calls.
#[tauri::command]
pub async fn agents_enable(background: Option<bool>) -> Result<AgentsInfo, String> {
    let config = tauri::async_runtime::spawn_blocking(move || {
        background::enable(background.unwrap_or(false))
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("Couldn't let agents in: {e}"))?;
    Ok(AgentsInfo {
        port: config.port,
        bridge_key: config.key,
    })
}

/// Stops letting agents in: the MCP server quits, and doesn't start at login any more.
#[tauri::command]
pub async fn agents_disable() {
    let _ = tauri::async_runtime::spawn_blocking(background::disable).await;
}

/// Whether MCP runs while Writan is closed and whether a call may open it.
#[tauri::command]
pub async fn agents_set_background(on: bool) -> Result<(), String> {
    tauri::async_runtime::spawn_blocking(move || background::set_background(on))
        .await
        .map_err(|e| e.to_string())?
}

/// Whether agents on the person's other devices can reach the MCP server through Tailscale.
#[tauri::command]
pub async fn agents_tailnet() -> tailnet::Tailnet {
    tauri::async_runtime::spawn_blocking(background::tailnet_status)
        .await
        .unwrap_or_default()
}

/// Lets agents on the person's other devices reach the MCP server through Tailscale, or stops.
/// A link Tailscale needs the person to follow first opens in the browser.
#[tauri::command]
pub async fn agents_tailnet_set<R: Runtime>(
    app: AppHandle<R>,
    on: bool,
) -> Result<tailnet::Tailnet, String> {
    tauri::async_runtime::spawn_blocking(move || {
        background::share_on_tailnet(on, |link| {
            use tauri_plugin_opener::OpenerExt;
            let _ = app.opener().open_url(link, None::<&str>);
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Forgets what an earlier page started: its connections and the sessions it shared, which are
/// paused. The page calls it when it loads, so reloading it doesn't leave others editing a session
/// no page follows. It goes on with them as it opens their documents again.
#[tauri::command]
pub async fn collab_reset() {
    for (_, c) in CLIENTS.lock().unwrap().drain() {
        c.close();
    }
    // The page counts its attempts from 1 again.
    *JOINING.lock().unwrap() = Joining::default();
    if let Some(server) = SERVER.lock().unwrap().take() {
        server.pause_all();
    }
    for host in [&*P2P_HOST, &*LAN_HOST] {
        if let Some(host) = host.lock().await.take() {
            host.shutdown();
        }
    }
    going_on::clear();
    // The page opens the copies it wants again.
    if let Some(guests) = GUESTS.get().cloned() {
        let _ = blocking(move || guests.settle()).await;
    }
    NEWS.notify_one();
}

/// How long quitting waits for that.
const PASSING: Duration = Duration::from_secs(3);

/// On quit: everyone in a shared document hears that it's closed, and its codes leave the directory.
/// Waits a few seconds at most, and only when something is shared over the internet or the
/// network.
pub fn end_on_exit() {
    if let Some(server) = SERVER.lock().unwrap().take() {
        server.pause_all();
        // Whoever has a session now that was here can be waiting for it.
        let mut passed = server.bridge().errands();
        passed.retain(|e| e.what == What::Passed);
        tauri::async_runtime::block_on(async {
            let mut running = tokio::task::JoinSet::new();
            for errand in passed {
                running.spawn(run_errand(server.bridge(), errand));
            }
            let _ = tokio::time::timeout(PASSING, running.join_all()).await;
        });
    }
    let take = |slot: &tokio::sync::Mutex<Option<Arc<P2pHost>>>| {
        slot.try_lock().ok().and_then(|mut slot| slot.take())
    };
    let (internet, nearby) = (take(&P2P_HOST), take(&LAN_HOST));
    if internet.is_some() || nearby.is_some() {
        let close = |host: Option<Arc<P2pHost>>| async move {
            if let Some(host) = host {
                host.shutdown_and_wait().await;
            }
        };
        tauri::async_runtime::block_on(async move {
            tokio::join!(close(internet), close(nearby));
        });
    }
    if let Some(guests) = GUESTS.get() {
        guests.settle();
    }
    keep::settle(keep::LIMIT);
}

/// Opens a connection to a relay (`ws://` or `wss://`) and returns its id.
#[tauri::command]
pub async fn collab_connect<R: Runtime>(
    app: AppHandle<R>,
    url: String,
    keep: Option<Who>,
    events: Channel<InvokeResponseBody>,
) -> Result<u32, String> {
    // Someone who has the session for its owner goes on keeping their own copy too.
    let keep = keep.and_then(|who| Some((who, guests(&app)?)));
    let pending = client::connect_async(&url).await?;
    let conn = NEXT_CONN.fetch_add(1, Ordering::Relaxed);
    // Held while the connection starts, so a quick close can't remove it before it's added.
    let mut clients = CLIENTS.lock().unwrap();
    let (on_message, on_closed) = (Frames(events.clone()), Frames(events));
    let client = pending.run_frames(
        move |frame| match frame {
            socket::Incoming::Text(data) => {
                if let Some((who, guests)) = &keep {
                    guests.hear(who, Heard::Text(data.as_str().to_owned()));
                }
                on_message.message(data.as_str());
            }
            socket::Incoming::Binary(data) => {
                if let Some((who, guests)) = &keep {
                    guests.hear(who, Heard::Binary(data.to_vec()));
                }
                on_message.binary(&data);
            }
        },
        move |reason| {
            CLIENTS.lock().unwrap().remove(&conn);
            on_closed.closed(reason);
        },
    )?;
    clients.insert(conn, Conn::Ws(client));
    Ok(conn)
}

/// Joins a session found in the directory or on the network (`writan-p2p://…` from `collab_find`),
/// as `name`, and
/// returns the connection's id, the session's token for the hello and the seat for this person's
/// agents. Once the host is asked, the page hears so (`Frames::waiting`), then this waits for the host
/// to let this copy in. `attempt` goes up with each
/// join from the Join dialog, for `collab_cancel_joins`.
///
/// An AI agent in this app joins a document its person joined with their `seat` and which `agent`
/// it is, and no `attempt`: closing the Join dialog doesn't give it up. `at` is where the page knows the session is,
/// when it went there from someone else's computer (`turns.rs`). With `keep`, what a person's
/// copy hears is kept on disk too (`guests.rs`).
#[tauri::command]
#[allow(clippy::too_many_arguments)] // The page passes them by name.
pub async fn collab_connect_p2p<R: Runtime>(
    app: AppHandle<R>,
    url: String,
    name: String,
    attempt: Option<u32>,
    seat: Option<String>,
    agent: Option<String>,
    resume: Option<bool>,
    engine: String,
    at: Option<Place>,
    keep: Option<Who>,
    events: Channel<InvokeResponseBody>,
) -> Result<P2pConnInfo, JoinFailed> {
    let invite = p2p::parse_invite(&url)?;
    let conn = NEXT_CONN.fetch_add(1, Ordering::Relaxed);
    let cancelled = match attempt {
        Some(attempt) => Some(start_join(conn, attempt)?),
        None => None,
    };
    let (on_waiting, on_message, on_closed) = (
        Frames(events.clone()),
        Frames(events.clone()),
        Frames(events),
    );
    let guests = guests(&app);
    let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let closed_cb = closed.clone();
    let can_host = keep.is_some() && agent.is_none();
    let ways = relay::Ways {
        internet: can_host && !invite.is_nearby(),
        nearby: can_host && invite.is_nearby(),
    };
    let watched = match keep.as_ref().filter(|_| can_host) {
        Some(who) => going_on::Watched::new(&app, &who.id, ways).await,
        None => None,
    };
    let at = match &watched {
        Some(watched) => watched.latest(at),
        None => at,
    };
    let (theirs, gone) = (watched.clone(), watched.clone());
    let guest = p2p::Guest {
        name,
        seat: seat.unwrap_or_default(),
        resume: resume.unwrap_or(false),
        engine,
        at,
        can_host,
        agent,
    };
    let joined = p2p::connect(
        invite,
        guest,
        move || on_waiting.waiting(),
        move |frame| {
            let keep = keep.as_ref().zip(guests.as_ref());
            match frame {
                                p2p::Frame::Text(data) => {
                    if let Some((who, guests)) = keep {
                        guests.hear(who, Heard::Text(data.to_owned()));
                    }
                    if let Some(watched) = &theirs {
                        watched.hears(data);
                    }
                    on_message.message(data);
                }
                p2p::Frame::Binary(data) => {
                    if let Some((who, guests)) = keep {
                        guests.hear(who, Heard::Binary(data.to_vec()));
                    }
                    on_message.binary(data);
                }
            }
        },
        move |reason| {
            {
                let mut clients = CLIENTS.lock().unwrap();
                                closed_cb.store(true, Ordering::Release);
                clients.remove(&conn);
                // Another one into it can have begun already.
                let is_into = |c: &Conn, w: &going_on::Watched| {
                    matches!(c, Conn::P2p(_, Some(s)) if *s == w.session)
                };
                if let Some(gone) = &gone {
                    if !clients.values().any(|c| is_into(c, gone)) {
                        gone.is_connected(false);
                    }
                }
            }
            on_closed.closed(reason);
        },
        async move {
            match cancelled {
                Some(cancelled) => drop(cancelled.await),
                None => std::future::pending().await,
            }
        },
    )
    .await;
    JOINING.lock().unwrap().waiting.remove(&conn);
    if let (Err(_), Some(_), Some(watched)) = (&joined, attempt, &watched) {
        // Nobody opened it.
        going_on::forget(&watched.session);
    }
    let (client, token, seat) = joined?;
    {
        let mut clients = CLIENTS.lock().unwrap();
        if !closed.load(Ordering::Acquire) {
            if let Some(watched) = &watched {
                watched.is_connected(true);
            }
            let session = watched.map(|w| w.session);
            clients.insert(conn, Conn::P2p(client, session));
        }
    }
    if can_host {
        // (Not when it closes: one that's lost is soon there again.)
        NEWS.notify_one();
    }
    Ok(P2pConnInfo { conn, token, seat })
}

/// The copies of documents others share, or `None` without a data folder.
fn guests<R: Runtime>(app: &AppHandle<R>) -> Option<Arc<Guests>> {
    if let Some(guests) = GUESTS.get() {
        return Some(guests.clone());
    }
    let root = files_root(app)?.join("guests");
    Some(GUESTS.get_or_init(|| Guests::new(root)).clone())
}

/// A copy of a document in Shared with me that was kept here, as a binary envelope for the page to go
/// on with (`Guests::open`). Empty when there's none.
#[tauri::command]
pub async fn shared_kept_open<R: Runtime>(
    app: AppHandle<R>,
    id: String,
) -> Result<tauri::ipc::Response, String> {
    let Some(guests) = guests(&app) else {
        return Ok(tauri::ipc::Response::new(Vec::new()));
    };
    let kept = blocking(move || guests.open(&id)).await??;
    Ok(tauri::ipc::Response::new(
        kept.map_or_else(Vec::new, |k| k.to_vec()),
    ))
}

/// Keeps a guest's unsent changes (`Guests::keep_unsent`).
#[tauri::command]
pub async fn shared_kept_unsent<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    unsent: Unsent,
) -> Result<(), String> {
    let guests = guests(&app).ok_or("Couldn't find Writan's data folder.")?;
    blocking(move || guests.keep_unsent(&id, unsent)).await?
}

/// The relay has another history than a kept copy: it goes back to what both have, and brings the rest
/// (`Guests::back`). The copy as from `shared_kept_open`, or empty when they have nothing in common.
#[tauri::command]
pub async fn shared_kept_back<R: Runtime>(
    app: AppHandle<R>,
    id: String,
    names: Vec<(u64, String)>,
) -> Result<tauri::ipc::Response, String> {
    let guests = guests(&app).ok_or("Couldn't find Writan's data folder.")?;
    let kept = blocking(move || guests.back(&id, names)).await??;
    Ok(tauri::ipc::Response::new(
        kept.map_or_else(Vec::new, |k| k.to_vec()),
    ))
}

/// Whether a kept copy has changes that never arrived.
#[tauri::command]
pub async fn shared_kept_has_unsent<R: Runtime>(app: AppHandle<R>, id: String) -> bool {
    match guests(&app) {
        Some(guests) => blocking(move || guests.has_unsent(&id))
            .await
            .unwrap_or(false),
        None => false,
    }
}

/// The copies that have something to bring to where their session is now, though nobody has them open (`Guests::leave`), by
/// their ids in Shared with me. `closed`: someone just closed one, so only those that were in its way are there to open.
#[tauri::command]
pub async fn shared_kept_left<R: Runtime>(
    app: AppHandle<R>,
    closed: bool,
) -> Result<Vec<String>, String> {
    let (Some(guests), Some(paused)) = (guests(&app), paused(&app)) else {
        return Ok(Vec::new());
    };
    blocking(move || {
        let new = guests.bring_left(&paused);
        if closed {
            new
        } else {
            guests.left()
        }
    })
    .await
}

/// A guest's tab closed, or with `forget` its sharing is over, and nothing of it stays.
#[tauri::command]
pub fn shared_kept_close<R: Runtime>(app: AppHandle<R>, id: String, forget: bool) {
    if let Some((_, session)) = going_on::session_in(&id) {
        going_on::forget(session);
    }
    if let Some(guests) = guests(&app) {
        if forget {
            guests.forget(&id);
        } else {
            guests.close(&id);
        }
    }
}

/// At launch: deletes the kept copies whose time is up, and says which the person has to be asked
/// about (`Guests::check`).
#[tauri::command]
pub async fn shared_kept_check<R: Runtime>(app: AppHandle<R>) -> Result<Vec<Waiting>, String> {
    match guests(&app) {
        Some(guests) => blocking(move || guests.check(SystemTime::now())).await,
        None => Ok(Vec::new()),
    }
}

/// The person keeps an old copy for as long again.
#[tauri::command]
pub fn shared_kept_longer<R: Runtime>(app: AppHandle<R>, id: String) {
    if let Some(guests) = guests(&app) {
        guests.keep_longer(&id);
    }
}

/// Notes a join as waiting, unless it was given up already. What finishes when it's given up.
fn start_join(conn: u32, attempt: u32) -> Result<tokio::sync::oneshot::Receiver<()>, String> {
    let mut joining = JOINING.lock().unwrap();
    if attempt <= joining.given_up_to {
        return Err("Cancelled.".into());
    }
    let (cancel, cancelled) = tokio::sync::oneshot::channel();
    joining.waiting.insert(conn, (attempt, cancel));
    Ok(cancelled)
}

/// Gives up the joins still connecting or waiting to be let in (the Join dialog closed).
#[tauri::command]
pub fn collab_cancel_joins(up_to: u32) {
    let mut joining = JOINING.lock().unwrap();
    joining.given_up_to = joining.given_up_to.max(up_to);
    let (given_up, rest) = std::mem::take(&mut joining.waiting)
        .into_iter()
        .partition::<HashMap<_, _>, _>(|(_, (attempt, _))| *attempt <= up_to);
    joining.waiting = rest;
    for (_, (_, cancel)) in given_up {
        let _ = cancel.send(());
    }
}

/// Sends one text or binary frame on a connection: raw bytes on the connection named by the
/// `x-conn` header. Frames starting with `relay::BINARY_MAGIC` travel as raw binary envelopes;
/// all other frames are UTF-8 JSON text.
#[tauri::command]
pub fn collab_send(request: Request<'_>) -> Result<(), String> {
    let conn = request
        .headers()
        .get("x-conn")
        .and_then(|v| v.to_str().ok())
        .and_then(|v| v.parse::<u32>().ok())
        .ok_or("Missing connection.")?;
    let InvokeBody::Raw(bytes) = request.body() else {
        return Err("Expected the message as bytes.".into());
    };
    if bytes.first() == Some(&relay::BINARY_MAGIC) {
        let data = relay::Bytes::from(bytes.clone());
        let clients = CLIENTS.lock().unwrap();
        return match clients.get(&conn) {
            Some(c) if c.send_binary(data) => Ok(()),
            _ => Err("Not connected.".into()),
        };
    }
    let data = String::from_utf8(bytes.clone()).map_err(|_| "The message isn't UTF-8.")?;
    let clients = CLIENTS.lock().unwrap();

    match clients.get(&conn) {
        Some(c) if c.send(data) => Ok(()),
        _ => Err("Not connected.".into()),
    }
}

/// Closes a connection. Its `{ closed }` frame follows.
#[tauri::command]
pub fn collab_close(conn: u32) {
    if let Some(c) = CLIENTS.lock().unwrap().get(&conn) {
        c.close();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use relay::Policy;

    #[test]
    fn collab_client_reaches_a_relay() {
        let server = Server::start(Policy::Open, &[0]).unwrap();
        let (tx, rx) = std::sync::mpsc::channel();
        let closed_tx = tx.clone();
        let client = client::connect(&format!("ws://127.0.0.1:{}/v1/s?token=t", server.port()))
            .unwrap()
            .run(
                move |text| tx.send(text.to_owned()).unwrap(),
                move |reason| closed_tx.send(format!("closed: {reason}")).unwrap(),
            )
            .unwrap();
        assert!(client.send(
            r#"{"t":"hello","v":1,"token":"t","client":"c","hostKey":"k","snapshot":{"name":"a","kind":"docx","bytes":""}}"#
                .into()
        ));
        let welcome = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert!(welcome.starts_with(r#"{"t":"welcome""#));
        client.close();
        let closed = rx.recv_timeout(std::time::Duration::from_secs(5)).unwrap();
        assert!(closed.starts_with("closed: "), "{closed}");
    }

    #[test]
    fn collab_unsharing_doesnt_overtake_the_hosts_last_messages() {
        let server = Server::start(Policy::Registered, &[0]).unwrap();
        server.register("s", "t", "k");
        let url = format!("ws://127.0.0.1:{}/v1/s", server.port());
        *SERVER.lock().unwrap() = Some(server);
        let join = |hello: &str| {
            let (tx, rx) = std::sync::mpsc::channel();
            let on_text = move |text: &str| drop(tx.send(text.to_owned()));
            let client = client::connect(&url).unwrap();
            let client = client.run(on_text, |_| {}).unwrap();
            assert!(client.send(hello.into()));
            let welcome = rx.recv_timeout(Duration::from_secs(5)).unwrap();
            assert!(welcome.starts_with(r#"{"t":"welcome""#));
            (client, rx)
        };
        let (host, _host_rx) = join(
            r#"{"t":"hello","v":1,"token":"t","client":"h","hostKey":"k","snapshot":{"name":"a","kind":"docx","bytes":""}}"#,
        );
        let (_guest, rx) = join(r#"{"t":"hello","v":1,"token":"t","client":"g"}"#);

        let picture = "x".repeat(4 << 20);
        host.send(format!(
            r#"{{"t":"op","id":"h:1","base":0,"steps":["{picture}"]}}"#
        ));
        host.send(r#"{"t":"end","missing":true}"#.into());
        host.close();
        tauri::async_runtime::block_on(collab_unshare("s".into(), None));

        let next = || rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(next().starts_with(r#"{"t":"op""#));
        assert!(next().contains(r#""missing":true"#));
    }
}
