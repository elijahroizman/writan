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
//! Each keeps the other in `people.json`. Nothing in the page turns invitations on yet, so for now
//! no key is made and nothing is sent.

use std::collections::HashMap;
use std::io::{ErrorKind, Write};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use iroh::endpoint::{Connection, RecvStream, SendStream};
use iroh::{EndpointId, SecretKey, Signature};
use serde::{Deserialize, Serialize};
use tokio::sync::watch;

use super::p2p::{clean_name, read_frame, write_frame, Met, Side};
use super::store::{create_private, create_root, publish};

/// An introduction is at most this long.
const MAX_FRAME: usize = 1024;
/// How long one swap may take, from its first word. The connection's document goes on either way.
const SWAP: Duration = Duration::from_secs(if cfg!(test) { 1 } else { 10 });
/// How many people are kept. Nobody is dropped to make room: whoever comes next isn't added, and the
/// person is told.
const MAX_PEOPLE: usize = if cfg!(test) { 3 } else { 500 };
/// How many others are remembered with the id they gave (`People::said`), until Writan quits.
const MAX_SAID: usize = 10_000;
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

    /// Who the other side is for as long as the document is shared, by what it can't change itself: the
    /// seat its host gave a guest, and the endpoint and session its guest dialed for a host.
    fn known_as(&self) -> String {
        match self.side {
            Side::Host => format!("guest {}", self.seat),
            Side::Guest => format!("host {} {}", self.host, self.session),
        }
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

impl Introduction {
    /// Whether the other side of `met` holds the key of the id it gave.
    fn proves(&self, met: &Met) -> bool {
        let said = met.statement(met.other(), &self.people);
        self.people.verify(&said, &self.sig).is_ok()
    }
}

/// What the page shows about people.
#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Overview {
    pub on: bool,
    pub people: Vec<Person>,
    /// No room for anyone new until someone is removed.
    pub full: bool,
}

/// What came of a swap.
#[derive(Clone, Debug, PartialEq)]
pub enum Kept {
    Yes,
    /// There's no room for them (`MAX_PEOPLE`), by the name they'd have had.
    Full(String),
    /// Blocked, or invitations were turned off meanwhile.
    No,
}

/// Hears that the files changed, or that someone doesn't fit.
type Changed = dyn Fn(&Kept) + Send + Sync;

/// The files, in a folder of their own.
pub struct People {
    dir: PathBuf,
    /// Held from reading a file to writing it.
    files: Mutex<()>,
    /// The first id each other side proved, by `Met::known_as`. The two can lose and make a
    /// connection any number of times without anyone being asked, so an id for each would let one
    /// person add as many made-up ones as they like.
    said: Mutex<HashMap<String, EndpointId>>,
    /// Changes when invitations are turned on, for the connections there are already.
    turned_on: watch::Sender<()>,
    changed: Box<Changed>,
}

impl People {
    pub fn new(dir: PathBuf) -> Self {
        Self::telling(dir, |_| {})
    }

    /// `new`, with who hears about changes.
    pub fn telling(dir: PathBuf, changed: impl Fn(&Kept) + Send + Sync + 'static) -> Self {
        Self {
            dir,
            files: Mutex::new(()),
            said: Mutex::default(),
            turned_on: watch::channel(()).0,
            changed: Box::new(changed),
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

    /// Holds the other side of `met` to the first id it proved.
    fn hold_to(&self, met: &Met, id: EndpointId) -> Result<(), String> {
        let mut said = self.said.lock().unwrap();
        let known_as = met.known_as();
        match said.get(&known_as) {
            Some(first) if *first == id => Ok(()),
            Some(_) => Err("They said before that they were someone else.".into()),
            None if said.len() >= MAX_SAID => Err("Too many people since Writan started.".into()),
            None => {
                said.insert(known_as, id);
                Ok(())
            }
        }
    }

    /// Keeps who the other side of `met` said they are, if they proved it and aren't blocked, and
    /// invitations are still on.
    fn remember(&self, met: &Met, them: &Introduction) -> Result<Kept, String> {
        if !them.proves(met) {
            return Err("That isn't their id.".to_owned());
        }
        self.hold_to(met, them.people)?;
        let name = clean_name(met.name.as_deref().unwrap_or(&them.name));
        let now = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map_or(0, |d| d.as_secs());
        self.edit(|book, me| {
            // Off, or their id is this person's own, as when both apps have one copied data folder.
            if me.is_none_or(|me| me == them.people) {
                return Kept::No;
            }
            let full = book.people.len() >= MAX_PEOPLE;
            match book.people.iter_mut().find(|p| p.id == them.people) {
                Some(p) if p.blocked => return Kept::No,
                Some(p) => {
                    p.last = now;
                    p.new_name = (p.name != name).then_some(name);
                }
                None if full => return Kept::Full(name),
                None => book.people.push(Person {
                    id: them.people,
                    name,
                    new_name: None,
                    met: now,
                    last: now,
                    blocked: false,
                }),
            }
            Kept::Yes
        })
    }

    /// Changes `people.json`, if `f` changes anything, and says so. `f` gets this person's own id
    /// while invitations are on.
    fn edit(&self, f: impl FnOnce(&mut Book, Option<EndpointId>) -> Kept) -> Result<Kept, String> {
        let files = self.files.lock().unwrap();
        let mut book = self.book()?;
        let before = serde_json::to_vec_pretty(&book).map_err(|e| e.to_string())?;
        let me = match book.on {
            true => Some(self.key()?.public()),
            false => None,
        };
        let kept = f(&mut book, me);
        let text = serde_json::to_vec_pretty(&book).map_err(|e| e.to_string())?;
        if text != before {
            self.write("people.json", &text)?;
        }
        drop(files);
        if text != before || matches!(kept, Kept::Full(_)) {
            (self.changed)(&kept);
        }
        Ok(kept)
    }

    pub fn overview(&self) -> Result<Overview, String> {
        let _files = self.files.lock().unwrap();
        let book = self.book()?;
        Ok(Overview {
            on: book.on,
            full: book.people.len() >= MAX_PEOPLE,
            people: book.people,
        })
    }

    /// Turns invitations on or off, under the name others are told. On, this asks everyone there's
    /// a connection with already.
    pub fn turn(&self, on: bool, name: &str) -> Result<(), String> {
        if on {
            let _files = self.files.lock().unwrap();
            self.book()?;
            // Made before anything says they're on.
            self.key()?;
        }
        let mut was = false;
        self.edit(|book, _| {
            was = book.on;
            book.on = on;
            book.name = clean_name(name);
            Kept::Yes
        })?;
        if on && !was {
            self.turned_on.send_replace(());
        }
        Ok(())
    }

    /// Takes someone out. They keep the seats they have.
    pub fn remove(&self, id: &EndpointId) -> Result<(), String> {
        self.edit(|book, _| {
            book.people.retain(|p| p.id != *id);
            Kept::Yes
        })
        .map(drop)
    }

    /// Changes one person, if they're there.
    fn change(&self, id: &EndpointId, f: impl FnOnce(&mut Person)) -> Result<(), String> {
        self.edit(|book, _| {
            if let Some(p) = book.people.iter_mut().find(|p| p.id == *id) {
                f(p);
            }
            Kept::Yes
        })
        .map(drop)
    }

    pub fn block(&self, id: &EndpointId, blocked: bool) -> Result<(), String> {
        self.change(id, |p| p.blocked = blocked)
    }

    /// The person calls them by their new name from now on.
    pub fn accept_name(&self, id: &EndpointId) -> Result<(), String> {
        self.change(id, |p| {
            if let Some(name) = p.new_name.take() {
                p.name = name;
            }
        })
    }

    /// Becomes someone new: another key, which nobody knows yet. Those who are blocked stay.
    pub fn start_over(&self) -> Result<(), String> {
        {
            let _files = self.files.lock().unwrap();
            self.book()?;
            self.write("people.key", &SecretKey::generate().to_bytes())?;
        }
        self.edit(|book, _| {
            book.people.retain(|p| p.blocked);
            Kept::Yes
        })
        .map(drop)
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
) -> Option<Kept> {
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

/// Swaps ids with the other side of `conn`: the guest asks once it's in, and either does when its
/// person turns invitations on later. Ends with the connection, and never ends it.
pub async fn meet(people: Arc<People>, conn: Connection, met: Met) {
    let met = Arc::new(met);
    let mut turned_on = people.turned_on.subscribe();
    let ask = async {
        let mut now = met.side == Side::Guest;
        loop {
            let store = people.clone();
            if now && on_disk(move || store.on()).await == Some(true) {
                let swapping =
                    async { swap(&people, &met, conn.open_bi().await.ok()?, true).await };
                let _ = tokio::time::timeout(SWAP, swapping).await;
            }
            if turned_on.changed().await.is_err() {
                return;
            }
            now = true;
        }
    };
    let answer = async {
        while let Ok(streams) = conn.accept_bi().await {
            let _ = tokio::time::timeout(SWAP, swap(&people, &met, streams, false)).await;
        }
    };
    tokio::select! {
        () = ask => {}
        () = answer => {}
    }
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
            seat: "seat".into(),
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
            seat: "seat".into(),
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
                seat: "seat".into(),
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

    fn met_again(
        sam: &People,
        at_host: &Met,
        them: &People,
        at_guest: &Met,
    ) -> Result<Kept, String> {
        let them = them.introduce(at_guest).unwrap().unwrap();
        sam.remember(at_host, &them)
    }

    /// The same person coming back over another connection is one person, whatever new id they
    /// bring, whichever side they are.
    #[test]
    fn people_are_held_to_the_first_id_they_prove() {
        let (_sam, sam) = person("Sam", true);
        let (_lee, lee) = person("Lee", true);
        let (_made_up, made_up) = person("Made up", true);
        let (at_host, at_guest) = both("Lee");
        assert_eq!(met_again(&sam, &at_host, &lee, &at_guest), Ok(Kept::Yes));
        // A guest that comes back with its seat, from another endpoint.
        let again = |met: Met| Met {
            guest: endpoint(3),
            ..met
        };
        let (at_host, at_guest) = (again(at_host), again(at_guest));
        assert!(met_again(&sam, &at_host, &made_up, &at_guest).is_err());
        assert_eq!(met_again(&sam, &at_host, &lee, &at_guest), Ok(Kept::Yes));
        assert_eq!(known(&sam).len(), 1);
        // A host that gives out another seat each time.
        let (_dee, dee) = person("Dee", true);
        assert_eq!(met_again(&dee, &at_guest, &sam, &at_host), Ok(Kept::Yes));
        let at_guest = Met {
            seat: "another".into(),
            ..at_guest
        };
        assert!(met_again(&dee, &at_guest, &made_up, &at_host).is_err());
        assert_eq!(known(&dee).len(), 1);
        // Another guest is someone else.
        let at_host = Met {
            seat: "Dee's".into(),
            ..at_host
        };
        assert_eq!(
            met_again(&sam, &at_host, &made_up, &at_guest),
            Ok(Kept::Yes)
        );
    }

    /// Nobody goes to make room. Who doesn't fit is said, and those who are there can still change.
    #[test]
    fn people_past_the_limit_are_turned_away_by_name() {
        let heard = Arc::new(Mutex::new(Vec::new()));
        let (dir, _) = person("Sam", true);
        let hears = heard.clone();
        let sam = People::telling(dir.path().join("collab"), move |kept| {
            hears.lock().unwrap().push(kept.clone());
        });
        let arrive = |n: usize| {
            let (dir, them) = person("x", true);
            let (at_host, at_guest) = both(&format!("Guest {n}"));
            let at_host = Met {
                seat: n.to_string(),
                ..at_host
            };
            let kept = met_again(&sam, &at_host, &them, &at_guest).unwrap();
            (kept, at_host, at_guest, them, dir)
        };
        let (_, at_host, at_guest, first, _dir) = arrive(1);
        for n in 2..=MAX_PEOPLE {
            assert_eq!(arrive(n).0, Kept::Yes);
        }
        let before = known(&sam);
        heard.lock().unwrap().clear();
        let turned_away = Kept::Full("Guest 9".into());
        assert_eq!(arrive(9).0, turned_away);
        assert_eq!(*heard.lock().unwrap(), [turned_away]);
        assert_eq!(known(&sam), before);
        assert!(sam.overview().unwrap().full);
        assert_eq!(met_again(&sam, &at_host, &first, &at_guest), Ok(Kept::Yes));
        sam.remove(&id(&first)).unwrap();
        assert!(!sam.overview().unwrap().full);
        assert_eq!(arrive(10).0, Kept::Yes);
        assert_eq!(known(&sam).len(), MAX_PEOPLE);
    }

    /// Someone who turns invitations on while they're in a document together is asked then, by
    /// whichever side was last.
    #[test]
    fn people_can_turn_invitations_on_later() {
        tokio::runtime::Runtime::new().unwrap().block_on(async {
            for last in [Side::Host, Side::Guest] {
                let (_sam, sam) = person("Sam", false);
                let (_lee, lee) = person("Lee", false);
                let (conn, ends) = facing(&sam, Side::Host).await;
                let met = Met {
                    guest: ends[1].id(),
                    host: ends[0].id(),
                    session: "doc".into(),
                    seat: "seat".into(),
                    side: Side::Guest,
                    name: None,
                };
                let meeting = tokio::spawn(meet(lee.clone(), conn, met));
                let mut order = [(&sam, "Sam"), (&lee, "Lee")];
                if last == Side::Host {
                    order.reverse();
                }
                for (people, name) in order {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                    assert!(known(&sam).is_empty() && known(&lee).is_empty());
                    people.turn(true, name).unwrap();
                }
                for _ in 0..200 {
                    if !known(&sam).is_empty() && !known(&lee).is_empty() {
                        break;
                    }
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
                assert_eq!(known(&sam), [(id(&lee), "Lee".to_owned())], "{last:?}");
                assert_eq!(known(&lee), [(id(&sam), "Sam".to_owned())], "{last:?}");
                meeting.abort();
            }
        });
    }

    #[test]
    fn people_can_be_renamed_blocked_and_left_behind() {
        let (_sam, sam) = person("Sam", true);
        let (_lee, lee) = person("Lee", true);
        let (_eve, eve) = person("Eve", true);
        let arrive = |them: &People, name: &str| {
            let (at_host, at_guest) = both(name);
            let at_host = Met {
                seat: id(them).to_string(),
                ..at_host
            };
            met_again(&sam, &at_host, them, &at_guest).unwrap()
        };
        arrive(&lee, "Lee");
        arrive(&lee, "Leah");
        sam.accept_name(&id(&lee)).unwrap();
        arrive(&eve, "Eve");
        sam.block(&id(&eve), true).unwrap();
        assert_eq!(arrive(&eve, "Eve"), Kept::No);
        assert_eq!(
            known(&sam),
            [(id(&lee), "Leah".into()), (id(&eve), "Eve".into())]
        );
        assert_eq!(sam.overview().unwrap().people[0].new_name, None);

        let was = id(&sam);
        sam.start_over().unwrap();
        assert_ne!(id(&sam), was);
        assert_eq!(known(&sam), [(id(&eve), "Eve".to_owned())]);
        sam.block(&id(&eve), false).unwrap();
        assert_eq!(arrive(&eve, "Eve"), Kept::Yes);
        sam.turn(false, "Sam").unwrap();
        let (at_host, _) = both("Lee");
        assert!(sam.introduce(&at_host).unwrap().is_none());
        assert_eq!(known(&sam).len(), 1, "turning it off forgets nobody");
    }
}
