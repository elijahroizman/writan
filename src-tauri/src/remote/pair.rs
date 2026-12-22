//! Letting another computer open this one's files, once.
//!
//! The computer with the files shows a code (`remote_pair_show`). Its app runs a short-lived iroh
//! endpoint and puts its address and a new 128-bit key under a six-digit code in Writan's code
//! directory, the same one sharing uses (`collab/directory.rs`), marked as a pairing so a
//! document's Join never takes it.
//!
//! The other computer looks the code up, dials, and sends the key, its name and its two ids
//! (`Hello`). Both work out the same two words, as when joining a document (`words.rs`), and show
//! them: the directory could name another computer, which would get at the files if nobody could
//! tell. The first computer's person allows it or not, and on yes it answers with its own name
//! and ids. Each side keeps the other in `remote.json`: the first one as let in, and the other one
//! as a computer it opens. The code is used once.
//!
//! A nightly from before the words can't pair with this, on either end: whoever is in between could
//! say it is one. Computers paired before stay paired.

use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use iroh::endpoint::{presets, Connection, RecvStream, SendStream};
use iroh::{Endpoint, EndpointAddr, EndpointId, TransportAddr};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::ipc::Channel;
use tokio::sync::oneshot;

use super::client::run;
use super::proto::{read_json, write_json};
use super::{Config, Machine, MachineInfo};
use crate::collab::directory;
use crate::collab::p2p::words::{GuestSide, HostSide, Value as Secret};

/// Names pairing to iroh.
const ALPN: &[u8] = b"writan/pair/1";

/// How long the person has to allow a computer.
const APPROVAL: Duration = Duration::from_secs(60);

/// Dialing and the first message take at most this long.
const HANDSHAKE: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 15 });

/// How often a code being shown is renewed in the directory, which keeps one for ten minutes.
const RENEW: Duration = Duration::from_secs(120);

/// How many computers the person is asked about for one code. Each is a chance for someone in
/// between to get the words right, one in 65,536.
const MAX_ASKS: usize = 5;

/// What the words are for, in place of a document's session.
const PURPOSE: &str = "pair computers";

// What a computer that isn't added is told. It shows only these, whatever else is sent, since
// whoever is in between could write "your words are …".
const EXPIRED: &str = "That code has expired.";
const NOT_ALLOWED: &str = "The other computer didn't allow it.";
const NOT_SAVED: &str = "The other computer couldn't save the pairing.";
const USED_UP: &str = "Several computers have tried that code. Show a new one.";
const REFUSALS: [&str; 4] = [EXPIRED, NOT_ALLOWED, NOT_SAVED, USED_UP];
const UNREACHABLE: &str = "Couldn't reach the other computer.";
const UNEXPECTED: &str = "The other computer sent something unexpected.";
const OLDER: &str = "The other computer has an older version of Writan. Update it, then try again.";
/// This version answers at once. One from before the words says nothing until its person decides.
const SILENT: &str = "The other computer didn't answer. If it has an older version of Writan, update it, then try again.";
/// For a computer from before the words, which shows this instead of going on.
const NEWER: &str =
    "The other computer has a newer version of Writan. Update this one, then try again.";

/// What the directory keeps under a pairing code, as `endpointAddr`.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Invite {
    addr: EndpointAddr,
    key: String,
    /// Tells a pairing code from a shared document's.
    pair: bool,
}

/// The joining computer's first message.
#[derive(Serialize, Deserialize)]
struct Hello {
    key: String,
    name: String,
    host: EndpointId,
    client: EndpointId,
    #[serde(default)]
    addr: Option<EndpointAddr>,
}

/// The joining computer's second message, once it has the other's `commit`.
#[derive(Serialize, Deserialize)]
struct Reveal {
    value: Secret,
}

/// The answers: `commit`, then `value` once the person is asked (`words.rs`), then the showing
/// computer's own name and ids, or why not.
#[derive(Serialize, Deserialize, Default)]
struct Answer {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    commit: Option<Secret>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    value: Option<Secret>,
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    name: String,
    #[serde(default)]
    host: Option<EndpointId>,
    #[serde(default)]
    client: Option<EndpointId>,
    #[serde(default)]
    addr: Option<EndpointAddr>,
    #[serde(default)]
    error: String,
}

/// Where this computer's server can be reached: its relay. iroh finds the rest by its id.
fn host_addr(endpoint: &Endpoint, host: EndpointId) -> EndpointAddr {
    let addrs = endpoint.addr().addrs.into_iter();
    EndpointAddr::from_parts(host, addrs.filter(|a| !matches!(a, TransportAddr::Ip(_))))
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

// ── Showing a code

struct Showing {
    endpoint: Endpoint,
    room: Option<(String, String, String)>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    /// Computers waiting for the person, by request id.
    waiting: HashMap<String, oneshot::Sender<bool>>,
    /// How many the person was asked about.
    asked: usize,
}

static SHOWING: LazyLock<Mutex<Option<Showing>>> = LazyLock::new(Default::default);

fn stop_showing() {
    let Some(s) = SHOWING.lock().unwrap().take() else {
        return;
    };
    for t in &s.tasks {
        t.abort();
    }
    if let Some((url, code, secret)) = s.room {
        std::thread::spawn(move || directory::delete_room(&url, &code, &secret));
    }
    let ep = s.endpoint;
    tauri::async_runtime::spawn(async move { ep.close().await });
}

#[derive(Serialize)]
pub struct Shown {
    code: String,
}

/// Shows a code until a computer pairs or `remote_pair_stop`. `events` hears
/// `{ type: 'request', request, name, words }`, `{ type: 'gone', request }` when that one stops
/// waiting, `{ type: 'paired', machine }` and `{ type: 'error', message }`.
#[tauri::command]
pub async fn remote_pair_show(events: Channel<Value>) -> Result<Shown, String> {
    stop_showing();
    if Config::load().shared().is_empty() {
        return Err("Choose a folder to share first.".into());
    }
    run(show(events)).await
}

async fn show(events: Channel<Value>) -> Result<Shown, String> {
    let endpoint = Endpoint::builder(presets::N0)
        .alpns(vec![ALPN.to_vec()])
        .bind()
        .await
        .map_err(|e| format!("Couldn't start pairing: {e}"))?;
    let _ = tokio::time::timeout(Duration::from_secs(5), endpoint.online()).await;
    let key = crate::collab::random_text(16)?;
    let invite = Invite {
        addr: endpoint.addr(),
        key: key.clone(),
        pair: true,
    };
    let url = directory::directory_url();
    let entry = serde_json::to_value(&invite).map_err(|e| e.to_string())?;
    let base = url.clone();
    let room = tokio::task::spawn_blocking(move || directory::create_room(&base, &entry))
        .await
        .map_err(|e| e.to_string())?;
    let room = match room {
        Ok(room) => room,
        Err(e) => {
            endpoint.close().await;
            return Err(format!("Couldn't get a code: {e}"));
        }
    };
    let code = room.code.clone();
    let mut tasks = Vec::new();
    let ep = endpoint.clone();
    let events = Arc::new(events);
    tasks.push(tokio::spawn({
        let events = events.clone();
        async move {
            while let Some(incoming) = ep.accept().await {
                let (key, events, ep) = (key.clone(), events.clone(), ep.clone());
                tokio::spawn(async move {
                    if let Ok(conn) = incoming.await {
                        arrival(conn, &key, &events, &ep).await;
                    }
                });
            }
        }
    }));
    tasks.push(tokio::spawn({
        let (url, code, secret) = (url.clone(), code.clone(), room.host_secret.clone());
        async move {
            loop {
                tokio::time::sleep(RENEW).await;
                let (u, c, s) = (url.clone(), code.clone(), secret.clone());
                let _ =
                    tokio::task::spawn_blocking(move || directory::renew_room(&u, &c, &s)).await;
            }
        }
    }));
    *SHOWING.lock().unwrap() = Some(Showing {
        endpoint,
        room: Some((url, code.clone(), room.host_secret)),
        tasks,
        waiting: HashMap::new(),
        asked: 0,
    });
    Ok(Shown { code })
}

/// A computer that dialed the code: checked, and shown to the person with the two words. What it
/// said, if they allow it.
async fn admit(
    conn: &Connection,
    key: &str,
    events: &Channel<Value>,
    me: EndpointId,
    send: &mut SendStream,
    recv: &mut RecvStream,
) -> Option<Hello> {
    let hello: Hello = tokio::time::timeout(HANDSHAKE, read_json(recv, 16 << 10))
        .await
        .ok()?
        .ok()?;
    if !same(&hello.key, key) {
        refuse(send, EXPIRED).await;
        return None;
    }
    let side = HostSide::new(conn.remote_id().as_bytes(), me.as_bytes(), PURPOSE).ok()?;
    let first = Answer {
        commit: Some(side.commitment()),
        error: NEWER.into(),
        ..Answer::default()
    };
    write_json(send, &first).await.ok()?;
    let theirs: Reveal = tokio::time::timeout(HANDSHAKE, read_json(recv, 1024))
        .await
        .ok()?
        .ok()?;
    let (words, value) = side.open(&theirs.value);
    // Unguessable, so an answer meant for one request never reaches another.
    let request = crate::collab::random_text(12).ok()?;
    let (tx, rx) = oneshot::channel();
    let asked = {
        let mut guard = SHOWING.lock().unwrap();
        let s = guard.as_mut()?;
        s.asked += 1;
        if s.asked <= MAX_ASKS {
            s.waiting.insert(request.clone(), tx);
        }
        s.asked
    };
    if asked > MAX_ASKS {
        if asked == MAX_ASKS + 1 {
            let message = "Several computers have tried this code. Close this and show a new one.";
            let _ = events.send(json!({ "type": "error", "message": message }));
        }
        refuse(send, USED_UP).await;
        return None;
    }
    let name: String = hello.name.chars().take(64).collect();
    // Before the value goes out, so nobody knows this computer's words before its person is asked.
    let _ =
        events.send(json!({ "type": "request", "request": request, "name": name, "words": words }));
    let opened = Answer {
        value: Some(value),
        ..Answer::default()
    };
    let allowed = write_json(send, &opened).await.is_ok()
        && tokio::select! {
            r = tokio::time::timeout(APPROVAL, rx) => matches!(r, Ok(Ok(true))),
            _ = conn.closed() => false,
        };
    if let Some(s) = SHOWING.lock().unwrap().as_mut() {
        s.waiting.remove(&request);
    }
    let _ = events.send(json!({ "type": "gone", "request": request }));
    if !allowed {
        refuse(send, NOT_ALLOWED).await;
        return None;
    }
    Some(Hello { name, ..hello })
}

/// A computer that dialed the code, kept if the person allows it.
async fn arrival(conn: Connection, key: &str, events: &Channel<Value>, ep: &Endpoint) {
    let Ok(Ok((mut send, mut recv))) = tokio::time::timeout(HANDSHAKE, conn.accept_bi()).await
    else {
        return;
    };
    let Some(hello) = admit(&conn, key, events, ep.id(), &mut send, &mut recv).await else {
        return;
    };
    let mut config = Config::load();
    let machine = Machine {
        name: hello.name,
        host: hello.host,
        client: hello.client,
        addr: hello.addr,
        opens: false,
        let_in: true,
        old: false,
    };
    // Pairing again replaces the record, and a pairing that fails puts the old one back.
    let previous = config
        .machines
        .iter()
        .find(|m| m.host == machine.host)
        .cloned();
    config.remember(machine);
    // With what already went the other way.
    let machine = config.machines.last().expect("remembered").clone();
    if let Err(e) = config.save() {
        let _ = events.send(json!({ "type": "error", "message": e }));
        refuse(&mut send, NOT_SAVED).await;
        return;
    }
    let host = config.host_key().public();
    let answer = Answer {
        ok: true,
        name: config.name.clone(),
        host: Some(host),
        client: Some(config.client_key().public()),
        addr: Some(host_addr(ep, host)),
        ..Answer::default()
    };
    let _ = write_json(&mut send, &answer).await;
    let _ = send.finish();
    // The other computer says when it has kept this one, so its server knows this one before
    // anyone here opens its files.
    let saved = matches!(
        tokio::time::timeout(HANDSHAKE, read_json::<Value>(&mut recv, 1024)).await,
        Ok(Ok(v)) if v["saved"] == true
    );
    if !saved {
        // It didn't keep this one, so this one doesn't keep it either.
        // Only if the record is still this attempt's: a Forget or another pairing since stays.
        let mut config = Config::load();
        if config.machines.contains(&machine) {
            config.machines.retain(|m| m != &machine);
            config.machines.extend(previous);
            let _ = config.save();
        }
        let _ = events.send(json!({ "type": "error", "message": NOT_SAVED }));
        return;
    }
    let sharing = config.sharing();
    let _ =
        tokio::task::spawn_blocking(move || crate::collab::background::set_sharing(sharing)).await;
    let _ = events.send(json!({ "type": "paired", "machine": MachineInfo::from(&machine) }));
    // Used once.
    stop_showing();
}

async fn refuse(send: &mut SendStream, why: &str) {
    let _ = write_json(
        send,
        &Answer {
            error: why.into(),
            ..Answer::default()
        },
    )
    .await;
    let _ = send.finish();
    let _ = tokio::time::timeout(Duration::from_secs(2), send.stopped()).await;
}

/// The person's answer to a computer waiting to pair.
#[tauri::command]
pub fn remote_pair_answer(request: String, allow: bool) {
    if let Some(tx) = SHOWING
        .lock()
        .unwrap()
        .as_mut()
        .and_then(|s| s.waiting.remove(&request))
    {
        let _ = tx.send(allow);
    }
}

#[tauri::command]
pub fn remote_pair_stop() {
    stop_showing();
}

// ── Joining

/// What stops the code being entered, and only while it waits for the other computer.
static JOINING: LazyLock<Mutex<Option<oneshot::Sender<()>>>> = LazyLock::new(Default::default);

/// Adds the computer showing `code`. Returns it once it's kept. `on_words` gets the two words the
/// other computer shows too, while its person decides, and `cancel` stops waiting for them.
async fn join(
    code: String,
    on_words: impl FnOnce(String),
    cancel: oneshot::Receiver<()>,
) -> Result<Machine, String> {
    let code: String = code.chars().filter(char::is_ascii_digit).collect();
    if code.len() != 6 {
        return Err("A code has six digits.".into());
    }
    let url = directory::directory_url();
    let found = tokio::task::spawn_blocking(move || directory::lookup_room(&url, &code))
        .await
        .map_err(|e| e.to_string())??
        .ok_or("No computer is showing that code. Check it, or show a new one.")?;
    let document = "That code is for a shared document. Use Join to open it.";
    let invite: Invite = serde_json::from_value(found.endpoint_addr).map_err(|_| document)?;
    if !invite.pair {
        return Err(document.into());
    }
    let mut config = Config::load();
    let endpoint = Endpoint::builder(presets::N0)
        .bind()
        .await
        .map_err(|e| format!("Couldn't start pairing: {e}"))?;
    let result = exchange(&endpoint, invite, &mut config, on_words, cancel).await;
    endpoint.close().await;
    result
}

/// The showing computer's next answer, without repeating what it wrote unless it's one of ours.
async fn next_answer(recv: &mut RecvStream, wait: Duration) -> Result<Answer, String> {
    let a: Answer = tokio::time::timeout(wait, read_json(recv, 16 << 10))
        .await
        .map_err(|_| "The other computer didn't answer in time.".to_owned())?
        .map_err(|_| "The other computer closed the connection.".to_owned())?;
    // A commitment comes with an error, for a computer that doesn't know what it is.
    if a.error.is_empty() || a.commit.is_some() {
        return Ok(a);
    }
    let known = REFUSALS.into_iter().find(|r| *r == a.error);
    Err(known.unwrap_or("Couldn't pair.").into())
}

/// Dials the showing computer, compares words with it and waits for its person to allow this one:
/// the connection and the answer with its ids.
async fn ask(
    endpoint: &Endpoint,
    addr: EndpointAddr,
    hello: Hello,
    on_words: impl FnOnce(String),
    cancel: oneshot::Receiver<()>,
) -> Result<(Connection, SendStream, RecvStream, Answer), String> {
    let unreachable = |_| UNREACHABLE.to_owned();
    let waiting = async {
        let (conn, mut send, mut recv) = tokio::time::timeout(HANDSHAKE, async {
            let conn = endpoint.connect(addr, ALPN).await.map_err(|_| ())?;
            let (send, recv) = conn.open_bi().await.map_err(|_| ())?;
            Ok::<_, ()>((conn, send, recv))
        })
        .await
        .map_err(|_| UNREACHABLE.to_owned())?
        .map_err(unreachable)?;
        write_json(&mut send, &hello)
            .await
            .map_err(|_| UNREACHABLE.to_owned())?;
        let commitment = tokio::time::timeout(HANDSHAKE, next_answer(&mut recv, APPROVAL))
            .await
            .map_err(|_| SILENT.to_owned())??
            .commit
            .ok_or(OLDER)?;
        let (me, host) = (endpoint.id(), conn.remote_id());
        let side = GuestSide::new(me.as_bytes(), host.as_bytes(), PURPOSE, commitment)?;
        let reveal = Reveal {
            value: side.value(),
        };
        write_json(&mut send, &reveal)
            .await
            .map_err(|_| UNREACHABLE.to_owned())?;
        let value = next_answer(&mut recv, HANDSHAKE).await?.value;
        on_words(value.and_then(|v| side.open(&v)).ok_or(UNEXPECTED)?);
        let answer = next_answer(&mut recv, APPROVAL + HANDSHAKE).await?;
        if !answer.ok {
            return Err(UNEXPECTED.into());
        }
        Ok((conn, send, recv, answer))
    };
    tokio::select! {
        r = waiting => r,
        // Asked to stop, or another code was entered since.
        _ = cancel => Err("Cancelled.".into()),
    }
}

/// Pairs over `endpoint`, and keeps the other computer in `config` before saying so.
async fn exchange(
    endpoint: &Endpoint,
    invite: Invite,
    config: &mut Config,
    on_words: impl FnOnce(String),
    cancel: oneshot::Receiver<()>,
) -> Result<Machine, String> {
    let host = config.host_key().public();
    let hello = Hello {
        key: invite.key,
        name: config.name.clone(),
        host,
        client: config.client_key().public(),
        addr: Some(host_addr(endpoint, host)),
    };
    let (conn, mut send, _recv, answer) =
        ask(endpoint, invite.addr, hello, on_words, cancel).await?;
    let (Some(host), Some(client)) = (answer.host, answer.client) else {
        conn.close(0u32.into(), b"");
        return Err(UNEXPECTED.into());
    };
    let machine = Machine {
        name: answer.name.chars().take(64).collect(),
        host,
        client,
        addr: answer.addr,
        opens: true,
        let_in: false,
        old: false,
    };
    // Read again: the folders or computers may have changed while the other computer decided.
    *config = Config::load();
    config.remember(machine.clone());
    let saved = config.save();
    let _ = write_json(&mut send, &json!({ "saved": saved.is_ok() })).await;
    let _ = send.finish();
    let _ = tokio::time::timeout(Duration::from_secs(2), send.stopped()).await;
    conn.close(0u32.into(), b"");
    saved.map(|()| machine)
}

/// The app's side of joining. `events` hears `{ type: 'words', words }` once the other computer's
/// person is asked.
#[tauri::command]
pub async fn remote_pair_join(code: String, events: Channel<Value>) -> Result<MachineInfo, String> {
    let (tx, cancel) = oneshot::channel();
    *JOINING.lock().unwrap() = Some(tx);
    let on_words = move |words: String| {
        let _ = events.send(json!({ "type": "words", "words": words }));
    };
    run(join(code, on_words, cancel))
        .await
        .map(|m| MachineInfo::from(&m))
}

/// Stops entering a code, unless the other computer has allowed it by now.
#[tauri::command]
pub fn remote_pair_cancel() {
    JOINING.lock().unwrap().take();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_shared_documents_entry_is_not_an_invite() {
        // What p2p.rs puts in the directory for a shared document.
        let key = iroh::SecretKey::from_bytes(&[9u8; 32]);
        let entry = json!({ "addr": EndpointAddr::new(key.public()), "session": "s", "key": "k" });
        assert!(serde_json::from_value::<Invite>(entry).is_err());
    }

    /// A code being shown, over endpoints on this computer. One at a time, as in the app.
    struct Shower {
        addr: EndpointAddr,
        events: std::sync::mpsc::Receiver<Value>,
        admitted: tokio::sync::mpsc::UnboundedReceiver<Option<String>>,
        _one: tokio::sync::MutexGuard<'static, ()>,
    }

    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    /// Allows or denies whoever asks. Says who was let in, and answers them as `arrival` does.
    async fn show_here(allow: Option<bool>) -> Shower {
        let one = ONE.lock().await;
        let endpoint = listening().await;
        let addr = endpoint.addr();
        *SHOWING.lock().unwrap() = Some(Showing {
            endpoint: endpoint.clone(),
            room: None,
            tasks: Vec::new(),
            waiting: HashMap::new(),
            asked: 0,
        });
        let (tx, events) = std::sync::mpsc::channel();
        let channel = Channel::<Value>::new(move |body| {
            let tauri::ipc::InvokeResponseBody::Json(text) = body else {
                return Ok(());
            };
            let event: Value = serde_json::from_str(&text).unwrap();
            if let (Some(allow), "request") = (allow, event["type"].as_str().unwrap()) {
                remote_pair_answer(event["request"].as_str().unwrap().into(), allow);
            }
            let _ = tx.send(event);
            Ok(())
        });
        let (tx, admitted) = tokio::sync::mpsc::unbounded_channel();
        tokio::spawn(async move {
            while let Some(incoming) = endpoint.accept().await {
                let (channel, tx, me) = (channel.clone(), tx.clone(), endpoint.id());
                tokio::spawn(async move {
                    let conn = incoming.await.unwrap();
                    let (mut send, mut recv) = conn.accept_bi().await.unwrap();
                    let who = admit(&conn, "key", &channel, me, &mut send, &mut recv).await;
                    if who.is_some() {
                        let ok = Answer {
                            ok: true,
                            ..Answer::default()
                        };
                        write_json(&mut send, &ok).await.unwrap();
                    }
                    let _ = tx.send(who.map(|h| h.name));
                    conn.closed().await;
                });
            }
        });
        Shower {
            addr,
            events,
            admitted,
            _one: one,
        }
    }

    async fn listening() -> Endpoint {
        Endpoint::builder(presets::Minimal)
            .alpns(vec![ALPN.to_vec()])
            .bind()
            .await
            .unwrap()
    }

    fn hello(key: &str) -> Hello {
        let id = iroh::SecretKey::from_bytes(&[9; 32]).public();
        Hello {
            key: key.into(),
            name: "macbook".into(),
            host: id,
            client: id,
            addr: None,
        }
    }

    /// Enters a code: the words this computer showed, and how it went.
    async fn enter(addr: EndpointAddr, key: &str) -> (Option<String>, Result<(), String>) {
        let endpoint = Endpoint::bind(presets::Minimal).await.unwrap();
        let (_keep, cancel) = oneshot::channel();
        let mut words = None;
        let got = ask(&endpoint, addr, hello(key), |w| words = Some(w), cancel).await;
        (words, got.map(drop))
    }

    fn runtime() -> tokio::runtime::Runtime {
        tokio::runtime::Runtime::new().unwrap()
    }

    #[test]
    fn both_computers_show_the_same_two_words() {
        runtime().block_on(async {
            for allow in [true, false] {
                let mut shower = show_here(Some(allow)).await;
                let (words, got) = enter(shower.addr.clone(), "key").await;
                let asked = shower.events.recv().unwrap();
                assert_eq!(asked["name"], "macbook");
                assert_eq!(asked["words"].as_str(), words.as_deref());
                assert!(words.is_some());
                let gone = shower.events.recv().unwrap();
                assert_eq!(
                    (&gone["type"], &gone["request"]),
                    (&json!("gone"), &asked["request"])
                );
                assert_eq!(shower.admitted.recv().await.unwrap().is_some(), allow);
                let want = if allow {
                    Ok(())
                } else {
                    Err(NOT_ALLOWED.into())
                };
                assert_eq!(got, want);
            }
            let shower = show_here(Some(true)).await;
            let (words, got) = enter(shower.addr.clone(), "old key").await;
            assert_eq!((words, got), (None, Err(EXPIRED.into())));
            assert!(shower.events.try_recv().is_err(), "asked about a wrong key");
        });
    }

    /// Someone who gave out another address for the code and passes everything on.
    #[test]
    fn whoever_is_in_between_is_noticed() {
        runtime().block_on(async {
            let mut shower = show_here(Some(true)).await;
            let middle = listening().await;
            let (to_middle, to_shower) = (middle.addr(), shower.addr.clone());
            tokio::spawn(async move {
                let a = middle.accept().await.unwrap().await.unwrap();
                let (mut to_a, mut from_a) = a.accept_bi().await.unwrap();
                let out = Endpoint::bind(presets::Minimal).await.unwrap();
                let b = out.connect(to_shower, ALPN).await.unwrap();
                let (mut to_b, mut from_b) = b.open_bi().await.unwrap();
                let there = tokio::io::copy(&mut from_a, &mut to_b);
                let back = tokio::io::copy(&mut from_b, &mut to_a);
                tokio::select! { _ = there => {}, _ = back => {}, _ = a.closed() => {} }
            });
            let (words, got) = enter(to_middle, "key").await;
            assert_eq!((words, got), (None, Err(UNEXPECTED.into())));
            drop(shower.admitted.recv().await);
        });
    }

    /// A computer from before the words, or whoever says it is one, isn't paired with, and what it
    /// writes isn't shown.
    #[test]
    fn the_words_cant_be_left_out() {
        runtime().block_on(async {
            for (sent, why) in [
                (json!({ "ok": true, "name": "nas" }), OLDER),
                (json!({ "value": vec![7; 32] }), OLDER),
                (
                    json!({ "error": "Your words are lemon tiger" }),
                    "Couldn't pair.",
                ),
                (json!({ "error": NOT_ALLOWED }), NOT_ALLOWED),
            ] {
                let endpoint = listening().await;
                let addr = endpoint.addr();
                tokio::spawn(async move {
                    let conn = endpoint.accept().await.unwrap().await.unwrap();
                    let (mut send, mut recv) = conn.accept_bi().await.unwrap();
                    let _: Value = read_json(&mut recv, 16 << 10).await.unwrap();
                    write_json(&mut send, &sent).await.unwrap();
                    conn.closed().await;
                });
                let (words, got) = enter(addr, "key").await;
                assert_eq!((words, got), (None, Err(why.into())));
            }
            // One whose person hasn't decided yet has said nothing.
            let endpoint = listening().await;
            let addr = endpoint.addr();
            tokio::spawn(async move {
                let conn = endpoint.accept().await.unwrap().await.unwrap();
                conn.closed().await;
            });
            assert_eq!(enter(addr, "key").await, (None, Err(SILENT.into())));
            // And the other way: it shows the error as it is, so that's what tells its person to
            // update. Nobody here is asked.
            let mut shower = show_here(Some(true)).await;
            let out = Endpoint::bind(presets::Minimal).await.unwrap();
            let conn = out.connect(shower.addr.clone(), ALPN).await.unwrap();
            let (mut send, mut recv) = conn.open_bi().await.unwrap();
            write_json(&mut send, &hello("key")).await.unwrap();
            let told: Value = read_json(&mut recv, 16 << 10).await.unwrap();
            assert_eq!(told["ok"], false);
            assert_eq!(told["error"], NEWER);
            write_json(&mut send, &json!({ "saved": true }))
                .await
                .unwrap();
            assert!(shower.admitted.recv().await.unwrap().is_none());
            assert!(shower.events.try_recv().is_err());
        });
    }

    #[test]
    fn a_code_is_good_for_only_so_many_computers() {
        runtime().block_on(async {
            let shower = show_here(Some(false)).await;
            for n in 1..=MAX_ASKS + 2 {
                let (words, got) = enter(shower.addr.clone(), "key").await;
                let past = n > MAX_ASKS;
                assert_eq!(words.is_none(), past);
                assert_eq!(got, Err(if past { USED_UP } else { NOT_ALLOWED }.into()));
            }
            let events: Vec<Value> = shower.events.try_iter().collect();
            let count = |kind: &str| events.iter().filter(|e| e["type"] == kind).count();
            assert_eq!((count("request"), count("error")), (MAX_ASKS, 1));
        });
    }

    /// Someone who sees other words can back out, and the other computer stops asking.
    #[test]
    fn entering_a_code_can_be_cancelled() {
        runtime().block_on(async {
            let mut shower = show_here(None).await;
            let endpoint = Endpoint::bind(presets::Minimal).await.unwrap();
            let (stop, cancel) = oneshot::channel();
            let stop = |_| drop(stop);
            let got = ask(&endpoint, shower.addr.clone(), hello("key"), stop, cancel).await;
            assert_eq!(got.err().as_deref(), Some("Cancelled."));
            endpoint.close().await;
            assert!(shower.admitted.recv().await.unwrap().is_none());
            let kinds: Vec<Value> = shower
                .events
                .try_iter()
                .map(|e| e["type"].clone())
                .collect();
            assert_eq!(kinds, ["request", "gone"]);
        });
    }
}
