//! The server's side: answers paired computers' requests for the folders this computer shares.
//!
//! It runs in the server process (`collab/background.rs`) while this computer shares folders with
//! at least one paired computer. Every connection's id is checked against `remote.json` when it
//! arrives, and every path against the shared folders when it's asked for, both read again each
//! time, so forgetting a computer or a folder in the app takes effect at once.

use std::path::{Path, PathBuf};
use std::sync::{Arc, LazyLock};

use iroh::endpoint::{presets, Connection, RecvStream, SendStream};
use iroh::Endpoint;
use serde_json::json;
use tokio::sync::Semaphore;
use writan_server::save::State;
use writan_server::serve::{self, Access};

use super::proto::{self, Request, Response, ALPN, MAX_BRIDGE, MAX_REQUEST};
use super::{Config, Private};
use crate::cli::plain_path;
use crate::collab::background::data_dir;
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

/// Versions of the files other computers saved here, apart from this computer's own history, which
/// only the app writes to.
static STATE: LazyLock<Result<State, String>> = LazyLock::new(|| {
    let dir = data_dir().ok_or("Couldn't find Writan's data folder.")?;
    State::open(dir.join("remote-files"))
        .map_err(|e| format!("Couldn't use {}: {e}", dir.display()))
});

/// What a paired computer may reach: the folders this one shares, as `remote.json` had them when
/// the request came.
struct Folders {
    who: iroh::EndpointId,
    config: Config,
    private: Option<Private>,
    state: State,
}

impl Folders {
    fn now(config: Config, who: iroh::EndpointId) -> Result<Folders, String> {
        Ok(Folders {
            who,
            private: config.private(),
            state: STATE.clone()?,
            config,
        })
    }
}

impl Access for Folders {
    fn name(&self) -> String {
        self.config.name.clone()
    }

    fn version(&self) -> String {
        env!("CARGO_PKG_VERSION").into()
    }

    fn folders(&self) -> Vec<String> {
        self.config.shared()
    }

    fn open(&self, path: &str) -> Option<PathBuf> {
        // Plain paths, without Windows' `\\?\` prefix, match the ones the app asks with.
        self.config
            .serves(path)
            .map(|full| PathBuf::from(plain_path(&full.to_string_lossy())))
    }

    fn hides(&self, path: &Path) -> bool {
        // A link counts by where it leads, as opening it does.
        self.private.as_ref().is_some_and(|p| {
            p.covers(path) || std::fs::canonicalize(path).is_ok_and(|to| p.covers(&to))
        })
    }

    fn refusal(&self, path: &str) -> String {
        format!("{path} isn't in a folder this computer shares.")
    }

    fn state(&self) -> &State {
        &self.state
    }

    fn open_now(&self, path: &str) -> Option<PathBuf> {
        let config = Config::load();
        if !config.allows(&self.who) {
            return None;
        }
        Folders::now(config, self.who).ok()?.open(path)
    }
}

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
    if let Request::Bridge = req {
        return bridge(send, recv, mcp, who).await;
    }
    match Folders::now(config, who) {
        Ok(access) => serve::request(req, &mut recv, &mut send, &Arc::new(access)).await,
        Err(e) => {
            let _ = answer(&mut send, Err(e)).await;
            let _ = send.finish();
        }
    }
    let _ = send.stopped().await;
}

async fn answer(
    send: &mut SendStream,
    result: Result<serde_json::Value, String>,
) -> Result<(), String> {
    let response = match result {
        Ok(value) => Response {
            value,
            ..Response::default()
        },
        Err(e) => Response {
            error: Some(e),
            ..Response::default()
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
