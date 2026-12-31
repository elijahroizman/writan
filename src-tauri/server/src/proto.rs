//! What the app and the computer with the files say to each other: over SSH to the helper, and over
//! iroh to a paired computer.
//!
//! The app opens a stream for each request (`mux.rs` over SSH, a QUIC stream over iroh). It sends
//! the request as a JSON frame, and the other side answers with a JSON frame. A frame is a 4-byte
//! big-endian length and that many bytes. A file's bytes go as frames of at most `CHUNK`, ended by
//! an empty one.

use std::time::Duration;

use serde::{Deserialize, Serialize};
use serde_json::Value;
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};

/// The protocol's number, in `Hello`. A paired computer from before `Open` and `Save` sends none,
/// one before `SameFile` sends 2, one before `Documents` sends 3, and one before `Rename` sends 4.
pub const PROTO: u32 = 5;

/// A request's JSON is at most this long.
pub const MAX_REQUEST: usize = 64 << 10;

/// An answer's JSON is at most this long: a folder's listing can be long.
pub const MAX_ANSWER: usize = 16 << 20;

/// The biggest file one request reads or writes.
pub const MAX_FILE: usize = 1 << 30;

/// An agent's call or its answer, on a bridge, is at most this long. Answers carry pictures.
pub const MAX_BRIDGE: usize = 64 << 20;

/// A piece of a file.
pub const CHUNK: usize = 256 << 10;

/// A save up to this size goes along with its request. A bigger one waits to hear how much of it
/// the other side already has.
pub const INLINE: u64 = 1 << 20;

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(tag = "op", rename_all = "camelCase")]
pub enum Request {
    /// `Hello`.
    Hello,
    /// Nothing, to show the app is still there.
    Ping,
    List {
        path: String,
        /// Also what's hidden. Before `PROTO` 4 it never is listed.
        #[serde(default)]
        hidden: bool,
    },
    #[serde(rename_all = "camelCase")]
    Walk {
        root: String,
        extensions: Vec<String>,
        limit: usize,
    },
    /// The documents under `root`, without those in folders of software: `files::Document`s. Since
    /// `PROTO` 4.
    Documents {
        root: String,
        extensions: Vec<String>,
        limit: usize,
    },
    Info {
        path: String,
    },
    /// Whether two paths lead to one file there: through a link, a hard link, or another way of
    /// writing the name. Since `PROTO` 3.
    SameFile {
        a: String,
        b: String,
    },
    /// Calls the file at `path` `name`, in the same folder, never over another file. Its versions go
    /// along. Since `PROTO` 5.
    Rename {
        path: String,
        name: String,
    },
    /// The whole file in one frame after the answer. Before `PROTO` 2.
    Read {
        path: String,
    },
    /// The whole file in one frame after the request. Before `PROTO` 2.
    #[serde(rename_all = "camelCase")]
    Write {
        path: String,
        #[serde(default)]
        expected_sha256: Option<String>,
        #[serde(default)]
        no_clobber: bool,
    },
    /// The file from byte `offset` on, when it's still the file with `stamp`, and from the start
    /// otherwise. Answers `Opened`, then the bytes, then `Read`.
    Open {
        path: String,
        #[serde(default)]
        offset: u64,
        #[serde(default)]
        stamp: Option<String>,
        /// Hold the version sent for this app, as `Hold` does, before `Read` says it all went:
        /// someone may edit it from the moment it arrives.
        #[serde(default)]
        hold: Option<String>,
    },
    Save(Save),
    /// A file's versions, newest first.
    History {
        path: String,
    },
    /// One version's bytes, after an answer with their number.
    HistoryRead {
        path: String,
        id: String,
    },
    HistoryLabel {
        path: String,
        id: String,
        label: Option<String>,
    },
    HistoryDelete {
        path: String,
        id: String,
    },
    /// Keeps version `sha256` for unsaved edits made on it. False when it's gone.
    Hold {
        path: String,
        sha256: String,
        who: String,
    },
    Release {
        path: String,
        sha256: String,
        who: String,
    },
    /// Version `sha256` of a file, to put unsaved edits back on. Answers its size, then the bytes.
    Base {
        path: String,
        sha256: String,
    },
    /// Answers, then sends a `Changed` for each of these files as it is now, and each time one is saved, replaced or deleted,
    /// until the app closes the stream. Its own saves are told too.
    Watch {
        paths: Vec<String>,
    },
    /// Agents' calls, for as long as the stream stays open.
    Bridge,
}

/// A save. Sending the same one again after the connection dropped is safe: a file that already has
/// these bytes counts as saved.
#[derive(Serialize, Deserialize, Debug, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct Save {
    pub path: String,
    /// The new bytes' digest and number. Up to `INLINE` bytes follow at once. More wait for
    /// `Staged`, and start where it says.
    pub sha256: String,
    pub size: u64,
    /// The file's digest when it was opened. The save is refused with `CONFLICT` if it isn't now.
    #[serde(default)]
    pub expected: Option<String>,
    /// Only as a new file.
    #[serde(default)]
    pub create: bool,
    /// Keep the save in version history, named `label` if there is one.
    #[serde(default)]
    pub history: bool,
    #[serde(default)]
    pub label: Option<String>,
    /// Put what the save replaces in version history first, or don't save.
    #[serde(default)]
    pub keep_current: bool,
    /// Hold the saved version for this app, as `Hold` does: the edits after it are made on it.
    #[serde(default)]
    pub hold: Option<String>,
    /// A save as a new file fails even if the one there has the same bytes. For apps before
    /// `PROTO` 2, which mean it that way.
    #[serde(skip)]
    pub strict: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Opened {
    pub size: u64,
    /// Where the bytes start.
    pub offset: u64,
    pub stamp: String,
}

/// After a file's bytes.
#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Read {
    /// The whole file's digest, including the bytes before `offset`.
    pub sha256: String,
    /// The file changed while it was read, so these bytes may mix two versions.
    pub changed: bool,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Staged {
    /// How many of the save's bytes are already here.
    pub have: u64,
}

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Changed {
    pub path: String,
    /// Its digest now, or null when it's gone.
    pub sha256: Option<String>,
}

/// `Response::code` when the file isn't what the save expected. `value` is its digest now, or null
/// when it's gone.
pub const CONFLICT: &str = "conflict";
/// `Response::code` when a save as a new file found one there.
pub const EXISTS: &str = "exists";
/// `Response::code` when the version asked for isn't kept any more.
pub const GONE: &str = "gone";

#[derive(Serialize, Deserialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct Response {
    /// What the request asked for. Absent when it failed.
    #[serde(default)]
    pub value: Value,
    /// Why it failed, in a line the person can read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    /// The failures the app acts on: `CONFLICT`, `EXISTS`, `GONE`.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Hello {
    pub name: String,
    pub folders: Vec<String>,
    pub version: String,
    #[serde(default)]
    pub proto: u32,
}

pub async fn write_frame(
    send: &mut (impl AsyncWrite + Unpin),
    payload: &[u8],
) -> Result<(), String> {
    let len = u32::try_from(payload.len()).map_err(|_| "The file is too big.".to_owned())?;
    send.write_all(&len.to_be_bytes())
        .await
        .map_err(|e| e.to_string())?;
    send.write_all(payload).await.map_err(|e| e.to_string())
}

/// `read_frame`, for a frame that's on its way: it fails when nothing of it comes for `stall`.
pub async fn read_moving_frame(
    recv: &mut (impl AsyncRead + Unpin),
    max: usize,
    stall: Duration,
) -> Result<Option<Vec<u8>>, String> {
    frame(recv, max, Some(stall)).await
}

/// The next frame, or `None` when the other side finished. Grows its buffer as bytes arrive, so a
/// length from the other side can't make it take memory up front.
pub async fn read_frame(
    recv: &mut (impl AsyncRead + Unpin),
    max: usize,
) -> Result<Option<Vec<u8>>, String> {
    frame(recv, max, None).await
}

async fn frame(
    recv: &mut (impl AsyncRead + Unpin),
    max: usize,
    stall: Option<Duration>,
) -> Result<Option<Vec<u8>>, String> {
    let mut len = [0u8; 4];
    let mut got = some(recv, &mut len, stall).await?;
    if got == 0 {
        return Ok(None);
    }
    while got < len.len() {
        match some(recv, &mut len[got..], stall).await? {
            0 => return Err("The connection ended mid-message.".into()),
            n => got += n,
        }
    }
    let len = u32::from_be_bytes(len) as usize;
    if len > max {
        return Err("Too big.".into());
    }
    let mut buf = Vec::new();
    while buf.len() < len {
        let start = buf.len();
        buf.resize(len.min(start + (1 << 20)), 0);
        let n = some(recv, &mut buf[start..], stall).await?;
        if n == 0 {
            return Err("The connection ended mid-message.".into());
        }
        buf.truncate(start + n);
    }
    Ok(Some(buf))
}

/// Some bytes, as many as there are, waiting for them no longer than `stall`.
async fn some(
    recv: &mut (impl AsyncRead + Unpin),
    buf: &mut [u8],
    stall: Option<Duration>,
) -> Result<usize, String> {
    let read = recv.read(buf);
    let read = match stall {
        Some(stall) => tokio::time::timeout(stall, read)
            .await
            .map_err(|_| "nothing came for a while".to_owned())?,
        None => read.await,
    };
    read.map_err(|e| e.to_string())
}

pub async fn write_json<T: Serialize>(
    send: &mut (impl AsyncWrite + Unpin),
    value: &T,
) -> Result<(), String> {
    let json = serde_json::to_string(value).map_err(|e| e.to_string())?;
    write_frame(send, json.as_bytes()).await
}

pub async fn read_json<T: for<'de> Deserialize<'de>>(
    recv: &mut (impl AsyncRead + Unpin),
    max: usize,
) -> Result<T, String> {
    let bytes = read_frame(recv, max)
        .await?
        .ok_or("The other computer closed the connection.")?;
    serde_json::from_slice(&bytes)
        .map_err(|_| "The other computer sent something unexpected.".into())
}

/// How long a piece may take to go. A side that stopped reading takes none.
const PIECE: Duration = Duration::from_secs(60);

/// Sends `bytes` in pieces, and the empty frame that ends them.
pub async fn write_pieces(
    send: &mut (impl AsyncWrite + Unpin),
    bytes: &[u8],
    mut sent: impl FnMut(usize),
) -> Result<(), String> {
    // The empty one ends them.
    for piece in bytes.chunks(CHUNK).chain([&[][..]]) {
        tokio::time::timeout(PIECE, write_frame(send, piece))
            .await
            .map_err(|_| "nothing went for a minute".to_owned())??;
        sent(piece.len());
    }
    Ok(())
}
