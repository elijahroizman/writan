//! The helper itself, over a pipe as ssh gives it one.

use std::path::Path;
use std::process::Stdio;

use serde_json::{json, Value};
use tokio::io::{AsyncBufReadExt, BufReader};
use writan_server::history::sha256_hex;
use writan_server::mux::{self, Opener};
use writan_server::proto::{self, Changed, Opened, Read, Response, CHUNK, MAX_ANSWER};

struct Helper {
    child: tokio::process::Child,
    open: Opener,
}

async fn start(home: &Path) -> Helper {
    let mut child = tokio::process::Command::new(env!("CARGO_BIN_EXE_writan-server"))
        .arg("serve")
        .env("HOME", home)
        .env_remove("XDG_DATA_HOME")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .kill_on_drop(true)
        .spawn()
        .unwrap();
    let mut out = BufReader::new(child.stdout.take().unwrap());
    let mut line = String::new();
    while line.trim() != "WRITAN-SERVER ready" {
        line.clear();
        assert_ne!(out.read_line(&mut line).await.unwrap(), 0);
    }
    let (open, drive) = mux::client(tokio::io::join(out, child.stdin.take().unwrap()));
    tokio::spawn(drive);
    Helper { child, open }
}

async fn ask(h: &Helper, req: Value) -> (Response, mux::Stream) {
    let mut s = h.open.open().await.unwrap();
    proto::write_json(&mut s, &req).await.unwrap();
    let r = proto::read_json(&mut s, MAX_ANSWER).await.unwrap();
    (r, s)
}

async fn pieces(s: &mut mux::Stream) -> Vec<u8> {
    let mut all = Vec::new();
    loop {
        let piece = proto::read_frame(s, CHUNK).await.unwrap().unwrap();
        if piece.is_empty() {
            return all;
        }
        all.extend(piece);
    }
}

#[tokio::test(flavor = "multi_thread")]
async fn opens_saves_and_keeps_versions() {
    let home = tempfile::tempdir().unwrap();
    let file = home.path().join("big one.bin");
    let old: Vec<u8> = (0..3_000_000u32).map(|i| (i % 251) as u8).collect();
    std::fs::write(&file, &old).unwrap();
    let mut h = start(home.path()).await;

    let (hello, _) = ask(&h, json!({ "op": "hello" })).await;
    assert_eq!(hello.value["proto"], proto::PROTO);
    assert_eq!(hello.value["folders"][0], home.path().to_str().unwrap());

    // The whole file, then from the middle, then from the middle of a file that has changed.
    let (r, mut s) = ask(&h, json!({ "op": "open", "path": file })).await;
    let opened: Opened = serde_json::from_value(r.value).unwrap();
    assert_eq!(pieces(&mut s).await, old);
    let end: Read = proto::read_json(&mut s, MAX_ANSWER).await.unwrap();
    assert_eq!((end.sha256, end.changed), (sha256_hex(&old), false));
    let rest = json!({ "op": "open", "path": file, "offset": 1_000_001, "stamp": opened.stamp });
    let (_, mut s) = ask(&h, rest).await;
    assert_eq!(pieces(&mut s).await, old[1_000_001..]);
    let end: Read = proto::read_json(&mut s, MAX_ANSWER).await.unwrap();
    assert_eq!(end.sha256, sha256_hex(&old));
    let stale = json!({ "op": "open", "path": file, "offset": 5, "stamp": "other" });
    let (r, mut s) = ask(&h, stale).await;
    assert_eq!(r.value["offset"], 0);
    assert_eq!(pieces(&mut s).await, old);

    // A big save stops partway with the connection, and goes on over a new one.
    let new: Vec<u8> = old.iter().map(|b| b ^ 0x55).collect();
    let save = json!({ "op": "save", "path": file, "sha256": sha256_hex(&new), "size": new.len(),
        "expected": sha256_hex(&old), "history": true });
    let (r, mut s) = ask(&h, save.clone()).await;
    assert_eq!(r.value["have"], 0);
    for piece in new[..CHUNK * 4].chunks(CHUNK) {
        proto::write_frame(&mut s, piece).await.unwrap();
    }
    // The answer to another request shows these pieces were read before the end.
    let _ = ask(&h, json!({ "op": "ping" })).await;
    tokio::time::sleep(std::time::Duration::from_millis(200)).await;
    drop(s);
    h.child.kill().await.unwrap();
    assert_eq!(
        std::fs::read(&file).unwrap(),
        old,
        "half a save changes nothing"
    );
    let h = start(home.path()).await;
    let (r, mut s) = ask(&h, save).await;
    let have = r.value["have"].as_u64().unwrap() as usize;
    assert!(have > 0 && have <= CHUNK * 4, "{have}");
    proto::write_pieces(&mut s, &new[have..], |_| {})
        .await
        .unwrap();
    let r: Response = proto::read_json(&mut s, MAX_ANSWER).await.unwrap();
    assert_eq!(r.error, None);
    assert_eq!(std::fs::read(&file).unwrap(), new);

    // A small save goes with its request. The file isn't what it expected, so nothing changes.
    let mut s = h.open.open().await.unwrap();
    let small = json!({ "op": "save", "path": file, "sha256": sha256_hex(b"x"), "size": 1,
        "expected": sha256_hex(&old) });
    proto::write_json(&mut s, &small).await.unwrap();
    proto::write_pieces(&mut s, b"x", |_| {}).await.unwrap();
    let r: Response = proto::read_json(&mut s, MAX_ANSWER).await.unwrap();
    assert_eq!(r.code.as_deref(), Some(proto::CONFLICT));
    assert_eq!(r.value, sha256_hex(&new));

    // A watch tells of a save by another program.
    let (r, mut watch) = ask(&h, json!({ "op": "watch", "paths": [file] })).await;
    assert_eq!(r.error, None);
    // It starts with what's there, which may have changed while nobody was connected.
    let now: Changed = proto::read_json(&mut watch, MAX_ANSWER).await.unwrap();
    assert_eq!(now.sha256, Some(sha256_hex(&new)));
    std::fs::write(&file, b"by vim").unwrap();
    let told: Changed = proto::read_json(&mut watch, MAX_ANSWER).await.unwrap();
    assert_eq!(told.sha256, Some(sha256_hex(b"by vim")));

    // Both versions are in the server's history.
    let (r, _) = ask(&h, json!({ "op": "history", "path": file })).await;
    let versions = r.value.as_array().unwrap();
    assert_eq!(versions.len(), 2);
    let read = json!({ "op": "historyRead", "path": file, "id": versions[1]["id"] });
    let (_, mut s) = ask(&h, read).await;
    assert_eq!(pieces(&mut s).await, old);
    let base = json!({ "op": "base", "path": file, "sha256": sha256_hex(b"never") });
    let (r, _) = ask(&h, base).await;
    assert_eq!(r.code.as_deref(), Some(proto::GONE));
}

#[tokio::test(flavor = "multi_thread")]
async fn ends_with_the_connection() {
    let home = tempfile::tempdir().unwrap();
    let mut h = start(home.path()).await;
    drop(h.open);
    let ended = tokio::time::timeout(std::time::Duration::from_secs(10), h.child.wait()).await;
    assert!(ended.unwrap().unwrap().success());
}

#[cfg(unix)]
#[tokio::test(flavor = "multi_thread")]
async fn tells_a_link_to_a_file_from_another_file() {
    let home = tempfile::tempdir().unwrap();
    let signed = home.path().join("signed.pdf");
    let copy = home.path().join("copy.pdf");
    std::fs::write(&signed, b"signed").unwrap();
    std::fs::write(&copy, b"signed").unwrap();
    std::os::unix::fs::symlink(&signed, home.path().join("link.pdf")).unwrap();
    std::fs::hard_link(&signed, home.path().join("hard.pdf")).unwrap();
    // Another app changed the original since.
    std::fs::write(&signed, b"changed").unwrap();
    let h = start(home.path()).await;
    let same = |b: &str| json!({ "op": "sameFile", "a": signed, "b": home.path().join(b) });
    for (b, want) in [
        ("link.pdf", true),
        ("hard.pdf", true),
        ("signed.pdf", true),
        ("copy.pdf", false),
        ("missing.pdf", false),
    ] {
        let (r, _) = ask(&h, same(b)).await;
        assert_eq!(r.value, json!(want), "{b}");
    }
}
