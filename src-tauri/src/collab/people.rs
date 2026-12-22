//! People this person has shared with, so either can invite the other later without a code
//! (docs/internals/collaboration-todo.md, "Shared with me, and inviting by name").
//!
//! Each app has a key for this, `people.key`, apart from the ones it shares documents with, and
//! gives its id only to people it let in or was let in by. Once a guest is in, both apps send their
//! ids over the connection whose two words the people compared (`words.rs`), and each keeps the
//! other's in `people.json`. That happens only while invitations are on in both. Nothing turns them on
//! yet, so for now no key is made and nothing is sent.

use std::io::{ErrorKind, Write};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

use iroh::endpoint::Connection;
use iroh::{EndpointId, SecretKey, Signature};
use serde::{Deserialize, Serialize};

use super::p2p::{clean_name, read_frame, write_frame};

/// An introduction is at most this long.
const MAX_FRAME: usize = 1024;
/// The version of `people.json`. Another one is left alone.
const VERSION: u32 = 1;

/// Someone who can be invited, and who can invite.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Person {
    pub id: EndpointId,
    /// What they were called when they met.
    pub name: String,
    /// What they call themselves since, until this person accepts it, so nobody quietly becomes
    /// someone else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub new_name: Option<String>,
    /// When they met and when they were last in a document together, in seconds since 1970.
    pub met: u64,
    pub last: u64,
    #[serde(default)]
    pub blocked: bool,
}

/// `people.json`.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Book {
    v: u32,
    /// Whether this person can be invited.
    on: bool,
    /// What others are told this person is called.
    name: String,
    people: Vec<Person>,
}

impl Default for Book {
    fn default() -> Self {
        Self {
            v: VERSION,
            on: false,
            name: String::new(),
            people: Vec::new(),
        }
    }
}

/// Which side of a connection someone is.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Side {
    Host,
    Guest,
}

/// A connection a guest was let in on: both endpoints it's between, and the session.
#[derive(Clone, Debug)]
pub struct Met {
    pub guest: EndpointId,
    pub host: EndpointId,
    pub session: String,
    /// This app's side.
    pub side: Side,
    /// Who the host let in. A guest hears the host's name with their id.
    pub name: Option<String>,
}

impl Met {
    /// What `side` signs with its people key: that `id` is its own, on this connection. The side is
    /// in it, so one's own introduction sent back isn't the other's.
    fn statement(&self, side: Side, id: &EndpointId) -> Vec<u8> {
        let mut out = b"writan/people/1\0".to_vec();
        out.push(match side {
            Side::Host => 1,
            Side::Guest => 2,
        });
        for part in [&self.guest, &self.host, id] {
            out.extend_from_slice(part.as_bytes());
        }
        out.extend_from_slice(self.session.as_bytes());
        out
    }

    fn other(&self) -> Side {
        match self.side {
            Side::Host => Side::Guest,
            Side::Guest => Side::Host,
        }
    }
}

/// What each side sends the other.
#[derive(Serialize, Deserialize)]
struct Introduction {
    people: EndpointId,
    name: String,
    sig: Signature,
}

/// The files, in a folder of their own.
pub struct People {
    dir: PathBuf,
    /// Held from reading a file to writing it.
    files: Mutex<()>,
}

impl People {
    pub fn new(dir: PathBuf) -> Self {
        Self {
            dir,
            files: Mutex::new(()),
        }
    }

    fn book(&self) -> Result<Book, String> {
        let path = self.dir.join("people.json");
        let text = match std::fs::read(&path) {
            Ok(text) => text,
            Err(e) if e.kind() == ErrorKind::NotFound => return Ok(Book::default()),
            Err(e) => return Err(format!("Couldn't read {}: {e}", path.display())),
        };
        // One that can't be read isn't started over: it may say who is blocked.
        let book: Book = serde_json::from_slice(&text)
            .map_err(|e| format!("Couldn't read {}: {e}", path.display()))?;
        if book.v == VERSION {
            Ok(book)
        } else {
            Err(format!("{} is from another version.", path.display()))
        }
    }

    /// This person's key, made the first time.
    fn key(&self) -> Result<SecretKey, String> {
        let path = self.dir.join("people.key");
        match std::fs::read(&path) {
            Ok(bytes) => <[u8; 32]>::try_from(bytes)
                .map(|bytes| SecretKey::from_bytes(&bytes))
                .map_err(|_| format!("{} isn't a key.", path.display())),
            Err(e) if e.kind() == ErrorKind::NotFound => {
                let key = SecretKey::generate();
                write_whole(&path, &key.to_bytes())?;
                Ok(key)
            }
            Err(e) => Err(format!("Couldn't read {}: {e}", path.display())),
        }
    }

    /// What to tell the other side of `met`. `None` while invitations are off.
    fn introduce(&self, met: &Met) -> Result<Option<Introduction>, String> {
        let _files = self.files.lock().unwrap();
        let book = self.book()?;
        if !book.on {
            return Ok(None);
        }
        let key = self.key()?;
        let people = key.public();
        Ok(Some(Introduction {
            people,
            name: clean_name(&book.name),
            sig: key.sign(&met.statement(met.side, &people)),
        }))
    }

    /// Keeps who the other side of `met` said they are, if they proved it and aren't blocked, and
    /// invitations are still on.
    fn remember(&self, met: &Met, them: &Introduction) -> Result<(), String> {
        them.people
            .verify(&met.statement(met.other(), &them.people), &them.sig)
            .map_err(|_| "That isn't their id.".to_owned())?;
        let name = clean_name(met.name.as_deref().unwrap_or(&them.name));
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        let _files = self.files.lock().unwrap();
        let mut book = self.book()?;
        // Their id is this person's own when both apps share one copied data folder.
        if !book.on || self.key()?.public() == them.people {
            return Ok(());
        }
        match book.people.iter_mut().find(|p| p.id == them.people) {
            Some(p) if p.blocked => return Ok(()),
            Some(p) => {
                p.last = now;
                p.new_name = (p.name != name).then_some(name);
            }
            None => book.people.push(Person {
                id: them.people,
                name,
                new_name: None,
                met: now,
                last: now,
                blocked: false,
            }),
        }
        let text = serde_json::to_vec_pretty(&book).map_err(|e| e.to_string())?;
        write_whole(&self.dir.join("people.json"), &text)
    }
}

/// Writes a file whole, readable only by its owner, as a new temporary file is.
fn write_whole(path: &Path, bytes: &[u8]) -> Result<(), String> {
    let failed = |e: std::io::Error| format!("Couldn't save {}: {e}", path.display());
    let dir = path.parent().ok_or("Couldn't find Writan's data folder.")?;
    let mut folder = std::fs::DirBuilder::new();
    folder.recursive(true);
    #[cfg(unix)]
    std::os::unix::fs::DirBuilderExt::mode(&mut folder, 0o700);
    folder.create(dir).map_err(failed)?;
    let mut tmp = tempfile::NamedTempFile::new_in(dir).map_err(failed)?;
    tmp.write_all(bytes).map_err(failed)?;
    tmp.as_file().sync_all().map_err(failed)?;
    tmp.persist(path).map_err(|e| failed(e.error))?;
    Ok(())
}

/// Tells the other side of `conn` who this is and keeps who they are, once both have said so. Each
/// goes on a stream of its own, beside the relay's. Someone whose Writan has invitations off, or
/// doesn't have them, sends nothing, and this ends with the connection.
pub async fn meet(people: Arc<People>, conn: Connection, met: Met) {
    let met = Arc::new(met);
    let (store, about) = (people.clone(), met.clone());
    let mine = tokio::task::spawn_blocking(move || store.introduce(&about)).await;
    let mine = match mine {
        Ok(Ok(Some(mine))) => serde_json::to_string(&mine).unwrap_or_default(),
        Ok(Err(e)) => return eprintln!("writan: {e}"),
        _ => return,
    };
    let say = async {
        let mut send = conn.open_uni().await.ok()?;
        write_frame(&mut send, mine.as_bytes()).await.ok()?;
        send.finish().ok()
    };
    let hear = async {
        let mut recv = conn.accept_uni().await.ok()?;
        let text = read_frame(&mut recv, MAX_FRAME).await.ok()??;
        serde_json::from_str::<Introduction>(&text).ok()
    };
    let (Some(()), Some(them)) = tokio::join!(say, hear) else {
        return;
    };
    let kept = tokio::task::spawn_blocking(move || people.remember(&met, &them)).await;
    if let Ok(Err(e)) = kept {
        eprintln!("writan: couldn't remember someone: {e}");
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;

    /// Someone's files, with invitations on or not. The folder goes when it's dropped.
    pub(crate) fn person(name: &str, on: bool) -> (tempfile::TempDir, Arc<People>) {
        let dir = tempfile::tempdir().unwrap();
        let people = People::new(dir.path().join("collab"));
        if on {
            let book = Book {
                on,
                name: name.into(),
                ..Book::default()
            };
            save(&people, &book);
        }
        (dir, Arc::new(people))
    }

    fn save(people: &People, book: &Book) {
        write_whole(
            &people.dir.join("people.json"),
            &serde_json::to_vec(book).unwrap(),
        )
        .unwrap();
    }

    /// Who `people` knows: their id and name.
    pub(crate) fn known(people: &People) -> Vec<(EndpointId, String)> {
        let book = people.book().unwrap();
        book.people.into_iter().map(|p| (p.id, p.name)).collect()
    }

    pub(crate) fn id(people: &People) -> EndpointId {
        people.key().unwrap().public()
    }

    fn endpoint(n: u8) -> EndpointId {
        SecretKey::from_bytes(&[n; 32]).public()
    }

    /// The two ends of one connection: the host's view and the guest's.
    fn both(name: &str) -> (Met, Met) {
        let host = Met {
            guest: endpoint(1),
            host: endpoint(2),
            session: "doc".into(),
            side: Side::Host,
            name: Some(name.into()),
        };
        let guest = Met {
            side: Side::Guest,
            name: None,
            ..host.clone()
        };
        (host, guest)
    }

    #[test]
    fn people_nothing_is_kept_or_made_while_invitations_are_off() {
        let (dir, sam) = person("Sam", false);
        let (_lee, lee) = person("Lee", true);
        let (at_host, at_guest) = both("Lee");
        assert!(sam.introduce(&at_host).unwrap().is_none());
        let them = lee.introduce(&at_guest).unwrap().unwrap();
        sam.remember(&at_host, &them).unwrap();
        assert!(known(&sam).is_empty());
        assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), 0);
    }

    #[test]
    fn people_are_kept_under_the_name_they_were_let_in_with() {
        let (_sam, sam) = person("Sam", true);
        let (_lee, lee) = person("Lee's other name", true);
        let (at_host, at_guest) = both("Lee");
        let them = lee.introduce(&at_guest).unwrap().unwrap();
        let me = sam.introduce(&at_host).unwrap().unwrap();
        sam.remember(&at_host, &them).unwrap();
        lee.remember(&at_guest, &me).unwrap();
        assert_eq!(known(&sam), [(id(&lee), "Lee".to_owned())]);
        assert_eq!(known(&lee), [(id(&sam), "Sam".to_owned())]);
        // Another name later waits to be accepted, and the old one takes it back.
        for (name, new) in [("Leah", Some("Leah".to_owned())), ("Lee", None)] {
            let (at_host, _) = both(name);
            sam.remember(&at_host, &them).unwrap();
            let book = sam.book().unwrap();
            assert_eq!(book.people.len(), 1);
            assert_eq!(book.people[0].name, "Lee");
            assert_eq!(book.people[0].new_name, new);
        }
    }

    /// An introduction holds only for its own connection, session and side, and only for an id
    /// whose key the sender has.
    #[test]
    fn people_cant_be_passed_off_as_someone_else() {
        let (_sam, sam) = person("Sam", true);
        let (_lee, lee) = person("Lee", true);
        let (_eve, eve) = person("Eve", true);
        let (at_host, at_guest) = both("Lee");
        let others = [
            Met {
                guest: endpoint(3),
                ..at_guest.clone()
            },
            Met {
                host: endpoint(3),
                ..at_guest.clone()
            },
            Met {
                session: "other".into(),
                ..at_guest.clone()
            },
        ];
        for other in others {
            let them = lee.introduce(&other).unwrap().unwrap();
            assert!(sam.remember(&at_host, &them).is_err());
        }
        // Lee's id with Eve's signature.
        let them = Introduction {
            people: id(&lee),
            ..eve.introduce(&at_guest).unwrap().unwrap()
        };
        assert!(sam.remember(&at_host, &them).is_err());
        // Sam's own, sent back, and Sam's own key on the other side.
        let back = sam.introduce(&at_host).unwrap().unwrap();
        assert!(sam.remember(&at_host, &back).is_err());
        let myself = sam.introduce(&at_guest).unwrap().unwrap();
        sam.remember(&at_host, &myself).unwrap();
        assert!(known(&sam).is_empty());
    }

    #[test]
    fn people_who_are_blocked_stay_as_they_are() {
        let (_sam, sam) = person("Sam", true);
        let (_lee, lee) = person("Lee", true);
        let (at_host, at_guest) = both("Lee");
        let them = lee.introduce(&at_guest).unwrap().unwrap();
        sam.remember(&at_host, &them).unwrap();
        let mut book = sam.book().unwrap();
        book.people[0].blocked = true;
        book.people[0].last = 5;
        save(&sam, &book);
        sam.remember(&at_host, &them).unwrap();
        assert_eq!(sam.book().unwrap().people, book.people);
    }

    /// A file that can't be read isn't replaced: it may say who is blocked, and a new key would be
    /// a new person.
    #[test]
    fn people_files_that_cant_be_read_are_left_alone() {
        let (_lee, lee) = person("Lee", true);
        let (at_host, at_guest) = both("Lee");
        let them = lee.introduce(&at_guest).unwrap().unwrap();
        for (file, text) in [
            ("people.json", "{\"v\":1,"),
            (
                "people.json",
                r#"{"v":2,"on":true,"name":"Sam","people":[]}"#,
            ),
            ("people.key", "short"),
        ] {
            let (_sam, sam) = person("Sam", true);
            let path = sam.dir.join(file);
            std::fs::write(&path, text).unwrap();
            assert!(sam.introduce(&at_host).is_err());
            assert!(sam.remember(&at_host, &them).is_err());
            assert_eq!(std::fs::read_to_string(&path).unwrap(), text);
        }
    }

    #[cfg(unix)]
    #[test]
    fn people_files_are_only_their_owners() {
        use std::os::unix::fs::PermissionsExt;
        let (_sam, sam) = person("Sam", true);
        id(&sam);
        let mode = |p: &Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&sam.dir), 0o700);
        assert_eq!(mode(&sam.dir.join("people.json")), 0o600);
        assert_eq!(mode(&sam.dir.join("people.key")), 0o600);
        // The key stays the same.
        assert_eq!(id(&sam), id(&People::new(sam.dir.clone())));
    }
}
