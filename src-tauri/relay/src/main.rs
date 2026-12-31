//! A relay on its own, without the app, for browser tests and trying out a server elsewhere:
//!
//! ```sh
//! cd src-tauri && cargo run -p collab-relay -- --port 47812
//! ```
//!
//! It's a package of its own that includes the app's files, so building it needs neither Tauri nor
//! GTK. Those files must not use the rest of the app outside their tests.
//!
//! `--port 0` lets the system pick a free port, and the first line printed says which.
//!
//! Unlike the app's, it takes any session id: the first hello that brings a snapshot creates
//! the session, and its token and host key become the session's.
//!
//! `--mcp <token> --bridge <key>` also serves Writan's MCP server for agents, as the app does
//! when they're let in: `http://127.0.0.1:<port>/mcp/<token>`, answered by a page that sets
//! localStorage `workspace.agentsBridgeKey` to `<key>`. Unlike the app's address, it has a token,
//! because this relay listens on every interface.
//!
//! `--files <folder>` keeps every session in a file there while it's shared, as the app does
//! (`keep.rs`).
//!
//! `--commands`, with `--files`, does what the app's page asks of Rust about sharing (`mod.rs`), for
//! browser tests of a host or a guest that quits and comes back: a JSON command a line on stdin, and
//! its answer on stdout (`answer`, `answer_guest`).
//!
//! `--p2p` also shares every session over the internet, as the app does: it puts each new one in
//! the code directory (`WRITAN_JOIN_URL`, or Writan's) and prints `code <session> <code>`. Guests,
//! such as the web build (docs/internals/web.md), join with the code and are let in after a
//! second, without asking anyone. They need the engine
//! `--engine` names, as printed by `node scripts/engine-id.mjs`; `--version` goes along for what they're told when it isn't theirs.

use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use base64::engine::general_purpose::STANDARD as BASE64;
use base64::Engine;
use collab::directory;
use collab::guests::{Guests, Heard, Who};
use collab::p2p::{self, Build, HostEvents, P2pHost};
use collab::paused::{Found, Paused};
use collab::relay::Policy;
use collab::server::Server;
use serde_json::{json, Value};

/// The app's own files (src-tauri/src/collab). The relay uses only some of what they have.
#[allow(dead_code)]
#[path = "../../src/collab"]
mod collab {
    pub mod client;
    pub mod codes;
    pub mod directory;
    pub mod errands;
    pub mod guests;
    mod keep;
    pub mod mcp;
    mod names;
    pub mod p2p;
    pub mod paused;
    mod random;
    pub mod relay;
    pub mod server;
    pub mod socket;
    pub mod store;
    pub mod tailnet;
    pub mod turns;

    pub(crate) use random::random_text;
}

fn main() {
    let mut port = 47812;
    let mut mcp: Option<String> = None;
    let mut bridge: Option<String> = None;
    let mut p2p = false;
    let mut files = None;
    let mut commands = false;
    let mut build = Build::default();
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--port" => {
                port = args
                    .next()
                    .and_then(|p| p.parse().ok())
                    .unwrap_or_else(|| exit("--port needs a number"));
            }
            "--mcp" => mcp = args.next(),
            "--bridge" => bridge = args.next(),
            "--p2p" => p2p = true,
            "--files" => files = args.next(),
            "--commands" => commands = true,
            "--engine" => build.engine = args.next().unwrap_or_default(),
            "--version" => build.version = args.next().unwrap_or_default(),
            _ => exit(&format!(
                "unknown argument {arg}; usage: collab-relay [--port N] [--files DIR [--commands]] [--mcp TOKEN --bridge KEY] [--p2p --engine ID --version V]"
            )),
        }
    }
    let server = Server::start(Policy::Open, &[port])
        .unwrap_or_else(|e| exit(&format!("couldn't listen on port {port}: {e}")));
    let guests = files
        .as_ref()
        .map(|files: &String| Guests::new(std::path::Path::new(files).join("guests")));
    let paused = files.map(|files| Paused::new(files.into()));
    let me = paused.as_ref().and_then(|p| p2p::identity(p.root()).ok());
    if let Some(paused) = &paused {
        server.keep_files(paused.clone());
    }
    if let Some(keys) = me {
        // Nothing is shared over the internet here, so that's the key it signs with (`p2p::address`).
        println!("id {}", keys.1.public());
        server.sign_with(p2p::signs_with(keys));
    }
    println!(
        "Relay listening on ws://0.0.0.0:{}/v1/<session>",
        server.port()
    );
    if let (Some(token), Some(key)) = (&mcp, &bridge) {
        server.set_mcp(Some((token, key)));
        println!(
            "MCP for agents at http://127.0.0.1:{}/mcp/{token}",
            server.port()
        );
    }
    if let (true, Some(paused), Some(guests)) = (commands, paused, guests) {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let command: Value = serde_json::from_str(&line).unwrap_or_default();
            let answered = match command["cmd"].as_str() {
                Some(cmd) if cmd.starts_with("kept_") => answer_guest(&guests, cmd, &command),
                Some(cmd) if cmd.starts_with("turn_") => {
                    answer_turns(&server, &paused, &guests, cmd, &command)
                }
                _ => answer(&server, &paused, &command),
            };
            let said = match answered {
                Ok(value) => json!({ "id": command["id"], "ok": value }),
                Err(e) => json!({ "id": command["id"], "error": e }),
            };
            println!("{said}");
        }
        return;
    }
    if p2p {
        tokio::runtime::Builder::new_multi_thread()
            .enable_all()
            .build()
            .unwrap()
            .block_on(share_over_internet(server, build));
    }
    loop {
        std::thread::park();
    }
}

/// What the app's command of that name does, but for codes and the internet. A check can take place
/// `days` from now.
fn answer(server: &Server, paused: &Arc<Paused>, command: &Value) -> Result<Value, String> {
    let text = |name: &str| command[name].as_str().unwrap_or_default();
    let go_on = |session: &str, file| {
        let on = server.resume(session, file);
        let on = on.map_err(|e| format!("What Writan kept of it can't be read: {e:?}"))?;
        Ok(json!({
            "state": "shared", "session": session, "token": on.token, "hostKey": on.host_key,
            "localUrl": format!("ws://127.0.0.1:{}/v1/{session}", server.port()),
            "name": on.name, "kind": on.kind, "saved": on.saved, "hasFile": on.has_file,
        }))
    };
    match text("cmd") {
        "share" => {
            let random = collab::random_text;
            let (session, token, key) = (random(12)?, random(24)?, random(24)?);
            server.register(&session, &token, &key);
            Ok(json!({ "session": session, "token": token, "hostKey": key }))
        }
        "paused" => Ok(paused.has(text("path")).into()),
        "resume" => match paused.find(text("path"), text("sha")) {
            None => Ok(Value::Null),
            Some(Found::Changed(session)) => Ok(json!({ "state": "changed", "session": session })),
            Some(Found::Same(session)) => go_on(&session, Some((text("path"), text("sha")))),
            Some(Found::Moved(session, at)) => {
                Ok(json!({ "state": "moved", "session": session, "at": at }))
            }
        },
        "resume_apart" => match paused.at(text("session")) {
            Some(at) => Ok(json!({ "state": "moved", "session": text("session"), "at": at })),
            None => go_on(text("session"), None),
        },
        // What `p2p.rs` says to someone who comes with a seat.
        "way" => {
            let (session, seat) = (text("session"), collab::relay::hashed(text("seat")));
            let bridge = server.bridge();
            let news = match command["at"].is_object() {
                true => bridge.hear(session, &from_value(&command["at"])?, false).1,
                false => false,
            };
            if command["canHost"] == true {
                bridge.wake(session, &seat);
            }
            let mut said = match (bridge.moved_to(session, &seat), server.local(session)) {
                (Some(at), _) => json!({ "at": at }),
                (_, Some((token, _))) => json!({ "token": token }),
                _ => json!({ "code": bridge.why_not(session) }),
            };
            said["news"] = news.into();
            Ok(said)
        }
        "check" => serde_json::to_value(paused.check(in_days(command))).map_err(|e| e.to_string()),
        "answer" => {
            paused.answer(text("session"), command["delete"] == true)?;
            Ok(Value::Null)
        }
        "remove" => {
            let seat = server.seat_of(text("session"), text("client"));
            server.remove(text("session"), &seat.ok_or("Nobody has that id.")?);
            Ok(Value::Null)
        }
        other => Err(format!("unknown command {other}")),
    }
}

/// The same for a session that goes from one computer to another (`turns.rs`). The tests carry what the
/// errands say from one relay to another themselves.
fn answer_turns(
    server: &Server,
    paused: &Arc<Paused>,
    guests: &Guests,
    cmd: &str,
    command: &Value,
) -> Result<Value, String> {
    let text = |name: &str| command[name].as_str().unwrap_or_default();
    let hold = |session: &str, file: Option<(&str, &str)>| {
        let on = server.hold(session, file).map_err(|e| format!("{e:?}"))?;
        Ok::<_, String>(json!({
            "session": session, "token": on.token, "hostKey": on.host_key, "saved": on.saved,
            "localUrl": format!("ws://127.0.0.1:{}/v1/{session}", server.port()),
        }))
    };
    let bridge = server.bridge();
    match cmd {
        "turn_ready" => {
            let offer: collab::relay::Offer =
                serde_json::from_str(text("offer")).map_err(|e| e.to_string())?;
            let me = p2p::identity(paused.root()).map_err(|e| e.to_string())?;
            let me = p2p::address(&me, offer.ways(), &offer.session);
            let copy = guests.contents(text("doc"))?;
            let home = match command["home"].is_object() {
                true => Some(from_value(&command["home"])?),
                false => None,
            };
            let ready = paused.ready(offer, copy, me, home);
            ready.map_err(|e| format!("{e:?}"))?;
        }
        "turn_forget" => paused.forget(text("session"), text("lock")),
        "turn_known" => {
            let (session, file) = (text("session"), &command["file"]);
            let own = command["own"] == true;
            if command["at"].is_object() {
                bridge.hear(session, &from_value(&command["at"])?, false);
            }
            let is_open = server.has_session(session) && server.is_own(session) == own;
            if paused.holds(session, own) || is_open {
                let here = hold(session, file[0].as_str().zip(file[1].as_str()))?;
                return Ok(json!({ "here": here }));
            }
            let there = paused.at(session);
            return Ok(there.map_or(Value::Null, |at| json!({ "there": at })));
        }
        "turn_held" => {
            if let Some(session) = paused.standing_in(text("doc")) {
                return hold(&session, None);
            }
        }
        "turn_follow" => {
            let session = paused.read(text("session"));
            let session = session.map_err(|e| format!("{e:?}"))?;
            guests.follow(from_value(&command["who"])?, session)?;
        }
        "turn_errands" => return serde_json::to_value(bridge.errands()).map_err(|e| e.to_string()),
        "turn_tell" => {
            let by_holder = command["what"] == "has";
            let (known, news) =
                bridge.hear(text("session"), &from_value(&command["place"])?, by_holder);
            return Ok(json!({ "known": known, "news": news }));
        }
        "turn_told" => bridge.told(
            &from_value(&command["errand"])?,
            &from_value(&command["known"])?,
        ),
        other => return Err(format!("unknown command {other}")),
    }
    Ok(Value::Null)
}

fn from_value<T: serde::de::DeserializeOwned>(value: &Value) -> Result<T, String> {
    serde_json::from_value(value.clone()).map_err(|e| e.to_string())
}

/// The same for a guest's kept copies, where `doc` is the document. What the page would hear comes with
/// `kept_hear`, from whom and as `text` or `binary`.
fn answer_guest(guests: &Guests, cmd: &str, command: &Value) -> Result<Value, String> {
    let doc = command["doc"].as_str().unwrap_or_default();
    match cmd {
        "kept_hear" => {
            let who: Who = serde_json::from_value(command["who"].clone())
                .map_err(|e| format!("who's listening: {e}"))?;
            let heard = match command["text"].as_str() {
                Some(text) => Heard::Text(text.to_owned()),
                None => {
                    let frame = command["binary"].as_str().unwrap_or_default();
                    Heard::Binary(BASE64.decode(frame).map_err(|e| e.to_string())?)
                }
            };
            guests.hear(&who, heard);
        }
        "kept_open" => {
            let kept = guests.open(doc)?;
            return Ok(kept.map(|kept| BASE64.encode(&*kept)).into());
        }
        "kept_back" => {
            let names = serde_json::from_value(command["names"].clone());
            let kept = guests.back(doc, names.map_err(|e| e.to_string())?)?;
            return Ok(kept.map(|kept| BASE64.encode(&*kept)).into());
        }
        "kept_unsent" => {
            let unsent = serde_json::from_value(command["unsent"].clone());
            guests.keep_unsent(doc, unsent.map_err(|e| e.to_string())?)?;
        }
        "kept_has_unsent" => return Ok(guests.has_unsent(doc).into()),
        "kept_close" if command["forget"] == true => guests.forget(doc),
        "kept_close" => guests.close(doc),
        "kept_longer" => guests.keep_longer(doc),
        "kept_check" => {
            let waiting = guests.check(in_days(command));
            return serde_json::to_value(waiting).map_err(|e| e.to_string());
        }
        other => return Err(format!("unknown command {other}")),
    }
    Ok(Value::Null)
}

/// When a check takes place.
fn in_days(command: &Value) -> SystemTime {
    let days = command["days"].as_u64().unwrap_or(0);
    SystemTime::now() + Duration::from_secs(days * 24 * 60 * 60)
}

/// Lets everyone who asks in, after a second.
struct LetIn(Arc<OnceLock<P2pHost>>);

impl HostEvents for LetIn {
    fn join_request(&self, request: &str, _: &str, name: &str, _: Option<&str>, waiting: bool) {
        if !waiting {
            return;
        }
        println!("letting in {name}");
        let (host, request) = (self.0.clone(), request.to_owned());
        tokio::spawn(async move {
            tokio::time::sleep(Duration::from_secs(1)).await;
            if let Some(host) = host.get() {
                host.answer(&request, true);
            }
        });
    }
}

async fn share_over_internet(server: Server, build: Build) -> ! {
    let cell = Arc::new(OnceLock::new());
    let key = iroh::SecretKey::generate();
    let host = P2pHost::start(server.bridge(), Arc::new(LetIn(cell.clone())), build, key)
        .await
        .unwrap_or_else(|e| exit(&e));
    if !host.is_online().await {
        exit(collab::p2p::OFFLINE);
    }
    let host = cell.get_or_init(|| host);
    let url = directory::directory_url();
    let mut shared = HashSet::new();
    loop {
        for (session, token) in server.session_tokens() {
            if shared.insert(session.clone()) {
                match host.register(&session, &token, url.clone()).await {
                    Ok(code) => println!("code {session} {code}"),
                    Err(e) => eprintln!("couldn't share {session}: {e}"),
                }
                let _ = std::io::stdout().flush();
            }
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}

fn exit(message: &str) -> ! {
    eprintln!("{message}");
    std::process::exit(2);
}
