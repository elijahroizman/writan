//! Opens files on a server over SSH, without a window: signs in to each host given, answers
//! `ssh`'s questions with WRITAN_PEER_ANSWER, and opens, saves and lists a file in its home folder.
//!
//! `cargo run --example server_peer -- <host>...`

use serde_json::Value;
use tauri::ipc::{Channel, InvokeResponseBody};
use writan_lib::remote::client::{self, block};
use writan_lib::remote::{askpass, proto::Save, servers};

fn main() {
    if let Some(code) = askpass::run() {
        std::process::exit(code);
    }
    let answer = std::env::var("WRITAN_PEER_ANSWER").ok();
    client::remote_events(Channel::new(move |body| {
        let InvokeResponseBody::Json(text) = body else {
            return Ok(());
        };
        let event: Value = serde_json::from_str(&text).unwrap_or_default();
        println!("  {text}");
        if event["type"] == "question" {
            let answer = match event["kind"].as_str() {
                Some("yesNo") => Some("yes".into()),
                _ => answer.clone(),
            };
            let question = event["question"].as_str().unwrap_or_default().to_owned();
            client::server_answer(question, answer);
        }
        Ok(())
    }));
    for host in std::env::args().skip(1) {
        match one(&host) {
            Ok(done) => println!("{host}: ok, {done}"),
            Err(e) => println!("{host}: FAILED, {e}"),
        }
    }
}

fn one(host: &str) -> Result<String, String> {
    let start = std::time::Instant::now();
    let host = servers::checked(host)?;
    let id = block(client::server_add(host))?.id;
    let connected = start.elapsed();
    let home = block(client::hello(id.clone()))?.folders.remove(0);
    let path = format!("{home}/writan peer's test.md");
    let save = |text: &str, create: bool| {
        let save = Save {
            path: path.clone(),
            create,
            history: true,
            ..Save::default()
        };
        block(client::write(id.clone(), save, text.into(), false))
    };
    save("one", true)?;
    save("two", false)?;
    let read = block(client::read(id.clone(), path.clone(), false))?;
    let listed = block(client::list(id.clone(), home, false))?.len();
    let versions = block(client::history(id, path))?.len();
    if read != b"two" || versions != 2 {
        return Err(format!("read {read:?}, {versions} versions"));
    }
    Ok(format!("{listed} entries, connected in {connected:?}"))
}
