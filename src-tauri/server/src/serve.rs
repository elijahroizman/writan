//! Answers the app's requests for files: the same for the helper on a server and for a paired
//! computer, with an `Access` that says what may be reached.

use std::io::{Read as _, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Duration;

use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use tokio::io::{AsyncRead, AsyncReadExt, AsyncWrite, AsyncWriteExt};
use tokio::task::spawn_blocking;

use crate::files::{self, display_name};
use crate::history;
use crate::proto::{
    self, Changed, Hello, Opened, Read, Request, Response, Save, Staged, CHUNK, CONFLICT, EXISTS,
    GONE, INLINE, MAX_FILE, PROTO,
};
use crate::save::{self, Bytes, Failure, State, Upload};

/// What a connection may reach. Every request's path goes through `open`.
pub trait Access: Send + Sync + 'static {
    /// The computer's name, for `Hello`.
    fn name(&self) -> String;
    fn version(&self) -> String;
    /// The folders to list first.
    fn folders(&self) -> Vec<String>;
    /// Where `path` leads, if this connection may open it.
    fn open(&self, path: &str) -> Option<PathBuf>;
    /// Whether listings leave out `path`.
    fn hides(&self, path: &Path) -> bool;
    /// Why `open` said no.
    fn refusal(&self, path: &str) -> String;
    fn state(&self) -> &State;
    /// `open` with the settings as they are now, for a request that stays open while they change.
    fn open_now(&self, path: &str) -> Option<PathBuf> {
        self.open(path)
    }
}

/// Everything the account this process runs as can open: "my account over SSH". Only the helper's
/// `main` makes one, after `ssh` signed the person in.
pub struct Account {
    home: PathBuf,
    state: State,
}

impl Account {
    pub fn signed_in(home: PathBuf, state: State) -> Account {
        Account { home, state }
    }
}

impl Access for Account {
    fn name(&self) -> String {
        std::fs::read_to_string("/etc/hostname")
            .map(|n| n.trim().to_owned())
            .ok()
            .filter(|n| !n.is_empty())
            .unwrap_or_else(|| "Server".into())
    }

    fn version(&self) -> String {
        String::new()
    }

    fn folders(&self) -> Vec<String> {
        vec![self.home.to_string_lossy().into_owned()]
    }

    fn open(&self, path: &str) -> Option<PathBuf> {
        let path = Path::new(path);
        path.is_absolute().then(|| path.to_path_buf())
    }

    fn hides(&self, _: &Path) -> bool {
        false
    }

    fn refusal(&self, path: &str) -> String {
        format!("{path} isn't a full path.")
    }

    fn state(&self) -> &State {
        &self.state
    }
}

/// A failure, with the code the app acts on and the value that goes with it.
struct Failed {
    error: String,
    code: Option<&'static str>,
    value: Value,
}

impl From<String> for Failed {
    fn from(error: String) -> Self {
        Failed {
            error,
            code: None,
            value: Value::Null,
        }
    }
}

type Answer = Result<Value, Failed>;

async fn answer(send: &mut (impl AsyncWrite + Unpin), result: Answer) -> Result<(), String> {
    let response = match result {
        Ok(value) => Response {
            value,
            ..Response::default()
        },
        Err(f) => Response {
            value: f.value,
            error: Some(f.error),
            code: f.code.map(str::to_owned),
        },
    };
    proto::write_json(send, &response).await?;
    send.flush().await.map_err(|e| e.to_string())
}

async fn blocking<T: Send + 'static>(
    work: impl FnOnce() -> Result<T, Failed> + Send + 'static,
) -> Result<T, Failed> {
    spawn_blocking(work)
        .await
        .map_err(|e| Failed::from(e.to_string()))?
}

/// Answers one request, already read from `recv`. `Bridge` isn't one of them: it
/// has nothing to do with files.
pub async fn request<A: Access>(
    req: Request,
    recv: &mut (impl AsyncRead + Unpin),
    send: &mut (impl AsyncWrite + Unpin),
    access: &Arc<A>,
) {
    // An error is the connection's: there's nobody left to tell.
    let _ = match req {
        Request::Open {
            path,
            offset,
            stamp,
            hold,
        } => open(send, access, path, offset, stamp, hold).await,
        Request::Save(save) => receive(recv, send, access, save).await,
        Request::Read { path } => {
            let access = access.clone();
            bytes(
                send,
                move || {
                    let full = reach(&*access, &path)?;
                    let bytes = std::fs::read(full).map_err(|e| open_error(&path, &e))?;
                    Ok(bytes)
                },
                true,
            )
            .await
        }
        Request::HistoryRead { path, id } => {
            let access = access.clone();
            bytes(
                send,
                move || {
                    let full = reach(&*access, &path)?;
                    Ok(history::read(
                        &access.state().history(),
                        &full.to_string_lossy(),
                        &id,
                    )?)
                },
                false,
            )
            .await
        }
        Request::Base { path, sha256 } => {
            let access = access.clone();
            bytes(
                send,
                move || {
                    let full = reach(&*access, &path)?;
                    history::by_hash(&access.state().history(), &full, &sha256)
                        .map_err(|e| open_error(&path, &e))?
                        .ok_or_else(|| Failed {
                            error: format!(
                                "The version of “{}” these edits were made on is gone.",
                                display_name(&path)
                            ),
                            code: Some(GONE),
                            value: Value::Null,
                        })
                },
                false,
            )
            .await
        }
        Request::Watch { paths } => watch(recv, send, access, paths).await,
        Request::Write {
            path,
            expected_sha256,
            no_clobber,
        } => write(recv, send, access, path, expected_sha256, no_clobber).await,
        other => {
            let access = access.clone();
            let result = blocking(move || small(&*access, other)).await;
            answer(send, result).await
        }
    };
    let _ = send.shutdown().await;
}

fn reach(access: &impl Access, path: &str) -> Result<PathBuf, Failed> {
    access
        .open(path)
        .ok_or_else(|| Failed::from(access.refusal(path)))
}

fn open_error(path: &str, e: &std::io::Error) -> String {
    format!("Couldn't open “{}”: {e}", display_name(path))
}

/// The requests whose answers are small, on a thread that may block.
fn small(access: &impl Access, req: Request) -> Answer {
    let root = access.state().history();
    match req {
        Request::Hello => Ok(json!(Hello {
            name: access.name(),
            folders: access.folders(),
            version: access.version(),
            proto: PROTO,
        })),
        Request::Ping => Ok(Value::Null),
        Request::List { path, hidden } => {
            let full = reach(access, &path)?;
            let mut entries = files::list_dir_sync(&full.to_string_lossy(), hidden)?;
            entries.retain(|e| !access.hides(Path::new(&e.path)));
            Ok(json!(entries))
        }
        Request::Walk {
            root,
            extensions,
            limit,
        } => {
            let full = reach(access, &root)?;
            Ok(json!(files::walk_dir_where(
                &full.to_string_lossy(),
                &extensions,
                limit.min(20_000),
                |dir| access.hides(dir),
            )))
        }
        Request::Documents {
            root,
            extensions,
            limit,
        } => {
            let full = reach(access, &root)?;
            Ok(json!(files::documents_sync(
                &full,
                &extensions,
                limit.min(20_000),
                |dir| access.hides(dir),
                |link| access.open(&link.to_string_lossy()).is_some(),
            )))
        }
        // A path that may not be opened looks like one that isn't there.
        Request::Info { path } => Ok(json!(access
            .open(&path)
            .map(files::info_of)
            .unwrap_or_default())),
        Request::SameFile { a, b } => Ok(json!(match (access.open(&a), access.open(&b)) {
            (Some(a), Some(b)) => files::same_file(a, b),
            _ => false,
        })),
        Request::Rename { path, name } => {
            let from = reach(access, &path)?;
            // Where its new name leads, which is the old one when only its capitals change.
            let there = reach(access, &files::renamed(&path, &name))?;
            if there.parent() != from.parent() {
                return Err(Failed::from(
                    "It's a link to a file in another folder.".to_owned(),
                ));
            }
            let _one = access.state().lock()?;
            files::rename(&from, &name)?;
            let to = from.with_file_name(&name);
            // The file has its new name either way.
            let _ = history::moved(&root, &from.to_string_lossy(), &to.to_string_lossy());
            Ok(Value::Null)
        }
        Request::History { path } => {
            let full = reach(access, &path)?;
            Ok(json!(history::list(&root, &full.to_string_lossy())))
        }
        Request::HistoryLabel { path, id, label } => {
            let full = reach(access, &path)?;
            let _one = access.state().lock()?;
            history::label(&root, &full.to_string_lossy(), &id, label)?;
            Ok(Value::Null)
        }
        Request::HistoryDelete { path, id } => {
            let full = reach(access, &path)?;
            let _one = access.state().lock()?;
            history::delete(&root, &full.to_string_lossy(), &id)?;
            Ok(Value::Null)
        }
        Request::Hold { path, sha256, who } => {
            let full = reach(access, &path)?;
            let _one = access.state().lock()?;
            history::hold(&root, &who, &full, &sha256)
                .map(|held| json!(held))
                .map_err(|e| open_error(&path, &e).into())
        }
        Request::Release { path, sha256, who } => {
            let full = reach(access, &path)?;
            let _one = access.state().lock()?;
            history::release(&root, &who, &full, &sha256);
            Ok(Value::Null)
        }
        Request::Read { .. }
        | Request::Write { .. }
        | Request::Open { .. }
        | Request::Save(_)
        | Request::HistoryRead { .. }
        | Request::Base { .. }
        | Request::Watch { .. }
        | Request::Bridge => Err(Failed::from("Unexpected request.".to_owned())),
    }
}

/// Answers with a number of bytes and then the bytes: in pieces, or in one frame for `Read`.
async fn bytes(
    send: &mut (impl AsyncWrite + Unpin),
    get: impl FnOnce() -> Result<Vec<u8>, Failed> + Send + 'static,
    whole: bool,
) -> Result<(), String> {
    match blocking(get).await {
        Ok(b) if b.len() > MAX_FILE => answer(send, Err(too_big())).await,
        Ok(b) => {
            answer(send, Ok(json!(b.len()))).await?;
            if whole {
                proto::write_frame(send, &b).await
            } else {
                proto::write_pieces(send, &b, |_| {}).await
            }
        }
        Err(f) => answer(send, Err(f)).await,
    }
}

fn too_big() -> Failed {
    Failed::from("The file is too big to open from here.".to_owned())
}

enum Piece {
    Opened(Opened),
    Bytes(Vec<u8>),
    End(Read),
}

/// Sends a file while a thread reads it, so a big one is never whole in memory here.
async fn open<A: Access>(
    send: &mut (impl AsyncWrite + Unpin),
    access: &Arc<A>,
    path: String,
    offset: u64,
    stamp: Option<String>,
    hold: Option<String>,
) -> Result<(), String> {
    let (tx, mut rx) = tokio::sync::mpsc::channel::<Result<Piece, Failed>>(4);
    let access = access.clone();
    spawn_blocking(move || {
        let result = (|| {
            let full = reach(&*access, &path)?;
            let failed = |e: std::io::Error| Failed::from(open_error(&path, &e));
            let mut file = std::fs::File::open(&full).map_err(failed)?;
            let meta = file.metadata().map_err(failed)?;
            if meta.is_dir() {
                return Err(Failed::from(format!("“{path}” is a folder.")));
            }
            if meta.len() > MAX_FILE as u64 {
                return Err(too_big());
            }
            let now = files::stamp_of(&meta);
            let start = if stamp.as_deref() == Some(&now) && offset <= meta.len() {
                offset
            } else {
                0
            };
            let opened = Opened {
                size: meta.len(),
                offset: start,
                stamp: now.clone(),
            };
            if tx.blocking_send(Ok(Piece::Opened(opened))).is_err() {
                return Ok(());
            }
            let mut hasher = Sha256::new();
            let mut at = 0u64;
            let mut buf = vec![0u8; CHUNK];
            file.seek(SeekFrom::Start(0)).map_err(failed)?;
            loop {
                let n = file.read(&mut buf).map_err(failed)?;
                if n == 0 {
                    break;
                }
                hasher.update(&buf[..n]);
                let skip = start.saturating_sub(at).min(n as u64) as usize;
                at += n as u64;
                if skip < n
                    && tx
                        .blocking_send(Ok(Piece::Bytes(buf[skip..n].to_vec())))
                        .is_err()
                {
                    return Ok(());
                }
            }
            let sha256 = history::format_sha256(hasher.finalize());
            let mut moved = false;
            if let Some(who) = hold {
                // A server that can't keep it (a full disk) still lets the file be opened.
                let state = access.state();
                let held = state.lock().and_then(|_one| {
                    history::hold(&state.history(), &who, &full, &sha256).map_err(|e| e.to_string())
                });
                moved = held == Ok(false);
            }
            let end = Read {
                sha256,
                // By its path: a save by another program may have put a new file there.
                changed: moved || at != meta.len() || files::stamp_text(&full) != Some(now),
            };
            let _ = tx.blocking_send(Ok(Piece::End(end)));
            Ok(())
        })();
        if let Err(f) = result {
            let _ = tx.blocking_send(Err(f));
        }
    });
    let mut started = false;
    while let Some(piece) = rx.recv().await {
        match piece {
            Ok(Piece::Opened(o)) => {
                started = true;
                answer(send, Ok(json!(o))).await?;
            }
            Ok(Piece::Bytes(b)) => proto::write_frame(send, &b).await?,
            Ok(Piece::End(end)) => {
                proto::write_frame(send, &[]).await?;
                proto::write_json(send, &end).await?;
            }
            // Partway through there's no place for an error: ending early says it.
            Err(_) if started => return Err("reading failed".into()),
            Err(f) => return answer(send, Err(f)).await,
        }
    }
    Ok(())
}

/// How often watched files are looked at. That works on network file systems too, where the system
/// tells nobody about other computers' saves.
const LOOK: Duration = Duration::from_secs(2);

/// The most files one `Watch` may name: far more than anyone has tabs.
const MAX_WATCHED: usize = 1000;

async fn watch<A: Access>(
    recv: &mut (impl AsyncRead + Unpin),
    send: &mut (impl AsyncWrite + Unpin),
    access: &Arc<A>,
    paths: Vec<String>,
) -> Result<(), String> {
    let mut seen: Vec<(String, Option<String>)> = paths
        .into_iter()
        .take(MAX_WATCHED)
        .filter(|p| access.open(p).is_some())
        .map(|p| (p, None))
        .collect();
    answer(send, Ok(Value::Null)).await?;
    let mut end = [0u8; 1];
    loop {
        let access = access.clone();
        // Looks at every file, and says which changed since the last look. The first time that's
        // all of them: they may have changed while nobody watched. Where a path leads, and whether
        // it may be opened, is asked anew each time.
        let look = blocking(move || {
            let mut changed = Vec::new();
            for (path, stamp) in &mut seen {
                let full = access.open_now(path).ok_or_else(|| access.refusal(path))?;
                let now = files::stamp_text(&full);
                if now != *stamp {
                    changed.push(Changed {
                        path: path.clone(),
                        sha256: history::sha256_file(&full).ok(),
                    });
                }
                *stamp = now;
            }
            Ok((seen, changed))
        });
        let changed;
        (seen, changed) = look.await.map_err(|f| f.error)?;
        for c in &changed {
            proto::write_json(send, c).await?;
        }
        send.flush().await.map_err(|e| e.to_string())?;
        tokio::select! {
            // The app sends nothing more: this is it closing the stream, or the connection ending.
            _ = recv.read(&mut end) => return Ok(()),
            () = tokio::time::sleep(LOOK) => {}
        }
    }
}

/// Takes a save's bytes, then puts them in place.
async fn receive<A: Access>(
    recv: &mut (impl AsyncRead + Unpin),
    send: &mut (impl AsyncWrite + Unpin),
    access: &Arc<A>,
    save: Save,
) -> Result<(), String> {
    let bytes = if save.size <= INLINE {
        let mut all = Vec::with_capacity(save.size as usize);
        loop {
            let piece = piece(recv).await?;
            if piece.is_empty() {
                break;
            }
            if all.len() + piece.len() > INLINE as usize {
                return Err("too long".into());
            }
            all.extend_from_slice(&piece);
        }
        Bytes::Memory(all)
    } else {
        // Before any bytes are stored: may this path be saved to at all?
        if let Err(f) = reach(&**access, &save.path) {
            return answer(send, Err(f)).await;
        }
        if save.size > MAX_FILE as u64 {
            return answer(send, Err(too_big())).await;
        }
        let mut upload = match Upload::open(access.state(), &save.sha256, save.size) {
            Ok(u) => u,
            Err(e) => return answer(send, Err(e.into())).await,
        };
        answer(
            send,
            Ok(json!(Staged {
                have: upload.have()
            })),
        )
        .await?;
        let mut failed = None;
        loop {
            let piece = piece(recv).await?;
            if piece.is_empty() {
                break;
            }
            // After a full disk, the rest is read and dropped, so the app hears why.
            if failed.is_none() {
                failed = upload.add(&piece).err();
            }
        }
        if let Some(e) = failed {
            return answer(send, Err(e.into())).await;
        }
        Bytes::Upload(upload)
    };
    let access = access.clone();
    let result = blocking(move || {
        let full = reach(&*access, &save.path)?;
        commit(&*access, &full, bytes, &save)
    })
    .await;
    answer(send, result).await
}

fn commit(access: &impl Access, full: &Path, bytes: Bytes, save: &Save) -> Answer {
    save::commit(access.state(), full, bytes, save)
        .map(|()| json!(save.sha256))
        .map_err(|f| {
            let name = display_name(&save.path);
            match f {
                Failure::Conflict(now) => Failed {
                    error: format!("“{name}” changed since it was opened."),
                    code: Some(CONFLICT),
                    value: json!(now),
                },
                Failure::Exists => Failed {
                    error: format!("“{name}” already exists."),
                    code: Some(EXISTS),
                    value: Value::Null,
                },
                Failure::Other(e) => e.into(),
            }
        })
}

async fn piece(recv: &mut (impl AsyncRead + Unpin)) -> Result<Vec<u8>, String> {
    // The empty frame ends a file. The connection ending instead means it didn't all arrive.
    proto::read_frame(recv, CHUNK)
        .await?
        .ok_or_else(|| "The connection ended mid-save.".into())
}

/// A save from an app before `PROTO` 2.
async fn write<A: Access>(
    recv: &mut (impl AsyncRead + Unpin),
    send: &mut (impl AsyncWrite + Unpin),
    access: &Arc<A>,
    path: String,
    expected: Option<String>,
    create: bool,
) -> Result<(), String> {
    let Some(bytes) = proto::read_frame(recv, MAX_FILE).await? else {
        return Err("no file".into());
    };
    let access = access.clone();
    let result = blocking(move || {
        let full = reach(&*access, &path)?;
        let save = Save {
            sha256: history::sha256_hex(&bytes),
            size: bytes.len() as u64,
            path,
            expected,
            create,
            strict: true,
            ..Save::default()
        };
        commit(&*access, &full, Bytes::Memory(bytes), &save).map_err(|mut f| {
            // The words those apps look for.
            if f.code == Some(CONFLICT) {
                f.error = "__WRITAN_CONFLICT__".into();
            }
            f
        })
    })
    .await;
    answer(send, result).await
}
