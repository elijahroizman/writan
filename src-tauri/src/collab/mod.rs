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
pub(crate) mod keep;
pub mod mcp;
pub mod p2p;
pub(crate) mod paused;
mod random;
pub mod relay;
pub mod server;
pub(crate) mod socket;
pub mod store;
pub mod tailnet;

use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, UdpSocket};
use std::path::PathBuf;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use serde::Serialize;
use tauri::ipc::{Channel, InvokeBody, InvokeResponseBody, Request};
use tauri::{AppHandle, Emitter, Manager, Runtime};

use p2p::{Build, DirectoryEntry, HostEvents, Listing, P2pClient, P2pHost};
use paused::{Choice, Found, Old};
pub(crate) use random::random_text;
use server::RelayBridge;
use server::Server;

/// The relay's port when it's free. Guests looking for a join code ask this port.
const PORT: u16 = codes::DISCOVERY_PORT;

/// The relay, while anything is shared.
static SERVER: Mutex<Option<Server>> = Mutex::new(None);

/// This app's `iroh` endpoint, while something is shared over the internet.
static P2P_HOST: LazyLock<tokio::sync::Mutex<Option<Arc<P2pHost>>>> =
    LazyLock::new(|| tokio::sync::Mutex::new(None));

/// This app's `iroh` endpoint for the local network, while something is shared only there.
static LAN_HOST: LazyLock<tokio::sync::Mutex<Option<Arc<P2pHost>>>> =
    LazyLock::new(|| tokio::sync::Mutex::new(None));

enum Conn {
    Ws(client::Client),
    P2p(P2pClient),
}

impl Conn {
    fn send(&self, data: String) -> bool {
        match self {
            Conn::Ws(c) => c.send(data),
            Conn::P2p(c) => c.send(data),
        }
    }

    fn send_binary(&self, data: relay::Bytes) -> bool {
        match self {
            Conn::Ws(c) => c.send_binary(data),
            Conn::P2p(c) => c.send_binary(data),
        }
    }

    fn close(&self) {
        match self {
            Conn::Ws(c) => c.close(),
            Conn::P2p(c) => c.close(),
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
    /// For a person: the two words on their screen too.
    #[serde(skip_serializing_if = "Option::is_none")]
    words: Option<&'a str>,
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

    /// The two words the person sharing sees too, before anything else when joining with a code.
    fn words(&self, words: String) {
        let body = serde_json::json!({ "words": words }).to_string();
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
        words: Option<&str>,
        waiting: bool,
    ) {
        let event = JoinRequestEvent {
            request,
            session,
            name,
            agent,
            words,
            waiting,
        };
        let _ = self.app.emit("collab-join-request", event);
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
    let (session, token, host_key, port) = {
        let mut slot = SERVER.lock().unwrap();
        let server = running(&mut slot, files_root(&app))
            .map_err(|e| format!("Couldn't start sharing: {e}"))?;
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

/// Gives a session shared with this computer's agents only (`collab_share` with `private`) a code,
/// so people can join it too.
#[tauri::command]
pub async fn collab_publish<R: Runtime>(
    app: AppHandle<R>,
    session: String,
    token: String,
    build: Build,
) -> Result<Published, String> {
    publish(&app, &session, &token, true, build).await
}

/// Gives `session` its code. Unless `internet` is false, the code goes in the directory, for
/// guests anywhere. When that fails (offline, say), the code is for the local network, as
/// `internetError` says. Guests wait for the host to let them in either way.
///
/// One that goes on after a pause gets the code it had, if that's still to be had, and whoever was
/// let in before comes back without one. They may only find this computer over the internet, so when
/// that can't be reached now, it's tried again later (`collab-published`).
async fn publish<R: Runtime>(
    app: &AppHandle<R>,
    session: &str,
    token: &str,
    internet: bool,
    build: Build,
) -> Result<Published, String> {
    let (port, bridge, old) = {
        let slot = SERVER.lock().unwrap();
        let server = slot
            .as_ref()
            .filter(|s| s.has_session(session))
            .ok_or("Sharing stopped before it started.")?;
        let old = server.code(session).and_then(Listing::from_note);
        (server.port(), server.bridge(), old)
    };
    // One that was for the local network stays that.
    let internet = internet && old.as_ref().is_none_or(|old| old.room.is_some());
    let online = if internet {
        Some(share_online(app, bridge, session, token, old.as_ref(), build.clone()).await)
    } else {
        None
    };
    let (listing, internet_error) = match online {
        Some(Ok(listing)) => (listing, None),
        // An internet code is never answered on the local network, where it would still work
        // after it's been replaced.
        other => {
            let nearby = share_nearby(app, session, token, old.as_ref(), build.clone()).await?;
            let error = other.and_then(Result::err);
            if error.is_some() && old.is_some() {
                let (app, session, token) = (app.clone(), session.to_owned(), token.to_owned());
                tauri::async_runtime::spawn(online_later(app, session, token, build));
            }
            (nearby, error)
        }
    };
    // Not a code that only stands in for the one on the internet.
    if internet_error.is_none() || old_code(session).is_none() {
        note_code(session, &listing);
    }
    Ok(published(port, session, token, listing, internet_error))
}

fn old_code(session: &str) -> Option<store::Note> {
    SERVER.lock().unwrap().as_ref()?.code(session)
}

/// Keeps how people join `session` in its file, to go on with.
fn note_code(session: &str, listing: &Listing) {
    if let Some(server) = SERVER.lock().unwrap().as_ref() {
        server.note(session, listing.note());
    }
}

/// What the page shows about how people join.
fn published(
    port: u16,
    session: &str,
    token: &str,
    listing: Listing,
    internet_error: Option<String>,
) -> Published {
    let addresses: Vec<String> = lan_addresses().iter().map(Ipv4Addr::to_string).collect();
    let first = addresses.first().map_or("127.0.0.1", String::as_str);
    Published {
        invite_url: format!("ws://{first}:{port}/v1/{session}?token={token}"),
        internet: listing.room.is_some(),
        code: listing.code,
        addresses,
        internet_error,
    }
}

/// How often a session that went on without the internet tries that again.
const ONLINE_AGAIN: Duration = Duration::from_secs(30);

/// `collab-published`: a session can be joined over the internet now.
#[derive(Serialize, Clone, Debug)]
struct PublishedEvent {
    session: String,
    #[serde(flatten)]
    published: Published,
}

/// Puts a session that went on after a pause on the internet once that can be reached, for as long
/// as it's shared.
async fn online_later<R: Runtime>(app: AppHandle<R>, session: String, token: String, build: Build) {
    loop {
        tokio::time::sleep(ONLINE_AGAIN).await;
        let shared = {
            let slot = SERVER.lock().unwrap();
            let server = slot.as_ref().filter(|s| s.has_session(&session));
            server.map(|s| (s.port(), s.bridge(), s.code(&session)))
        };
        let Some((port, bridge, old)) = shared else {
            return;
        };
        let old = old.and_then(Listing::from_note);
        let online =
            share_online(&app, bridge, &session, &token, old.as_ref(), build.clone()).await;
        let Ok(listing) = online else { continue };
        if old_code(&session).is_none() {
            // It stopped or paused meanwhile, and nobody knew it was here.
            return close_session(&session, false).await;
        }
        note_code(&session, &listing);
        let event = PublishedEvent {
            published: published(port, &session, &token, listing, None),
            session,
        };
        let _ = app.emit("collab-published", event);
        return;
    }
}

/// This computer's key for good, for its endpoints (`p2p::endpoint_key`).
async fn endpoint_key<R: Runtime>(app: &AppHandle<R>) -> iroh::SecretKey {
    static ONE: tokio::sync::Mutex<Option<iroh::SecretKey>> = tokio::sync::Mutex::const_new(None);
    let mut one = ONE.lock().await;
    if let Some(key) = &*one {
        return key.clone();
    }
    let root = files_root(app);
    let read = move || root.map(|root| p2p::endpoint_key(&root));
    let key = tauri::async_runtime::spawn_blocking(read).await;
    let key = key.ok().flatten().unwrap_or_else(iroh::SecretKey::generate);
    one.insert(key).clone()
}

/// Starts this app's endpoint if need be and puts `session` in the directory, with the code it had
/// (`old`) if that works.
async fn share_online<R: Runtime>(
    app: &AppHandle<R>,
    bridge: RelayBridge,
    session: &str,
    token: &str,
    old: Option<&Listing>,
    build: Build,
) -> Result<Listing, String> {
    let key = endpoint_key(app).await;
    let host = {
        let mut slot = P2P_HOST.lock().await;
        if slot.is_none() {
            let events = Arc::new(AppHostEvents { app: app.clone() });
            *slot = Some(Arc::new(P2pHost::start(bridge, events, build, key).await?));
        }
        slot.clone().expect("set above")
    };
    let registered = async {
        let again = match old {
            Some(old) => host.register_again(session, token, old).await?,
            None => false,
        };
        if !again {
            let url = directory::directory_url();
            host.register(session, token, url).await?;
        }
        let listing = host.listing(session);
        listing.ok_or_else(|| "Sharing stopped.".to_owned())
    }
    .await;
    if registered.is_err() {
        let mut slot = P2P_HOST.lock().await;
        if slot.as_ref().is_some_and(|h| h.is_empty()) {
            slot.take().expect("checked").shutdown();
        }
    }
    registered
}

/// Starts the local network's endpoint if need be, lets guests ask to join `session` there, and
/// gives it a code the relay answers lookups for on the network.
async fn share_nearby<R: Runtime>(
    app: &AppHandle<R>,
    session: &str,
    token: &str,
    old: Option<&Listing>,
    build: Build,
) -> Result<Listing, String> {
    let endpoint = endpoint_key(app).await;
    let bridge = SERVER
        .lock()
        .unwrap()
        .as_ref()
        .ok_or("Sharing stopped before it started.")?
        .bridge();
    let mut slot = LAN_HOST.lock().await;
    if slot.is_none() {
        let events = Arc::new(AppHostEvents { app: app.clone() });
        *slot = Some(Arc::new(
            P2pHost::local(bridge, events, build.clone(), endpoint).await?,
        ));
    }
    let host = slot.clone().expect("set above");
    let old = old.filter(|old| old.room.is_none());
    let added = (|| {
        let key = host.add_local(session, token, old)?;
        let found = found(&host, session, key.clone(), build)?;
        let server = SERVER.lock().unwrap();
        let server = server
            .as_ref()
            .ok_or("Sharing stopped before it started.")?;
        let code = match old {
            Some(old) => server.add_code_again(&old.code, found)?,
            None => server.add_code(found)?,
        };
        Ok(Listing {
            code,
            key,
            room: None,
        })
    })();
    if added.is_err() {
        host.unregister(session);
        if host.is_empty() {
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
    let host = p2p_host().await?;
    let code = host.rotate(&session).await?;
    if let Some(listing) = host.listing(&session) {
        note_code(&session, &listing);
    }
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
    end_seat(&session, &seat).await;
    let (code, code_error) = match change_code(&session).await {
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

/// Makes the code people join `session` with stop working, and then gets another. `None` when it had
/// none.
async fn change_code(session: &str) -> Result<Option<String>, String> {
    let online = P2P_HOST.lock().await.clone();
    let nearby = LAN_HOST.lock().await.clone();
    // It can have one of each (`online_later`).
    let here = match &nearby {
        Some(host) => host.change_key(session)?.map(|key| (host, key)),
        None => None,
    };
    if let Some(host) = online {
        if host.change_key(session)?.is_some() {
            let code = host.rotate(session).await?;
            if let Some(listing) = host.listing(session) {
                note_code(session, &listing);
            }
            return Ok(Some(code));
        }
    }
    let Some((host, key)) = here else {
        return Ok(None);
    };
    let found = found(host, session, key.clone(), host.build())?;
    let server = SERVER.lock().unwrap();
    let server = server
        .as_ref()
        .ok_or("This document isn't shared any more.")?;
    let code = server.change_code(found)?;
    // Also in place of one that would be on the internet again: they know that too.
    let listing = Listing {
        code: code.clone(),
        key,
        room: None,
    };
    server.note(session, listing.note());
    Ok(Some(code))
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

/// Goes on sharing the document at `path`, whose file holds `sha`, if that was paused. The page
/// then connects to `localUrl` and says hello with `hostKey`, as someone new, and gets the document
/// from the relay, with what isn't in the file. Then `collab_publish` lets the others back in.
///
/// `null` when nothing was paused. `changed` when something else changed the file meanwhile: then
/// the page asks, and either calls this again with `shared`, or `collab_forget`.
#[tauri::command]
pub async fn collab_resume<R: Runtime>(
    app: AppHandle<R>,
    path: String,
    sha: String,
    shared: bool,
) -> Result<Option<Resumed>, String> {
    let Some(root) = files_root(&app) else {
        return Ok(None);
    };
    let choice = if shared { Choice::Shared } else { Choice::Ask };
    let found = tauri::async_runtime::spawn_blocking(move || {
        // Not one that can't be read, is a later Writan's, or is open in another.
        paused::open(&root, &path, &sha, choice).unwrap_or(Found::Nothing)
    });
    let opened = match found.await.map_err(|e| e.to_string())? {
        Found::Nothing => return Ok(None),
        Found::Changed(session) => return Ok(Some(Resumed::Changed { session })),
        Found::Open(opened) => *opened,
    };
    let mut slot = SERVER.lock().unwrap();
    let server =
        running(&mut slot, files_root(&app)).map_err(|e| format!("Couldn't start sharing: {e}"))?;
    let (head, port) = (&opened.contents.head, server.port());
    let info = ShareInfo {
        local_url: format!("ws://127.0.0.1:{port}/v1/{}", head.session),
        session: head.session.clone(),
        token: head.token.clone(),
        host_key: head.host_key.clone().unwrap_or_default(),
        port,
        published: None,
    };
    if !server.resume(opened.store, &opened.contents) {
        return Ok(None);
    }
    Ok(Some(Resumed::Open {
        info,
        saved: opened.saved,
    }))
}

#[derive(Serialize)]
#[serde(tag = "t", rename_all = "lowercase")]
pub enum Resumed {
    Changed {
        session: String,
    },
    Open {
        #[serde(flatten)]
        info: ShareInfo,
        /// Whether the file has everything the document has.
        saved: bool,
    },
}

/// Deletes a paused session: the person goes on with the document's file instead.
#[tauri::command]
pub async fn collab_forget<R: Runtime>(app: AppHandle<R>, session: String) -> Result<(), String> {
    forget_folder(&app, format!("host-{session}")).await?;
    if let Some(server) = SERVER.lock().unwrap().as_ref() {
        server.forget(&session);
    }
    close_idle().await;
    Ok(())
}

async fn forget_folder<R: Runtime>(app: &AppHandle<R>, folder: String) -> Result<(), String> {
    let root = files_root(app).ok_or("Writan's data folder can't be found.")?;
    tauri::async_runtime::spawn_blocking(move || store::forget(&root, &folder))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| format!("Couldn't delete it: {e:?}"))
}

/// Clears away paused sessions nobody needs, and returns those the person has to decide about
/// (`paused::old`). The page asks once, after it has started.
#[tauri::command]
pub async fn collab_old<R: Runtime>(app: AppHandle<R>) -> Vec<Old> {
    let Some(root) = files_root(&app) else {
        return Vec::new();
    };
    let old = move || paused::old(&root, std::time::SystemTime::now()).unwrap_or_default();
    let old = tauri::async_runtime::spawn_blocking(old).await;
    old.unwrap_or_default()
}

/// What the person decided about one of `collab_old`: to delete it, or keep it as long again.
#[tauri::command]
pub async fn collab_old_done<R: Runtime>(
    app: AppHandle<R>,
    folder: String,
    delete: bool,
) -> Result<(), String> {
    if delete {
        return forget_folder(&app, folder).await;
    }
    let root = files_root(&app).ok_or("Writan's data folder can't be found.")?;
    tauri::async_runtime::spawn_blocking(move || store::keep_longer(&root, &folder))
        .await
        .map_err(|e| e.to_string())?
        .map_err(|e| e.to_string())
}

/// The relay's server, started if it isn't running. It keeps its sessions in files in `root`.
fn running(slot: &mut Option<Server>, root: Option<PathBuf>) -> std::io::Result<&Server> {
    if slot.is_none() {
        let server = Server::start_app(&[PORT, 0])?;
        if let Some(root) = root {
            server.keep_files(root);
        }
        *slot = Some(server);
    }
    Ok(slot.as_ref().expect("started above"))
}

/// Stops sharing: everyone in the session is told and disconnected, and its code leaves the
/// directory. When nothing else is shared, the relay stops listening, and when nothing is shared
/// over the internet or the network, so does that endpoint.
#[tauri::command]
pub async fn collab_unshare(session: String) {
    // The relay first, so guests over the internet get its `end` before the endpoint closes.
    if let Some(server) = SERVER.lock().unwrap().as_ref() {
        server.end_session(&session);
    }
    close_session(&session, false).await;
}

/// The document is closed here: everyone is told and disconnected, and sharing goes on when it's
/// open again (`collab_resume`). Until then, and while Writan is open, whoever tries to come back
/// hears that. One that can't go on ends.
#[tauri::command]
pub async fn collab_pause(session: String) {
    let paused = {
        let server = SERVER.lock().unwrap();
        server.as_ref().is_some_and(|s| s.pause_session(&session))
    };
    close_session(&session, paused).await;
}

/// Lets nobody else into `session`, which the relay has let go of. Its code stays in the directory
/// when it's only `paused`.
async fn close_session(session: &str, paused: bool) {
    for host in [&*P2P_HOST, &*LAN_HOST] {
        if let Some(host) = host.lock().await.as_ref() {
            match paused {
                true => host.pause(session),
                false => host.unregister(session),
            }
        }
    }
    close_idle().await;
}

/// Stops the relay and the endpoints nothing needs. They stay for a document that's paused, to say
/// so to whoever comes back to it.
async fn close_idle() {
    let idle = {
        let mut slot = SERVER.lock().unwrap();
        if slot.as_ref().is_some_and(Server::is_idle) {
            *slot = None;
        }
        slot.is_none()
    };
    for host in [&*P2P_HOST, &*LAN_HOST] {
        let mut slot = host.lock().await;
        if idle && slot.as_ref().is_some_and(|h| h.is_empty()) {
            slot.take().expect("checked").shutdown();
        }
    }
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
    tauri::async_runtime::spawn_blocking(|| tailnet::status(background::port()))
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
        tailnet::set(background::port(), on, |link| {
            use tauri_plugin_opener::OpenerExt;
            let _ = app.opener().open_url(link, None::<&str>);
        })
    })
    .await
    .map_err(|e| e.to_string())?
}

/// Forgets what an earlier page started: its connections, and the sessions it shared, which pause.
/// The page calls it when it loads, so reloading it doesn't leave others editing a session no page
/// follows.
#[tauri::command]
pub async fn collab_reset() {
    for (_, c) in CLIENTS.lock().unwrap().drain() {
        c.close();
    }
    // The page counts its attempts from 1 again.
    *JOINING.lock().unwrap() = Joining::default();
    let server = SERVER.lock().unwrap().take();
    let paused = server.map(|s| s.pause_all()).unwrap_or_default();
    for host in [&*P2P_HOST, &*LAN_HOST] {
        if let Some(host) = host.lock().await.take() {
            paused.iter().for_each(|session| host.pause(session));
            host.shutdown();
        }
    }
}

/// On quit: sharing pauses. Everyone in a shared document hears so, and it goes on when it's open
/// again (`collab_resume`). One that can't go on ends, and its code leaves the directory.
/// Waits a few seconds at most, and only when something is shared over the internet or the
/// network.
pub fn pause_on_exit() {
    let server = SERVER.lock().unwrap().take();
    let paused = server.map(|s| s.pause_all()).unwrap_or_default();
    let take = |slot: &tokio::sync::Mutex<Option<Arc<P2pHost>>>| {
        let host = slot.try_lock().ok().and_then(|mut slot| slot.take())?;
        paused.iter().for_each(|session| host.pause(session));
        Some(host)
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
    keep::settle(Duration::from_millis(500));
}

/// Opens a connection to a relay (`ws://` or `wss://`) and returns its id.
#[tauri::command]
pub async fn collab_connect(
    url: String,
    events: Channel<InvokeResponseBody>,
) -> Result<u32, String> {
    let pending = client::connect_async(&url).await?;
    let conn = NEXT_CONN.fetch_add(1, Ordering::Relaxed);
    // Held while the connection starts, so a quick close can't remove it before it's added.
    let mut clients = CLIENTS.lock().unwrap();
    let (on_message, on_closed) = (Frames(events.clone()), Frames(events));
    let client = pending.run_frames(
        move |frame| match frame {
            socket::Incoming::Text(data) => on_message.message(data.as_str()),
            socket::Incoming::Binary(data) => on_message.binary(&data),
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
/// agents. The two words both people see come first (`Frames::words`), then this waits for the host
/// to let this copy in. `attempt` goes up with each
/// join from the Join dialog, for `collab_cancel_joins`.
///
/// An AI agent in this app joins a document its person joined with their `seat` and which `agent`
/// it is, and no `attempt`: closing the Join dialog doesn't give it up.
#[tauri::command]
#[allow(clippy::too_many_arguments)] // The page passes them by name.
pub async fn collab_connect_p2p(
    url: String,
    name: String,
    attempt: Option<u32>,
    seat: Option<String>,
    agent: Option<String>,
    resume: Option<bool>,
    engine: String,
    events: Channel<InvokeResponseBody>,
) -> Result<P2pConnInfo, String> {
    let invite = p2p::parse_invite(&url)?;
    let conn = NEXT_CONN.fetch_add(1, Ordering::Relaxed);
    let cancelled = match attempt {
        Some(attempt) => Some(start_join(conn, attempt)?),
        None => None,
    };
    let (on_words, on_message, on_closed) = (
        Frames(events.clone()),
        Frames(events.clone()),
        Frames(events),
    );
    let closed = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let closed_cb = closed.clone();
    let guest = p2p::Guest {
        name,
        seat: seat.unwrap_or_default(),
        agent,
        resume: resume.unwrap_or(false),
        engine,
    };
    let joined = p2p::connect(
        invite,
        guest,
        move |words| on_words.words(words),
        move |frame| match frame {
            p2p::Frame::Text(data) => on_message.message(data),
            p2p::Frame::Binary(data) => on_message.binary(data),
        },
        move |reason| {
            {
                let mut clients = CLIENTS.lock().unwrap();
                closed_cb.store(true, Ordering::Release);
                clients.remove(&conn);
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
    let (client, token, seat) = joined?;
    {
        let mut clients = CLIENTS.lock().unwrap();
        if !closed.load(Ordering::Acquire) {
            clients.insert(conn, Conn::P2p(client));
        }
    }
    Ok(P2pConnInfo { conn, token, seat })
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
    fn collab_ids_are_url_safe_and_long_enough() {
        let session = random_text(12).unwrap();
        assert_eq!(session.len(), 16);
        let token = random_text(24).unwrap();
        assert_eq!(token.len(), 32);
        assert!(token
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'));
        assert_ne!(token, random_text(24).unwrap());
    }

    #[test]
    fn collab_a_join_given_up_before_it_starts_stays_given_up() {
        collab_cancel_joins(2);
        assert!(start_join(101, 1).is_err() && start_join(102, 2).is_err());
        let mut third = start_join(103, 3).unwrap();
        assert!(third.try_recv().is_err());
        collab_cancel_joins(3);
        assert!(third.try_recv().is_ok());
    }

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
}
