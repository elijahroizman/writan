//! Letting another computer open this one's files, once.
//!
//! The computer with the files shows a code (`remote_pair_show`). Its app runs a short-lived iroh
//! endpoint and puts its address and a new 128-bit key under a six-digit code in Writan's code
//! directory, the same one sharing uses (`collab/directory.rs`), marked as a pairing so a
//! document's Join never takes it.
//!
//! The other computer looks the code up, dials, and sends the key, its name and its two ids
//! (`Hello`). Both work out the same two words, as when joining a document (`words.rs`), and show
//! them: the directory could name another computer, which would get at the files if nobody could
//! tell. Then a person at each computer says that the words match:
//!
//! ```text
//! shows the code    waits for Allow here, and for `agree` from the other
//! enters the code   sends `agree` after "Yes, they match", and only then takes an `ok`
//! shows the code    has both: keeps the other as let in, sends `ok` with its name and ids
//! enters the code   keeps it as a computer it opens, sends `saved`
//! shows the code    without `saved`, takes the other out again
//! ```
//!
//! So neither keeps the other in `remote.json` unless both said yes. The code is good for one
//! computer.
//!
//! This has its own name in iroh. A nightly from before the words used `OLD_ALPN`: one that enters
//! a code is told to update, and one that shows a code is never sent anything.

use std::collections::{HashMap, VecDeque};
use std::pin::pin;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;

use iroh::endpoint::{
    presets, ConnectError, ConnectingError, Connection, ConnectionError, RecvStream, SendStream,
};
use iroh::{Endpoint, EndpointAddr, EndpointId, TransportAddr};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use tauri::ipc::Channel;
use tokio::sync::oneshot;

use super::client::run;
use super::proto::{read_json, write_json};
use super::{Config, Machine, MachineInfo};
use crate::collab::directory;
use crate::collab::p2p::words::{GuestSide, HostSide, Value as Secret};

/// Names pairing to iroh.
const ALPN: &[u8] = b"writan/pair/2";
/// Pairing without the words.
const OLD_ALPN: &[u8] = b"writan/pair/1";

/// How long the people have to say that the words match, at both computers.
const APPROVAL: Duration = Duration::from_secs(if cfg!(test) { 10 } else { 120 });

/// Dialing and each message that nobody has to think about take at most this long.
const HANDSHAKE: Duration = Duration::from_secs(if cfg!(test) { 3 } else { 15 });

/// How often a code being shown is renewed in the directory, which keeps one for ten minutes.
const RENEW: Duration = Duration::from_secs(120);

/// How many computers the person is asked about for one code. Each is a chance for someone in
/// between to get the words right, one in 65,536.
const MAX_ASKS: usize = 5;

/// What the words are for, in place of a document's session.
const PURPOSE: &str = "pair computers";

// What a computer that isn't added is told. It shows only these, whatever else is sent, since
// whoever is in between could write "your words are …".
const EXPIRED: &str = "That code has expired.";
const NOT_ALLOWED: &str = "The other computer didn't allow it.";
const NOT_SAVED: &str = "The other computer couldn't save the pairing.";
const USED_UP: &str = "Several computers have tried that code. Show a new one.";
const REFUSALS: [&str; 4] = [EXPIRED, NOT_ALLOWED, NOT_SAVED, USED_UP];
const UNREACHABLE: &str = "Couldn't reach the other computer.";
const UNEXPECTED: &str = "The other computer sent something unexpected.";
const CANCELLED: &str = "Cancelled.";
const OLDER: &str =
    "The other computer has an older version of Writan. Update it there, then try again.";
/// For a computer from before the words, which shows it as it is.
const NEWER: &str =
    "The other computer has a newer version of Writan. Update this one, then try again.";

/// What the directory keeps under a pairing code, as `endpointAddr`.
#[derive(Serialize, Deserialize, Clone, Debug)]
struct Invite {
    addr: EndpointAddr,
    key: String,
    /// Tells a pairing code from a shared document's.
    pair: bool,
}

/// The joining computer's first message.
#[derive(Serialize, Deserialize)]
struct Hello {
    key: String,
    name: String,
    host: EndpointId,
    client: EndpointId,
    #[serde(default)]
    addr: Option<EndpointAddr>,
}

/// The joining computer's second message, once it has the other's `commit`.
#[derive(Serialize, Deserialize)]
struct Reveal {
    value: Secret,
}

/// Its third, once its person said that the words match.
#[derive(Serialize, Deserialize)]
struct Agreed {
    agree: bool,
}

/// The answers: `commit`, then `value` once the person is asked (`words.rs`), then `ok` with the
/// showing computer's own name and ids. Or why not, at any time.
#[derive(Serialize, Deserialize, Default)]
struct Answer {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    commit: Option<Secret>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    value: Option<Secret>,
    #[serde(default)]
    ok: bool,
    #[serde(default)]
    name: String,
    #[serde(default)]
    host: Option<EndpointId>,
    #[serde(default)]
    client: Option<EndpointId>,
    #[serde(default)]
    addr: Option<EndpointAddr>,
    #[serde(default)]
    error: String,
}

/// Where this computer's server can be reached: its relay. iroh finds the rest by its id.
fn host_addr(endpoint: &Endpoint, host: EndpointId) -> EndpointAddr {
    let addrs = endpoint.addr().addrs.into_iter();
    EndpointAddr::from_parts(host, addrs.filter(|a| !matches!(a, TransportAddr::Ip(_))))
}

fn same(a: &str, b: &str) -> bool {
    a.len() == b.len()
        && a.bytes()
            .zip(b.bytes())
            .fold(0u8, |acc, (x, y)| acc | (x ^ y))
            == 0
}

/// Where a pairing is kept: `remote.json`, or a test's own.
trait Book: Send + Sync + 'static {
    fn load(&self) -> Config;
    fn save(&self, config: &Config) -> Result<(), String>;
    /// Starts or stops the server for the computers let in.
    fn serve(&self, sharing: bool);
}

struct Disk;

impl Book for Disk {
    fn load(&self) -> Config {
        Config::load()
    }

    fn save(&self, config: &Config) -> Result<(), String> {
        config.save()
    }

    fn serve(&self, sharing: bool) {
        let _ = crate::collab::background::set_sharing(sharing);
    }
}

/// Showings and attempts the page ended before their start got here, as the two can pass each other
/// on the way. Kept until that start comes. Ending one that's over leaves its id here for good, so
/// the oldest go.
#[derive(Default)]
struct Stops(VecDeque<String>);

const MAX_STOPS: usize = 32;

impl Stops {
    fn add(&mut self, id: &str) {
        if self.0.len() >= MAX_STOPS {
            self.0.pop_front();
        }
        self.0.push_back(id.to_owned());
    }

    /// Whether `id`, which starts now, was ended already.
    fn has(&mut self, id: &str) -> bool {
        let at = self.0.iter().position(|s| s == id);
        at.map(|at| self.0.remove(at)).is_some()
    }
}

// ── Showing a code

/// The code on screen.
struct Showing {
    endpoint: Endpoint,
    room: Option<(String, String, String)>,
    tasks: Vec<tokio::task::JoinHandle<()>>,
    /// Computers waiting for the person, by request id.
    waiting: HashMap<String, oneshot::Sender<bool>>,
    /// How many the person was asked about.
    asked: usize,
    /// The request the code went to with Allow, until it's done or didn't work.
    taken: Option<String>,
}

impl Showing {
    fn end(self) {
        for t in &self.tasks {
            t.abort();
        }
        if let Some((url, code, secret)) = self.room {
            std::thread::spawn(move || directory::delete_room(&url, &code, &secret));
        }
        let ep = self.endpoint;
        tauri::async_runtime::spawn(async move { ep.close().await });
    }
}

/// One code at a time, by an id the page picks for each time it shows one. Getting a code takes a
/// while, and computers that dialed an earlier one can still be around, so everything that has to
/// do with a showing names it and does nothing once another took its place.
#[derive(Default)]
struct Shows {
    current: Option<String>,
    /// The current one, once it has a code.
    showing: Option<Showing>,
    stops: Stops,
}

static SHOWS: LazyLock<Mutex<Shows>> = LazyLock::new(Default::default);

/// Makes `id` the current showing and ends the one before.
fn begin(id: &str) -> Result<(), String> {
    let mut shows = SHOWS.lock().unwrap();
    if shows.stops.has(id) {
        return Err(CANCELLED.into());
    }
    shows.current = Some(id.to_owned());
    if let Some(before) = shows.showing.take() {
        before.end();
    }
    Ok(())
}

/// Puts `id`'s code up, unless it was stopped while the code was being made.
fn publish(id: &str, showing: Showing) -> Result<(), String> {
    let mut shows = SHOWS.lock().unwrap();
    if shows.current.as_deref() != Some(id) {
        showing.end();
        return Err(CANCELLED.into());
    }
    shows.showing = Some(showing);
    Ok(())
}

/// Ends `id`, wherever it's got to, and no other.
fn stop(id: &str) {
    let mut shows = SHOWS.lock().unwrap();
    if shows.current.as_deref() == Some(id) {
        shows.current = None;
        if let Some(showing) = shows.showing.take() {
            showing.end();
        }
    } else {
        shows.stops.add(id);
    }
}

/// What a computer that dialed needs to know about the showing it dialed.
struct Show {
    id: String,
    key: String,
    endpoint: Endpoint,
    events: Channel<Value>,
    book: Arc<dyn Book>,
}

impl Show {
    /// Runs `f` on this showing, if it's still the current one.
    fn with<T>(&self, f: impl FnOnce(&mut Showing) -> T) -> Option<T> {
        let mut shows = SHOWS.lock().unwrap();
        if shows.current.as_deref() != Some(&self.id) {
            return None;
        }
        shows.showing.as_mut().map(f)
    }

    fn tell(&self, event: Value) {
        if self.with(|_| ()).is_some() {
            let _ = self.events.send(event);
        }
    }

    fn fail(&self, message: &str) {
        self.tell(json!({ "type": "error", "message": message }));
    }
}

/// A computer the person is asked about. However that ends, the request goes away, and the code is
/// free again if this one had it.
struct Asking<'a> {
    show: &'a Show,
    request: String,
}

impl Asking<'_> {
    fn has_the_code(&self) -> bool {
        let taken = |s: &mut Showing| s.taken.as_ref() == Some(&self.request);
        self.show.with(taken) == Some(true)
    }
}

impl Drop for Asking<'_> {
    fn drop(&mut self) {
        self.show.with(|s| {
            s.waiting.remove(&self.request);
            s.taken.take_if(|t| *t == self.request);
        });
        self.show
            .tell(json!({ "type": "gone", "request": self.request }));
    }
}

#[derive(Serialize)]
pub struct Shown {
    code: String,
}

/// Shows a code until a computer pairs or `remote_pair_stop` names the same `showing`. `events`
/// hears `{ type: 'request', request, name, words }`, `{ type: 'gone', request }` when that one
/// stops waiting, `{ type: 'paired', machine }` and `{ type: 'error', message }`.
#[tauri::command]
pub async fn remote_pair_show(showing: String, events: Channel<Value>) -> Result<Shown, String> {
    begin(&showing)?;
    let shown = if Config::load().shared().is_empty() {
        Err("Choose a folder to share first.".into())
    } else {
        run(show(showing.clone(), events)).await
    };
    if shown.is_err() {
        let mut shows = SHOWS.lock().unwrap();
        shows.current.take_if(|c| *c == showing);
    }
    shown
}

fn accepting(show: Arc<Show>) -> tokio::task::JoinHandle<()> {
    tokio::spawn(async move {
        while let Some(incoming) = show.endpoint.accept().await {
            let show = show.clone();
            tokio::spawn(async move {
                if let Ok(conn) = incoming.await {
                    arrival(conn, &show).await;
                }
            });
        }
    })
}

async fn show(id: String, events: Channel<Value>) -> Result<Shown, String> {
    let endpoint = Endpoint::builder(presets::N0)
        .alpns(vec![ALPN.to_vec(), OLD_ALPN.to_vec()])
        .bind()
        .await
        .map_err(|e| format!("Couldn't start pairing: {e}"))?;
    let _ = tokio::time::timeout(Duration::from_secs(5), endpoint.online()).await;
    let key = crate::collab::random_text(16)?;
    let invite = Invite {
        addr: endpoint.addr(),
        key: key.clone(),
        pair: true,
    };
    let url = directory::directory_url();
    let entry = serde_json::to_value(&invite).map_err(|e| e.to_string())?;
    let base = url.clone();
    let room = tokio::task::spawn_blocking(move || directory::create_room(&base, &entry))
        .await
        .map_err(|e| e.to_string())?;
    let room = match room {
        Ok(room) => room,
        Err(e) => {
            endpoint.close().await;
            return Err(format!("Couldn't get a code: {e}"));
        }
    };
    let code = room.code.clone();
    let accept = accepting(Arc::new(Show {
        id: id.clone(),
        key,
        endpoint: endpoint.clone(),
        events,
        book: Arc::new(Disk),
    }));
    let renew = tokio::spawn({
        let (url, code, secret) = (url.clone(), code.clone(), room.host_secret.clone());
        async move {
            loop {
                tokio::time::sleep(RENEW).await;
                let (u, c, s) = (url.clone(), code.clone(), secret.clone());
                let _ =
                    tokio::task::spawn_blocking(move || directory::renew_room(&u, &c, &s)).await;
            }
        }
    });
    let showing = Showing {
        endpoint,
        room: Some((url, code.clone(), room.host_secret)),
        tasks: vec![accept, renew],
        waiting: HashMap::new(),
        asked: 0,
        taken: None,
    };
    publish(&id, showing)?;
    Ok(Shown { code })
}

/// A computer that dialed the code.
async fn arrival(conn: Connection, show: &Show) {
    let Ok(Ok((mut send, mut recv))) = tokio::time::timeout(HANDSHAKE, conn.accept_bi()).await
    else {
        return;
    };
    if conn.alpn() == OLD_ALPN {
        refuse(&mut send, NEWER).await;
        return;
    }
    // The code stays taken until it's gone.
    if let Some((machine, _asking)) = pair(&conn, show, &mut send, &mut recv).await {
        let sharing = show.book.load().sharing();
        let book = show.book.clone();
        let _ = tokio::task::spawn_blocking(move || book.serve(sharing)).await;
        show.tell(json!({ "type": "paired", "machine": MachineInfo::from(&machine) }));
        // Used once.
        stop(&show.id);
    }
}

/// Checks a computer, shows it to the person with the two words, and keeps it once this person
/// allowed it and the one at the other computer agreed.
async fn pair<'a>(
    conn: &Connection,
    show: &'a Show,
    send: &mut SendStream,
    recv: &mut RecvStream,
) -> Option<(Machine, Asking<'a>)> {
    let hello: Hello = tokio::time::timeout(HANDSHAKE, read_json(recv, 16 << 10))
        .await
        .ok()?
        .ok()?;
    if !same(&hello.key, &show.key) {
        refuse(send, EXPIRED).await;
        return None;
    }
    let (them, me) = (conn.remote_id(), show.endpoint.id());
    let side = HostSide::new(them.as_bytes(), me.as_bytes(), PURPOSE).ok()?;
    let first = Answer {
        commit: Some(side.commitment()),
        ..Answer::default()
    };
    write_json(send, &first).await.ok()?;
    let theirs: Reveal = tokio::time::timeout(HANDSHAKE, read_json(recv, 1024))
        .await
        .ok()?
        .ok()?;
    let (words, value) = side.open(&theirs.value);
    // Unguessable, so an answer meant for one request never reaches another.
    let request = crate::collab::random_text(12).ok()?;
    let (tx, rx) = oneshot::channel();
    let asked = show.with(|s| {
        s.asked += 1;
        if s.asked <= MAX_ASKS {
            s.waiting.insert(request.clone(), tx);
        }
        s.asked
    })?;
    if asked > MAX_ASKS {
        if asked == MAX_ASKS + 1 {
            show.fail("Several computers have tried this code. Close this and show a new one.");
        }
        refuse(send, USED_UP).await;
        return None;
    }
    let asking = Asking { show, request };
    let name: String = hello.name.chars().take(64).collect();
    // Before the value goes out, so nobody knows this computer's words before its person is asked.
    show.tell(
        json!({ "type": "request", "request": asking.request, "name": name, "words": words }),
    );
    let opened = Answer {
        value: Some(value),
        ..Answer::default()
    };
    write_json(send, &opened).await.ok()?;
    let allowed = async { rx.await.unwrap_or(false).then_some(()).ok_or(true) };
    let agreed = async {
        let said = read_json::<Agreed>(recv, 1024).await;
        said.is_ok_and(|a| a.agree).then_some(()).ok_or(false)
    };
    // Both, or whichever says no first.
    let both = async { tokio::try_join!(allowed, agreed) };
    let said = tokio::select! {
        said = tokio::time::timeout(APPROVAL, both) => said.unwrap_or(Err(true)),
        _ = conn.closed() => Err(false),
    };
    if let Err(here) = said {
        if !here && asking.has_the_code() {
            show.fail("The other computer didn't confirm the words, so it wasn't added.");
        }
        refuse(send, NOT_ALLOWED).await;
        return None;
    }
    let machine = keep(show, &asking, Hello { name, ..hello }, send, recv).await?;
    Some((machine, asking))
}

/// Keeps a computer that both people said yes to, tells it so, and takes it out again unless it
/// says that it has kept this one.
async fn keep(
    show: &Show,
    asking: &Asking<'_>,
    hello: Hello,
    send: &mut SendStream,
    recv: &mut RecvStream,
) -> Option<Machine> {
    // Stopped meanwhile, or the code isn't this computer's.
    if !asking.has_the_code() {
        refuse(send, NOT_ALLOWED).await;
        return None;
    }
    let mut config = show.book.load();
    let machine = Machine {
        name: hello.name,
        host: hello.host,
        client: hello.client,
        addr: hello.addr,
        opens: false,
        let_in: true,
        old: false,
    };
    // Pairing again replaces the record, and a pairing that fails puts the old one back.
    let previous = config
        .machines
        .iter()
        .find(|m| m.host == machine.host)
        .cloned();
    config.remember(machine);
    // With what already went the other way.
    let machine = config.machines.last().expect("remembered").clone();
    if let Err(e) = show.book.save(&config) {
        show.fail(&e);
        refuse(send, NOT_SAVED).await;
        return None;
    }
    let host = config.host_key().public();
    let answer = Answer {
        ok: true,
        name: config.name.clone(),
        host: Some(host),
        client: Some(config.client_key().public()),
        addr: Some(host_addr(&show.endpoint, host)),
        ..Answer::default()
    };
    let _ = write_json(send, &answer).await;
    let _ = send.finish();
    // The other computer says when it has kept this one, so its server knows this one before
    // anyone here opens its files.
    let saved = matches!(
        tokio::time::timeout(HANDSHAKE, read_json::<Value>(recv, 1024)).await,
        Ok(Ok(v)) if v["saved"] == true
    );
    if saved {
        return Some(machine);
    }
    // It didn't keep this one, so this one doesn't keep it either.
    // Only if the record is still this attempt's: a Forget or another pairing since stays.
    let mut config = show.book.load();
    if config.machines.contains(&machine) {
        config.machines.retain(|m| m != &machine);
        config.machines.extend(previous);
        let _ = show.book.save(&config);
    }
    show.fail(NOT_SAVED);
    None
}

async fn refuse(send: &mut SendStream, why: &str) {
    let _ = write_json(
        send,
        &Answer {
            error: why.into(),
            ..Answer::default()
        },
    )
    .await;
    let _ = send.finish();
    let _ = tokio::time::timeout(Duration::from_secs(2), send.stopped()).await;
}

/// The person's answer to a computer waiting to pair. Allowing one takes the code, so another can't
/// be allowed until that one is done or didn't work.
#[tauri::command]
pub fn remote_pair_answer(request: String, allow: bool) -> Result<(), String> {
    let gone = || "That computer isn't waiting any more.".to_owned();
    let mut shows = SHOWS.lock().unwrap();
    let s = shows.showing.as_mut().ok_or_else(gone)?;
    if allow && s.taken.is_some() {
        return Err("Another computer is being added with this code.".into());
    }
    let tx = s.waiting.remove(&request).ok_or_else(gone)?;
    if allow {
        s.taken = Some(request);
    }
    tx.send(allow).map_err(|_| {
        s.taken.take_if(|_| allow);
        gone()
    })
}

#[tauri::command]
pub fn remote_pair_stop(showing: String) {
    stop(&showing);
}

// ── Joining

/// The person at the computer that entered the code: whether the words match, or they stopped.
struct Person {
    agree: oneshot::Receiver<()>,
    cancel: oneshot::Receiver<()>,
}

/// The attempt to enter a code that's going on: the other ends of `Person`, for the page. The page
/// gives each an id, so a late click never reaches the next one.
struct Attempt {
    id: String,
    agree: Option<oneshot::Sender<()>>,
    /// The words are on screen. Before that there's nothing to agree to.
    shown: bool,
    /// Dropped to stop, as when another code is entered.
    _cancel: oneshot::Sender<()>,
}

#[derive(Default)]
struct Joining {
    current: Option<Attempt>,
    stops: Stops,
}

impl Joining {
    /// Starts `id`, which ends the one before.
    fn begin(&mut self, id: &str) -> Result<Person, String> {
        if self.stops.has(id) {
            return Err(CANCELLED.into());
        }
        let (agreed, agree) = oneshot::channel();
        let (cancelled, cancel) = oneshot::channel();
        self.current = Some(Attempt {
            id: id.to_owned(),
            agree: Some(agreed),
            shown: false,
            _cancel: cancelled,
        });
        Ok(Person { agree, cancel })
    }

    fn attempt(&mut self, id: &str) -> Option<&mut Attempt> {
        self.current.as_mut().filter(|a| a.id == id)
    }

    fn agree(&mut self, id: &str) {
        let shown = self.attempt(id).filter(|a| a.shown);
        if let Some(agree) = shown.and_then(|a| a.agree.take()) {
            let _ = agree.send(());
        }
    }

    fn stop(&mut self, id: &str) {
        if self.attempt(id).is_some() {
            self.current = None;
        } else {
            self.stops.add(id);
        }
    }
}

static JOINING: LazyLock<Mutex<Joining>> = LazyLock::new(Default::default);

/// Adds the computer showing `code`. Returns it once it's kept. `on_words` gets the two words the
/// other computer shows too, for the person to compare.
async fn join(
    code: String,
    on_words: impl FnOnce(String),
    person: Person,
) -> Result<Machine, String> {
    let code: String = code.chars().filter(char::is_ascii_digit).collect();
    if code.len() != 6 {
        return Err("A code has six digits.".into());
    }
    let url = directory::directory_url();
    let found = tokio::task::spawn_blocking(move || directory::lookup_room(&url, &code))
        .await
        .map_err(|e| e.to_string())??
        .ok_or("No computer is showing that code. Check it, or show a new one.")?;
    let document = "That code is for a shared document. Use Join to open it.";
    let invite: Invite = serde_json::from_value(found.endpoint_addr).map_err(|_| document)?;
    if !invite.pair {
        return Err(document.into());
    }
    let endpoint = Endpoint::builder(presets::N0)
        .bind()
        .await
        .map_err(|e| format!("Couldn't start pairing: {e}"))?;
    let result = exchange(&endpoint, invite, &Disk, on_words, person).await;
    endpoint.close().await;
    result
}

/// Why dialing failed. A computer that's there but doesn't know this kind of pairing is older.
fn dial_error(e: &ConnectError) -> &'static str {
    let source = match e {
        ConnectError::Connecting {
            source: ConnectingError::ConnectionError { source, .. },
            ..
        }
        | ConnectError::Connection { source, .. } => source,
        _ => return UNREACHABLE,
    };
    match source {
        // TLS's `no_application_protocol`, which is 120.
        ConnectionError::ConnectionClosed(c) if u64::from(c.error_code) == 0x100 + 120 => OLDER,
        _ => UNREACHABLE,
    }
}

/// The showing computer's next answer, without repeating what it wrote unless it's one of ours.
async fn next_answer(recv: &mut RecvStream, wait: Duration) -> Result<Answer, String> {
    let a: Answer = tokio::time::timeout(wait, read_json(recv, 16 << 10))
        .await
        .map_err(|_| "The other computer didn't answer in time.".to_owned())?
        .map_err(|_| "The other computer closed the connection.".to_owned())?;
    if a.error.is_empty() {
        return Ok(a);
    }
    let known = REFUSALS.into_iter().find(|r| *r == a.error);
    Err(known.unwrap_or("Couldn't pair.").into())
}

/// Dials the showing computer, shows the words, and once this person says they match, waits for the
/// other one's: the connection and the answer with its ids.
async fn ask(
    endpoint: &Endpoint,
    addr: EndpointAddr,
    hello: Hello,
    on_words: impl FnOnce(String),
    person: Person,
) -> Result<(Connection, SendStream, RecvStream, Answer), String> {
    let hung_up = |_| "The other computer closed the connection.".to_owned();
    let Person { agree, cancel } = person;
    let asking = async {
        let conn = tokio::time::timeout(HANDSHAKE, endpoint.connect(addr, ALPN))
            .await
            .map_err(|_| UNREACHABLE)?
            .map_err(|e| dial_error(&e))?;
        let (mut send, mut recv) = conn.open_bi().await.map_err(|_| UNREACHABLE)?;
        write_json(&mut send, &hello).await.map_err(hung_up)?;
        let commitment = next_answer(&mut recv, HANDSHAKE)
            .await?
            .commit
            .ok_or(UNEXPECTED)?;
        let (me, host) = (endpoint.id(), conn.remote_id());
        let side = GuestSide::new(me.as_bytes(), host.as_bytes(), PURPOSE, commitment)?;
        let reveal = Reveal {
            value: side.value(),
        };
        write_json(&mut send, &reveal).await.map_err(hung_up)?;
        let value = next_answer(&mut recv, HANDSHAKE).await?.value;
        on_words(value.and_then(|v| side.open(&v)).ok_or(UNEXPECTED)?);
        let answer = {
            // One read for both, since dropping it would lose what it has of an answer.
            let mut answer = pin!(next_answer(&mut recv, APPROVAL + HANDSHAKE));
            // The other one may say no first, but not yes: it waits for this one's.
            tokio::select! {
                agreed = agree => agreed.map_err(|_| CANCELLED)?,
                early = &mut answer => {
                    early?;
                    return Err(UNEXPECTED.to_owned());
                }
            }
            // If the other one said no and hung up just before, this can't be sent, but the answer
            // is here and says why.
            let _ = write_json(&mut send, &Agreed { agree: true }).await;
            answer.await?
        };
        if !answer.ok {
            return Err(UNEXPECTED.into());
        }
        Ok((conn, send, recv, answer))
    };
    tokio::select! {
        biased;
        // Asked to stop, or another code was entered since.
        _ = cancel => Err(CANCELLED.into()),
        r = asking => r,
    }
}

/// Pairs over `endpoint`, and keeps the other computer in `book` before saying so.
async fn exchange(
    endpoint: &Endpoint,
    invite: Invite,
    book: &dyn Book,
    on_words: impl FnOnce(String),
    person: Person,
) -> Result<Machine, String> {
    let config = book.load();
    let host = config.host_key().public();
    let hello = Hello {
        key: invite.key,
        name: config.name.clone(),
        host,
        client: config.client_key().public(),
        addr: Some(host_addr(endpoint, host)),
    };
    let (conn, mut send, _recv, answer) =
        ask(endpoint, invite.addr, hello, on_words, person).await?;
    let (Some(host), Some(client)) = (answer.host, answer.client) else {
        conn.close(0u32.into(), b"");
        return Err(UNEXPECTED.into());
    };
    let machine = Machine {
        name: answer.name.chars().take(64).collect(),
        host,
        client,
        addr: answer.addr,
        opens: true,
        let_in: false,
        old: false,
    };
    // Read again: the folders or computers may have changed while the people decided.
    let mut config = book.load();
    config.remember(machine.clone());
    let saved = book.save(&config);
    let _ = write_json(&mut send, &json!({ "saved": saved.is_ok() })).await;
    let _ = send.finish();
    let _ = tokio::time::timeout(Duration::from_secs(2), send.stopped()).await;
    conn.close(0u32.into(), b"");
    saved.map(|()| machine)
}

/// The app's side of joining, as `attempt`. `events` hears `{ type: 'words', words }` once the other
/// computer's person is asked. Then this waits for `remote_pair_agree`, and for the other person.
#[tauri::command]
pub async fn remote_pair_join(
    attempt: String,
    code: String,
    events: Channel<Value>,
) -> Result<MachineInfo, String> {
    let person = JOINING.lock().unwrap().begin(&attempt)?;
    let on_words = move |words: String| {
        if let Some(a) = JOINING.lock().unwrap().attempt(&attempt) {
            a.shown = true;
            let _ = events.send(json!({ "type": "words", "words": words }));
        }
    };
    run(join(code, on_words, person))
        .await
        .map(|m| MachineInfo::from(&m))
}

/// The person says that the words `attempt` shows are on the other computer too.
#[tauri::command]
pub fn remote_pair_agree(attempt: String) {
    JOINING.lock().unwrap().agree(&attempt);
}

/// Stops entering a code: the words don't match, or the person closed it. Does nothing once the
/// other computer has allowed it.
#[tauri::command]
pub fn remote_pair_cancel(attempt: String) {
    JOINING.lock().unwrap().stop(&attempt);
}

#[cfg(test)]
mod tests {
    use super::super::new_key;
    use super::*;

    /// A computer's `remote.json`, in memory.
    struct Memory {
        config: Mutex<Config>,
        /// Whether saving works.
        saves: bool,
    }

    impl Memory {
        fn new(name: &str) -> Arc<Self> {
            Self::saving(name, true)
        }

        fn saving(name: &str, saves: bool) -> Arc<Self> {
            let config = Config {
                name: name.into(),
                host_key: new_key(),
                client_key: new_key(),
                ..Config::default()
            };
            Arc::new(Self {
                config: Mutex::new(config),
                saves,
            })
        }

        /// The names of the computers in it.
        fn kept(&self) -> Vec<String> {
            let config = self.config.lock().unwrap();
            config.machines.iter().map(|m| m.name.clone()).collect()
        }
    }

    impl Book for Memory {
        fn load(&self) -> Config {
            self.config.lock().unwrap().clone()
        }

        fn save(&self, config: &Config) -> Result<(), String> {
            if !self.saves {
                return Err("The disk is full.".into());
            }
            *self.config.lock().unwrap() = config.clone();
            Ok(())
        }

        fn serve(&self, _: bool) {}
    }

    /// Only one test at a time shows codes, as they share `SHOWS`.
    static ONE: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());

    type Events = tokio::sync::mpsc::UnboundedReceiver<Value>;

    /// A code being shown, on an endpoint on this computer.
    struct Shower {
        addr: EndpointAddr,
        events: Events,
        book: Arc<Memory>,
    }

    impl Shower {
        fn invite(&self) -> Invite {
            Invite {
                addr: self.addr.clone(),
                key: "key".into(),
                pair: true,
            }
        }

        /// The next event of this kind, past any others.
        async fn next(&mut self, kind: &str) -> Value {
            loop {
                let next = tokio::time::timeout(Duration::from_secs(5), self.events.recv());
                let event = next.await.expect(kind).expect(kind);
                if event["type"] == kind {
                    return event;
                }
            }
        }
    }

    async fn show_here(id: &str) -> Shower {
        begin(id).unwrap();
        let (shower, showing) = ready(id, Memory::new("nas")).await;
        publish(id, showing).unwrap();
        shower
    }

    /// A showing that has its code and isn't up yet.
    async fn ready(id: &str, book: Arc<Memory>) -> (Shower, Showing) {
        let endpoint = listening(&[ALPN, OLD_ALPN]).await;
        let (tx, events) = tokio::sync::mpsc::unbounded_channel();
        let channel = Channel::new(move |body| {
            if let tauri::ipc::InvokeResponseBody::Json(text) = body {
                let _ = tx.send(serde_json::from_str(&text).unwrap());
            }
            Ok(())
        });
        let accept = accepting(Arc::new(Show {
            id: id.into(),
            key: "key".into(),
            endpoint: endpoint.clone(),
            events: channel,
            book: book.clone(),
        }));
        let shower = Shower {
            addr: endpoint.addr(),
            events,
            book,
        };
        let showing = Showing {
            endpoint,
            room: None,
            tasks: vec![accept],
            waiting: HashMap::new(),
            asked: 0,
            taken: None,
        };
        (shower, showing)
    }

    async fn listening(alpns: &[&[u8]]) -> Endpoint {
        Endpoint::builder(presets::Minimal)
            .alpns(alpns.iter().map(|a| a.to_vec()).collect())
            .bind()
            .await
            .unwrap()
    }

    /// A computer entering the code, with its person's answers in the test's hands.
    struct Entering {
        words: Option<oneshot::Receiver<String>>,
        agree: Option<oneshot::Sender<()>>,
        cancel: Option<oneshot::Sender<()>>,
        book: Arc<Memory>,
        done: tokio::task::JoinHandle<Result<Machine, String>>,
    }

    fn enter(invite: Invite, book: Arc<Memory>) -> Entering {
        let (agree, agreed) = oneshot::channel();
        let (cancel, cancelled) = oneshot::channel();
        let (tx, words) = oneshot::channel();
        let theirs = book.clone();
        let done = tokio::spawn(async move {
            let endpoint = Endpoint::bind(presets::Minimal).await.unwrap();
            let person = Person {
                agree: agreed,
                cancel: cancelled,
            };
            let on_words = |w| drop(tx.send(w));
            let result = exchange(&endpoint, invite, &*theirs, on_words, person).await;
            endpoint.close().await;
            result
        });
        Entering {
            words: Some(words),
            agree: Some(agree),
            cancel: Some(cancel),
            book,
            done,
        }
    }

    impl Entering {
        async fn words(&mut self) -> String {
            let words = self.words.take().unwrap();
            let soon = tokio::time::timeout(Duration::from_secs(5), words);
            soon.await.unwrap().expect("no words")
        }

        fn agree(&mut self) {
            self.agree.take().unwrap().send(()).unwrap();
        }

        /// How it ended, as a message for the person.
        async fn end(self) -> Result<String, String> {
            let soon = tokio::time::timeout(Duration::from_secs(20), self.done);
            soon.await.unwrap().unwrap().map(|m| m.name)
        }
    }

    fn id_of(event: &Value) -> String {
        event["request"].as_str().unwrap().to_owned()
    }

    async fn a_moment() {
        tokio::time::sleep(Duration::from_millis(300)).await;
    }

    macro_rules! test {
        ($(#[$doc:meta])* $name:ident, $body:block) => {
            $(#[$doc])*
            #[test]
            fn $name() {
                tokio::runtime::Runtime::new().unwrap().block_on(async {
                    let _one = ONE.lock().await;
                    *SHOWS.lock().unwrap() = Shows::default();
                    $body
                });
            }
        };
    }

    test! {
        /// Both show the same words, and nothing is kept until both people said yes, whoever is
        /// first.
        neither_keeps_the_other_until_both_people_agree, {
            // Each has its own id, as in the app: the first one's end can come after the second starts.
            for (id, here_first) in [("a", true), ("b", false)] {
                let mut shower = show_here(id).await;
                let mut there = enter(shower.invite(), Memory::new("macbook"));
                let words = there.words().await;
                let asked = shower.next("request").await;
                assert_eq!((&asked["name"], &asked["words"]), (&json!("macbook"), &json!(words)));
                if here_first {
                    remote_pair_answer(id_of(&asked), true).unwrap();
                } else {
                    there.agree();
                }
                a_moment().await;
                assert!(shower.book.kept().is_empty() && there.book.kept().is_empty());
                if here_first {
                    there.agree();
                } else {
                    remote_pair_answer(id_of(&asked), true).unwrap();
                }
                let book = there.book.clone();
                assert_eq!(there.end().await.as_deref(), Ok("nas"));
                assert_eq!(shower.next("paired").await["machine"]["name"], "macbook");
                assert_eq!(shower.book.kept(), ["macbook"]);
                assert_eq!(book.kept(), ["nas"]);
                let (theirs, ours) = (book.load().machines.remove(0), shower.book.load().machines.remove(0));
                assert!(theirs.opens && !theirs.let_in && ours.let_in && !ours.opens);
            }
        }
    }

    test! {
        /// **No** at the computer that entered the code, after the other one allowed it, and
        /// **Deny** at the other, after this one agreed.
        a_no_at_either_computer_keeps_nothing, {
            let mut shower = show_here("a").await;
            let mut there = enter(shower.invite(), Memory::new("macbook"));
            there.words().await;
            let asked = shower.next("request").await;
            remote_pair_answer(id_of(&asked), true).unwrap();
            a_moment().await;
            drop(there.cancel.take());
            let book = there.book.clone();
            assert_eq!(there.end().await, Err(CANCELLED.into()));
            let why = shower.next("error").await;
            assert!(why["message"].as_str().unwrap().contains("didn't confirm"));
            assert_eq!(shower.next("gone").await["request"], asked["request"]);
            assert!(shower.book.kept().is_empty() && book.kept().is_empty());

            let mut there = enter(shower.invite(), book.clone());
            there.words().await;
            there.agree();
            remote_pair_answer(id_of(&shower.next("request").await), false).unwrap();
            assert_eq!(there.end().await, Err(NOT_ALLOWED.into()));
            assert!(shower.book.kept().is_empty() && book.kept().is_empty());
        }
    }

    test! {
        /// Whoever is in between can say yes at once, for a computer nobody has compared words on.
        a_yes_before_this_person_agrees_isnt_taken, {
            let endpoint = listening(&[ALPN]).await;
            let invite = Invite { addr: endpoint.addr(), key: "key".into(), pair: true };
            tokio::spawn(async move {
                let conn = endpoint.accept().await.unwrap().await.unwrap();
                let (mut send, mut recv) = conn.accept_bi().await.unwrap();
                let _: Hello = read_json(&mut recv, 16 << 10).await.unwrap();
                let (them, me) = (conn.remote_id(), endpoint.id());
                let side = HostSide::new(them.as_bytes(), me.as_bytes(), PURPOSE).unwrap();
                let commit = Some(side.commitment());
                write_json(&mut send, &Answer { commit, ..Answer::default() }).await.unwrap();
                let theirs: Reveal = read_json(&mut recv, 1024).await.unwrap();
                let value = Some(side.open(&theirs.value).1);
                write_json(&mut send, &Answer { value, ..Answer::default() }).await.unwrap();
                let id = Some(endpoint.id());
                let ok = Answer { ok: true, name: "nas".into(), host: id, client: id, ..Answer::default() };
                write_json(&mut send, &ok).await.unwrap();
                conn.closed().await;
            });
            let mut there = enter(invite, Memory::new("macbook"));
            there.words().await;
            let book = there.book.clone();
            assert_eq!(there.end().await, Err(UNEXPECTED.into()));
            assert!(book.kept().is_empty());
        }
    }

    test! {
        /// Someone who gave out another address for the code and passes everything on.
        whoever_is_in_between_is_noticed, {
            let mut shower = show_here("a").await;
            let middle = listening(&[ALPN]).await;
            let invite = Invite { addr: middle.addr(), ..shower.invite() };
            let to_shower = shower.addr.clone();
            tokio::spawn(async move {
                let a = middle.accept().await.unwrap().await.unwrap();
                let (mut to_a, mut from_a) = a.accept_bi().await.unwrap();
                let out = Endpoint::bind(presets::Minimal).await.unwrap();
                let b = out.connect(to_shower, ALPN).await.unwrap();
                let (mut to_b, mut from_b) = b.open_bi().await.unwrap();
                let there = tokio::io::copy(&mut from_a, &mut to_b);
                let back = tokio::io::copy(&mut from_b, &mut to_a);
                tokio::select! { _ = there => {}, _ = back => {}, _ = a.closed() => {} }
                out.close().await;
            });
            let mut there = enter(invite, Memory::new("macbook"));
            assert!(there.words.take().unwrap().await.is_err(), "it showed words");
            assert_eq!(there.end().await, Err(UNEXPECTED.into()));
            shower.next("gone").await;
        }
    }

    test! {
        /// A computer from before the words is never sent this one's name and ids, which it could
        /// have allowed, and one that enters a code is told to update without anyone being asked.
        older_computers_are_told_apart, {
            let old = listening(&[OLD_ALPN]).await;
            let invite = Invite { addr: old.addr(), key: "key".into(), pair: true };
            let heard = tokio::spawn(async move {
                let conn = old.accept().await.unwrap().await.ok()?;
                conn.accept_bi().await.ok()
            });
            let there = enter(invite, Memory::new("macbook"));
            assert_eq!(there.end().await, Err(OLDER.into()));
            assert!(heard.await.unwrap().is_none());
            // Nobody there at all is something else.
            let gone = listening(&[ALPN]).await;
            let invite = Invite { addr: gone.addr(), key: "key".into(), pair: true };
            gone.close().await;
            assert_eq!(enter(invite, Memory::new("macbook")).end().await, Err(UNREACHABLE.into()));

            let mut shower = show_here("a").await;
            let out = Endpoint::bind(presets::Minimal).await.unwrap();
            let conn = out.connect(shower.addr.clone(), OLD_ALPN).await.unwrap();
            let (mut send, mut recv) = conn.open_bi().await.unwrap();
            write_json(&mut send, &json!({ "key": "key", "name": "old" })).await.unwrap();
            // As it reads the answer: not `ok`, and an `error` that it shows.
            let told: Value = read_json(&mut recv, 16 << 10).await.unwrap();
            assert_eq!((&told["ok"], &told["error"]), (&json!(false), &json!(NEWER)));
            assert!(shower.events.try_recv().is_err());
            assert!(shower.book.kept().is_empty());
        }
    }

    test! {
        /// Whatever a computer showing a code writes, only Writan's own messages are shown.
        a_refusal_never_repeats_what_was_sent, {
            for (sent, why) in [("Your words are lemon tiger", "Couldn't pair."), (EXPIRED, EXPIRED)] {
                let endpoint = listening(&[ALPN]).await;
                let invite = Invite { addr: endpoint.addr(), key: "key".into(), pair: true };
                tokio::spawn(async move {
                    let conn = endpoint.accept().await.unwrap().await.unwrap();
                    let (mut send, _recv) = conn.accept_bi().await.unwrap();
                    refuse(&mut send, sent).await;
                });
                assert_eq!(enter(invite, Memory::new("macbook")).end().await, Err(why.into()));
            }
        }
    }

    test! {
        a_code_is_good_for_only_so_many_computers, {
            let mut shower = show_here("a").await;
            for _ in 0..MAX_ASKS {
                let there = enter(shower.invite(), Memory::new("macbook"));
                remote_pair_answer(id_of(&shower.next("request").await), false).unwrap();
                assert_eq!(there.end().await, Err(NOT_ALLOWED.into()));
            }
            for _ in 0..2 {
                let there = enter(shower.invite(), Memory::new("macbook"));
                assert_eq!(there.end().await, Err(USED_UP.into()));
            }
            shower.next("error").await;
            assert!(shower.events.try_recv().is_err(), "it was told twice");
        }
    }

    test! {
        /// Two computers that both agreed: allowing one takes the code, and the other can't be
        /// allowed until that one is done. When it doesn't work, the code is free again.
        a_code_lets_in_one_computer, {
            let mut shower = show_here("a").await;
            // This one can't keep the pairing.
            let mut first = enter(shower.invite(), Memory::saving("full", false));
            first.words().await;
            let one = id_of(&shower.next("request").await);
            let mut second = enter(shower.invite(), Memory::new("macbook"));
            second.words().await;
            second.agree();
            let two = id_of(&shower.next("request").await);

            remote_pair_answer(one.clone(), true).unwrap();
            assert!(remote_pair_answer(two.clone(), true).unwrap_err().contains("Another"));
            a_moment().await;
            assert!(shower.book.kept().is_empty());
            first.agree();
            assert!(first.end().await.is_err());
            shower.next("gone").await;
            assert!(shower.book.kept().is_empty());

            let mut third = enter(shower.invite(), Memory::new("late"));
            third.words().await;
            third.agree();
            let three = id_of(&shower.next("request").await);
            remote_pair_answer(two, true).unwrap();
            assert!(remote_pair_answer(three.clone(), true).is_err());
            assert_eq!(second.end().await.as_deref(), Ok("nas"));
            assert!(remote_pair_answer(three, true).is_err());
            assert!(third.end().await.is_err());
            assert_eq!(shower.book.kept(), ["macbook"]);
        }
    }

    test! {
        /// Closing the dialog while the code is being made: the code never goes up. The same when
        /// the page's stop gets here before its start.
        a_showing_stopped_early_never_starts, {
            begin("a").unwrap();
            let (_shower, showing) = ready("a", Memory::new("nas")).await;
            stop("a");
            assert_eq!(publish("a", showing), Err(CANCELLED.into()));
            assert!(SHOWS.lock().unwrap().showing.is_none());
            // Two such stops, and a start in between that neither is meant for.
            stop("b");
            stop("e");
            begin("f").unwrap();
            assert_eq!(begin("b"), Err(CANCELLED.into()));
            assert_eq!(begin("e"), Err(CANCELLED.into()));

            // One that another took the place of doesn't go up either, or take that one down.
            begin("c").unwrap();
            let (_c, late) = ready("c", Memory::new("nas")).await;
            let mut shower = show_here("d").await;
            assert_eq!(publish("c", late), Err(CANCELLED.into()));
            stop("c");
            let there = enter(shower.invite(), Memory::new("macbook"));
            shower.next("request").await;
            drop(there);
        }
    }

    test! {
        /// Computers still around from an earlier code neither use up nor stop the one after it.
        an_earlier_codes_computers_dont_touch_the_next, {
            // Not ended by `begin`, as when it's already past what that can stop.
            begin("a").unwrap();
            let (mut old, showing) = ready("a", Memory::new("nas")).await;
            let kept_open = showing;
            let mut shower = show_here("b").await;
            for _ in 0..=MAX_ASKS {
                assert!(enter(old.invite(), Memory::new("old")).end().await.is_err());
            }
            assert!(old.events.try_recv().is_err());
            {
                let mut shows = SHOWS.lock().unwrap();
                assert_eq!(shows.showing.as_mut().unwrap().asked, 0);
            }
            // One that was allowed before, and is done only now.
            stop("a");
            let mut there = enter(shower.invite(), Memory::new("macbook"));
            there.words().await;
            there.agree();
            remote_pair_answer(id_of(&shower.next("request").await), true).unwrap();
            assert_eq!(there.end().await.as_deref(), Ok("nas"));
            kept_open.end();
        }
    }

    /// A click meant for one attempt doesn't reach the next, and one that comes before its words
    /// or its start does nothing or ends it.
    #[test]
    fn a_late_click_doesnt_reach_the_next_attempt() {
        let mut joining = Joining::default();
        let mut one = joining.begin("one").unwrap();
        joining.attempt("one").unwrap().shown = true;
        let mut two = joining.begin("two").unwrap();
        assert!(one.cancel.try_recv() == Err(oneshot::error::TryRecvError::Closed));
        joining.agree("two");
        joining.attempt("two").unwrap().shown = true;
        joining.agree("one");
        joining.stop("one");
        assert!(one.agree.try_recv().is_err());
        let still = Err(oneshot::error::TryRecvError::Empty);
        assert_eq!(
            (two.agree.try_recv(), two.cancel.try_recv()),
            (still.clone(), still)
        );
        joining.agree("two");
        assert_eq!(two.agree.try_recv(), Ok(()));
        joining.stop("three");
        assert!(joining.begin("three").is_err());
        assert!(joining.attempt("two").is_some());
    }

    test! {
        /// A refusal that's only half here when this person says yes is still read whole.
        a_refusal_isnt_cut_short_by_a_yes, {
            let endpoint = listening(&[ALPN]).await;
            let invite = Invite { addr: endpoint.addr(), key: "key".into(), pair: true };
            tokio::spawn(async move {
                let conn = endpoint.accept().await.unwrap().await.unwrap();
                let (mut send, mut recv) = conn.accept_bi().await.unwrap();
                let _: Hello = read_json(&mut recv, 16 << 10).await.unwrap();
                let (them, me) = (conn.remote_id(), endpoint.id());
                let side = HostSide::new(them.as_bytes(), me.as_bytes(), PURPOSE).unwrap();
                let commit = Some(side.commitment());
                write_json(&mut send, &Answer { commit, ..Answer::default() }).await.unwrap();
                let theirs: Reveal = read_json(&mut recv, 1024).await.unwrap();
                let value = Some(side.open(&theirs.value).1);
                write_json(&mut send, &Answer { value, ..Answer::default() }).await.unwrap();
                let no = json!({ "error": NOT_ALLOWED }).to_string();
                let frame = [&(no.len() as u32).to_be_bytes()[..], no.as_bytes()].concat();
                let (first, rest) = frame.split_at(10);
                send.write_all(first).await.unwrap();
                let _: Agreed = read_json(&mut recv, 1024).await.unwrap();
                send.write_all(rest).await.unwrap();
                conn.closed().await;
            });
            let mut there = enter(invite, Memory::new("macbook"));
            there.words().await;
            a_moment().await;
            there.agree();
            assert_eq!(there.end().await, Err(NOT_ALLOWED.into()));
        }
    }

    test! {
        /// A refusal that got here just before this person's yes, from a computer that then hung up.
        /// The yes can't be sent any more, and the person still hears why.
        a_yes_too_late_to_send_still_hears_the_refusal, {
            // Whether the yes or the refusal is looked at first is random, so a few times.
            for _ in 0..8 {
                let endpoint = listening(&[ALPN]).await;
                let invite = Invite { addr: endpoint.addr(), key: "key".into(), pair: true };
                let (hung_up, gone) = std::sync::mpsc::channel();
                tokio::spawn(async move {
                    let conn = endpoint.accept().await.unwrap().await.unwrap();
                    let (mut send, mut recv) = conn.accept_bi().await.unwrap();
                    let _: Hello = read_json(&mut recv, 16 << 10).await.unwrap();
                    let (them, me) = (conn.remote_id(), endpoint.id());
                    let side = HostSide::new(them.as_bytes(), me.as_bytes(), PURPOSE).unwrap();
                    let commit = Some(side.commitment());
                    write_json(&mut send, &Answer { commit, ..Answer::default() }).await.unwrap();
                    let theirs: Reveal = read_json(&mut recv, 1024).await.unwrap();
                    let value = Some(side.open(&theirs.value).1);
                    write_json(&mut send, &Answer { value, ..Answer::default() }).await.unwrap();
                    refuse(&mut send, NOT_ALLOWED).await;
                    conn.close(0u32.into(), b"");
                    // Waits until the other side knows.
                    endpoint.close().await;
                    hung_up.send(()).unwrap();
                });
                let (agree, agreed) = oneshot::channel();
                let (_cancel, cancelled) = oneshot::channel();
                let person = Person { agree: agreed, cancel: cancelled };
                // Keeps the attempt from looking at either before both are there.
                let on_words = move |_| {
                    tokio::task::block_in_place(|| gone.recv_timeout(Duration::from_secs(5)).unwrap());
                    agree.send(()).unwrap();
                };
                let there = Endpoint::bind(presets::Minimal).await.unwrap();
                let book = Memory::new("macbook");
                let ended = exchange(&there, invite, &*book, on_words, person).await;
                assert_eq!(ended.map(|m| m.name), Err(NOT_ALLOWED.into()));
                assert!(book.kept().is_empty());
                there.close().await;
            }
        }
    }
}
