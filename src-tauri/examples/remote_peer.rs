//! Plays the app's side of opening files on another computer, without a window, to test the real
//! flow between two computers (docs/internals/remote-files.md):
//!
//! ```sh
//! # The computer with the app's side: shows a code and allows whoever uses it.
//! cargo run --example remote_peer
//! # The other computer:
//! writan serve ~/reports
//! writan pair <code>
//! ```
//!
//! Once paired, it lists the other computer's folders, reads the first Markdown file it finds,
//! writes it back with a line added (checked against the digest it read), reads it again, and
//! answers the other computer's agents: `tools/list` with one tool, and each call with a line
//! naming the call. It keeps answering until stopped. With `--paired` it skips pairing and uses the
//! first computer it already paired with. Set `XDG_DATA_HOME` (Linux) to give it a data
//! folder of its own, so it doesn't use the app's pairings.

use std::sync::mpsc;
use std::time::Duration;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tauri::ipc::{Channel, InvokeResponseBody};
use writan_lib::remote::proto::Save;
use writan_lib::remote::{self, client, pair};

fn channel(tx: mpsc::Sender<Value>) -> Channel<Value> {
    Channel::new(move |body| {
        if let InvokeResponseBody::Json(text) = body {
            if let Ok(v) = serde_json::from_str(&text) {
                let _ = tx.send(v);
            }
        }
        Ok(())
    })
}

fn main() {
    // Already paired: use the first computer.
    let machine = match remote::Config::load().machines.first() {
        Some(m) if std::env::args().any(|a| a == "--paired") => {
            json!({ "id": m.id(), "name": m.name })
        }
        _ => pair_now(),
    };
    run(machine);
}

fn pair_now() -> Value {
    let (tx, rx) = mpsc::channel();
    let shown =
        tauri::async_runtime::block_on(pair::remote_pair_show(channel(tx))).expect("show a code");
    let code = serde_json::to_value(&shown).unwrap()["code"]
        .as_str()
        .unwrap()
        .to_owned();
    println!("code {code}");
    println!("On the other computer: writan pair {code}");
    let machine = loop {
        let msg = rx
            .recv_timeout(Duration::from_secs(600))
            .expect("nobody paired");
        match msg["type"].as_str() {
            Some("request") => {
                println!("{} asks to pair: allowing", msg["name"]);
                pair::remote_pair_answer(msg["request"].as_str().unwrap().into(), true);
            }
            Some("paired") => break msg["machine"].clone(),
            Some("error") => panic!("pairing failed: {}", msg["message"]),
            _ => {}
        }
    };
    machine
}

fn run(machine: Value) {
    let id = machine["id"].as_str().unwrap().to_owned();
    println!("paired with {} as {id}", machine["name"]);

    let hello = client::block(client::hello(id.clone())).expect("hello");
    println!("{} shares {:?}", hello.name, hello.folders);
    let Some(folder) = hello.folders.first().cloned() else {
        println!("it shares no folder");
        return;
    };
    let hidden = client::block(client::read(
        id.clone(),
        format!("{folder}/.ssh/config"),
        false,
    ));
    println!(
        "a hidden file in the shared folder: {:?}",
        hidden.map(|b| b.len())
    );
    let files =
        client::block(client::walk(id.clone(), folder, vec!["md".into()], 50)).expect("walk");
    println!("markdown files: {files:?}");
    if let Some(file) = files.first() {
        let (_, path) = remote::split(file).expect("a remote path");
        let before = client::block(client::read(id.clone(), path.into(), false)).expect("read");
        println!("read {} bytes", before.len());
        let digest: String = Sha256::digest(&before)
            .iter()
            .map(|b| format!("{b:02x}"))
            .collect();
        let mut after = before.clone();
        after.extend_from_slice(b"\nWritten from the other computer.\n");
        let saved = client::block(client::write(
            id.clone(),
            Save {
                path: path.into(),
                expected: Some(digest.clone()),
                ..Save::default()
            },
            after.clone(),
            false,
        ))
        .expect("write");
        println!("saved, digest {saved}");
        let stale = client::block(client::write(
            id.clone(),
            Save {
                path: path.into(),
                expected: Some(digest),
                ..Save::default()
            },
            after.clone(),
            false,
        ));
        println!("a save from a stale copy: {stale:?}");
        let again =
            client::block(client::read(id.clone(), path.into(), false)).expect("read again");
        println!("read back matches: {}", again == after);
        let outside = client::block(client::read(id.clone(), "/etc/hostname".into(), false));
        println!("a file outside the shared folders: {outside:?}");
    }

    // Agents on the other computer reach this "page".
    let (btx, brx) = mpsc::channel();
    client::remote_bridge(channel(btx));
    // Like the page with a tab from that computer open.
    client::remote_bridge_machines(vec![id.clone()]);
    println!("answering the other computer's agents");
    while let Ok(msg) = brx.recv() {
        let machine = msg["machine"].as_str().unwrap_or_default().to_owned();
        let Ok(call) = serde_json::from_str::<Value>(msg["data"].as_str().unwrap_or("{}")) else {
            continue;
        };
        if call["t"] != "call" {
            continue;
        }
        let result = if call["method"] == "tools/list" {
            json!({ "tools": [{ "name": "list_documents", "description": "Lists documents.", "inputSchema": { "type": "object" } }] })
        } else {
            let text = format!(
                "answered by the peer: {} from {} (local there: {})",
                call["params"]["name"], call["client"], call["local"]
            );
            json!({ "content": [{ "type": "text", "text": text }] })
        };
        println!("call {} {}", call["method"], call["params"]["name"]);
        let answer = json!({ "t": "result", "id": call["id"], "result": result }).to_string();
        if let Err(e) = client::remote_bridge_send(machine, answer) {
            println!("couldn't answer: {e}");
        }
    }
}
