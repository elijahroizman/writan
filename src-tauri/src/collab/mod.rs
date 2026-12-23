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
mod random;
pub mod relay;
pub mod server;
pub mod shared;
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

use p2p::{Build, DirectoryEntry, HostEvents, P2pClient, P2pHost};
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

/// Why joining failed. The page shows `message`, or its own words for `code`, which is the host's
/// `error` (`Answer` in p2p.rs) when it gave one.
#[derive(Serialize, Clone, Debug)]
pub struct JoinFailed {
    code: Option<&'static str>,
    message: String,
}

impl From<String> for JoinFailed {
    fn from(message: String) -> Self {
        Self {
            code: p2p::words::error_of(&message),
            message,
        }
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
async fn publish<R: Runtime>(
    app: &AppHandle<R>,
    session: &str,
    token: &str,
    internet: bool,
    build: Build,
) -> Result<Published, String> {
    let (port, bridge) = {
        let slot = SERVER.lock().unwrap();
        let server = slot
            .as_ref()
            .filter(|s| s.has_session(session))
            .ok_or("Sharing stopped before it started.")?;
        (server.port(), server.bridge())
    };
    let online = if internet {
        Some(share_online(app, bridge, session, token, build.clone()).await)
    } else {
        None
    };
    let (code, internet, internet_error) = match online {
        Some(Ok(code)) => (code, true, None),
        // An internet code is never answered on the local network, where it would still work
        // after it's been replaced.
        other => (
            share_nearby(app, session, token, build).await?,
            false,
            other.and_then(Result::err),
        ),
    };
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

/// Starts this app's endpoint if need be and puts `session` in the directory.
async fn share_online<R: Runtime>(
    app: &AppHandle<R>,
    bridge: RelayBridge,
    session: &str,
    token: &str,
    build: Build,
) -> Result<String, String> {
    let host = {
        let mut slot = P2P_HOST.lock().await;
        if slot.is_none() {
            let events = Arc::new(AppHostEvents { app: app.clone() });
            *slot = Some(Arc::new(P2pHost::start(bridge, events, build).await?));
        }
        slot.clone().expect("set above")
    };
    let registered = host
        .register(session, token, directory::directory_url())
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
    build: Build,
) -> Result<String, String> {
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
            P2pHost::local(bridge, events, build.clone()).await?,
        ));
    }
    let host = slot.clone().expect("set above");
    let added = (|| {
        let key = host.add_local(session, token)?;
        let found = found(&host, session, key, build)?;
        let server = SERVER.lock().unwrap();
        let server = server
            .as_ref()
            .ok_or("Sharing stopped before it started.")?;
        server.add_code(found)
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
        if host.change_key(session)?.is_some() {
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

/// At launch: takes away the session files an earlier one left (`store::clear_left`).
pub fn clear_left_files<R: Runtime>(app: &AppHandle<R>) {
    if let Some(root) = files_root(app) {
        keep::spawn(move || drop(store::clear_left(&root)));
    }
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
    // The page has just sent its last changes and `end`, and closed its connection. Those come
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
    // The relay first, so guests over the internet get its `end` before the endpoint closes.
    {
        let mut slot = SERVER.lock().unwrap();
        if let Some(server) = slot.as_ref() {
            server.end_session(&session);
            if server.session_count() == 0 {
                *slot = None;
            }
        }
    }
    for host in [&*P2P_HOST, &*LAN_HOST] {
        let mut slot = host.lock().await;
        if let Some(host) = slot.as_ref() {
            host.unregister(&session);
            if host.is_empty() {
                slot.take().expect("checked").shutdown();
            }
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

/// Forgets what an earlier page started: its connections and the sessions it shared. The page
/// calls it when it loads, so reloading it doesn't leave others editing a session no page
/// follows.
#[tauri::command]
pub async fn collab_reset() {
    for (_, c) in CLIENTS.lock().unwrap().drain() {
        c.close();
    }
    // The page counts its attempts from 1 again.
    *JOINING.lock().unwrap() = Joining::default();
    if let Some(server) = SERVER.lock().unwrap().take() {
        server.end_all();
    }
    for host in [&*P2P_HOST, &*LAN_HOST] {
        if let Some(host) = host.lock().await.take() {
            host.shutdown();
        }
    }
}

/// On quit: everyone in a shared document hears that it ended, and its codes leave the directory.
/// Waits a few seconds at most, and only when something is shared over the internet or the
/// network.
pub fn end_on_exit() {
    if let Some(server) = SERVER.lock().unwrap().take() {
        server.end_all();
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
) -> Result<P2pConnInfo, JoinFailed> {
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
        tauri::async_runtime::block_on(collab_unshare("s".into()));

        let next = || rx.recv_timeout(Duration::from_secs(5)).unwrap();
        assert!(next().starts_with(r#"{"t":"op""#));
        assert!(next().contains(r#""missing":true"#));
    }
}
