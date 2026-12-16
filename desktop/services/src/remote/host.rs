//! The server's side: answers paired computers' requests for the folders this computer shares.
//!
//! It runs in the server process (`collab/background.rs`) while this computer shares folders with
//! at least one paired computer. Every connection's id is checked against `remote.json` when it
//! arrives, and every path against the shared folders when it's asked for, both read again each
//! time, so forgetting a computer or a folder in the app takes effect at once.

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use iroh::endpoint::{presets, Connection, RecvStream, SendStream};
use iroh::Endpoint;
use serde_json::json;
use tokio::sync::Semaphore;

use super::proto::{self, Hello, Request, Response, ALPN, MAX_BRIDGE, MAX_FILE, MAX_REQUEST};
use super::Config;
use crate::cli::plain_path;
use crate::collab::mcp::{self, SharedMcp};
use crate::collab::socket::Cmd;

/// Requests one computer may have going at once.
const PER_CONNECTION: usize = 16;

/// Woken when `remote.json` may have changed, so bridges of computers forgotten since close.
static RECHECK: tokio::sync::Notify = tokio::sync::Notify::const_new();

/// Closes the bridges of computers that are no longer paired. The server calls it on each reload.
pub fn recheck() {
    RECHECK.notify_waiters();
}

/// Saves other computers ask for, one at a time.
static WRITES: Mutex<()> = Mutex::new(());

pub struct Host {
    endpoint: Endpoint,
    accept: tokio::task::JoinHandle<()>,
}

impl Host {
    /// Starts answering on this computer's server id. `mcp` is the server's MCP state, for bridges.
    pub async fn start(mcp: SharedMcp) -> Result<Host, String> {
        let config = Config::load();
        let builder = || {
            Endpoint::builder(presets::N0)
                .secret_key(config.host_key())
                .alpns(vec![ALPN.to_vec()])
        };
        // On the port paired computers were told, when it's free; iroh finds it by its id anyway.
        let fixed = builder()
            .clear_ip_transports()
            .bind_addr(format!("0.0.0.0:{}", super::pair::HOST_PORT).as_str())
            .and_then(|b| b.bind_addr(format!("[::]:{}", super::pair::HOST_PORT).as_str()));
        let bound = match fixed {
            Ok(b) => b.bind().await.ok(),
            Err(_) => None,
        };
        let endpoint = match bound {
            Some(ep) => ep,
            None => builder()
                .bind()
                .await
                .map_err(|e| format!("Couldn't start sharing folders: {e}"))?,
        };
        let ep = endpoint.clone();
        let accept = tokio::spawn(async move {
            while let Some(incoming) = ep.accept().await {
                let mcp = mcp.clone();
                tokio::spawn(async move {
                    if let Ok(conn) = incoming.await {
                        serve(conn, mcp).await;
                    }
                });
            }
        });
        Ok(Host { endpoint, accept })
    }

    pub async fn stop(self) {
        self.accept.abort();
        self.endpoint.close().await;
    }
}

async fn serve(conn: Connection, mcp: SharedMcp) {
    if !Config::load().allows(&conn.remote_id()) {
        conn.close(1u32.into(), b"not paired");
        return;
    }
    let busy = Arc::new(Semaphore::new(PER_CONNECTION));
    loop {
        let Ok((send, recv)) = conn.accept_bi().await else {
            break;
        };
        let Ok(permit) = busy.clone().acquire_owned().await else {
            break;
        };
        let mcp = mcp.clone();
        let who = conn.remote_id();
        tokio::spawn(async move {
            let _permit = permit;
            request(send, recv, mcp, who).await;
        });
    }
}

async fn request(
    mut send: SendStream,
    mut recv: RecvStream,
    mcp: SharedMcp,
    who: iroh::EndpointId,
) {
    let req: Request = match proto::read_json(&mut recv, MAX_REQUEST).await {
        Ok(r) => r,
        Err(_) => return,
    };
    let config = Config::load();
    // Unpaired since the connection opened.
    if !config.allows(&who) {
        let _ = answer(
            &mut send,
            Err("This computer doesn't know yours any more.".into()),
        )
        .await;
        return;
    }
    match req {
        Request::Bridge => bridge(send, recv, mcp, who).await,
        Request::Read { path } => {
            let got = match config.serves(&path) {
                Some(full) => tokio::task::spawn_blocking(move || std::fs::read(full))
                    .await
                    .map_err(|e| e.to_string())
                    .and_then(|r| r.map_err(|e| read_error(&path, e))),
                None => Err(not_shared(&path)),
            };
            match got {
                Ok(bytes) if bytes.len() <= MAX_FILE => {
                    if answer(&mut send, Ok(json!(bytes.len()))).await.is_ok() {
                        let _ = proto::write_frame(&mut send, &bytes).await;
                    }
                }
                Ok(_) => {
                    let _ = answer(
                        &mut send,
                        Err("The file is too big to open from here.".into()),
                    )
                    .await;
                }
                Err(e) => {
                    let _ = answer(&mut send, Err(e)).await;
                }
            }
            let _ = send.finish();
            let _ = send.stopped().await;
        }
        Request::Write {
            path,
            expected_sha256,
            no_clobber,
        } => {
            let bytes = match proto::read_frame(&mut recv, MAX_FILE).await {
                Ok(Some(b)) => b,
                _ => return,
            };
            let result = match config.serves(&path) {
                Some(full) => tokio::task::spawn_blocking(move || {
                    // One save at a time, so two can't both pass the digest check.
                    let _one = WRITES.lock().unwrap_or_else(|e| e.into_inner());
                    crate::files::write_local(&full, &bytes, expected_sha256.as_deref(), no_clobber)
                })
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r)
                .map(|digest| json!(digest)),
                None => Err(not_shared(&path)),
            };
            let _ = answer(&mut send, result).await;
            let _ = send.finish();
            let _ = send.stopped().await;
        }
        other => {
            let result = tokio::task::spawn_blocking(move || small(other, &config))
                .await
                .map_err(|e| e.to_string())
                .and_then(|r| r);
            let _ = answer(&mut send, result).await;
            let _ = send.finish();
            let _ = send.stopped().await;
        }
    }
}

/// The requests whose answers are small, on a thread that may block.
fn small(req: Request, config: &Config) -> Result<serde_json::Value, String> {
    match req {
        Request::Hello => Ok(json!(Hello {
            name: config.name.clone(),
            folders: config.shared(),
            version: env!("CARGO_PKG_VERSION").into(),
        })),
        Request::List { path } => {
            let full = config.serves(&path).ok_or_else(|| not_shared(&path))?;
            // Plain paths, without Windows' `\\?\` prefix, match the ones the app asks with.
            let mut entries = crate::files::list_dir_sync(&plain_path(&full.to_string_lossy()))?;
            if let Some(private) = config.private() {
                // A link counts by where it leads, as opening it does.
                entries.retain(|e| {
                    let path = Path::new(&e.path);
                    !private.covers(path)
                        && !std::fs::canonicalize(path).is_ok_and(|to| private.covers(&to))
                });
            }
            Ok(json!(entries))
        }
        Request::Walk {
            root,
            extensions,
            limit,
        } => {
            let full = config.serves(&root).ok_or_else(|| not_shared(&root))?;
            let private = config.private();
            Ok(json!(crate::files::walk_dir_where(
                &plain_path(&full.to_string_lossy()),
                &extensions,
                limit.min(20_000),
                |dir| private.as_ref().is_some_and(|p| p.covers(dir)),
            )))
        }
        Request::Info { path } => {
            // A path outside the shared folders looks like one that isn't there.
            let info = match config.serves(&path) {
                Some(full) => crate::files::path_info(full.to_string_lossy().into_owned()),
                None => crate::files::path_info(String::new()),
            };
            Ok(json!(info))
        }
        Request::Read { .. } | Request::Write { .. } | Request::Bridge => {
            Err("Unexpected request.".into())
        }
    }
}

fn not_shared(path: &str) -> String {
    format!("{path} isn't in a folder this computer shares.")
}

fn read_error(path: &str, e: std::io::Error) -> String {
    let name = PathBuf::from(path)
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| path.to_owned());
    format!("Couldn't open “{name}”: {e}")
}

async fn answer(
    send: &mut SendStream,
    result: Result<serde_json::Value, String>,
) -> Result<(), String> {
    let response = match result {
        Ok(value) => Response { value, error: None },
        Err(e) => Response {
            value: serde_json::Value::Null,
            error: Some(e),
        },
    };
    proto::write_json(send, &response).await
}

/// Passes agents' calls to the app on the other end, which runs them in its page, until either
/// side closes. Its page is used only while this computer's own page isn't open (`mcp.rs`).
async fn bridge(mut send: SendStream, mut recv: RecvStream, mcp: SharedMcp, who: iroh::EndpointId) {
    // Listening for a Forget before checking the pairing again, so none slips between the two.
    let recheck = RECHECK.notified();
    tokio::pin!(recheck);
    recheck.as_mut().enable();
    if !Config::load().allows(&who) {
        return;
    }
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel::<Cmd>();
    let Some(id) = mcp::remote_bridge_opened(&mcp, tx) else {
        let _ = answer(
            &mut send,
            Err("Agents aren't let in on that computer.".into()),
        )
        .await;
        let _ = send.finish();
        return;
    };
    if answer(&mut send, Ok(json!(true))).await.is_ok() {
        let writer = async {
            while let Some(cmd) = rx.recv().await {
                // A computer forgotten since the bridge opened gets no more calls.
                if !Config::load().allows(&who) {
                    break;
                }
                let sent = match cmd {
                    Cmd::Text(text) => proto::write_frame(&mut send, text.as_bytes()).await,
                    Cmd::Binary(_) => Ok(()),
                    Cmd::Close => break,
                };
                if sent.is_err() {
                    break;
                }
            }
        };
        let reader = async {
            while let Ok(Some(frame)) = proto::read_frame(&mut recv, MAX_BRIDGE).await {
                if let Ok(text) = std::str::from_utf8(&frame) {
                    mcp::bridge_text(&mcp, id, text);
                }
            }
        };
        let revoked = async {
            loop {
                recheck.as_mut().await;
                recheck.set(RECHECK.notified());
                recheck.as_mut().enable();
                if !Config::load().allows(&who) {
                    break;
                }
            }
        };
        tokio::select! {
            () = writer => {}
            () = reader => {}
            () = revoked => {}
        }
    }
    mcp::remote_bridge_closed(&mcp, id);
    let _ = send.finish();
}
