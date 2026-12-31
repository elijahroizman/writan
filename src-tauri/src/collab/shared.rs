//! Shared with me: the documents others let this person into, so they can come back without a code
//! (docs/internals/collaboration-connections.md, "Shared with me").
//!
//! `shared-with-me.json` keeps the invite each was joined with, without the code's key, and the seat
//! its host gave. The seat is what lets this person back in without the host being asked, so the file
//! is only its owner's to read.

use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::sync::{LazyLock, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use super::background::data_dir;
use super::p2p::{encode_invite, parse_invite};
use super::store::{create_private, create_root, publish, Way};
use super::turns::Place;

const NAME: &str = "shared-with-me.json";
/// The version of the file. Another one is left alone.
const VERSION: u32 = 1;
/// How many documents are kept. The one opened longest ago goes first.
const MAX_DOCUMENTS: usize = 200;
/// A name or title is cut to this many characters. Both are the host's to choose.
const MAX_TEXT: usize = 200;
/// An invite, a session or a seat longer than this isn't one of Writan's.
const MAX_INVITE: usize = 8 << 10;
/// What can be shared.
const KINDS: [&str; 3] = ["docx", "pptx", "xlsx"];

/// One document.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
struct Document {
    invite: String,
    seat: String,
    title: String,
    kind: String,
    /// The host's.
    name: String,
    /// When it was last opened, in seconds since 1970.
    opened: u64,
    /// Where it is while someone else has it for its host (`turns.rs`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    meanwhile: Option<Place>,
}

/// The file.
#[derive(Serialize, Deserialize)]
struct List {
    v: u32,
    documents: Vec<Document>,
}

/// One document as the page lists it: without what lets this person in.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct Listed {
    id: String,
    title: String,
    kind: String,
    name: String,
}

/// What the page dials with: its host and, first, whoever has the document for them.
#[derive(Serialize, Clone, Debug, PartialEq)]
pub struct WayBack {
    invite: String,
    seat: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    meanwhile: Option<Place>,
}

impl Document {
    /// Which document it is: the host's endpoint, which only the host can answer for, and the session.
    /// The session alone isn't enough, since another host could give its document the same one.
    fn id(&self) -> Option<String> {
        let entry = parse_invite(&self.invite).ok()?;
        Some(format!("{}/{}", entry.addr.id, entry.session))
    }
}

fn cut(text: &str) -> String {
    let text = text.trim().chars().filter(|c| !c.is_control());
    text.take(MAX_TEXT).collect()
}

pub struct SharedWithMe {
    dir: PathBuf,
    /// Held from reading the file to writing it.
    file: Mutex<()>,
}

impl SharedWithMe {
    fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            file: Mutex::new(()),
        }
    }

    fn read(&self) -> Result<List, String> {
        let failed = |e: String| format!("Couldn't read the documents shared with you: {e}");
        let text = match std::fs::read(self.dir.join(NAME)) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => {
                return Ok(List {
                    v: VERSION,
                    documents: Vec::new(),
                })
            }
            Err(e) => return Err(failed(e.to_string())),
        };
        // One that can't be read isn't started over: every document in it would need a new code.
        let list: List = serde_json::from_slice(&text).map_err(|e| failed(e.to_string()))?;
        if list.v == VERSION {
            Ok(list)
        } else {
            Err(failed("a newer Writan wrote the list.".into()))
        }
    }

    /// Replaces the file whole, so that a power cut leaves the old one or the new one.
    fn write(&self, list: &List) -> Result<(), String> {
        let text = serde_json::to_vec_pretty(list).map_err(|e| e.to_string())?;
        let new = self.dir.join(format!("{NAME}.new"));
        let write = || {
            create_root(&self.dir)?;
            // One left by a crash.
            let _ = std::fs::remove_file(&new);
            // Closed before it's renamed.
            let mut file = create_private(&new)?;
            file.write_all(&text)?;
            file.sync_all()?;
            drop(file);
            publish(&new, &self.dir.join(NAME))
        };
        write().map_err(|e| format!("Couldn't save the documents shared with you: {e}"))
    }

    /// The documents, the last opened first.
    fn list(&self) -> Result<Vec<Listed>, String> {
        let _file = self.file.lock().unwrap();
        let mut documents = self.read()?.documents;
        documents.sort_by_key(|d| std::cmp::Reverse(d.opened));
        let listed = |d: Document| {
            Some(Listed {
                id: d.id()?,
                title: d.title,
                kind: d.kind,
                name: d.name,
            })
        };
        Ok(documents.into_iter().filter_map(listed).collect())
    }

    /// Keeps a document this person is in, in place of what was kept for it before. Its id.
    fn keep(&self, mut document: Document) -> Result<String, String> {
        let known = KINDS.contains(&document.kind.as_str());
        if !known || document.seat.is_empty() || document.seat.len() > MAX_INVITE {
            return Err("That isn't a shared document.".into());
        }
        let mut entry = parse_invite(&document.invite)?;
        // It's only for asking to be let in, and the seat is what's needed now.
        entry.key = String::new();
        document.invite = encode_invite(&entry)?;
        if document.invite.len() > MAX_INVITE {
            return Err("That invite is too long.".into());
        }
        document.title = cut(&document.title);
        document.name = cut(&document.name);
        let id = document.id().ok_or("That isn't a shared document.")?;
        let _file = self.file.lock().unwrap();
        let mut list = self.read()?;
        let before = list.documents.iter().find(|d| d.id().as_ref() == Some(&id));
        document.meanwhile = before.and_then(|d| d.meanwhile.clone());
        list.documents.retain(|d| d.id().as_ref() != Some(&id));
        list.documents.push(document);
        list.documents.sort_by_key(|d| std::cmp::Reverse(d.opened));
        list.documents.truncate(MAX_DOCUMENTS);
        self.write(&list)?;
        Ok(id)
    }

    fn forget(&self, id: &str) -> Result<(), String> {
        let _file = self.file.lock().unwrap();
        let mut list = self.read()?;
        let before = list.documents.len();
        list.documents.retain(|d| d.id().as_deref() != Some(id));
        if list.documents.len() == before {
            return Ok(());
        }
        self.write(&list)
    }

    /// Someone else has the document for its host now, or (`None`) the host has it again.
    fn moved(&self, id: &str, at: Option<Place>) -> Result<(), String> {
        if let Some(at) = &at {
            parse_invite(&at.to)?;
            if [&at.to, &at.seat, &at.pass]
                .iter()
                .any(|s| s.len() > MAX_INVITE)
            {
                return Err("That invite is too long.".into());
            }
        }
        let _file = self.file.lock().unwrap();
        let mut list = self.read()?;
        let is = |d: &&mut Document| d.id().as_deref() == Some(id);
        match list.documents.iter_mut().find(is) {
            Some(d) if d.meanwhile != at => d.meanwhile = at,
            _ => return Ok(()),
        }
        self.write(&list)
    }

    fn way_back(&self, id: &str) -> Result<WayBack, String> {
        let _file = self.file.lock().unwrap();
        let mut documents = self.read()?.documents.into_iter();
        let d = documents
            .find(|d| d.id().as_deref() == Some(id))
            .ok_or("That document isn't in the list any more.")?;
        Ok(WayBack {
            invite: d.invite,
            seat: d.seat,
            meanwhile: d.meanwhile,
        })
    }
}

static SHARED: LazyLock<Option<SharedWithMe>> =
    LazyLock::new(|| Some(SharedWithMe::new(data_dir()?.join("collab"))));

/// Runs `f` on the list where it may wait for the disk.
async fn on_disk<T: Send + 'static>(
    f: impl FnOnce(&SharedWithMe) -> Result<T, String> + Send + 'static,
) -> Result<T, String> {
    tauri::async_runtime::spawn_blocking(move || {
        f(SHARED
            .as_ref()
            .ok_or("Couldn't find Writan's data folder.")?)
    })
    .await
    .map_err(|e| e.to_string())?
}

/// The documents others shared with this person, the last opened first.
#[tauri::command]
pub async fn shared_with_me() -> Result<Vec<Listed>, String> {
    on_disk(SharedWithMe::list).await
}

/// Keeps a document this person was just let into, or came back to. `name` is the host's. Returns
/// its id in the list.
#[tauri::command]
pub async fn shared_with_me_keep(
    invite: String,
    seat: String,
    title: String,
    kind: String,
    name: String,
) -> Result<String, String> {
    let opened = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let document = Document {
        invite,
        seat,
        title,
        kind,
        name,
        opened,
        meanwhile: None,
    };
    on_disk(move |s| s.keep(document)).await
}

/// Takes a document off the list. The host isn't told, and the seat goes with it.
#[tauri::command]
pub async fn shared_with_me_forget(id: String) -> Result<(), String> {
    on_disk(move |s| s.forget(&id)).await
}

/// See `SharedWithMe::moved`.
#[tauri::command]
pub async fn shared_with_me_moved(id: String, at: Option<Place>) -> Result<(), String> {
    on_disk(move |s| s.moved(&id, at)).await
}

/// What to come back to a document with (`collab_connect_p2p` with `resume`).
#[tauri::command]
pub async fn shared_with_me_open(id: String) -> Result<WayBack, String> {
    on_disk(move |s| s.way_back(&id)).await
}

/// The way to the owner of a document in the list, for this computer to have it for them.
pub async fn way_to_owner(id: String) -> Result<Way, String> {
    let WayBack { invite, seat, .. } = on_disk(move |s| s.way_back(&id)).await?;
    Ok(Way { invite, seat })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::collab::p2p::{Build, DirectoryEntry};

    fn shared() -> (tempfile::TempDir, SharedWithMe) {
        let dir = tempfile::tempdir().unwrap();
        let shared = SharedWithMe::new(dir.path().join("collab"));
        (dir, shared)
    }

    fn document(host: u8, session: &str, title: &str, opened: u64) -> Document {
        let entry = DirectoryEntry {
            addr: iroh::EndpointAddr::new(iroh::SecretKey::from_bytes(&[host; 32]).public())
                .with_ip_addr(([127, 0, 0, 1], 47812).into()),
            session: session.into(),
            key: "the code's key".into(),
            build: Build::default(),
        };
        Document {
            invite: encode_invite(&entry).unwrap(),
            seat: format!("seat of {title}"),
            title: title.into(),
            kind: "xlsx".into(),
            name: "Sam".into(),
            opened,
            meanwhile: None,
        }
    }

    fn titles(shared: &SharedWithMe) -> Vec<String> {
        let list = shared.list().unwrap();
        list.into_iter().map(|d| d.title).collect()
    }

    #[test]
    fn shared_documents_come_back_with_their_seat() {
        let (_dir, shared) = shared();
        assert!(shared.list().unwrap().is_empty());
        let budget = shared.keep(document(1, "a", "Budget", 5)).unwrap();
        shared.keep(document(1, "b", "Plan", 7)).unwrap();
        // Another host's document that says it has the same session is another document.
        let other = shared.keep(document(2, "a", "Notes", 6)).unwrap();
        assert_eq!(titles(&shared), ["Plan", "Notes", "Budget"]);

        let back = shared.way_back(&budget).unwrap();
        assert_eq!(back.seat, "seat of Budget");
        let entry = parse_invite(&back.invite).unwrap();
        assert_eq!(entry.session, "a");
        assert_eq!(entry.key, "", "the code's key was kept");
        assert_eq!(entry.addr.ip_addrs().count(), 1);

        // Opened again, renamed by its host.
        let again = shared.keep(document(1, "a", "Budget 2027", 8)).unwrap();
        assert_eq!(again, budget);
        assert_eq!(titles(&shared), ["Budget 2027", "Plan", "Notes"]);
        shared.forget(&budget).unwrap();
        shared.forget("nothing").unwrap();
        assert_eq!(titles(&shared), ["Plan", "Notes"]);
        assert!(shared.way_back(&budget).is_err() && shared.way_back(&other).is_ok());
    }

    /// The page works out which document an invite is for by itself (`sharedId` in
    /// src/collab/shared.ts), from the invite's JSON.
    #[test]
    fn shared_documents_have_the_id_the_page_gives_them() {
        use base64::Engine;
        let document = document(1, "a-session", "Budget", 5);
        let payload = document.invite.strip_prefix("writan-p2p://").unwrap();
        let json = base64::engine::general_purpose::URL_SAFE_NO_PAD.decode(payload);
        let invite: serde_json::Value = serde_json::from_slice(&json.unwrap()).unwrap();
        let text = |v: &serde_json::Value| v.as_str().unwrap().to_owned();
        let id = format!(
            "{}/{}",
            text(&invite["addr"]["id"]),
            text(&invite["session"])
        );
        assert_eq!(document.id(), Some(id));
    }

    #[test]
    fn shared_documents_are_only_so_many_and_only_real_ones() {
        let (_dir, shared) = shared();
        for n in 0..MAX_DOCUMENTS as u64 + 3 {
            let d = document(1, &n.to_string(), &n.to_string(), n);
            shared.keep(d).unwrap();
        }
        let titles = titles(&shared);
        assert_eq!(titles.len(), MAX_DOCUMENTS);
        assert_eq!(
            (titles[0].as_str(), titles.last().unwrap().as_str()),
            ("202", "3")
        );

        let long = Document {
            title: format!("  a\n{}", "b".repeat(MAX_TEXT * 2)),
            ..document(3, "long", "", 900)
        };
        shared.keep(long).unwrap();
        let title = &shared.list().unwrap()[0].title;
        assert!(title.starts_with("ab") && title.len() == MAX_TEXT);
        for bad in [
            Document {
                kind: "exe".into(),
                ..document(1, "x", "x", 1)
            },
            Document {
                seat: String::new(),
                ..document(1, "x", "x", 1)
            },
            Document {
                invite: "ws://127.0.0.1/v1/x".into(),
                ..document(1, "x", "x", 1)
            },
        ] {
            assert!(shared.keep(bad).is_err());
        }
    }
}
