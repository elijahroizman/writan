//! What paired computers say to each other over iroh, on `ALPN`.
//!
//! The app opens a stream for each request. It sends the request as a JSON frame, and for a write
//! the file's bytes as a second frame, then finishes its side. The server answers with a JSON
//! frame, and for a read the bytes as a second frame. A frame is a 4-byte big-endian length and
//! that many bytes. A `bridge` request keeps its stream open instead: the server's MCP server sends
//! agents' calls on it, and the app's page answers them (`host.rs`, `client.rs`).

use iroh::endpoint::{RecvStream, SendStream};
use serde::{Deserialize, Serialize};
use serde_json::Value;

/// Names the file protocol to iroh.
pub const ALPN: &[u8] = b"writan/files/1";

/// A request's JSON is at most this long.
pub const MAX_REQUEST: usize = 64 << 10;

/// An answer's JSON is at most this long: a folder's listing can be long.
pub const MAX_ANSWER: usize = 16 << 20;

/// The biggest file one request reads or writes.
pub const MAX_FILE: usize = 1 << 30;

/// An agent's call or its answer, on a bridge, is at most this long. Answers carry pictures.
pub const MAX_BRIDGE: usize = 64 << 20;

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Request {
    /// The server's name and the folders it shares.
    Hello,
    List {
        path: String,
    },
    #[serde(rename_all = "camelCase")]
    Walk {
        root: String,
        extensions: Vec<String>,
        limit: usize,
    },
    Info {
        path: String,
    },
    Read {
        path: String,
    },
    /// The bytes follow in the next frame.
    #[serde(rename_all = "camelCase")]
    Write {
        path: String,
        #[serde(default)]
        expected_sha256: Option<String>,
        #[serde(default)]
        no_clobber: bool,
    },
    /// Agents' calls, for as long as the stream stays open.
    Bridge,
}

#[derive(Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    /// What the request asked for. Absent when it failed.
    #[serde(default)]
    pub value: Value,
    /// Why it failed, in a line the person can read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    pub name: String,
    pub folders: Vec<String>,
    pub version: String,
}

pub async fn write_frame(send: &mut SendStream, payload: &[u8]) -> Result<(), String> {
    let len = u32::try_from(payload.len()).map_err(|_| "The file is too big.".to_owned())?;
    send.write_all(&len.to_be_bytes())
        .await
        .map_err(|e| e.to_string())?;
    send.write_all(payload).await.map_err(|e| e.to_string())
}

/// The next frame, or `None` when the other side finished. Grows its buffer as bytes arrive, so a
/// length from the other side can't make it take memory up front.
pub async fn read_frame(recv: &mut RecvStream, max: usize) -> Result<Option<Vec<u8>>, String> {
    let mut len = [0u8; 4];
    match recv.read_exact(&mut len).await {
        Ok(()) => {}
        Err(iroh::endpoint::ReadExactError::FinishedEarly(0)) => return Ok(None),
        Err(e) => return Err(e.to_string()),
    }
    let len = u32::from_be_bytes(len) as usize;
    if len > max {
        return Err("Too big.".into());
    }
    let mut buf = Vec::new();
    while buf.len() < len {
        let start = buf.len();
        buf.resize(len.min(start + (1 << 20)), 0);
        match recv
            .read(&mut buf[start..])
            .await
            .map_err(|e| e.to_string())?
        {
            Some(n) => buf.truncate(start + n),
            None => return Err("The connection ended mid-message.".into()),
        }
    }
    Ok(Some(buf))
}

pub async fn write_json<T: Serialize>(send: &mut SendStream, value: &T) -> Result<(), String> {
    write_frame(
        send,
        serde_json::to_string(value)
            .map_err(|e| e.to_string())?
            .as_bytes(),
    )
    .await
}

pub async fn read_json<T: for<'de> Deserialize<'de>>(
    recv: &mut RecvStream,
    max: usize,
) -> Result<T, String> {
    let bytes = read_frame(recv, max)
        .await?
        .ok_or("The other computer closed the connection.")?;
    serde_json::from_slice(&bytes)
        .map_err(|_| "The other computer sent something unexpected.".into())
}
