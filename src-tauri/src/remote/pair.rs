//! Letting another computer open this one's files, once.
//!
//! The computer with the files shows a code (`remote_pair_show`). Its app runs a short-lived iroh
//! endpoint and puts its address and a new 128-bit key under a six-digit code in Writan's code
//! directory, the same one sharing uses (`collab/directory.rs`), marked as a pairing so a
//! document's Join never takes it.
//!
//! The other computer looks the code up, dials, and sends the key, its name and its two ids
//! (`Hello`). The first computer's person allows it or not, and on yes it answers with its own name
//! and ids. Each side keeps the other in `remote.json`: the first one as let in, and the other one
//! as a computer it opens. The code is used once.
//!
//! The messages are the ones from when a pairing went both ways, so an older nightly on either end
//! still pairs. It then lists this computer both ways, but this one keeps to its own side.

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

/// Names pairing to iroh.
const ALPN: &[u8] = b"writan/pair/1";

/// How long the person has to allow a computer.
const APPROVAL: Duration = Duration::from_secs(60);

/// Dialing and the first message take at most this long.
const HANDSHAKE: Duration = Duration::from_secs(15);

/// How often a code being shown is renewed in the directory, which keeps one for ten minutes.
const RENEW: Duration = Duration::from_secs(120);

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

/// The answer: the showing computer's own name and ids, or why not.
#[derive(Serialize, Deserialize, Default)]
struct Answer {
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
/// `{ type: 'request', request, name }`, `{ type: 'paired', machine }` and `{ type: 'error', message }`.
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
    });
    Ok(Shown { code })
}

/// A computer that dialed the code: checked, shown to the person, and kept if they allow it.
async fn arrival(conn: Connection, key: &str, events: &Channel<Value>, ep: &Endpoint) {
    let Ok(Ok((mut send, mut recv))) = tokio::time::timeout(HANDSHAKE, conn.accept_bi()).await
    else {
        return;
    };
    let hello: Hello = match tokio::time::timeout(HANDSHAKE, read_json(&mut recv, 16 << 10)).await {
        Ok(Ok(h)) => h,
        _ => return,
    };
    if !same(&hello.key, key) {
        refuse(&mut send, "That code has expired.").await;
        return;
    }
    let (tx, rx) = oneshot::channel();
    let request = {
        let mut guard = SHOWING.lock().unwrap();
        let Some(s) = guard.as_mut() else {
            return;
        };
        // Unguessable, so an answer meant for one request never reaches another.
        let Ok(id) = crate::collab::random_text(12) else {
            return;
        };
        s.waiting.insert(id.clone(), tx);
        id
    };
    let name: String = hello.name.chars().take(64).collect();
    let _ = events.send(json!({ "type": "request", "request": request, "name": name }));
    let allowed = tokio::select! {
        r = tokio::time::timeout(APPROVAL, rx) => matches!(r, Ok(Ok(true))),
        _ = conn.closed() => false,
    };
    if let Some(s) = SHOWING.lock().unwrap().as_mut() {
        s.waiting.remove(&request);
    }
    if !allowed {
        refuse(&mut send, "The other computer didn't allow it.").await;
        return;
    }
    let mut config = Config::load();
    let machine = Machine {
        name: name.clone(),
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
        refuse(&mut send, "The other computer couldn't save the pairing.").await;
        return;
    }
    let host = config.host_key().public();
    let answer = Answer {
        ok: true,
        name: config.name.clone(),
        host: Some(host),
        client: Some(config.client_key().public()),
        addr: Some(host_addr(ep, host)),
        error: String::new(),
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
        let _ = events.send(
            json!({ "type": "error", "message": "The other computer couldn't save the pairing." }),
        );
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

/// Adds the computer showing `code`. Returns it once it's kept.
pub async fn join(code: String) -> Result<Machine, String> {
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
    let result = exchange(&endpoint, invite, &mut config).await;
    endpoint.close().await;
    result
}

/// Pairs over `endpoint`, and keeps the other computer in `config` before saying so.
async fn exchange(
    endpoint: &Endpoint,
    invite: Invite,
    config: &mut Config,
) -> Result<Machine, String> {
    let unreachable = "Couldn't reach the other computer.";
    let (conn, mut send, mut recv): (Connection, SendStream, RecvStream) =
        tokio::time::timeout(HANDSHAKE, async {
            let conn = endpoint
                .connect(invite.addr, ALPN)
                .await
                .map_err(|_| unreachable.to_owned())?;
            let (send, recv) = conn.open_bi().await.map_err(|_| unreachable.to_owned())?;
            Ok::<_, String>((conn, send, recv))
        })
        .await
        .map_err(|_| unreachable.to_owned())??;
    let host = config.host_key().public();
    let hello = Hello {
        key: invite.key,
        name: config.name.clone(),
        host,
        client: config.client_key().public(),
        addr: Some(host_addr(endpoint, host)),
    };
    write_json(&mut send, &hello).await?;
    let answer: Answer = tokio::time::timeout(APPROVAL + HANDSHAKE, read_json(&mut recv, 16 << 10))
        .await
        .map_err(|_| "The other computer didn't answer in time.".to_owned())??;
    if !answer.ok {
        conn.close(0u32.into(), b"");
        return Err(if answer.error.is_empty() {
            "Couldn't pair.".into()
        } else {
            answer.error
        });
    }
    let (Some(host), Some(client)) = (answer.host, answer.client) else {
        conn.close(0u32.into(), b"");
        return Err("The other computer sent something unexpected.".into());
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

/// The app's side of joining.
#[tauri::command]
pub async fn remote_pair_join(code: String) -> Result<MachineInfo, String> {
    run(join(code)).await.map(|m| MachineInfo::from(&m))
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
}
