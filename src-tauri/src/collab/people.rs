//! People this person has shared with, so either can invite the other later without a code
//! (docs/internals/collaboration-todo.md, "Shared with me, and inviting by name").
//!
//! Each app has a key for this, `people.key`, apart from the ones it shares documents with, and
//! gives its id only to people it let in or was let in by, and only when both have invitations on.
//! Once a guest is in, the two apps can swap ids over the connection whose two words the people
//! compared (`words.rs`), on a stream of its own beside the relay's:
//!
//! ```text
//! one side    { on: true }              nothing about who it is
//! the other   { people, name, sig }     only if it has invitations on too
//! one side    { people, name, sig }
//! ```
//!
//! Each keeps the other in `people.json`. Nothing turns invitations on yet, so for now no key is
//! made and nothing is sent.

use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iroh::endpoint::{Connection, RecvStream, SendStream};
use iroh::{EndpointId, SecretKey, Signature};
use serde::{Deserialize, Serialize};

use super::p2p::{clean_name, read_frame, write_frame, Met, Side};
use super::store::{create_private, create_root, publish};

/// An introduction is at most this long.
const MAX_FRAME: usize = 1024;
/// How long one swap may take, from its first word. The connection's document goes on either way.
const SWAP: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });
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

/// What a swap starts with, which says nothing about who is asking.
#[derive(Serialize, Deserialize)]
struct Asking {
    on: bool,
}

/// What each side sends the other, once both have invitations on.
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
                self.write("people.key", &key.to_bytes())?;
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
        self.write("people.json", &text)
    }

    fn on(&self) -> Result<bool, String> {
        let _files = self.files.lock().unwrap();
        Ok(self.book()?.on)
    }

    /// Replaces a file whole, for its owner only, so that a power cut leaves the old one or the new
    /// one, and the folder it's in. Holds `files`.
    fn write(&self, name: &str, bytes: &[u8]) -> Result<(), String> {
        let (path, new) = (self.dir.join(name), self.dir.join(format!("{name}.new")));
        let write = || {
            create_root(&self.dir)?;
            // One left by a crash.
            let _ = std::fs::remove_file(&new);
            // Closed before it's renamed.
            let mut file = create_private(&new)?;
            file.write_all(bytes)?;
            file.sync_all()?;
            drop(file);
            publish(&new, &path)
        };
        write().map_err(|e| format!("Couldn't save {}: {e}", path.display()))
    }
}

/// Runs what reads or writes the files where it may wait for the disk. Failing is only worth a line
/// on the terminal: the document goes on.
async fn on_disk<T: Send + 'static>(
    f: impl FnOnce() -> Result<T, String> + Send + 'static,
) -> Option<T> {
    match tokio::task::spawn_blocking(f).await.ok()? {
        Ok(v) => Some(v),
        Err(e) => {
            eprintln!("writan: {e}");
            None
        }
    }
}

async fn say<T: Serialize>(send: &mut SendStream, it: &T) -> Option<()> {
    let text = serde_json::to_string(it).ok()?;
    write_frame(send, text.as_bytes()).await.ok()
}

async fn hear<T: for<'de> Deserialize<'de>>(recv: &mut RecvStream) -> Option<T> {
    let text = read_frame(recv, MAX_FRAME).await.ok()??;
    serde_json::from_str(&text).ok()
}

/// One swap, started here or by the other side. `None` when either has invitations off or it
/// didn't work.
async fn swap(
    people: &Arc<People>,
    met: &Arc<Met>,
    (mut send, mut recv): (SendStream, RecvStream),
    started_here: bool,
) -> Option<()> {
    let (store, about) = (people.clone(), met.clone());
    let introduce = on_disk(move || store.introduce(&about));
    let them = if started_here {
        say(&mut send, &Asking { on: true }).await?;
        let them: Introduction = hear(&mut recv).await?;
        say(&mut send, &introduce.await??).await?;
        them
    } else {
        // Nothing goes back before this, not even whether invitations are on.
        hear::<Asking>(&mut recv).await?.on.then_some(())?;
        say(&mut send, &introduce.await??).await?;
        hear(&mut recv).await?
    };
    let _ = send.finish();
    let (store, about) = (people.clone(), met.clone());
    on_disk(move || store.remember(&about, &them)).await
}

/// Swaps ids with the other side of `conn`: the guest asks once it's in, and either may ask later,
/// for when someone turns invitations on. Ends with the connection, and never ends it.
pub async fn meet(people: Arc<People>, conn: Connection, met: Met) {
    let met = Arc::new(met);
    let ask = async {
        let store = people.clone();
        if met.side == Side::Guest && on_disk(move || store.on()).await == Some(true) {
            let swapping = async { swap(&people, &met, conn.open_bi().await.ok()?, true).await };
            let _ = tokio::time::timeout(SWAP, swapping).await;
        }
    };
    let answer = async {
        while let Ok(streams) = conn.accept_bi().await {
            let _ = tokio::time::timeout(SWAP, swap(&people, &met, streams, false)).await;
        }
    };
    tokio::join!(ask, answer);
}

#[cfg(test)]
pub(crate) mod tests {
    use iroh::endpoint::presets;
    use iroh::Endpoint;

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
        let text = serde_json::to_vec(book).unwrap();
        people.write("people.json", &text).unwrap();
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
        let mode = |p: &std::path::Path| std::fs::metadata(p).unwrap().permissions().mode() & 0o777;
        assert_eq!(mode(&sam.dir), 0o700);
        assert_eq!(mode(&sam.dir.join("people.json")), 0o600);
        assert_eq!(mode(&sam.dir.join("people.key")), 0o600);
        // The key stays the same.
        assert_eq!(id(&sam), id(&People::new(sam.dir.clone())));
    }

    /// A new name in a folder lasts through a power cut only once the folder is synced, and so
    /// does the folder in the one above it.
    #[cfg(unix)]
    #[test]
    fn people_files_last_through_a_power_cut() {
        use crate::collab::store::tests::SYNCED;
        let above = tempfile::tempdir().unwrap();
        let sam = People::new(above.path().join("collab"));
        SYNCED.take();
        sam.write("people.json", b"{}").unwrap();
        let synced = SYNCED.take();
        assert!(synced.contains(&above.path().to_owned()), "{synced:?}");
        assert_eq!(synced.last(), Some(&sam.dir));
        sam.write("people.json", b"{ }").unwrap();
        assert_eq!(SYNCED.take().last(), Some(&sam.dir));
        let left = std::fs::read_dir(&sam.dir).unwrap().count();
        assert_eq!(left, 1, "the temporary file is still there");
    }

    /// A connection with `people` on one side, and the other side in the test's hands.
    async fn facing(people: &Arc<People>, side: Side) -> (Connection, [Endpoint; 2]) {
        let bind = || async {
            let endpoint = Endpoint::builder(presets::Minimal).alpns(vec![b"test".to_vec()]);
            endpoint.bind().await.unwrap()
        };
        let (here, there) = (bind().await, bind().await);
        let dial = there.connect(here.addr(), b"test");
        let (theirs, mine) =
            tokio::join!(dial, async { here.accept().await.unwrap().await.unwrap() });
        let met = Met {
            guest: if side == Side::Guest {
                here.id()
            } else {
                there.id()
            },
            host: if side == Side::Guest {
                there.id()
            } else {
                here.id()
            },
            session: "doc".into(),
            side,
            name: (side == Side::Host).then(|| "Lee".into()),
        };
        tokio::spawn(meet(people.clone(), mine, met));
        (theirs.unwrap(), [here, there])
    }

    /// The next frame, or `None` when the other side is done with the stream.
    async fn next(recv: &mut RecvStream) -> Option<String> {
        let read = read_frame(recv, MAX_FRAME);
        let read = tokio::time::timeout(Duration::from_secs(5), read).await;
        read.expect("still waiting").ok().flatten()
    }

    /// Someone with invitations on says only that, until the other side has said the same. Someone
    /// with them off says nothing at all.
    #[test]
    fn people_say_who_they_are_only_when_both_want_to() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let (_lee, lee) = person("Lee", true);
            let (conn, _keep) = facing(&lee, Side::Guest).await;
            let (_send, mut recv) = conn.accept_bi().await.unwrap();
            assert_eq!(next(&mut recv).await.as_deref(), Some(r#"{"on":true}"#));
            assert_eq!(next(&mut recv).await, None);

            for (on, asked) in [
                (true, r#"{"on":false}"#),
                (true, "{}"),
                (false, r#"{"on":true}"#),
            ] {
                let (_sam, sam) = person("Sam", on);
                let (conn, _keep) = facing(&sam, Side::Host).await;
                let (mut send, mut recv) = conn.open_bi().await.unwrap();
                write_frame(&mut send, asked.as_bytes()).await.unwrap();
                assert_eq!(next(&mut recv).await, None, "{on} {asked}");
            }
        });
    }

    /// Someone who starts and says nothing more is given up on, and the connection and the next
    /// swap go on.
    #[test]
    fn people_who_stall_are_given_up_on() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            let (_sam, sam) = person("Sam", true);
            let (_lee, lee) = person("Lee", true);
            let (conn, _keep) = facing(&sam, Side::Host).await;
            let (mut stalled, mut recv) = conn.open_bi().await.unwrap();
            write_frame(&mut stalled, br#"{"on":true}"#).await.unwrap();
            assert!(next(&mut recv).await.unwrap().contains("sig"));
            // Sam stops listening to it, and the stream alone.
            let stopped = tokio::time::timeout(SWAP * 3, stalled.stopped()).await;
            assert!(stopped.is_ok(), "still waiting");
            assert!(conn.close_reason().is_none());
            let met = Met {
                guest: _keep[1].id(),
                host: _keep[0].id(),
                session: "doc".into(),
                side: Side::Guest,
                name: None,
            };
            let meeting = tokio::spawn(meet(lee.clone(), conn, met));
            for _ in 0..100 {
                if !known(&sam).is_empty() && !known(&lee).is_empty() {
                    break;
                }
                tokio::time::sleep(Duration::from_millis(20)).await;
            }
            assert_eq!(known(&sam), [(id(&lee), "Lee".to_owned())]);
            assert_eq!(known(&lee), [(id(&sam), "Sam".to_owned())]);
            meeting.abort();
        });
    }
}
