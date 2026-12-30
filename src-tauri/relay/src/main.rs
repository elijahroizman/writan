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
//! browser tests of a host that quits and comes back: a JSON command a line on stdin, and its answer
//! on stdout (`answer`).
//!
//! `--p2p` also shares every session over the internet, as the app does: it puts each new one in
//! the code directory (`WRITAN_JOIN_URL`, or Writan's) and prints `code <session> <code>`. Guests,
//! such as the web build (docs/internals/web.md), join with the code and are let in after a
//! second, without asking anyone, and it prints the two words they see. They need the engine
//! `--engine` names, as printed by `node scripts/engine-id.mjs`; `--version` goes along for what they're told when it isn't theirs.

use std::collections::HashSet;
use std::io::{BufRead, Write};
use std::sync::{Arc, OnceLock};
use std::time::{Duration, SystemTime};

use collab::directory;
use collab::p2p::{Build, HostEvents, P2pHost};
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
    mod keep;
    pub mod mcp;
    pub mod p2p;
    pub mod paused;
    mod random;
    pub mod relay;
    pub mod server;
    pub mod socket;
    pub mod store;
    pub mod tailnet;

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
    let paused = files.map(|files| Paused::new(files.into()));
    if let Some(paused) = &paused {
        server.keep_files(paused.clone());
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
    if let (true, Some(paused)) = (commands, paused) {
        for line in std::io::stdin().lock().lines().map_while(Result::ok) {
            let command: Value = serde_json::from_str(&line).unwrap_or_default();
            let said = match answer(&server, &paused, &command) {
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

/// What the app's command of that name does, but for codes and the internet. `days` from now is when
/// a check takes place.
fn answer(server: &Server, paused: &Arc<Paused>, command: &Value) -> Result<Value, String> {
    let text = |name: &str| command[name].as_str().unwrap_or_default();
    let go_on = |session: &str, file| {
        let on = server
            .resume(session, file)
            .map_err(|e| format!("What Writan kept of it can't be read: {e:?}"))?;
        Ok(json!({
            "state": "shared", "session": session, "token": on.token, "hostKey": on.host_key,
            "localUrl": format!("ws://127.0.0.1:{}/v1/{session}", server.port()),
            "name": on.name, "kind": on.kind, "saved": on.saved,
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
        },
        "resume_apart" => go_on(text("session"), None),
        "check" => {
            let days = command["days"].as_u64().unwrap_or(0);
            let now = SystemTime::now() + Duration::from_secs(days * 24 * 60 * 60);
            serde_json::to_value(paused.check(now)).map_err(|e| e.to_string())
        }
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

/// Lets everyone who asks in, after a second.
struct LetIn(Arc<OnceLock<P2pHost>>);

impl HostEvents for LetIn {
    fn join_request(
        &self,
        request: &str,
        _: &str,
        name: &str,
        _: Option<&str>,
        words: Option<&str>,
        waiting: bool,
    ) {
        if !waiting {
            return;
        }
        println!("letting in {name}: {}", words.unwrap_or("no words"));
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
