//! Saving for an app on another computer: takes the new bytes in pieces that survive a dropped
//! connection, checks them and the file they replace, and puts them in place in one step.
//!
//! At every moment the file is either the old version or the whole new one. The steps, in order:
//!
//! 1. The bytes arrive in memory or in `uploads/<digest>-<size>`. The file isn't touched.
//! 2. Under the lock: a file that already has these bytes is done. That's what a save sent again
//!    finds when the connection dropped after step 5 and before the answer.
//! 3. A file that isn't what the app last saw is a conflict, and nothing changes.
//! 4. What the save replaces goes into version history.
//! 5. The bytes go to a temporary file beside it, are checked against their digest as they do, go
//!    to the disk, and then over the file by a rename.
//! 6. The save goes into version history, and the app is told.

use std::fs;
use std::io::{Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::sync::{Mutex, MutexGuard};
use std::time::Duration;

use sha2::{Digest, Sha256};

use crate::files::{self, display_name};
use crate::history;
use crate::proto::Save;

/// An upload nobody finished is thrown away after this long.
const KEEP_UPLOADS: Duration = Duration::from_secs(7 * 24 * 3600);

/// Where the side with the files keeps its version history, and saves that are still arriving.
#[derive(Clone, Debug)]
pub struct State {
    root: PathBuf,
}

/// One save, or one change to version history, at a time: among this process's requests, and among
/// the helpers of several connections.
pub struct Lock {
    _file: fs::File,
    _threads: MutexGuard<'static, ()>,
}

static THREADS: Mutex<()> = Mutex::new(());

impl State {
    /// Makes its folder, readable only by this account, and clears out old uploads.
    pub fn open(root: PathBuf) -> std::io::Result<State> {
        let uploads = root.join("uploads");
        fs::create_dir_all(&uploads)?;
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&root, fs::Permissions::from_mode(0o700))?;
        }
        for old in fs::read_dir(&uploads)?.flatten() {
            let age = old.metadata().and_then(|m| m.modified()).ok();
            if age
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|a| a > KEEP_UPLOADS)
            {
                let _ = fs::remove_file(old.path());
            }
        }
        Ok(State { root })
    }

    pub fn history(&self) -> PathBuf {
        self.root.join("history")
    }

    pub fn lock(&self) -> Result<Lock, String> {
        let threads = THREADS.lock().unwrap_or_else(|e| e.into_inner());
        // Without it, two connections could both find the file as they expect, and both save.
        let file = fs::File::create(self.root.join("lock"))
            .and_then(|f| f.lock().map(|()| f))
            .map_err(|e| format!("Couldn't lock {} to save safely: {e}", self.root.display()))?;
        Ok(Lock {
            _file: file,
            _threads: threads,
        })
    }
}

/// Why a save didn't happen. The file is as it was.
#[derive(Debug, PartialEq)]
pub enum Failure {
    /// The file isn't what the app last saw. Its digest now, or `None` when it's gone.
    Conflict(Option<String>),
    /// There's already a file where a new one was to go.
    Exists,
    Other(String),
}

impl From<String> for Failure {
    fn from(e: String) -> Self {
        Failure::Other(e)
    }
}

fn is_digest(s: &str) -> bool {
    s.len() == 64
        && s.bytes()
            .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The bytes of a big save as they arrive. They're named by their digest, so two connections
/// sending the same save write the same bytes to the same places.
pub struct Upload {
    path: PathBuf,
    file: fs::File,
    have: u64,
    size: u64,
}

impl Upload {
    pub fn open(state: &State, sha256: &str, size: u64) -> Result<Upload, String> {
        if !is_digest(sha256) {
            return Err("That isn't a digest.".into());
        }
        let path = state.root.join("uploads").join(format!("{sha256}-{size}"));
        let open = || -> std::io::Result<(fs::File, u64)> {
            let mut options = fs::OpenOptions::new();
            options.create(true).truncate(false).read(true).write(true);
            #[cfg(unix)]
            {
                use std::os::unix::fs::OpenOptionsExt;
                options.mode(0o600);
            }
            let mut file = options.open(&path)?;
            let have = file.metadata()?.len();
            if have > size {
                file.set_len(0)?;
                return Ok((file, 0));
            }
            file.seek(SeekFrom::Start(have))?;
            Ok((file, have))
        };
        let (file, have) = open().map_err(|e| upload_error(&e))?;
        Ok(Upload {
            path,
            file,
            have,
            size,
        })
    }

    pub fn have(&self) -> u64 {
        self.have
    }

    pub fn add(&mut self, piece: &[u8]) -> Result<(), String> {
        if self.have + piece.len() as u64 > self.size {
            return Err("The save is longer than it said.".into());
        }
        self.file.write_all(piece).map_err(|e| upload_error(&e))?;
        self.have += piece.len() as u64;
        Ok(())
    }
}

fn upload_error(e: &std::io::Error) -> String {
    format!("Couldn't save: {}.", files::save_error(e))
}

/// A save's bytes, all of them here.
pub enum Bytes {
    Memory(Vec<u8>),
    Upload(Upload),
}

impl Bytes {
    /// Copies them to `to`, and returns the digest of what was copied. Someone else sending the
    /// same save can still be writing to an upload, so only these bytes are known to be right.
    fn copy_to(&mut self, to: &mut fs::File) -> std::io::Result<String> {
        match self {
            Bytes::Memory(b) => {
                to.write_all(b)?;
                Ok(history::sha256_hex(b))
            }
            Bytes::Upload(u) => {
                u.file.seek(SeekFrom::Start(0))?;
                let mut hasher = Sha256::new();
                let mut buf = vec![0u8; 256 << 10];
                loop {
                    let n = u.file.read(&mut buf)?;
                    if n == 0 {
                        break;
                    }
                    hasher.update(&buf[..n]);
                    to.write_all(&buf[..n])?;
                }
                Ok(history::format_sha256(hasher.finalize()))
            }
        }
    }
}

/// The file's digest now, or `None` when there is none.
fn digest_now(path: &Path) -> Result<Option<String>, String> {
    match history::sha256_file(path) {
        Ok(d) => Ok(Some(d)),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(format!(
            "Couldn't check “{}” before saving: {e}",
            display_name(&path.to_string_lossy())
        )),
    }
}

/// Steps 2 to 6. `path` is where the request's own path leads.
pub fn commit(state: &State, path: &Path, mut bytes: Bytes, save: &Save) -> Result<(), Failure> {
    let name = display_name(&path.to_string_lossy());
    let root = state.history();
    let _one = state.lock()?;
    let stamp = files::stamp_text(path);
    let now = digest_now(path)?;
    if save.strict && save.create && now.is_some() {
        return Err(Failure::Exists);
    }
    if now.as_deref() != Some(&save.sha256) {
        if save.create && now.is_some() {
            return Err(Failure::Exists);
        }
        if let Some(expected) = save.expected.as_deref().filter(|_| !save.create) {
            if now.as_deref() != Some(expected) {
                return Err(Failure::Conflict(now));
            }
        }
        if now.is_some() {
            if save.keep_current {
                history::keep_current(&root, path).map_err(|e| {
                    format!(
                        "Couldn't keep the other version of “{name}”, so it wasn't replaced: {e}."
                    )
                })?;
            } else if save.history {
                history::remember_original(&root, path);
            }
        }
        let mut changed = false;
        let mut damaged = false;
        let written = files::atomic_write_with(
            path,
            save.create,
            |tmp| {
                damaged = bytes.copy_to(tmp)? != save.sha256;
                if damaged {
                    return Err(std::io::Error::other("damaged"));
                }
                Ok(())
            },
            || {
                // Another program can save it while these bytes go to the disk.
                changed = files::stamp_text(path) != stamp;
                if changed {
                    return Err(std::io::Error::other("changed"));
                }
                Ok(())
            },
        );
        if let Err(e) = written {
            if save.create && e.kind() == std::io::ErrorKind::AlreadyExists {
                return Err(Failure::Exists);
            }
            if damaged {
                if let Bytes::Upload(u) = &bytes {
                    let _ = fs::remove_file(&u.path);
                }
                return Err(Failure::Other(format!(
                    "“{name}” was damaged on the way, so it wasn't saved. Try again."
                )));
            }
            if changed {
                return Err(Failure::Conflict(digest_now(path)?));
            }
            return Err(Failure::Other(format!(
                "Couldn't save “{name}”: {}.",
                files::save_error(&e)
            )));
        }
    }
    if let Some(who) = &save.hold {
        // Without it, only putting back edits made after this on a later version is at risk.
        let _ = history::hold(&root, who, path, &save.sha256);
    }
    if save.history {
        // The save itself is done: a full disk here only costs this version's entry.
        let _ = history::record_with_hash_opt(
            &root,
            path,
            None,
            save.size,
            save.sha256.clone(),
            save.label.clone(),
            history::stamp(path),
        );
    }
    if let Bytes::Upload(u) = &bytes {
        let _ = fs::remove_file(&u.path);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct Fixture {
        dir: tempfile::TempDir,
        state: State,
        file: PathBuf,
    }

    fn fixture(content: &[u8]) -> Fixture {
        let dir = tempfile::tempdir().unwrap();
        let state = State::open(dir.path().join("state")).unwrap();
        let file = dir.path().join("a.md");
        fs::write(&file, content).unwrap();
        Fixture { dir, state, file }
    }

    fn save(new: &[u8], expected: Option<&[u8]>) -> Save {
        Save {
            sha256: history::sha256_hex(new),
            size: new.len() as u64,
            expected: expected.map(history::sha256_hex),
            history: true,
            ..Save::default()
        }
    }

    fn put(f: &Fixture, new: &[u8], s: &Save) -> Result<(), Failure> {
        commit(&f.state, &f.file, Bytes::Memory(new.to_vec()), s)
    }

    fn versions(f: &Fixture) -> Vec<(String, Vec<u8>)> {
        let path = f.file.to_string_lossy();
        history::list(&f.state.history(), &path)
            .into_iter()
            .map(|v| {
                let bytes = history::read(&f.state.history(), &path, &v.id).unwrap();
                (v.source, bytes)
            })
            .collect()
    }

    #[test]
    fn a_save_sent_again_after_a_lost_answer_counts_as_saved() {
        let f = fixture(b"one");
        let s = save(b"two", Some(b"one"));
        put(&f, b"two", &s).unwrap();
        // The answer never arrived, so the app still expects "one".
        put(&f, b"two", &s).unwrap();
        assert_eq!(fs::read(&f.file).unwrap(), b"two");
        assert_eq!(versions(&f).len(), 2, "no second entry for the same save");
        let s = Save {
            create: true,
            ..save(b"two", None)
        };
        put(&f, b"two", &s).unwrap();
    }

    #[test]
    fn a_file_changed_or_deleted_elsewhere_is_a_conflict_and_stays() {
        let f = fixture(b"theirs");
        let s = save(b"mine", Some(b"base"));
        assert_eq!(
            put(&f, b"mine", &s),
            Err(Failure::Conflict(Some(history::sha256_hex(b"theirs"))))
        );
        assert_eq!(fs::read(&f.file).unwrap(), b"theirs");
        fs::remove_file(&f.file).unwrap();
        assert_eq!(put(&f, b"mine", &s), Err(Failure::Conflict(None)));
        assert!(!f.file.exists());
    }

    #[test]
    fn replacing_keeps_the_other_version_even_with_history_off() {
        let f = fixture(b"theirs");
        let s = Save {
            keep_current: true,
            history: false,
            ..save(b"mine", Some(b"theirs"))
        };
        put(&f, b"mine", &s).unwrap();
        assert_eq!(fs::read(&f.file).unwrap(), b"mine");
        assert_eq!(versions(&f), [("outside".into(), b"theirs".to_vec())]);
    }

    #[test]
    fn a_new_file_never_replaces_one() {
        let f = fixture(b"theirs");
        let s = Save {
            create: true,
            ..save(b"mine", None)
        };
        assert_eq!(put(&f, b"mine", &s), Err(Failure::Exists));
        assert_eq!(fs::read(&f.file).unwrap(), b"theirs");
    }

    #[test]
    fn an_upload_goes_on_where_it_stopped_and_is_checked() {
        let f = fixture(b"one");
        let new = vec![7u8; 300_000];
        let s = save(&new, Some(b"one"));
        let mut u = Upload::open(&f.state, &s.sha256, s.size).unwrap();
        u.add(&new[..100_000]).unwrap();
        drop(u);
        assert_eq!(fs::read(&f.file).unwrap(), b"one");
        let mut u = Upload::open(&f.state, &s.sha256, s.size).unwrap();
        assert_eq!(u.have(), 100_000);
        assert!(u.add(&vec![0; 300_000]).is_err());
        u.add(&new[100_000..]).unwrap();
        commit(&f.state, &f.file, Bytes::Upload(u), &s).unwrap();
        assert_eq!(fs::read(&f.file).unwrap(), new);
        let uploads = f.dir.path().join("state/uploads");
        assert_eq!(fs::read_dir(&uploads).unwrap().count(), 0);

        // Damaged: nothing changes, and the next try starts over.
        let bad = save(b"right", None);
        let mut u = Upload::open(&f.state, &bad.sha256, 5).unwrap();
        u.add(b"wrong").unwrap();
        assert!(matches!(
            commit(&f.state, &f.file, Bytes::Upload(u), &bad),
            Err(Failure::Other(_))
        ));
        assert_eq!(fs::read(&f.file).unwrap(), new);
        assert_eq!(Upload::open(&f.state, &bad.sha256, 5).unwrap().have(), 0);
        assert!(Upload::open(&f.state, "../../etc/passwd", 5).is_err());
    }

    #[test]
    fn without_the_lock_nothing_is_saved() {
        let f = fixture(b"one");
        fs::create_dir(f.dir.path().join("state/lock")).unwrap();
        assert!(matches!(
            put(&f, b"two", &save(b"two", Some(b"one"))),
            Err(Failure::Other(_))
        ));
        assert_eq!(fs::read(&f.file).unwrap(), b"one");
    }

    #[test]
    fn unsaved_edits_can_go_back_on_a_version_the_file_no_longer_has() {
        let f = fixture(b"base");
        let root = f.state.history();
        let base = history::sha256_hex(b"base");
        assert!(history::hold(&root, "laptop1", &f.file, &base).unwrap());
        fs::write(&f.file, b"changed elsewhere").unwrap();
        assert_eq!(
            history::by_hash(&root, &f.file, &base).unwrap().as_deref(),
            Some(&b"base"[..])
        );
        // Someone else can hold it from there, though the file has moved on.
        assert!(history::hold(&root, "laptop3", &f.file, &base).unwrap());
        history::release(&root, "laptop3", &f.file, &base);
        // Another file's path doesn't reach it.
        let other = f.dir.path().join("other.md");
        assert_eq!(history::by_hash(&root, &other, &base).unwrap(), None);
        assert!(!history::hold(&root, "laptop2", &f.file, &base.replace('a', "b")).unwrap());
        history::release(&root, "laptop1", &f.file, &base);
        assert_eq!(history::by_hash(&root, &f.file, &base).unwrap(), None);
        assert!(history::hold(&root, "../x", &f.file, &base).is_err());
    }
}
