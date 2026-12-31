//! The relay on the network: a WebSocket server at `ws://<this machine>:<port>/v1/<session>`.
//!
//! Each connection gets a thread (see `socket.rs`). The relay itself sits behind one lock, and
//! messages are queued to their connections while that lock is held, so every client sees ops
//! in the order the relay numbered them. Nothing here needs Tauri, so the standalone relay in
//! `src-tauri/relay` runs the same code.
//!
//! The standalone relay serves Writan's MCP server for AI agents on the same port (`mcp.rs`), for
//! the browser build: `/mcp/<token>` is plain HTTP, and `/bridge/<key>` is the page's WebSocket
//! that answers agents' tool calls. The relay listens on every interface, so unlike the app's
//! server its MCP address keeps a secret. The app serves MCP from `background.rs` instead.
//!
//! Join codes are looked up on it too: `GET /join/<code>`, and UDP broadcasts on
//! `codes::DISCOVERY_PORT` (see `codes.rs`).
//!
//! In the app, each session is also kept in a file while it's shared, and what the relay answers
//! waits until the changes before it are on disk (`keep.rs`).
//!
//! The app starts a server when the first document is shared, and drops it when nothing is
//! shared any more, which closes the port. Connections already open finish on
//! their own. The app's server takes WebSockets from this computer only (`Server::start_app`):
//! guests on other computers reach its relay through `p2p.rs`, which is encrypted.

use std::collections::HashMap;
use std::io;
use std::net::{Ipv4Addr, TcpListener, TcpStream, UdpSocket};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::Duration;

use iroh::EndpointId;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener as AsyncTcpListener, TcpStream as AsyncTcpStream};
use tokio::sync::{mpsc, watch};
use tokio::time::Instant;
use tungstenite::handshake::server::{ErrorResponse, Request, Response};
use tungstenite::http::StatusCode;
use tungstenite::protocol::WebSocketConfig;

use super::codes::{self, Found, SharedCodes};
use super::errands::{Errand, What, Whereabouts, NEWS};
use super::keep::{self, Done, Keeper};
use super::lost::{Answer, Ask, Goes, Lost};
use super::mcp::{self, Mcp, SharedMcp};
use super::p2p::id_of;
use super::paused::Paused;
use super::relay::{Bytes, ConnId, Next, Outgoing, Policy, Relay, Seat, Ways, AWAY, MAX_FRAME};
use super::socket::{pump, runtime, Cmd, Incoming};
use super::store::{Contents, Head, Note, OnDisk, OpenError, Record, Store, StoreError, Way};
use super::turns::{Keys, Place};

/// A connection must finish its handshake and send its hello within this long.
const HELLO_TIMEOUT: Duration = Duration::from_secs(10);

/// One session at a time goes on from its file, as its page and someone who comes for it can both want it to.
static OPENING: Mutex<()> = Mutex::new(());

/// How many more files a session gets when the disk was too slow for the one before.
const TRIES: u32 = 5;

/// How long a session that went on for whoever came to it waits for this person's own page.
const OPENS: Duration = Duration::from_secs(if cfg!(test) { 3600 } else { 10 });

/// How long someone has to answer whether they can have a session.
const ANSWERS: Duration = Duration::from_secs(if cfg!(test) { 3600 } else { 8 });

struct State {
    me: Weak<Mutex<State>>,
    relay: Relay,
    queues: HashMap<ConnId, mpsc::UnboundedSender<Cmd>>,
    next: ConnId,
    keep: Option<Keep>,
    /// The sessions this computer is in as a guest, which their holder can be lost from.
    lost: Option<Arc<Mutex<Lost>>>,
}

/// Makes a session's file.
type Create = dyn Fn(&Head, &[u8]) -> Result<Store, OpenError> + Send + Sync;

/// The sessions' files (`keep.rs`), while there are any.
struct Keep {
    create: Arc<Create>,
    /// Where those go that are paused.
    paused: Arc<Paused>,
    /// The longest anything waits for the disk, and how many bytes may.
    limit: Duration,
    most: usize,
    sessions: HashMap<String, Keeper>,
    state: Weak<Mutex<State>>,
    runtime: tokio::runtime::Handle,
}

impl Keep {
    /// What hears from the store's thread how each of a session's records went.
    fn done(state: &Weak<Mutex<State>>, session: &str) -> impl Fn(u64) -> Done {
        let (state, session) = (state.clone(), session.to_owned());
        move |n| {
            let (state, session) = (state.clone(), session.clone());
            Box::new(move |result| {
                if let Some(state) = state.upgrade() {
                    state.lock().unwrap().kept(&session, n, result);
                }
            })
        }
    }
}

impl State {
    /// Queues the relay's answers. Called with the lock held, which keeps ops in order.
    fn dispatch(&mut self, out: Vec<Outgoing>) {
        for o in out {
            match o {
                Outgoing::Send(conn, text) => {
                    if let Some(q) = self.queues.get(&conn) {
                        let _ = q.send(Cmd::Text(text));
                    }
                }
                Outgoing::SendBinary(conn, data) => {
                    if let Some(q) = self.queues.get(&conn) {
                        let _ = q.send(Cmd::Binary(data));
                    }
                }
                Outgoing::Close(conn) => {
                    if let Some(q) = self.queues.remove(&conn) {
                        let _ = q.send(Cmd::Close);
                    }
                }
                // Without a file there's nowhere for it.
                Outgoing::Note(_) => {}
            }
        }
    }

    /// Hands the relay something from `conn`, and sends what it answers, or keeps that back until
    /// the session's file has what it rests on.
    fn run(&mut self, conn: ConnId, f: impl FnOnce(&mut Relay) -> Vec<Outgoing>) {
        let session = self.relay.session_of(conn);
        let session = session.map(str::to_owned);
        let out = f(&mut self.relay);
        match session {
            Some(session) => self.pass(&session, out),
            None => self.dispatch(out),
        }
    }

    /// A connection ended.
    fn gone(&mut self, conn: ConnId) {
        self.queues.remove(&conn);
        for keeper in self.keep.iter_mut().flat_map(|k| k.sessions.values_mut()) {
            keeper.forget(conn);
        }
        self.run(conn, |relay| relay.disconnect(conn));
    }

    /// Has something happen in a session after a while, if there's reason to by then.
    fn after(
        &self,
        wait: Duration,
        session: &str,
        f: impl FnOnce(&mut Relay, &str) -> Vec<Outgoing> + Send + 'static,
    ) {
        let (state, session) = (self.me.clone(), session.to_owned());
        runtime().spawn(async move {
            tokio::time::sleep(wait).await;
            if let Some(state) = state.upgrade() {
                let mut state = state.lock().unwrap();
                let out = f(&mut state.relay, &session);
                state.pass(&session, out);
            }
        });
    }

    fn pass(&mut self, session: &str, mut out: Vec<Outgoing>) {
        out.extend(self.relay.tell_next(session));
        for client in self.relay.missing_since(session) {
            self.after(AWAY, session, move |relay, id| relay.is_gone(id, &client));
        }
        if let Some(lock) = self.relay.asks_since(session) {
            self.after(ANSWERS, session, move |relay, id| {
                relay.took_too_long(id, &lock)
            });
        }
        let Some(keep) = &mut self.keep else {
            self.dispatch(out);
            return self.leave(session);
        };
        if !self.relay.has_session(session) {
            if let Some(mut keeper) = keep.sessions.remove(session) {
                let (store, waited) = keeper.give_up();
                match store {
                    Some(store) if self.relay.is_paused(session) => {
                        keep.paused.put_away(session, store);
                    }
                    store => keep::remove(store),
                }
                self.dispatch(keep::after_the_end(waited));
            }
            return self.dispatch(out);
        }
        if !keep.sessions.contains_key(session) && !self.open(session) {
            return self.dispatch(out);
        }
        let keep = self.keep.as_mut().expect("checked above");
        let keeper = keep.sessions.get_mut(session).expect("made above");
        let done = Keep::done(&keep.state, session);
        let mut added = Ok(());
        for (h, entry) in self.relay.changes(session, keeper.entries()) {
            added = added.and_then(|()| keeper.change(&h, entry, &done));
        }
        let mut rest = Vec::with_capacity(out.len());
        for o in out {
            match o {
                Outgoing::Note(note) => {
                    added = added.and_then(|()| keeper.add(Record::Note(note), &done));
                }
                o => rest.push(o),
            }
        }
        let ready = keeper.pass(rest);
        if keeper.bytes() > keep.most {
            added = added.and(Err(StoreError::Slow));
        }
        let watch = keeper.waited().is_some() && !std::mem::replace(&mut keeper.watched, true);
        if watch {
            let watching = watch_disk(keep.state.clone(), session.to_owned(), keep.limit);
            keep.runtime.spawn(watching);
        }
        self.dispatch(ready);
        if let Err(e) = added {
            self.unkept(session, &e);
        }
        self.leave(session);
    }

    /// Lets go of a session that someone else has now, once its file says so and everyone has heard.
    fn leave(&mut self, session: &str) {
        let keeper = self.keep.as_ref().and_then(|k| k.sessions.get(session));
        if self.relay.is_leaving(session) && keeper.is_none_or(|k| k.waited().is_none()) {
            let out = self.relay.has_left(session);
            self.pass(session, out);
            NEWS.notify_one();
        }
    }

    /// Starts making a session's file, once the host has brought the document.
    fn open(&mut self, session: &str) -> bool {
        let Some(keep) = &mut self.keep else {
            return false;
        };
        let Some((head, opening)) = self.relay.head(session) else {
            return false;
        };
        let mut keeper = Keeper::new();
        // It can have had a code before it had the document.
        let ways = self.relay.ways(session);
        for internet in [(ways.internet, true), (ways.nearby, false)]
            .into_iter()
            .filter_map(|(has, internet)| has.then_some(internet))
        {
            let done = Keep::done(&keep.state, session);
            let _ = keeper.add(Record::Note(Note::Way { internet }), done);
        }
        keep.sessions.insert(session.to_owned(), keeper);
        let (create, state) = (keep.create.clone(), keep.state.clone());
        keep::spawn(move || make_file(&*create, &state, &head, &opening));
        true
    }

    /// A session's file was made, or couldn't be. Returns it when it's no use any more: the
    /// session ended, or went on without one.
    fn made(&mut self, head: &Head, made: Result<Store, OpenError>) -> Option<Store> {
        let session = &head.session;
        let store = match made {
            Ok(store) => store,
            Err(e) => {
                let e = match e {
                    OpenError::Io(e) => StoreError::from(&e),
                    e => StoreError::Io(io::ErrorKind::Other, format!("{e:?}")),
                };
                self.unkept(session, &e);
                return None;
            }
        };
        let keep = self.keep.as_mut();
        let Some((keeper, done)) = keep.and_then(|k| {
            let done = Keep::done(&k.state, session);
            let keeper = k.sessions.get_mut(session)?;
            keeper.is_opening().then_some((keeper, done))
        }) else {
            return Some(store);
        };
        let opened = keeper.opened(store, done);
        let again = keeper.before > 0;
        self.relay.set_kept(session, true);
        let host = self.relay.host_conn(session).filter(|_| again);
        self.kept(session, 1, opened);
        if let Some(host) = host {
            self.dispatch(vec![Outgoing::Send(host, r#"{"t":"kept"}"#.into())]);
        }
        None
    }

    /// Record `n` of a session is on disk, or isn't known to be.
    fn kept(&mut self, session: &str, n: u64, result: Result<(), StoreError>) {
        if let Err(e) = result {
            return self.unkept(session, &e);
        }
        let keep = self.keep.as_mut();
        if let Some(keeper) = keep.and_then(|k| k.sessions.get_mut(session)) {
            let ready = keeper.kept(n);
            self.dispatch(ready);
            self.leave(session);
        }
    }

    /// What to do once the file that was given up on is gone. After a disk that was only slow, a new one is
    /// made: a computer that's busy for a moment, as when sharing starts, shouldn't cost all of it.
    fn again(
        state: &Weak<Mutex<State>>,
        session: &str,
        e: &StoreError,
    ) -> impl FnOnce() + Send + 'static {
        let (state, session, slow) = (state.clone(), session.to_owned(), *e == StoreError::Slow);
        move || {
            if let Some(state) = state.upgrade().filter(|_| slow) {
                state.lock().unwrap().keep_again(&session);
            }
        }
    }

    fn keep_again(&mut self, session: &str) {
        let Some(keep) = &mut self.keep else { return };
        let Some(before) = keep
            .sessions
            .get(session)
            .filter(|k| k.is_off())
            .map(|k| k.before)
        else {
            return;
        };
        // Each time, everyone may have waited for it.
        if before == TRIES || !self.relay.has_session(session) {
            return;
        }
        keep.sessions.remove(session);
        if !self.open(session) {
            return;
        }
        let keep = self.keep.as_mut().expect("checked above");
        let keeper = keep.sessions.get_mut(session).expect("made above");
        keeper.before = before + 1;
        for note in self.relay.notes(session) {
            // (While the file is made nothing can fail.)
            let _ = keeper.add(Record::Note(note), Keep::done(&keep.state, session));
        }
        self.pass(session, Vec::new());
    }

    /// Goes on sharing without a file, and tells the host's page.
    fn unkept(&mut self, session: &str, e: &StoreError) {
        let Some(keep) = &mut self.keep else { return };
        let Some(keeper) = keep.sessions.get_mut(session).filter(|k| !k.is_off()) else {
            return;
        };
        let leaves = self.relay.is_leaving(session);
        if leaves && *e == StoreError::Slow {
            // Nothing else is on its way, and until it's there nobody hears that it's somewhere else.
            return;
        }
        let (store, mut out) = keeper.give_up();
        if leaves {
            keep::remove(store);
            self.relay.set_kept(session, false);
            let out = self.relay.cannot_leave(session);
            keep.sessions.remove(session);
            return self.dispatch(out);
        }
        let after = Self::again(&keep.state, session, e);
        keep::remove_and(store, after);
        self.relay.set_kept(session, false);
        if let Some(host) = self.relay.host_conn(session) {
            let text = serde_json::json!({ "t": "unkept", "why": keep::why(e) });
            out.push(Outgoing::Send(host, text.to_string().into()));
        }
        self.dispatch(out);
        self.leave(session);
    }
}

/// Makes a session's file, on a thread of its own, and gives it to the session. If that ended, or
/// went on without one meanwhile, the file goes again. It took that long, and may not the next time.
fn make_file(create: &Create, state: &Weak<Mutex<State>>, head: &Head, opening: &Bytes) {
    let made = create(head, opening);
    let unused = match state.upgrade() {
        Some(state) => state.lock().unwrap().made(head, made),
        None => made.ok(),
    };
    if let Some(store) = unused {
        let after = State::again(state, &head.session, &StoreError::Slow);
        if store.end().delete().is_ok() {
            after();
        }
    }
}

/// Gives up on a session's file when something has waited for it too long.
async fn watch_disk(state: Weak<Mutex<State>>, session: String, limit: Duration) {
    loop {
        tokio::time::sleep(limit / 4).await;
        let Some(state) = state.upgrade() else { return };
        let mut s = state.lock().unwrap();
        let keep = s.keep.as_mut();
        let Some(keeper) = keep.and_then(|k| k.sessions.get_mut(&session)) else {
            return;
        };
        match keeper.waited() {
            None => {
                keeper.watched = false;
                return;
            }
            Some(waited) if waited >= limit => return s.unkept(&session, &StoreError::Slow),
            Some(_) => {}
        }
    }
}

type Shared = Arc<Mutex<State>>;

/// Lets connections that aren't WebSockets (`p2p.rs`) into the relay.
#[derive(Clone)]
pub struct RelayBridge {
    state: Shared,
}

impl RelayBridge {
    /// Whether this is the same relay's.
    pub fn is(&self, other: &RelayBridge) -> bool {
        Arc::ptr_eq(&self.state, &other.state)
    }

    pub fn connect_async(&self, session: &str) -> (ConnId, mpsc::UnboundedReceiver<Cmd>) {
        self.connect_guest(session, None)
    }

    /// See `Relay::connect_guest`.
    pub fn connect_guest(
        &self,
        session: &str,
        seat: Option<String>,
    ) -> (ConnId, mpsc::UnboundedReceiver<Cmd>) {
        let (tx, rx) = mpsc::unbounded_channel();
        let mut s = self.state.lock().unwrap();
        let conn = s.next;
        s.next += 1;
        s.queues.insert(conn, tx);
        s.relay.connect_guest(conn, session, seat);
        (conn, rx)
    }

    /// See `Relay::let_in`. False when the session has ended.
    pub fn let_in(&self, session: &str, seat: &str, name: &str) -> bool {
        let mut s = self.state.lock().unwrap();
        let out = s.relay.let_in(session, seat, name);
        s.pass(session, out);
        s.relay.has_session(session)
    }

    /// See `Relay::seat`.
    pub fn seat(&self, session: &str, seat: &str) -> Option<Seat> {
        let s = self.state.lock().unwrap();
        s.relay.seat(session, seat).cloned()
    }

    /// Why a session can't be joined that has no code or ways in here: it's paused, or was a moment
    /// ago and is on its way back. Or there's no such session.
    pub fn why_not(&self, session: &str) -> &'static str {
        let s = self.state.lock().unwrap();
        if s.relay.is_paused(session) || s.relay.has_session(session) {
            "paused"
        } else {
            "no-session"
        }
    }

    /// Whether nobody gets in with this seat (its hash), of a session that isn't open here ([`Paused::refuses`]).
    pub fn refuses(&self, session: &str, seat: &str) -> bool {
        let is_open = self.state.lock().unwrap().relay.has_session(session);
        !is_open && self.paused().is_some_and(|p| p.refuses(session, seat))
    }

    /// See `Relay::moved_to`.
    pub fn moved_to(&self, session: &str, seat: &str) -> Option<Place> {
        self.state.lock().unwrap().relay.moved_to(session, seat)
    }

    fn paused(&self) -> Option<Arc<Paused>> {
        let state = self.state.lock().unwrap();
        state.keep.as_ref().map(|k| k.paused.clone())
    }

    /// Someone says where a session is, which can mean that it's here from now on ([`Paused::hear`]), or not any more. What
    /// this computer knows of it then, and whether that's news. Waits for the disk.
    pub fn hear(&self, session: &str, place: &Place, by_holder: bool) -> (Whereabouts, bool) {
        let here = {
            let mut state = self.state.lock().unwrap();
            let turn = state.relay.at(session).map(|at| at.turn);
            turn.map(|turn| {
                let Some(out) = state.relay.is_elsewhere(session, place) else {
                    return (turn, false);
                };
                state.pass(session, out);
                let at = state.relay.at(session).filter(|at| at.turn > place.turn);
                (at.map_or(place.turn, |at| at.turn), true)
            })
        };
        match here {
            Some((turn, true)) if turn > place.turn => {
                // Its owner has it in a later turn now. Nobody hears that before it's on disk.
                self.is_written(session);
                NEWS.notify_one();
                return (Whereabouts::Here(turn), false);
            }
            Some((turn, false)) => return (Whereabouts::Here(turn), false),
            Some((turn, true)) => {
                // Its file can have something to bring there, which is only known once it's closed.
                self.wait(|state| state.relay.has_session(session));
                return (Whereabouts::There(turn), true);
            }
            None => {}
        }
        // Someone who's in it may only have a copy.
        let lost = self.lost();
        let told = lost.is_some_and(|l| l.lock().unwrap().is_told(session, place));
        if told {
            NEWS.notify_one();
        }
        let Some(paused) = self.paused() else {
            return (Whereabouts::Unclear, told);
        };
        let (known, news) = paused.hear(session, place, by_holder);
        if news {
            let passed = paused.passed_on(session);
            let mut state = self.state.lock().unwrap();
            // Whoever comes here for it is sent on.
            let passed = passed.map(|passed| (session.to_owned(), passed));
            state.relay.were_passed(passed);
            if matches!(known, Whereabouts::Here(_)) && !state.relay.has_session(session) {
                state.relay.is_back(session);
            }
            NEWS.notify_one();
        }
        let known = match known {
            Whereabouts::Unknown if told => Whereabouts::There(place.turn),
            known => known,
        };
        (known, news || told)
    }

    fn lost(&self) -> Option<Arc<Mutex<Lost>>> {
        self.state.lock().unwrap().lost.clone()
    }

    /// Waits until everything that was said in a session is in its file.
    fn is_written(&self, session: &str) {
        self.wait(|state| {
            let keep = state.keep.as_ref().and_then(|k| k.sessions.get(session));
            keep.is_some_and(|k| k.waited().is_some())
        });
    }

    /// Waits for as long as something is so, or a slow disk gets.
    fn wait(&self, is_so: impl Fn(&State) -> bool) {
        for _ in 0..200 {
            if !is_so(&self.state.lock().unwrap()) {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    /// Whether whoever comes from an address was in a session ([`Known::was_in`]). Waits for the disk.
    fn was_in(
        &self,
        session: &str,
        from: EndpointId,
        place: Option<&Place>,
        next: Option<&Next>,
    ) -> bool {
        let mut known = self.state.lock().unwrap().relay.knows(session);
        if let Some(paused) = self.paused() {
            known.add(paused.knows(session));
        }
        if let Some(lost) = self.lost() {
            known.add(lost.lock().unwrap().knows(session));
        }
        let roster = next.and_then(|n| n.roster.as_ref());
        known.was_in(session, from, place, roster, id_of)
    }

    /// Someone lost the holder of a session, and asks whether they can go on ([`Lost::is_asked`]). `from` is their address,
    /// and `now` the time. Waits for the disk.
    pub fn is_asked(&self, ask: &Ask, from: EndpointId, now: u64) -> Answer {
        if !self.was_in(&ask.session, from, None, ask.next.as_ref()) {
            return Answer::No;
        }
        let there = |at: &Place| {
            // Whoever comes there has a seat of their own.
            let place = Place {
                pass: String::new(),
                seat: String::new(),
                ..at.clone()
            };
            (at.turn > ask.from).then_some(Answer::There(place))
        };
        if let Some(at) = self.state.lock().unwrap().relay.at(&ask.session) {
            // It's lost only to them.
            return there(at).unwrap_or(Answer::Here);
        }
        let paused = self.paused().and_then(|p| p.at(&ask.session));
        if let Some(answer) = paused.as_ref().and_then(there) {
            return answer;
        }
        let lost = self.lost();
        lost.map_or(Answer::No, |l| l.lock().unwrap().is_asked(ask, from, now))
    }

    /// Goes on with a session that was lost ([`Paused::go_on`]). Waits for the disk.
    pub fn go_on_without(
        &self,
        goes: &Goes,
        copy: Contents,
        home: Option<Way>,
    ) -> Result<(), OpenError> {
        self.paused()
            .ok_or(OpenError::None)?
            .go_on(goes, copy, home)?;
        if let Some(lost) = self.lost() {
            lost.lock().unwrap().has(&goes.session);
        }
        self.state.lock().unwrap().relay.is_back(&goes.session);
        NEWS.notify_one();
        Ok(())
    }

    /// Someone who could have a session, and has a seat there (its hash), comes for one that's on this computer, but not
    /// open. It goes on for them then, and is handed on unless this person opens it soon. `me` is where they reached this
    /// computer. Its token, or `None` when it isn't open. Waits for the disk.
    pub fn wake(&self, session: &str, seat: &str, me: Option<String>) -> Option<String> {
        let _one = OPENING.lock().unwrap();
        let waits = self.paused().is_some_and(|p| p.is_for(session, seat));
        if waits && self.open_paused(session, None, true).is_ok() {
            // Without that it can't sign that it passes it on.
            if let Some(me) = me {
                self.is_at(session, me);
            }
            let mut state = self.state.lock().unwrap();
            state.relay.is_alone(session, true);
            state.after(OPENS, session, |relay, id| relay.nobody_opened(id));
        }
        let state = self.state.lock().unwrap();
        state.relay.local(session).map(|(token, _)| token)
    }

    /// Whom this computer has to tell something about a session (`errands.rs`). Waits for the disk.
    pub fn errands(&self) -> Vec<Errand> {
        let mut all = self.paused().map(|p| p.errands()).unwrap_or_default();
        let (open, went_on) = {
            let state = self.state.lock().unwrap();
            (state.relay.others(), state.relay.went())
        };
        all.extend(went_on);
        all.extend(open.into_iter().map(|(session, home, place)| Errand {
            session,
            to: home.invite,
            place,
            what: What::Has,
            seat: home.seat,
        }));
        all
    }

    /// Where a session is that someone said was at `place`, when this computer knows of a later turn. With no seat of theirs
    /// there. `from` is their address: only who was in it hears that. Or they have a `seat` here (its hash), as someone with
    /// one from before the owner's newest number shows nothing with the rest. Waits for the disk.
    pub fn later(
        &self,
        session: &str,
        place: &Place,
        from: EndpointId,
        seat: &str,
    ) -> Option<Place> {
        let here = self.state.lock().unwrap().relay.at(session).cloned();
        // An owner who has it can sign that anew. There's nobody else in that, so anyone may hear it.
        let owners = self.state.lock().unwrap().relay.says_its_here(session);
        if let Some(owners) = owners {
            return Some(owners).filter(|at| at.turn > place.turn);
        }
        let at = here.or_else(|| self.paused()?.where_now(session))?;
        let at = Place {
            pass: String::new(),
            seat: String::new(),
            ..at
        };
        let at = Some(at).filter(|at| at.turn > place.turn)?;
        if self.was_in(session, from, Some(place), None) {
            return Some(at);
        }
        let moved = self.moved_to(session, seat);
        moved.filter(|at| at.turn > place.turn)
    }

    /// Whoever an errand was to knows this of the session, and that it's at `later` by now. Waits for the disk.
    pub fn told(&self, errand: &Errand, known: &Whereabouts, later: Option<&Place>) {
        if let Some(later) = later {
            self.hear(&errand.session, later, true);
        }
        match (errand.what, known) {
            (What::Passed, Whereabouts::Here(turn) | Whereabouts::There(turn))
                if *turn >= errand.place.turn =>
            {
                if let Some(paused) = self.paused() {
                    paused.is_known(&errand.session, errand.place.turn);
                }
            }
            // Its owner ended it.
            (What::Has, Whereabouts::Unknown) => self.end_session(&errand.session),
            _ => {}
        }
    }

    /// Where others can reach this computer for a session that's open here.
    pub fn is_at(&self, session: &str, to: String) {
        let mut state = self.state.lock().unwrap();
        let out = state.relay.is_at(session, to);
        state.pass(session, out);
    }

    /// See `Relay::end_session`. One that isn't open goes too.
    fn end_session(&self, session: &str) {
        let paused = {
            let mut state = self.state.lock().unwrap();
            let is_open = state.relay.has_session(session);
            let out = state.relay.end_session(session);
            state.pass(session, out);
            state
                .keep
                .as_ref()
                .map(|k| k.paused.clone())
                .filter(|_| !is_open)
        };
        if let Some(paused) = paused {
            let _ = paused.answer(session, true);
        }
    }

    pub fn is_paused(&self, session: &str) -> bool {
        self.state.lock().unwrap().relay.is_paused(session)
    }

    pub fn has_session(&self, session: &str) -> bool {
        self.state.lock().unwrap().relay.has_session(session)
    }

    pub fn handle(&self, conn: ConnId, text: &str) {
        let mut s = self.state.lock().unwrap();
        s.run(conn, |relay| relay.handle(conn, text));
    }

    pub fn handle_binary(&self, conn: ConnId, frame: &[u8]) {
        let mut s = self.state.lock().unwrap();
        s.run(conn, |relay| relay.handle_binary(conn, frame));
    }

    pub fn disconnect(&self, conn: ConnId) {
        let mut s = self.state.lock().unwrap();
        s.gone(conn);
    }

    /// As when the computer stops: nothing that happens from now on is written.
    #[cfg(test)]
    pub fn stop(&self) {
        self.settle();
        let mut state = self.state.lock().unwrap();
        let keepers = state.keep.iter_mut().flat_map(|k| k.sessions.drain());
        let stores: Vec<_> = keepers.filter_map(|(_, mut k)| k.give_up().0).collect();
        state.keep = None;
        state.queues.clear();
        // What's written last says so to the state.
        drop(state);
        for store in stores {
            let _ = store.close().wait();
        }
        // And nothing here has a file open any more.
        keep::settle(keep::LIMIT);
    }

    /// What was asked for so far is on disk, and everyone heard what waited for that.
    #[cfg(test)]
    pub fn settle(&self) {
        let waits = |k: &Keeper| k.is_opening() || k.waited().is_some();
        let until = std::time::Instant::now() + keep::LIMIT;
        while std::time::Instant::now() < until {
            let state = self.state.lock().unwrap();
            let keep = state.keep.as_ref();
            if !keep.is_some_and(|k| k.sessions.values().any(waits)) {
                return;
            }
            drop(state);
            std::thread::sleep(Duration::from_micros(20));
        }
        panic!("the disk takes too long");
    }

    /// As if everything a session waits for took too long.
    #[cfg(test)]
    pub fn time_out(&self, session: &str) {
        let mut state = self.state.lock().unwrap();
        let out = match state.relay.asks(session) {
            Some(lock) => state.relay.took_too_long(session, &lock),
            None => state.relay.nobody_opened(session),
        };
        state.pass(session, out);
    }

    /// See `Relay::at`, `Relay::changes` and whether anything is held back.
    #[cfg(test)]
    pub fn serves(&self, session: &str) -> Option<(u64, Vec<String>, bool)> {
        let state = self.state.lock().unwrap();
        let at = state.relay.at(session)?.turn;
        let changes = state.relay.changes(session, 0);
        let changes = changes.map(|(_, entry)| entry.get().to_owned()).collect();
        Some((at, changes, state.relay.holds_back(session)))
    }

    #[cfg(test)]
    pub fn at_for_tests(&self, session: &str) -> Option<Place> {
        self.state.lock().unwrap().relay.at(session).cloned()
    }

    /// See [`Server::resume`].
    fn go_on(&self, session: &str, file: Option<(&str, &str)>) -> Result<Resumed, OpenError> {
        let _one = OPENING.lock().unwrap();
        // It may have gone on already, for others who came (`wake`).
        if self.paused().is_some_and(|p| p.is_opened(session)) {
            self.state.lock().unwrap().relay.is_alone(session, false);
            if let Some(resumed) = self.is_open(session) {
                return Ok(resumed);
            }
        }
        self.open_paused(session, file, false)
    }

    /// What a session that's open here is joined with.
    fn is_open(&self, session: &str) -> Option<Resumed> {
        let state = self.state.lock().unwrap();
        let (head, _) = state.relay.head(session)?;
        Some(Resumed {
            token: head.token,
            host_key: head.host_key,
            name: head.name,
            kind: head.kind,
            saved: None,
            has_file: head.path.is_some(),
            ways: state.relay.ways(session),
        })
    }

    /// Goes on with a session from its file. `alone`: this person didn't ask for it.
    fn open_paused(
        &self,
        session: &str,
        file: Option<(&str, &str)>,
        alone: bool,
    ) -> Result<Resumed, OpenError> {
        // Reads the file, so not with the relay's lock held.
        let paused = self.paused().ok_or(OpenError::None)?;
        let (store, mut contents) = paused.take(session, alone)?;
        let outline = contents.outline();
        contents.head.name = outline.name();
        if let Some(offer) = outline.offer() {
            contents.head.token.clone_from(&offer.token);
            contents.head.host_key.clone_from(&offer.host_key);
        }
        let on_disk = file.map_or(OnDisk::Changed, |(path, sha)| {
            let is = |p: &str| super::paused::same_file(p.as_ref(), path.as_ref());
            outline.on_disk(is, Some(sha))
        });
        // Known by its bytes, but without what wasn't saved when sharing started.
        let lacks = file.is_some_and(|(_, sha)| outline.as_opened(Some(sha)));
        let mut resumed = Resumed {
            token: contents.head.token.clone(),
            host_key: contents.head.host_key.clone(),
            name: contents.head.name.clone(),
            kind: contents.head.kind.clone(),
            saved: None,
            has_file: outline.path().is_some(),
            ways: Ways::default(),
        };
        let mut state = self.state.lock().unwrap();
        state.relay.resume(contents);
        resumed.ways = state.relay.ways(session);
        let entries = state.relay.changes(session, 0).count();
        let keep = state.keep.as_mut().expect("checked above");
        let mut keeper = Keeper::resumed(store, entries);
        let mut noted = Ok(());
        resumed.saved = match on_disk {
            OnDisk::Holds(seq) => Some(seq),
            OnDisk::Unnoted(seq, note) => {
                let done = Keep::done(&keep.state, session);
                noted = keeper.add(Record::Note(note), done);
                (!lacks).then_some(seq)
            }
            OnDisk::Before | OnDisk::Changed => None,
        };
        keep.sessions.insert(session.to_owned(), keeper);
        if let Err(e) = noted {
            state.unkept(session, &e);
        }
        Ok(resumed)
    }
}

/// A session that goes on, for its host's page.
#[derive(Debug, Clone, PartialEq)]
pub struct Resumed {
    pub token: String,
    pub host_key: String,
    /// The document's.
    pub name: String,
    pub kind: String,
    /// How many of the changes the document's file has. `None` when something else changed it, or
    /// it lacks what wasn't saved when sharing started.
    pub saved: Option<u64>,
    /// Whether the document has ever had a file.
    pub has_file: bool,
    pub ways: Ways,
}

/// A running relay server. Dropping it stops accepting connections.
pub struct Server {
    state: Shared,
    mcp: SharedMcp,
    codes: SharedCodes,
    port: u16,
    /// The port other computers find it at, while it's open to them.
    network: Option<u16>,
    stop: Arc<AtomicBool>,
    stop_tx: watch::Sender<bool>,
    accept_done: Vec<std::sync::mpsc::Receiver<()>>,
    discovering: Option<JoinHandle<()>>,
}

impl Server {
    /// Listens on every interface, on the first of `ports` that's free (0 lets the system pick).
    pub fn start(policy: Policy, ports: &[u16]) -> io::Result<Server> {
        let mut server = Self::new(policy);
        server.port = server.listen(Ipv4Addr::UNSPECIFIED, ports, true)?;
        server.network = Some(server.port);
        server.discover();
        Ok(server)
    }

    /// The app's server: `start` with `Policy::Registered`, whose relay takes WebSockets only
    /// from this computer. Join codes are still looked up from the network.
    pub fn start_app(ports: &[u16]) -> io::Result<Server> {
        let mut server = Self::new(Policy::Registered);
        server.port = server.listen(Ipv4Addr::UNSPECIFIED, ports, false)?;
        server.network = Some(server.port);
        server.discover();
        Ok(server)
    }

    /// The app's server while this person shares nothing themselves, but has a session for someone else or may get
    /// one: only this computer reaches it. Windows asks about its firewall otherwise, out of nowhere.
    pub fn start_here() -> io::Result<Server> {
        let mut server = Self::new(Policy::Registered);
        server.port = server.listen(Ipv4Addr::LOCALHOST, &[0], false)?;
        Ok(server)
    }

    /// Has other computers find it too, for its codes, as [`Server::start_app`].
    pub fn open_to_network(&mut self, ports: &[u16]) -> io::Result<()> {
        if self.network.is_none() {
            self.network = Some(self.listen(Ipv4Addr::UNSPECIFIED, ports, false)?);
            self.discover();
        }
        Ok(())
    }

    fn new(policy: Policy) -> Server {
        let state = Arc::new_cyclic(|me| {
            Mutex::new(State {
                me: me.clone(),
                relay: Relay::new(policy),
                queues: HashMap::new(),
                next: 1,
                keep: None,
                lost: None,
            })
        });
        Server {
            state,
            mcp: Arc::new(Mutex::new(None)),
            codes: Arc::default(),
            port: 0,
            network: None,
            stop: Arc::new(AtomicBool::new(false)),
            stop_tx: watch::channel(false).0,
            accept_done: Vec::new(),
            discovering: None,
        }
    }

    /// Listens on the first of `ports` that's free, and says which.
    fn listen(&mut self, ip: Ipv4Addr, ports: &[u16], remote: bool) -> io::Result<u16> {
        let mut last = io::Error::new(io::ErrorKind::InvalidInput, "no port to try");
        let listener = ports
            .iter()
            .find_map(|&port| match TcpListener::bind((ip, port)) {
                Ok(l) => Some(l),
                Err(e) => {
                    last = e;
                    None
                }
            })
            .ok_or(last)?;
        let port = listener.local_addr()?.port();
        listener.set_nonblocking(true)?;
        let rt = runtime();
        let async_listener = {
            let _enter = rt.enter();
            AsyncTcpListener::from_std(listener)?
        };
        let (done_tx, done_rx) = std::sync::mpsc::sync_channel(1);
        rt.spawn(accept(
            async_listener,
            self.state.clone(),
            self.mcp.clone(),
            self.codes.clone(),
            remote,
            self.stop_tx.subscribe(),
            done_tx,
        ));
        self.accept_done.push(done_rx);
        Ok(port)
    }

    /// Answers lookups of its codes over UDP too. Without the port (something else has it), they're still found over
    /// TCP.
    fn discover(&mut self) {
        let socket = UdpSocket::bind(("0.0.0.0", codes::DISCOVERY_PORT)).ok();
        self.discovering = socket.and_then(|socket| {
            let (codes, stop) = (self.codes.clone(), self.stop.clone());
            std::thread::Builder::new()
                .name("collab-discovery".into())
                .spawn(move || codes::serve_udp(socket, codes, stop))
                .ok()
        });
    }

    /// The port other computers find it at, or this one's while they don't.
    pub fn network_port(&self) -> u16 {
        self.network.unwrap_or(self.port)
    }

    pub fn port(&self) -> u16 {
        self.port
    }

    /// Keeps every session shared from now on in a file (`keep.rs`), and those that are paused in
    /// `paused`. Whoever asks for one of these hears so.
    pub fn keep_files(&self, paused: Arc<Paused>) {
        let root = paused.root().to_owned();
        let (before, passed) = (paused.ids(), paused.passed());
        self.keep_with(keep::LIMIT, keep::MOST, paused, move |head, opening| {
            Store::create(&root, head, opening)
        });
        let mut state = self.state.lock().unwrap();
        state.relay.were_paused(before);
        state.relay.were_passed(passed);
    }

    fn keep_with(
        &self,
        limit: Duration,
        most: usize,
        paused: Arc<Paused>,
        create: impl Fn(&Head, &[u8]) -> Result<Store, OpenError> + Send + Sync + 'static,
    ) {
        self.state.lock().unwrap().keep = Some(Keep {
            create: Arc::new(create),
            paused,
            limit,
            most,
            sessions: HashMap::new(),
            state: Arc::downgrade(&self.state),
            runtime: runtime(),
        });
    }

    /// Goes on with a paused session. `file` is the document's, as the path its person opened and
    /// the SHA-256 of what's there. The host's page then connects as for a new one, and gets the
    /// document from the relay's welcome.
    ///
    /// Not with one that someone else has: that would be a second one.
    pub fn resume(&self, session: &str, file: Option<(&str, &str)>) -> Result<Resumed, OpenError> {
        self.bridge().go_on(session, file)
    }

    /// [`Server::resume`] for a session that came here from someone else, which its page can ask for more than once.
    pub fn hold(&self, session: &str, file: Option<(&str, &str)>) -> Result<Resumed, OpenError> {
        let bridge = self.bridge();
        let resumed = bridge.go_on(session, file);
        resumed.or_else(|e| bridge.is_open(session).ok_or(e))
    }

    /// See `Relay::register`.
    pub fn register(&self, session: &str, token: &str, host_key: &str) {
        self.state
            .lock()
            .unwrap()
            .relay
            .register(session, token, host_key);
    }

    /// A six-digit code guests find `found.session` with, until it ends.
    pub fn add_code(&self, found: Found) -> Result<String, String> {
        self.codes.lock().unwrap().add(found)
    }

    /// See `Relay::has_way`.
    pub fn has_way(&self, session: &str, internet: bool) {
        let mut state = self.state.lock().unwrap();
        let out = state.relay.has_way(session, internet);
        state.pass(session, out);
    }

    /// See `Relay::ways`.
    pub fn ways(&self, session: &str) -> Ways {
        self.state.lock().unwrap().relay.ways(session)
    }

    /// See `Codes::change`.
    pub fn change_code(&self, found: Found) -> Result<String, String> {
        self.codes.lock().unwrap().change(found)
    }

    /// A session's code for the local network finds nobody any more.
    pub fn drop_code(&self, session: &str) {
        self.codes.lock().unwrap().remove_session(session);
    }

    /// See `Relay::seat_of`.
    pub fn seat_of(&self, session: &str, client: &str) -> Option<String> {
        let s = self.state.lock().unwrap();
        s.relay.seat_of(session, client).map(str::to_owned)
    }

    /// See `Relay::remove`.
    pub fn remove(&self, session: &str, seat: &str) {
        let mut state = self.state.lock().unwrap();
        let out = state.relay.remove(session, seat);
        state.pass(session, out);
    }

    /// For connections that aren't WebSockets (`p2p.rs`).
    pub fn bridge(&self) -> RelayBridge {
        RelayBridge {
            state: self.state.clone(),
        }
    }

    /// Has a session count as one that's in a file.
    #[cfg(test)]
    pub fn keep_for_tests(&self, session: &str) {
        self.state.lock().unwrap().relay.set_kept(session, true);
    }

    /// See `Relay::is_leaving`.
    pub fn is_leaving(&self, session: &str) -> bool {
        self.state.lock().unwrap().relay.is_leaving(session)
    }

    /// Whether a session that's open here is this person's own.
    pub fn is_own(&self, session: &str) -> bool {
        let state = self.state.lock().unwrap();
        state.relay.has_session(session) && !state.relay.is_others(session)
    }

    /// What the host's own page connects to a session with: its token, and the host's key.
    pub fn local(&self, session: &str) -> Option<(String, String)> {
        self.state.lock().unwrap().relay.local(session)
    }

    /// What others ask this computer when they lost a session's holder is about these.
    pub fn watches(&self, lost: Arc<Mutex<Lost>>) {
        self.state.lock().unwrap().lost = Some(lost);
    }

    /// See `Relay::sign_with`.
    pub fn sign_with(&self, keys: Keys) {
        let mut state = self.state.lock().unwrap();
        if let Some(keep) = &state.keep {
            keep.paused.sign_with(keys.clone());
        }
        state.relay.sign_with(keys);
    }

    /// Ends a session for everyone in it, as the host's `end` would. One that this person only has for its owner is
    /// paused: it's theirs to end.
    pub fn end_session(&self, session: &str) {
        if self.state.lock().unwrap().relay.is_others(session) {
            return self.pause_session(session);
        }
        self.codes.lock().unwrap().remove_session(session);
        let mut state = self.state.lock().unwrap();
        let out = state.relay.end_session(session);
        state.pass(session, out);
    }

    /// Pauses a session for everyone in it, as the host's `pause` would.
    pub fn pause_session(&self, session: &str) {
        self.codes.lock().unwrap().remove_session(session);
        let mut state = self.state.lock().unwrap();
        let out = state.relay.pause(session);
        state.pass(session, out);
    }

    /// Pauses every session (see `Relay::pause_all`).
    pub fn pause_all(&self) {
        self.codes.lock().unwrap().clear();
        let mut state = self.state.lock().unwrap();
        let out = state.relay.pause_all();
        let kept = state.keep.iter().flat_map(|k| k.sessions.keys().cloned());
        for session in kept.collect::<Vec<_>>() {
            state.pass(&session, Vec::new());
        }
        state.dispatch(out);
    }

    pub fn session_count(&self) -> usize {
        self.state.lock().unwrap().relay.session_count()
    }

    /// See `Relay::session_tokens`.
    pub fn session_tokens(&self) -> Vec<(String, String)> {
        self.state.lock().unwrap().relay.session_tokens()
    }

    pub fn has_session(&self, session: &str) -> bool {
        self.state.lock().unwrap().relay.has_session(session)
    }

    /// Lets agents in at `/mcp/<token>`, with the page answering at `/bridge/<bridge_key>`, or
    /// (`None`) stops. Agents' sessions start over either way. The token stays because this
    /// server listens on every interface.
    pub fn set_mcp(&self, token_and_key: Option<(&str, &str)>) {
        *self.mcp.lock().unwrap() = token_and_key.map(|(token, key)| Mcp::new(Some(token), key));
    }
}

impl Drop for Server {
    fn drop(&mut self) {
        self.stop.store(true, Ordering::SeqCst);
        let _ = self.stop_tx.send(true);
        for done in self.accept_done.drain(..) {
            let _ = done.recv_timeout(Duration::from_millis(500));
        }
        if let Some(t) = self.discovering.take() {
            let _ = t.join();
        }
    }
}

async fn accept(
    listener: AsyncTcpListener,
    state: Shared,
    mcp: SharedMcp,
    codes: SharedCodes,
    remote: bool,
    mut stop_rx: watch::Receiver<bool>,
    done_tx: std::sync::mpsc::SyncSender<()>,
) {
    loop {
        tokio::select! {
            _ = stop_rx.changed() => break,
            res = listener.accept() => {
                let Ok((stream, _)) = res else { continue };
                let _ = stream.set_nodelay(true);
                let (state, mcp, codes) = (state.clone(), mcp.clone(), codes.clone());
                tokio::spawn(serve(stream, state, mcp, codes, remote));
            }
        }
    }
    drop(listener);
    let _ = done_tx.send(());
}

/// The path a request is for, read without taking it off the socket, so the WebSocket
/// handshake can still read the whole request.
pub(super) async fn peek_path(stream: &AsyncTcpStream, by: Instant) -> Option<String> {
    let mut buf = [0u8; 4096];
    loop {
        let n = tokio::time::timeout_at(by, stream.peek(&mut buf))
            .await
            .ok()?
            .ok()?;
        if n == 0 {
            return None;
        }
        if let Some(end) = buf[..n].iter().position(|&b| b == b'\n') {
            let line = std::str::from_utf8(&buf[..end]).ok()?;
            let target = line.split(' ').nth(1)?;
            return Some(target.split('?').next().unwrap_or(target).to_owned());
        }
        if n == buf.len() || Instant::now() >= by {
            return None;
        }
        tokio::time::sleep(Duration::from_millis(5)).await;
    }
}

/// The longest head a request may have.
const MAX_HEAD: usize = 16 << 10;

/// Takes a request's head off the socket, without what came after it. `None` when it doesn't end
/// by `by`, or within 16 KB.
pub(super) async fn read_head(stream: &mut AsyncTcpStream, by: Instant) -> Option<Vec<u8>> {
    let mut head = Vec::new();
    let mut buf = [0u8; 1024];
    loop {
        match tokio::time::timeout_at(by, stream.read(&mut buf)).await {
            Ok(Ok(n)) if n > 0 => head.extend_from_slice(&buf[..n]),
            _ => return None,
        }
        if let Some(at) = head.windows(4).position(|w| w == b"\r\n\r\n") {
            head.truncate(at + 4);
            return (head.len() <= MAX_HEAD).then_some(head);
        }
        if head.len() >= MAX_HEAD {
            return None;
        }
    }
}

/// Answers a request with a status and nothing else, and closes. Closing with some of the request
/// unread resets the connection, which can cut the answer off, on Windows most of all. So this
/// reads the head first, and then what else comes until the other side closes, or `by`.
async fn turn_away(mut stream: AsyncTcpStream, status: &str, by: Instant) {
    if read_head(&mut stream, by).await.is_none() {
        return;
    }
    let answer = format!("HTTP/1.1 {status}\r\nContent-Length: 0\r\nConnection: close\r\n\r\n");
    if stream.write_all(answer.as_bytes()).await.is_err() || stream.shutdown().await.is_err() {
        return;
    }
    let mut rest = [0u8; 4096];
    while let Ok(Ok(1..)) = tokio::time::timeout_at(by, stream.read(&mut rest)).await {}
}

pub(super) fn into_blocking_std(stream: AsyncTcpStream) -> Option<TcpStream> {
    let std_stream = stream.into_std().ok()?;
    std_stream.set_nonblocking(false).ok()?;
    std_stream.set_read_timeout(Some(HELLO_TIMEOUT)).ok()?;
    std_stream.set_write_timeout(Some(HELLO_TIMEOUT)).ok()?;
    Some(std_stream)
}

/// The page's end of the MCP server: agents' tool calls go out on it, and answers come back.
/// Only this computer can open it.
pub(super) async fn bridge(stream: AsyncTcpStream, mcp: SharedMcp, path: &str, by: Instant) {
    let local = stream.peer_addr().is_ok_and(|a| a.ip().is_loopback());
    if !local || !mcp::bridge_allowed(&mcp, path) {
        return turn_away(stream, "404 Not Found", by).await;
    }
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_FRAME))
        .max_frame_size(Some(MAX_FRAME));
    let Ok(Ok(mut ws)) = tokio::time::timeout_at(
        by,
        tokio_tungstenite::accept_async_with_config(stream, Some(config)),
    )
    .await
    else {
        return;
    };
    let (tx, mut rx) = mpsc::unbounded_channel();
    let id = mcp::bridge_opened(&mcp, tx);
    pump(&mut ws, &mut rx, None, |frame| {
        if let Incoming::Text(text) = frame {
            mcp::bridge_text(&mcp, id, text.as_str());
        }
    })
    .await;
    mcp::bridge_closed(&mcp, id);
}

/// The session id in a `/v1/<session>` path.
fn session_from_path(path: &str) -> Option<&str> {
    let id = path.strip_prefix("/v1/")?;
    (!id.is_empty() && !id.contains('/')).then_some(id)
}

/// One TCP connection. With `remote` false, a relay WebSocket from another computer is turned
/// away.
async fn serve(
    stream: AsyncTcpStream,
    state: Shared,
    mcp: SharedMcp,
    codes: SharedCodes,
    remote: bool,
) {
    let by = Instant::now() + HELLO_TIMEOUT;
    match peek_path(&stream, by).await {
        Some(p) if mcp::is_mcp_path(&p) => {
            if let Some(s) = into_blocking_std(stream) {
                tokio::task::spawn_blocking(move || mcp::serve_http(s, &mcp));
            }
            return;
        }
        Some(p) if p.starts_with("/bridge/") => return bridge(stream, mcp, &p, by).await,
        Some(p) if p.starts_with("/join/") => {
            if let Some(s) = into_blocking_std(stream) {
                tokio::task::spawn_blocking(move || codes::serve_http(s, &codes));
            }
            return;
        }
        _ => {}
    }
    if !remote && !stream.peer_addr().is_ok_and(|a| a.ip().is_loopback()) {
        return turn_away(stream, "403 Forbidden", by).await;
    }
    let mut session = String::new();
    // tungstenite's callback type; its error is an HTTP response, which is big.
    #[allow(clippy::result_large_err)]
    let check_path = |req: &Request, res: Response| -> Result<Response, ErrorResponse> {
        // The token comes in the hello, so a query string (from an invite link) is ignored.
        match session_from_path(req.uri().path()) {
            Some(id) => {
                session = id.to_owned();
                Ok(res)
            }
            None => {
                let mut err = ErrorResponse::new(Some("Not a Writan session.".into()));
                *err.status_mut() = StatusCode::NOT_FOUND;
                Err(err)
            }
        }
    };
    let config = WebSocketConfig::default()
        .max_message_size(Some(MAX_FRAME))
        .max_frame_size(Some(MAX_FRAME));
    let Ok(Ok(mut ws)) = tokio::time::timeout_at(
        by,
        tokio_tungstenite::accept_hdr_async_with_config(stream, check_path, Some(config)),
    )
    .await
    else {
        return;
    };

    let (tx, mut rx) = mpsc::unbounded_channel();
    let conn = {
        let mut s = state.lock().unwrap();
        let conn = s.next;
        s.next += 1;
        s.queues.insert(conn, tx);
        s.relay.connect(conn, &session);
        conn
    };
    pump(&mut ws, &mut rx, Some(by), |frame| {
        let mut s = state.lock().unwrap();
        s.run(conn, |relay| match frame {
            Incoming::Text(text) => relay.handle(conn, text.as_str()),
            Incoming::Binary(data) => relay.handle_binary(conn, &data),
        });
    })
    .await;
    let mut s = state.lock().unwrap();
    s.gone(conn);
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};
    use tungstenite::{Message, WebSocket};

    type Ws = WebSocket<tungstenite::stream::MaybeTlsStream<TcpStream>>;

    fn open(port: u16, session: &str) -> Ws {
        let url = format!("ws://127.0.0.1:{port}/v1/{session}?token=ignored");
        let (ws, _) = tungstenite::connect(url).unwrap();
        if let tungstenite::stream::MaybeTlsStream::Plain(s) = ws.get_ref() {
            s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        }
        ws
    }

    fn send(ws: &mut Ws, v: Value) {
        ws.send(Message::text(v.to_string())).unwrap();
    }

    fn recv(ws: &mut Ws) -> Value {
        loop {
            match ws.read().unwrap() {
                Message::Text(t) => return serde_json::from_str(t.as_str()).unwrap(),
                _ => continue,
            }
        }
    }

    #[test]
    fn collab_two_clients_share_a_document_over_sockets() {
        let server = Server::start(Policy::Registered, &[0]).unwrap();
        server.register("doc", "tok", "hk");
        let port = server.port();

        let mut host = open(port, "doc");
        send(
            &mut host,
            json!({ "t": "hello", "v": 1, "token": "tok", "client": "h", "name": "Host",
                    "color": "#f00", "hostKey": "hk",
                    "snapshot": { "name": "Deck.pptx", "kind": "pptx", "bytes": "UEsDBA==" } }),
        );
        assert_eq!(recv(&mut host)["t"], "welcome");
        send(
            &mut host,
            json!({ "t": "op", "id": "h1", "base": 0, "steps": ["a"] }),
        );
        assert_eq!(recv(&mut host)["seq"], 1);

        let mut guest = open(port, "doc");
        send(
            &mut guest,
            json!({ "t": "hello", "v": 1, "token": "tok", "client": "g", "name": "Guest", "color": "#0f0" }),
        );
        let welcome = recv(&mut guest);
        assert_eq!(welcome["snapshot"], "UEsDBA==");
        assert_eq!(welcome["session"]["kind"], "pptx");
        assert_eq!(welcome["ops"][0]["steps"], json!(["a"]));
        assert_eq!(recv(&mut host)["t"], "join");

        // Both send at once; both see the same order.
        for i in 0..20 {
            send(
                &mut host,
                json!({ "t": "op", "id": format!("h{i}"), "base": 1, "steps": [i] }),
            );
            send(
                &mut guest,
                json!({ "t": "op", "id": format!("g{i}"), "base": 1, "steps": [i] }),
            );
        }
        let order = |ws: &mut Ws| -> Vec<(u64, String)> {
            (0..40)
                .map(|_| {
                    let m = recv(ws);
                    assert_eq!(m["t"], "op");
                    (
                        m["seq"].as_u64().unwrap(),
                        m["id"].as_str().unwrap().to_owned(),
                    )
                })
                .collect()
        };
        let seen_by_host = order(&mut host);
        let seen_by_guest = order(&mut guest);
        assert_eq!(seen_by_host, seen_by_guest);
        let seqs: Vec<u64> = seen_by_host.iter().map(|(s, _)| *s).collect();
        assert_eq!(seqs, (2..42).collect::<Vec<_>>());

        // Unsharing tells everyone and closes them.
        server.end_session("doc");
        assert_eq!(
            recv(&mut guest),
            json!({ "t": "end", "reason": "host-stopped" })
        );
        assert_eq!(recv(&mut host)["t"], "end");
        assert_eq!(server.session_count(), 0);
    }

    /// The app's relay takes WebSockets from this computer only; another computer joins through
    /// `p2p.rs`. Reaching this computer at its own network address counts as another computer.
    #[test]
    fn collab_the_apps_relay_turns_away_websockets_from_the_network() {
        let server = Server::start_app(&[0]).unwrap();
        server.register("doc", "tok", "hk");
        let mut ws = open(server.port(), "doc");
        send(
            &mut ws,
            json!({ "t": "hello", "v": 1, "token": "tok", "client": "c", "hostKey": "hk", "snapshot": { "name": "a", "kind": "docx", "bytes": "" } }),
        );
        assert_eq!(recv(&mut ws)["t"], "welcome");
        let Some(ip) = super::super::lan_addresses().into_iter().next() else {
            eprintln!("no network address; skipped");
            return;
        };
        let url = format!("ws://{ip}:{}/v1/doc", server.port());
        let err = tungstenite::connect(url).unwrap_err().to_string();
        assert!(err.contains("403"), "{err}");
        // Codes are still looked up from the network.
        let code = server.add_code(codes::test_found("doc")).unwrap();
        let (status, _, _) = http_at(ip, server.port(), &format!("/join/{code}"));
        assert!(status.contains("200"), "{status}");
    }

    /// Someone who only has a session for its owner didn't ask to be found on the network.
    #[test]
    fn nobody_else_reaches_the_relay_before_this_person_shares() {
        let mut server = Server::start_here().unwrap();
        server.register("doc", "tok", "hk");
        open(server.port(), "doc");
        let Some(ip) = super::super::lan_addresses().into_iter().next() else {
            eprintln!("no network address; skipped");
            return;
        };
        assert!(TcpStream::connect((ip, server.network_port())).is_err());
        let code = server.add_code(codes::test_found("doc")).unwrap();
        server.open_to_network(&[0]).unwrap();
        let port = server.network_port();
        let (status, _, _) = http_at(ip, port, &format!("/join/{code}"));
        assert!(status.contains("200"), "{status}");
        // It's the same one, and what this computer knew it by still works.
        open(server.port(), "doc");
        server.open_to_network(&[0]).unwrap();
        assert_eq!(server.network_port(), port);
        drop(server);
        assert!(TcpStream::connect((ip, port)).is_err());
    }

    /// One HTTP request; returns the status line, headers and body.
    fn http(
        port: u16,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> (String, String, String) {
        http_to(
            std::net::Ipv4Addr::LOCALHOST,
            port,
            method,
            path,
            headers,
            body,
        )
    }

    fn http_at(ip: std::net::Ipv4Addr, port: u16, path: &str) -> (String, String, String) {
        http_to(ip, port, "GET", path, &[], "")
    }

    fn http_to(
        ip: std::net::Ipv4Addr,
        port: u16,
        method: &str,
        path: &str,
        headers: &[(&str, &str)],
        body: &str,
    ) -> (String, String, String) {
        use std::io::{Read, Write};
        let mut s = TcpStream::connect((ip, port)).unwrap();
        s.set_read_timeout(Some(Duration::from_secs(5))).unwrap();
        let mut req = format!(
            "{method} {path} HTTP/1.1\r\nContent-Length: {}\r\n",
            body.len()
        );
        if !headers.iter().any(|(k, _)| k.eq_ignore_ascii_case("host")) {
            req.push_str(&format!("Host: {ip}:{port}\r\n"));
        }
        for (k, v) in headers {
            req.push_str(&format!("{k}: {v}\r\n"));
        }
        req.push_str("\r\n");
        req.push_str(body);
        s.write_all(req.as_bytes()).unwrap();
        let mut out = String::new();
        s.read_to_string(&mut out).unwrap();
        let (head, body) = out.split_once("\r\n\r\n").unwrap();
        let (status, headers) = head.split_once("\r\n").unwrap_or((head, ""));
        (status.to_owned(), headers.to_owned(), body.to_owned())
    }

    #[test]
    fn collab_join_codes_are_looked_up_over_http() {
        let server = Server::start(Policy::Registered, &[0]).unwrap();
        let port = server.port();
        server.register("doc", "tok", "hk");
        let code = server.add_code(codes::test_found("doc")).unwrap();
        let (status, _, body) = http(port, "GET", &format!("/join/{code}"), &[], "");
        assert!(status.contains("200"), "{status}");
        // The endpoint to ask at and a key to ask with, never the relay's token.
        let found: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            found,
            serde_json::to_value(codes::test_found("doc")).unwrap()
        );
        assert!(!body.contains("tok"), "{body}");
        // A web page can't look codes up, and a wrong code finds nothing.
        let (status, _, _) = http(
            port,
            "GET",
            &format!("/join/{code}"),
            &[("Origin", "http://evil.example")],
            "",
        );
        assert!(status.contains("403"), "{status}");
        // Nor can one that rebinds its own name to this computer.
        let (status, _, _) = http(
            port,
            "GET",
            &format!("/join/{code}"),
            &[("Host", "evil.example")],
            "",
        );
        assert!(status.contains("403"), "{status}");
        let wrong = if code == "000000" { "000001" } else { "000000" };
        assert!(http(port, "GET", &format!("/join/{wrong}"), &[], "")
            .0
            .contains("404"));
        // Once the session ends, its code does too.
        server.end_session("doc");
        assert!(http(port, "GET", &format!("/join/{code}"), &[], "")
            .0
            .contains("404"));
    }

    #[test]
    fn collab_mcp_calls_go_to_the_page_and_back() {
        let server = Server::start(Policy::Registered, &[0]).unwrap();
        let port = server.port();
        // Off until it's turned on.
        let init = r#"{"jsonrpc":"2.0","id":1,"method":"initialize","params":{"protocolVersion":"2025-06-18","clientInfo":{"name":"codex-mcp-client"}}}"#;
        assert!(http(port, "POST", "/mcp/tok", &[], init).0.contains("404"));
        server.set_mcp(Some(("tok", "key")));
        assert!(http(port, "POST", "/mcp/nope", &[], init).0.contains("404"));
        // A web page, and Tailscale Funnel passing on a request from the internet, are refused.
        for header in [
            ("Origin", "http://evil.example"),
            ("Tailscale-Funnel-Request", "?1"),
        ] {
            assert!(http(port, "POST", "/mcp/tok", &[header], init)
                .0
                .contains("403"));
        }
        // A web page can't drive it.
        assert!(http(
            port,
            "POST",
            "/mcp/tok",
            &[("Origin", "http://evil.example")],
            init
        )
        .0
        .contains("403"));

        let (status, headers, body) = http(
            port,
            "POST",
            "/mcp/tok?agent=codex",
            &[("Content-Type", "application/json")],
            init,
        );
        assert!(status.contains("200"), "{status}");
        let reply: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(reply["result"]["protocolVersion"], "2025-06-18");
        assert_eq!(reply["result"]["serverInfo"]["name"], "writan");
        let session = headers
            .lines()
            .find_map(|l| l.strip_prefix("Mcp-Session-Id: "))
            .unwrap()
            .to_owned();

        // Without the page, a tool call says so.
        let list = r#"{"jsonrpc":"2.0","id":2,"method":"tools/list"}"#;
        let (_, _, body) = http(
            port,
            "POST",
            "/mcp/tok",
            &[("Mcp-Session-Id", &session)],
            list,
        );
        assert!(body.contains("Writan is closed"), "{body}");

        // The page's bridge: the wrong key is refused, the right one gets the call.
        assert!(tungstenite::connect(format!("ws://127.0.0.1:{port}/bridge/nope")).is_err());
        let (mut page, _) =
            tungstenite::connect(format!("ws://127.0.0.1:{port}/bridge/key")).unwrap();
        std::thread::sleep(Duration::from_millis(100));
        let caller = std::thread::spawn(move || {
            http(
                port,
                "POST",
                "/mcp/tok",
                &[("Mcp-Session-Id", &session)],
                list,
            )
        });
        let call: Value = loop {
            if let Message::Text(t) = page.read().unwrap() {
                break serde_json::from_str(t.as_str()).unwrap();
            }
        };
        assert_eq!(call["t"], "call");
        assert_eq!(call["method"], "tools/list");
        assert_eq!(call["agent"], "codex");
        assert_eq!(call["client"], "codex-mcp-client");
        page.send(Message::text(
            json!({ "t": "result", "id": call["id"], "result": { "tools": [] } }).to_string(),
        ))
        .unwrap();
        let (status, _, body) = caller.join().unwrap();
        assert!(status.contains("200"));
        let reply: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            reply,
            json!({ "jsonrpc": "2.0", "id": 2, "result": { "tools": [] } })
        );
        assert_eq!(call["local"], true);

        // Tailscale passes a call from another device on from 127.0.0.1, with X-Forwarded-For.
        let session = call["session"].as_str().unwrap().to_owned();
        let session2 = session.clone();
        let caller = std::thread::spawn(move || {
            let headers = [
                ("Mcp-Session-Id", session2.as_str()),
                ("X-Forwarded-For", "100.100.1.2"),
            ];
            http(port, "POST", "/mcp/tok", &headers, list)
        });
        let call: Value = loop {
            if let Message::Text(t) = page.read().unwrap() {
                break serde_json::from_str(t.as_str()).unwrap();
            }
        };
        assert_eq!(call["local"], false);
        page.send(Message::text(
            json!({ "t": "result", "id": call["id"], "result": { "tools": [] } }).to_string(),
        ))
        .unwrap();
        caller.join().unwrap();

        // The page's list of tools answers tools/list once the page is gone.
        page.send(Message::text(
            json!({ "t": "tools", "tools": [{ "name": "list_documents" }] }).to_string(),
        ))
        .unwrap();
        page.close(None).unwrap();
        while page.read().is_ok() {}
        std::thread::sleep(Duration::from_millis(100));
        let (_, _, body) = http(
            port,
            "POST",
            "/mcp/tok",
            &[("Mcp-Session-Id", &session)],
            list,
        );
        let reply: Value = serde_json::from_str(&body).unwrap();
        assert_eq!(
            reply["result"]["tools"][0]["name"], "list_documents",
            "{body}"
        );

        // A notification gets no answer; an unknown session starts over.
        let note = r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#;
        assert!(http(
            port,
            "POST",
            "/mcp/tok",
            &[("Mcp-Session-Id", call["session"].as_str().unwrap())],
            note
        )
        .0
        .contains("202"));
        assert!(http(
            port,
            "POST",
            "/mcp/tok",
            &[("Mcp-Session-Id", "gone")],
            list
        )
        .0
        .contains("404"));
        // The newer handshake isn't spoken; clients fall back to initialize.
        let discover = r#"{"jsonrpc":"2.0","id":3,"method":"server/discover"}"#;
        let (_, _, body) = http(port, "POST", "/mcp/tok", &[], discover);
        assert!(body.contains("-32601"), "{body}");
        // The relay still works on the same port.
        let mut ws = open(port, "nothing");
        send(
            &mut ws,
            json!({ "t": "hello", "v": 1, "token": "x", "client": "c" }),
        );
    }

    #[test]
    fn collab_async_socket_delivers_burst_past_batch_limit_before_close() {
        let server = Server::start(Policy::Open, &[0]).unwrap();
        let url = format!("ws://127.0.0.1:{}/v1/burst", server.port());
        let (htx, hrx) = std::sync::mpsc::channel::<String>();
        let host = super::super::client::connect(&url)
            .unwrap()
            .run(
                move |t| {
                    let _ = htx.send(t.to_owned());
                },
                |_| {},
            )
            .unwrap();
        assert!(host.send(
            r#"{"t":"hello","v":1,"token":"t","client":"h","hostKey":"k","snapshot":{"name":"a.docx","kind":"docx","bytes":"AAAA"}}"#
                .into()
        ));
        assert!(hrx
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .contains("welcome"));

        let (gtx, grx) = std::sync::mpsc::channel::<String>();
        let (closed_tx, closed_rx) = std::sync::mpsc::channel::<String>();
        let guest = super::super::client::connect(&url)
            .unwrap()
            .run(
                move |t| {
                    let _ = gtx.send(t.to_owned());
                },
                move |r| {
                    let _ = closed_tx.send(r);
                },
            )
            .unwrap();
        assert!(guest.send(r#"{"t":"hello","v":1,"token":"t","client":"g"}"#.into()));
        assert!(grx
            .recv_timeout(Duration::from_secs(5))
            .unwrap()
            .contains("welcome"));

        // Queue 65 frames (> MAX_BATCH = 64) back-to-back followed immediately by `end` + close.
        for i in 1..=65u64 {
            assert!(host.send(format!(
                r#"{{"t":"op","id":"b{i}","base":{},"steps":[{i}]}}"#,
                i - 1
            )));
        }
        assert!(host.send(r#"{"t":"end"}"#.into()));
        host.close();

        for i in 1..=65u64 {
            let msg: Value =
                serde_json::from_str(&grx.recv_timeout(Duration::from_secs(5)).unwrap()).unwrap();
            assert_eq!(msg["t"], "op");
            assert_eq!(msg["seq"], i);
            assert_eq!(msg["id"], format!("b{i}"));
        }
        let end: Value =
            serde_json::from_str(&grx.recv_timeout(Duration::from_secs(5)).unwrap()).unwrap();
        assert_eq!(end["t"], "end");
        assert!(closed_rx.recv_timeout(Duration::from_secs(5)).is_ok());
    }

    #[test]
    fn collab_binary_snapshot_transfers_over_async_websockets() {
        let server = Server::start(Policy::Open, &[0]).unwrap();
        let url = format!("ws://127.0.0.1:{}/v1/bin-doc", server.port());
        let doc_bytes: Vec<u8> = (0..(512 << 10)).map(|i| (i * 13 + 5) as u8).collect();

        let (htx, hrx) = std::sync::mpsc::channel::<Incoming>();
        let host = super::super::client::connect(&url)
            .unwrap()
            .run_frames(
                move |f| {
                    let _ = htx.send(f);
                },
                |_| {},
            )
            .unwrap();
        let host_hdr = json!({
            "t": "hello", "v": 1, "binary": true, "token": "tok", "client": "h",
            "hostKey": "hk", "snapshot": { "name": "Big.docx", "kind": "docx" }
        })
        .to_string();
        assert!(
            host.send_binary(super::super::relay::encode_binary_envelope(
                &host_hdr, &doc_bytes
            ))
        );
        let Incoming::Binary(hw) = hrx.recv_timeout(Duration::from_secs(5)).unwrap() else {
            panic!("expected binary welcome for host");
        };
        let (_, hp) = super::super::relay::decode_binary_envelope(&hw).unwrap();
        assert_eq!(hp, doc_bytes.as_slice());

        let (gtx, grx) = std::sync::mpsc::channel::<Incoming>();
        let guest = super::super::client::connect(&url)
            .unwrap()
            .run_frames(
                move |f| {
                    let _ = gtx.send(f);
                },
                |_| {},
            )
            .unwrap();
        assert!(
            guest.send(r#"{"t":"hello","v":1,"binary":true,"token":"tok","client":"g"}"#.into())
        );
        let Incoming::Binary(gw) = grx.recv_timeout(Duration::from_secs(5)).unwrap() else {
            panic!("expected binary welcome for guest");
        };
        let (gh, gp) = super::super::relay::decode_binary_envelope(&gw).unwrap();
        let parsed: Value = serde_json::from_str(gh).unwrap();
        assert_eq!(parsed["t"], "welcome");
        assert_eq!(parsed["binarySnapshot"], true);
        assert_eq!(gp, doc_bytes.as_slice());
        // Binary wire frame must be strictly smaller than raw base64 alone (4/3 inflation).
        assert!(gw.len() < (doc_bytes.len() * 4) / 3);

        host.close();
        guest.close();
    }
}

/// Sessions kept in files, on disks that behave and ones that don't.
#[cfg(test)]
mod file_tests {
    use super::super::p2p::{self, invite_for_tests};
    use super::super::relay::Offer;
    use super::super::store::tests::{create_on, Fake, Plan};
    use super::super::store::{Contents, Left, Note, OnDisk, Way};
    use super::*;
    use serde_json::{json, Value};
    use std::path::{Path, PathBuf};
    use std::time::Instant as Clock;

    const SOON: Duration = Duration::from_secs(5);
    /// A limit for a disk that's stuck. With one that works, a busy computer can take longer than this.
    const SHORT: Duration = Duration::from_millis(300);

    struct Room {
        server: Server,
        disk: Fake,
        tmp: tempfile::TempDir,
    }

    struct Person {
        bridge: RelayBridge,
        conn: ConnId,
        rx: mpsc::UnboundedReceiver<Cmd>,
        name: String,
        made: u64,
    }

    fn room(limit: Duration, plan: Plan) -> Room {
        let tmp = tempfile::tempdir().unwrap();
        let server = Server::start(Policy::Registered, &[0]).unwrap();
        let disk = Fake(Arc::new(Mutex::new(plan)));
        let (root, on) = (tmp.path().join("collab"), disk.clone());
        let paused = Paused::new(root.clone());
        server.keep_with(limit, keep::MOST, paused, move |head, opening| {
            create_on(&on, &root, head, opening)
        });
        Room { server, disk, tmp }
    }

    impl Room {
        fn root(&self) -> PathBuf {
            self.tmp.path().join("collab")
        }

        fn folder(&self, session: &str) -> PathBuf {
            self.root().join(format!("host-{session}"))
        }

        fn plan(&self, f: impl FnOnce(&mut Plan)) {
            f(&mut self.disk.0.lock().unwrap());
        }

        /// How long anything waits for the disk from now on.
        fn limit(&self, limit: Duration) {
            let mut s = self.server.state.lock().unwrap();
            let keep = s.keep.as_mut().unwrap();
            keep.limit = limit;
            // Whoever looks already goes by the old one.
            for keeper in keep.sessions.values_mut() {
                keeper.watched = false;
            }
        }

        /// Someone says hello, the host with the document. Doesn't wait for the welcome.
        fn hello(&self, session: &str, name: &str) -> Person {
            let bridge = self.server.bridge();
            let (conn, rx) = bridge.connect_async(session);
            let mut hello =
                json!({ "t": "hello", "v": 1, "token": "t", "client": name, "clientKey": name });
            if name == "host" {
                let file = json!({ "path": "/a.docx", "sha": "s0", "engine": "e", "version": "1" });
                hello["hostKey"] = "h".into();
                hello["snapshot"] =
                    json!({ "name": "a.docx", "kind": "docx", "bytes": "AAEC", "file": file });
            }
            bridge.handle(conn, &hello.to_string());
            Person {
                bridge,
                conn,
                rx,
                name: name.into(),
                made: 0,
            }
        }

        fn share(&self, session: &str) -> (Person, Person) {
            self.server.register(session, "t", "h");
            let mut host = self.hello(session, "host");
            host.until("welcome");
            let mut guest = self.hello(session, "guest");
            guest.until("welcome");
            host.until("join");
            (host, guest)
        }
    }

    impl Person {
        fn send(&self, msg: Value) {
            self.bridge.handle(self.conn, &msg.to_string());
        }

        fn change(&mut self) {
            self.made += 1;
            let id = format!("{}:{}", self.name, self.made);
            self.send(json!({ "t": "op", "id": id, "base": 0, "steps": { "n": self.made } }));
        }

        /// What came so far: messages, and `null` for the end of the connection.
        fn heard(&mut self) -> Vec<Value> {
            let mut all = Vec::new();
            while let Ok(cmd) = self.rx.try_recv() {
                all.push(match cmd {
                    Cmd::Text(text) => serde_json::from_str(text.as_str()).unwrap(),
                    Cmd::Binary(_) => json!({ "t": "binary" }),
                    Cmd::Close => Value::Null,
                });
            }
            all
        }

        /// The first message of a kind.
        fn one(&mut self, t: &str) -> Value {
            let all = self.until(t);
            all.into_iter().find(|m| m["t"] == t).unwrap()
        }

        /// Everything up to the first message of a kind.
        fn until(&mut self, t: &str) -> Vec<Value> {
            self.until_any(&[t])
        }

        fn until_any(&mut self, t: &[&str]) -> Vec<Value> {
            self.until_one(|m| t.iter().any(|t| m["t"] == *t))
        }

        fn until_change(&mut self, seq: u64) -> Vec<Value> {
            self.until_one(|m| m["t"] == "op" && m["seq"] == seq)
        }

        fn until_one(&mut self, is: impl Fn(&Value) -> bool) -> Vec<Value> {
            let by = Clock::now() + SOON;
            let mut all = Vec::new();
            loop {
                all.extend(self.heard());
                if all.iter().any(&is) {
                    return all;
                }
                assert!(Clock::now() < by, "{} only heard {all:?}", self.name);
                std::thread::sleep(Duration::from_millis(1));
            }
        }
    }

    fn kinds(all: &[Value]) -> Vec<&str> {
        all.iter()
            .map(|m| m["t"].as_str().unwrap_or("close"))
            .collect()
    }

    fn wait_for(what: &str, ok: impl Fn() -> bool) {
        let by = Clock::now() + SOON;
        while !ok() {
            assert!(Clock::now() < by, "{what}");
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    /// Opens a copy of a session's folder, as a launch after a power cut now would find it.
    fn read(root: &Path, session: &str) -> Contents {
        let tmp = tempfile::tempdir().unwrap();
        let to = tmp.path().join("collab").join(format!("host-{session}"));
        std::fs::create_dir_all(&to).unwrap();
        let from = root.join(format!("host-{session}"));
        std::fs::copy(from.join("log"), to.join("log")).unwrap();
        let opened = Store::open(&tmp.path().join("collab"), session);
        opened.unwrap().1
    }

    #[test]
    fn nobody_hears_of_a_change_before_its_on_disk() {
        let room = room(SOON * 4, Plan::default());
        let (mut host, mut guest) = room.share("doc");
        room.plan(|p| p.stuck = true);
        guest.change();
        host.send(json!({ "t": "presence", "data": 1 }));
        host.send(json!({ "t": "settled" }));
        host.change();
        // Someone who comes now would be told of the change too.
        let mut late = room.hello("doc", "late");
        std::thread::sleep(Duration::from_millis(100));
        for person in [&mut host, &mut guest, &mut late] {
            assert_eq!(person.heard(), Vec::<Value>::new());
        }
        room.plan(|p| p.stuck = false);
        assert_eq!(
            kinds(&guest.until("join")),
            ["op", "presence", "op", "join"]
        );
        assert_eq!(kinds(&host.until("join")), ["op", "settled", "op", "join"]);
        let welcome = &late.until("welcome")[0];
        assert_eq!(welcome["ops"].as_array().unwrap().len(), 2);
    }

    #[test]
    fn sharing_goes_on_when_the_disk_doesnt() {
        type Trouble = fn(&mut Plan);
        let cases: [(&str, Duration, Trouble); 3] = [
            ("slow", SHORT, |p| p.stuck = true),
            ("full", SOON * 4, |p| p.room = Some(p.bytes.len() + 200)),
            ("failed", SOON * 4, |p| p.bad_sync = Some(p.syncs + 1)),
        ];
        for (why, limit, trouble) in cases {
            let room = room(SOON * 4, Plan::default());
            let (mut host, mut guest) = room.share("doc");
            room.plan(trouble);
            room.limit(limit);
            for _ in 0..20 {
                guest.change();
                host.change();
            }
            let heard = host.until("unkept");
            let told = heard.iter().find(|m| m["t"] == "unkept").unwrap();
            assert_eq!(told["why"], why);
            // And from here on nothing waits, or is told twice.
            host.change();
            host.send(json!({ "t": "save", "seq": 1, "sha": "s1" }));
            let mut all = heard;
            all.extend(host.until("noted"));
            for (who, all) in [
                ("host", all),
                ("guest", {
                    wait_for("the guest's", || guest.rx.len() >= 41);
                    guest.heard()
                }),
            ] {
                let seqs = all
                    .iter()
                    .filter(|m| m["t"] == "op")
                    .map(|m| m["seq"].as_u64().unwrap());
                assert_eq!(
                    seqs.collect::<Vec<_>>(),
                    (1..=41).collect::<Vec<_>>(),
                    "{why} {who}"
                );
                let unkept = all.iter().filter(|m| m["t"] == "unkept").count();
                assert_eq!(unkept, usize::from(who == "host"), "{why}");
            }
            room.plan(|p| p.stuck = false);
            if why == "slow" {
                continue;
            }
            wait_for("the file to go", || !room.folder("doc").exists());
        }
    }

    /// Someone else only has the session once the file here says so.
    #[test]
    fn nobody_hears_that_its_somewhere_else_before_its_on_disk() {
        for fails in [false, true] {
            // Slow only once it's asked to be.
            let room = room(SOON, Plan::default());
            let mut host = room.share("doc").0;
            room.server.has_way("doc", true);
            let bridge = room.server.bridge();
            assert!(bridge.let_in("doc", "tom's", "Tom"));
            let (conn, rx) = bridge.connect_guest("doc", Some("tom's".into()));
            let hello = json!({ "t": "hello", "v": 1, "token": "t", "client": "tom", "clientKey": "k", "name": "Tom", "canHost": true });
            bridge.handle(conn, &hello.to_string());
            let (name, made) = ("tom".into(), 0);
            let mut tom = Person {
                bridge,
                conn,
                rx,
                name,
                made,
            };
            tom.until("welcome");
            host.send(json!({ "t": "hand-over" }));
            let lock = tom.one("offer")["lock"].clone();
            host.heard();
            room.limit(SOON / 10);
            room.plan(|p| match fails {
                true => p.bad_sync = Some(p.syncs + 1),
                false => p.stuck = true,
            });
            tom.send(json!({ "t": "ready", "lock": lock, "to": "x" }));
            if fails {
                // It ends instead: nothing here would know where it is.
                for person in [&mut host, &mut tom] {
                    assert_eq!(kinds(&person.until("end"))[0], "end");
                }
                wait_for("the file to go", || !room.folder("doc").exists());
                continue;
            }
            // However long that takes.
            std::thread::sleep(SOON / 4);
            assert!(host.heard().is_empty() && tom.heard().is_empty());
            room.plan(|p| p.stuck = false);
            assert_eq!(kinds(&tom.until("moved"))[0], "moved");
            assert_eq!(kinds(&host.until("moved"))[0], "moved");
        }
    }

    /// A slow moment as sharing starts, when much else happens.
    #[test]
    fn a_session_whose_file_took_long_to_make_is_kept_all_the_same() {
        let room = room(SOON, Plan::default());
        let (asks, root) = (Arc::new(AtomicBool::new(true)), room.root());
        let asking = asks.clone();
        let paused = Paused::new(root.clone());
        room.server
            .keep_with(SHORT, keep::MOST, paused, move |head, opening| {
                while asking.load(Ordering::SeqCst) {
                    std::thread::sleep(Duration::from_millis(5));
                }
                Store::create(&root, head, opening)
            });
        // (Which takes until sharing goes on without a file.)
        let (mut host, mut guest) = room.share("doc");
        room.limit(SOON * 4);
        guest.change();
        let save = |host: &Person, t: &str, seq: u64, sha: &str, path: Option<&str>| {
            host.send(json!({ "t": t, "seq": seq, "sha": sha, "path": path }));
        };
        save(&host, "save", 0, "s1", Some("/b.docx"));
        save(&host, "saved", 0, "s1", Some("/b.docx"));
        host.change();
        guest.until_change(2);
        // This one is only done once there's a file again.
        save(&host, "save", 2, "s2", None);
        asks.store(false, Ordering::SeqCst);
        host.until("kept");
        save(&host, "saved", 2, "s2", None);
        guest.change();
        guest.until_change(3);
        let c = read(&room.root(), "doc");
        assert_eq!(c.ops().count(), 3);
        // As if it had been there from the start.
        let at = |p: &str| p == "/b.docx";
        assert_eq!(c.outline().on_disk(at, Some("s2")), OnDisk::Holds(2));
        let claims = c.notes().filter(|n| matches!(n, Note::Claim { .. }));
        assert_eq!(claims.count(), 2);
    }

    /// The same later on.
    #[test]
    fn a_session_is_kept_again_once_a_slow_disk_answers() {
        let room = room(SOON * 4, Plan::default());
        let (mut host, mut guest) = room.share("doc");
        guest.change();
        guest.until_change(1);
        room.plan(|p| p.stuck = true);
        room.limit(SHORT);
        host.change();
        host.until("unkept");
        room.limit(SOON * 4);
        guest.change();
        guest.until_change(3);
        room.plan(|p| p.stuck = false);
        host.until("kept");
        guest.change();
        guest.until_change(4);
        room.plan(|p| {
            // The last file starts over with whose the changes are, and then has all of them.
            let all = String::from_utf8_lossy(&p.bytes);
            let last = &all[all.rfind(r#""r":"claim""#).unwrap()..];
            assert_eq!(last.matches(r#""r":"op""#).count(), 4);
        });
    }

    /// The document's owner closes it, someone else has it, and the owner gets it back, each with their
    /// own files.
    #[test]
    fn a_session_goes_to_someone_else_and_back_on_disk() {
        let [owners, mias] = [0, 1].map(|_| {
            let room = room(SOON, Plan::default());
            room.server.keep_files(Paused::new(room.root()));
            room
        });
        owners.server.register("doc", "t", "h");
        owners.server.has_way("doc", true);
        let mut host = owners.hello("doc", "host");
        host.until("welcome");
        let bridge = owners.server.bridge();
        assert!(bridge.let_in("doc", "mia's", "Mia"));
        let (conn, rx) = bridge.connect_guest("doc", Some("mia's".into()));
        let hello = json!({ "t": "hello", "v": 1, "token": "t", "client": "mia", "clientKey": "k", "name": "Mia", "canHost": true });
        bridge.handle(conn, &hello.to_string());
        let mut mia = Person {
            bridge,
            conn,
            rx,
            name: "mia".into(),
            made: 0,
        };
        mia.until("welcome");
        mia.change();
        host.change();
        host.until_change(2);
        host.send(json!({ "t": "save", "seq": 2, "sha": "s2" }));
        host.send(json!({ "t": "saved", "seq": 2, "sha": "s2" }));

        // Mia's Writan writes it down from her copy, and says so. The owner's file says it before anyone hears.
        host.send(json!({ "t": "hand-over" }));
        let offer: Offer = serde_json::from_value(mia.one("offer")).unwrap();
        let mut copy = read(&owners.root(), "doc");
        copy.head.guest = Some(crate::collab::store::AsGuest {
            id: "hers".into(),
            client: "mia".into(),
            client_key: "k".into(),
            home: None,
        });
        let keys = [1, 2].map(|n| iroh::SecretKey::from_bytes(&[n; 32]));
        let [at_home, at_hers] = [&keys[0], &keys[1]].map(|k| invite_for_tests(k, "doc"));
        let home = Way {
            invite: at_home.clone(),
            seat: "mia's".into(),
        };
        let sign_with = keys[1].clone();
        mias.server
            .sign_with(p2p::signs_with((sign_with.clone(), sign_with)));
        let hers = Paused::new(mias.root());
        hers.ready(offer.clone(), copy, at_hers.clone(), Some(home))
            .unwrap();
        // It isn't hers before she hears the pass, whatever happens to her Writan.
        let hers = Paused::new(mias.root());
        assert!(hers.standing_in("hers").is_none() && hers.take("doc", false).is_err());
        assert!(hers.listens().internet, "someone may bring it");
        mia.send(json!({ "t": "ready", "lock": offer.lock, "to": at_hers }));
        let moved: Place = serde_json::from_value(host.one("moved")).unwrap();
        assert_eq!((moved.turn, &*moved.name), (1, "Mia"));
        wait_for("the owner's to be put away", || {
            !owners.server.has_session("doc")
        });
        // The owner's Writan knows from its file, also after a restart.
        wait_for("the owner's file to be let go of", || {
            Paused::new(owners.root()).at("doc").is_some()
        });
        let theirs = Paused::new(owners.root());
        // Something else changed the file: that opens as it is, with an offer of the shared version.
        assert!(matches!(
            theirs.find("/a.docx", "other"),
            Some(crate::collab::paused::Found::Changed(_))
        ));
        let went = crate::collab::paused::Found::Moved("doc".into(), moved.clone());
        assert_eq!(theirs.find("/a.docx", "s2"), Some(went));
        assert!(theirs.take("doc", false).is_err() && theirs.listens().internet);

        // The owner's Writan brings hers the pass, in case nobody else could.
        mias.server.keep_files(hers.clone());
        let (owners_bridge, bridge) = (owners.server.bridge(), mias.server.bridge());
        let [bring] = &owners_bridge.errands()[..] else {
            panic!("it's known already");
        };
        assert_eq!((bring.what, &bring.to), (What::Passed, &at_hers));
        assert!(!serde_json::to_string(bring).unwrap().contains(&moved.seat));
        let wrong = Place {
            pass: "other".into(),
            ..bring.place.clone()
        };
        assert_eq!(
            bridge.hear("doc", &wrong, false),
            (Whereabouts::Unclear, false)
        );
        assert_eq!(
            bridge.hear("doc", &bring.place, false),
            (Whereabouts::Here(1), true)
        );
        assert_eq!(
            bridge.hear("doc", &bring.place, false),
            (Whereabouts::Here(1), false)
        );
        owners_bridge.told(bring, &Whereabouts::Here(1), None);
        assert!(owners_bridge.errands().is_empty());
        // Hers tells the owner's.
        let [has] = &bridge.errands()[..] else {
            panic!("they don't know");
        };
        assert_eq!((has.what, &has.to), (What::Has, &at_home));
        assert_eq!(
            owners_bridge.hear("doc", &has.place, true).0,
            Whereabouts::There(1)
        );
        // Hers is in Shared with me, so there's nothing to say about it at launch, and it never goes by itself.
        let years = std::time::SystemTime::now() + Duration::from_secs(1 << 27);
        assert!(hers.check(years).is_empty());
        assert_eq!(hers.standing_in("hers").as_deref(), Some("doc"));
        let at_hers = mias.server.resume("doc", None).unwrap();
        // It's still hers to tell the owner about while it's open.
        assert_eq!(bridge.errands(), std::slice::from_ref(has));

        // Mia goes on with it, and the owner comes back.
        let (conn, rx) = bridge.connect_async("doc");
        let mut hello = json!({ "t": "hello", "v": 1, "token": at_hers.token, "client": "mia", "clientKey": "k", "hostKey": at_hers.host_key });
        bridge.handle(conn, &hello.to_string());
        let mut mia = Person {
            bridge: bridge.clone(),
            conn,
            rx,
            name: "mia".into(),
            made: 1,
        };
        assert_eq!(mia.until("welcome")[0]["ops"].as_array().unwrap().len(), 2);
        mia.change();
        mia.until_change(3);
        let seat = crate::collab::relay::hashed(&moved.seat);
        let (conn, rx) = bridge.connect_guest("doc", Some(seat));
        hello = json!({ "t": "hello", "v": 1, "token": at_hers.token, "client": "host2", "clientKey": "k2", "canHost": true });
        bridge.handle(conn, &hello.to_string());
        let mut host = Person {
            bridge,
            conn,
            rx,
            name: "host2".into(),
            made: 0,
        };
        host.until("welcome");
        host.send(json!({ "t": "hand-over" }));
        let offer: Offer = serde_json::from_value(host.one("offer")).unwrap();
        let mut copy = read(&mias.root(), "doc");
        copy.head.guest = None;
        let lock = offer.lock.clone();
        theirs.ready(offer, copy, at_home.clone(), None).unwrap();
        // Until they hear the pass, the owner's file still says that she has it.
        assert_eq!(theirs.at("doc").as_ref(), Some(&moved));
        host.send(json!({ "t": "ready", "lock": lock, "to": at_home }));
        let back: Place = serde_json::from_value(host.one("moved")).unwrap();
        wait_for("Mia's to go", || !mias.server.has_session("doc"));
        assert_eq!(
            theirs.hear("doc", &back, false),
            (Whereabouts::Here(2), true)
        );
        let theirs = Paused::new(owners.root());
        // It's an ordinary session of the document again, with what the file has and what it doesn't.
        assert_eq!(
            theirs.find("/a.docx", "s2"),
            Some(crate::collab::paused::Found::Same("doc".into()))
        );
        let (store, contents) = theirs.take("doc", false).unwrap();
        assert_eq!(contents.ops().count(), 3);
        assert_eq!(
            contents.outline().on_disk(|p| p == "/a.docx", Some("s2")),
            OnDisk::Holds(2)
        );
        drop(store);
        // Hers knows where it went, for whoever comes there for it. After a while nobody does.
        let hers = || Paused::new(mias.root());
        wait_for("Mia's file to be let go of", || hers().at("doc").is_some());
        let hers = hers();
        assert_eq!(hers.at("doc").unwrap().turn, 2);
        let after =
            |days: u64| std::time::SystemTime::now() + Duration::from_secs(days * 24 * 60 * 60);
        assert!(hers.check(after(59)).is_empty() && hers.ids() == ["doc"]);
        assert!(hers.check(after(61)).is_empty() && hers.ids().is_empty());
    }

    #[test]
    fn the_file_has_what_everyone_heard_and_goes_with_the_session() {
        for quit in [false, true] {
            let room = room(SOON, Plan::default());
            room.server.keep_files(Paused::new(room.root()));
            let (mut host, mut guest) = room.share("doc");
            guest.change();
            host.until("op");
            host.send(json!({ "t": "save", "seq": 1, "sha": "s1", "old": "s0" }));
            host.until("noted");
            let c = read(&room.root(), "doc");
            let here = |p: &str| p == "/a.docx";
            assert_eq!(
                (c.cut, c.ops().count(), c.opening.as_slice()),
                (0, 1, &[0u8, 1, 2][..])
            );
            assert_eq!(
                (c.head.path.as_deref(), c.head.sha.as_deref()),
                (Some("/a.docx"), Some("s0"))
            );
            assert_eq!(c.head.engine, "e");
            assert!(matches!(
                c.outline().on_disk(here, Some("s1")),
                OnDisk::Unnoted(1, Note::Saved { .. })
            ));
            // A guest can't say it was saved.
            guest.send(json!({ "t": "saved", "seq": 1, "sha": "s1" }));
            assert_eq!(guest.until("error").last().unwrap()["code"], "not-host");
            host.send(json!({ "t": "saved", "seq": 1, "sha": "s1" }));
            host.change();
            host.until("op");
            let c = read(&room.root(), "doc");
            let on_disk = c.outline().on_disk(here, Some("s1"));
            assert_eq!((c.ops().count(), on_disk), (2, OnDisk::Holds(1)));
            // Nobody elsewhere had a way in, so there's nobody to wait for.
            if quit {
                room.server.pause_all();
            } else {
                host.bridge.disconnect(host.conn);
            }
            guest.until("end");
            wait_for("the file to go", || !room.folder("doc").exists());
        }
    }

    #[test]
    fn a_change_nobody_heard_of_isnt_taken_when_sharing_ends() {
        let room = room(SOON * 4, Plan::default());
        let (mut host, mut guest) = room.share("doc");
        guest.change();
        guest.until("op");
        room.plan(|p| p.stuck = true);
        guest.change();
        host.send(json!({ "t": "presence", "data": 1 }));
        let mut late = room.hello("doc", "late");
        host.send(json!({ "t": "end" }));
        // Nor someone who came meanwhile, whose welcome has it.
        let heard = late.until("end");
        assert_eq!(kinds(&heard)[0], "end");
        assert!(!heard.iter().any(|m| m.to_string().contains("steps")));
        let heard = guest.until("end");
        assert_eq!(kinds(&heard)[0], "end");
        host.until("end");
        room.plan(|p| p.stuck = false);
        wait_for("the file to go", || !room.folder("doc").exists());
    }

    #[test]
    fn nothing_waits_for_a_connection_thats_gone() {
        let room = room(SOON * 4, Plan::default());
        let (mut host, mut guest) = room.share("doc");
        room.plan(|p| p.stuck = true);
        guest.change();
        let waits = || {
            let s = room.server.state.lock().unwrap();
            s.keep.as_ref().unwrap().sessions["doc"].waits_for()
        };
        let here = [host.conn, guest.conn];
        // It drops, and the relay hears of that.
        let gone = room.hello("doc", "late");
        assert_eq!(waits(), [host.conn, guest.conn, gone.conn].into());
        gone.bridge.disconnect(gone.conn);
        assert_eq!(waits(), here.into());
        // Or the relay finds out when it comes back.
        room.hello("doc", "late");
        let mut again = room.hello("doc", "late");
        assert_eq!(waits(), [host.conn, guest.conn, again.conn].into());
        room.plan(|p| p.stuck = false);
        assert_eq!(kinds(&again.until("welcome")), ["welcome"]);
        host.until("op");
        guest.until("op");
    }

    #[test]
    fn everyone_hears_everything_in_order_on_a_slow_disk() {
        let slow = Duration::from_millis(7);
        let room = room(
            SOON,
            Plan {
                slow,
                ..Plan::default()
            },
        );
        let (host, guest) = room.share("doc");
        let mut people = [host, guest];
        std::thread::scope(|s| {
            for person in &mut people {
                s.spawn(move || {
                    for i in 0..200 {
                        person.change();
                        if i % 3 == 0 {
                            person.send(json!({ "t": "presence", "data": i }));
                        }
                        if i % 20 == 0 {
                            std::thread::sleep(Duration::from_millis(3));
                        }
                    }
                });
            }
        });
        for person in &mut people {
            wait_for("all of it", || person.rx.len() >= 400 + 67);
            let heard = person.heard();
            let seqs = heard.iter().filter_map(|m| m["seq"].as_u64());
            assert_eq!(seqs.collect::<Vec<_>>(), (1..=400).collect::<Vec<_>>());
            // A caret comes after its own person's changes before it.
            let mut made = 0;
            for m in &heard {
                match m["t"].as_str().unwrap() {
                    "op" if m["client"] != person.name.as_str() => made += 1,
                    "presence" => assert_eq!(made, m["data"].as_u64().unwrap() + 1),
                    _ => {}
                }
            }
        }
        // Many changes to a sync, or this would have taken seconds.
        assert!(room.disk.0.lock().unwrap().syncs < 200);
    }

    /// The file says who was let in, whose client ids are whose, and who was removed, all with
    /// hashes only, and nobody hears of a removal before it's there.
    #[test]
    fn the_file_has_who_was_let_in_and_removed() {
        use super::super::relay::hashed;
        let room = room(SOON * 4, Plan::default());
        let (mut host, _) = room.share("doc");
        let seat = hashed("lee's seat");
        let bridge = room.server.bridge();
        assert!(bridge.let_in("doc", &seat, "Lee"));
        let (conn, rx) = bridge.connect_guest("doc", Some(seat.clone()));
        let mut lee = Person {
            bridge,
            conn,
            rx,
            name: "lee".into(),
            made: 0,
        };
        lee.send(
            json!({ "t": "hello", "v": 1, "token": "t", "client": "lee", "clientKey": "lee's key" }),
        );
        lee.until("welcome");
        assert_eq!(room.server.seat_of("doc", "lee"), Some(seat.clone()));
        room.plan(|p| p.stuck = true);
        host.heard();
        room.server.remove("doc", &seat);
        std::thread::sleep(Duration::from_millis(50));
        assert!(lee.heard().is_empty() && host.heard().is_empty());
        room.plan(|p| p.stuck = false);
        assert_eq!(kinds(&host.until("removed")), ["leave", "removed"]);
        assert_eq!(lee.until("end")[0]["reason"], "removed");
        // And without a file.
        let away = hashed("another seat");
        lee.bridge.let_in("doc", &away, "Bo");
        room.server
            .state
            .lock()
            .unwrap()
            .unkept("doc", &StoreError::Slow);
        room.server.remove("doc", &away);
        host.until("removed");
    }

    #[test]
    fn who_was_let_in_and_removed_reads_back() {
        use super::super::relay::hashed;
        let room = room(SOON, Plan::default());
        // However busy the disk is.
        let root = room.root();
        room.server.keep_with(
            SOON * 4,
            keep::MOST,
            Paused::new(root.clone()),
            move |head, opening| Store::create(&root, head, opening),
        );
        let (mut host, _) = room.share("doc");
        let seat = hashed("lee's seat");
        let bridge = room.server.bridge();
        bridge.let_in("doc", &seat, "Lee");
        let (conn, _rx) = bridge.connect_guest("doc", Some(seat.clone()));
        let hello = json!({ "t": "hello", "v": 1, "token": "t", "client": "lee", "clientKey": "lee's key" });
        bridge.handle(conn, &hello.to_string());
        room.server.remove("doc", &seat);
        host.until("removed");
        let notes = read(&room.root(), "doc").records;
        let guest = |removed| {
            Record::Note(Note::Guest {
                seat: seat.clone(),
                name: "Lee".into(),
                removed,
                first: None,
            })
        };
        let claim = |client: &str, key: &str, seat: &str| {
            Record::Note(Note::Claim {
                client: client.into(),
                key: hashed(key),
                seat: seat.into(),
                name: String::new(),
                agent: None,
                host: client == "host",
            })
        };
        assert_eq!(
            notes,
            [
                claim("host", "host", ""),
                claim("guest", "guest", ""),
                guest(false),
                claim("lee", "lee's key", &seat),
                guest(true),
            ]
        );
        let log = std::fs::read(room.folder("doc").join("log")).unwrap();
        let has = |s: &str| log.windows(s.len()).any(|w| w == s.as_bytes());
        assert!(!has("lee's seat") && !has("lee's key"));
    }

    // ── Pausing and going on ──

    use super::super::relay::hashed;

    /// A Writan that shares `/a.docx`, whose files outlive it.
    struct Writan {
        server: Server,
        root: PathBuf,
    }

    impl Writan {
        fn start(root: &Path) -> Writan {
            let server = Server::start(Policy::Registered, &[0]).unwrap();
            server.keep_files(Paused::new(root.to_owned()));
            Writan {
                server,
                root: root.to_owned(),
            }
        }

        fn join(&self, client: &str, seat: Option<&str>, more: Value) -> Person {
            let bridge = self.server.bridge();
            let (conn, rx) = bridge.connect_guest("doc", seat.map(hashed));
            let mut hello = json!({ "t": "hello", "v": 1, "token": "t", "client": client,
                "clientKey": client, "name": client });
            for (k, v) in more.as_object().unwrap() {
                hello[k] = v.clone();
            }
            bridge.handle(conn, &hello.to_string());
            Person {
                bridge,
                conn,
                rx,
                name: client.into(),
                made: 0,
            }
        }

        /// Shares the document with two people, `lee` and `bo`.
        fn share(&self) -> (Person, Person, Person) {
            self.server.register("doc", "t", "h");
            let file = json!({ "path": "/a.docx", "sha": "s0" });
            let snapshot =
                json!({ "name": "a.docx", "kind": "docx", "bytes": "AAEC", "file": file });
            let hello = json!({ "hostKey": "h", "snapshot": snapshot });
            let mut host = self.join("host", None, hello);
            host.until("welcome");
            self.server.has_way("doc", true);
            for name in ["lee", "bo"] {
                assert!(self.server.bridge().let_in("doc", &hashed(name), name));
            }
            let mut lee = self.join("lee", Some("lee"), json!({}));
            lee.until("welcome");
            let mut bo = self.join("bo", Some("bo"), json!({}));
            bo.until("welcome");
            (host, lee, bo)
        }

        fn resume(&self, sha: &str) -> Resumed {
            let resumed = self.server.resume("doc", Some(("/a.docx", sha)));
            resumed.unwrap()
        }

        /// The host's page comes back, as a new copy.
        fn host_again(&self, client: &str) -> (Person, Value) {
            let mut host = self.join(client, None, json!({ "hostKey": "h" }));
            let welcome = host.until("welcome").remove(0);
            (host, welcome)
        }
    }

    /// The last change someone heard, as they say it when they come back.
    fn last(heard: &[Value]) -> Value {
        let op = heard.iter().rfind(|m| m["t"] == "op").unwrap();
        json!({ "since": op["seq"], "h": op["h"] })
    }

    fn seqs(ops: &Value) -> Vec<u64> {
        let ops = ops.as_array().unwrap().iter();
        ops.map(|op| op["seq"].as_u64().unwrap()).collect()
    }

    #[test]
    fn a_document_thats_opened_again_goes_on_being_shared() {
        // The host closes the tab, or the page goes, or Writan quits, or stops dead.
        for how in ["pause", "page", "quit", "crash"] {
            let tmp = tempfile::tempdir().unwrap();
            let writan = Writan::start(&tmp.path().join("collab"));
            let (mut host, mut lee, mut bo) = writan.share();
            lee.change();
            host.change();
            host.until("op");
            host.send(json!({ "t": "save", "id": 1, "seq": 1, "sha": "s1", "old": "s0" }));
            host.until("noted");
            host.send(json!({ "t": "saved", "seq": 1, "sha": "s1" }));
            bo.change();
            let has = last(&lee.until_change(3));
            bo.until("op");
            writan.server.remove("doc", &hashed("bo"));
            bo.until("end");
            let after = tempfile::tempdir().unwrap();
            let mut root = writan.root.clone();
            match how {
                "pause" => host.send(json!({ "t": "pause" })),
                "page" => host.bridge.disconnect(host.conn),
                "quit" => writan.server.pause_all(),
                _ => {
                    host.until("removed");
                    root = after.path().join("collab");
                    std::fs::create_dir_all(root.join("host-doc")).unwrap();
                    let log = |root: &Path| root.join("host-doc").join("log");
                    std::fs::copy(log(&writan.root), log(&root)).unwrap();
                }
            }
            if how != "crash" {
                assert_eq!(kinds(&lee.until("paused")).last(), Some(&"close"), "{how}");
                // They ask at once whether it's back.
                let mut early = writan.join("lee", Some("lee"), has.clone());
                assert_eq!(early.until("error")[0]["code"], "paused", "{how}");
            }
            wait_for("it to close", || {
                !matches!(store_look(&root), Left::NotOurs)
            });
            let writan = Writan::start(&root);
            let mut early = writan.join("lee", Some("lee"), has.clone());
            assert_eq!(early.until("error")[0]["code"], "paused", "{how}");

            let resumed = writan.resume("s1");
            assert_eq!((resumed.saved, resumed.name.as_str()), (Some(1), "a.docx"));
            assert!(resumed.ways.internet && !resumed.ways.nearby);
            let (mut host, welcome) = writan.host_again("host-2");
            assert_eq!(welcome["snapshot"], "AAEC");
            assert_eq!(seqs(&welcome["ops"]), [1, 2, 3], "{how}");
            let gone = welcome["gone"].as_array().unwrap().iter();
            let gone: Vec<_> = gone
                .map(|g| (g["name"].as_str(), g["host"] == true))
                .collect();
            let people = [
                (Some("host"), true),
                (Some("lee"), false),
                (Some("bo"), false),
            ];
            assert_eq!(gone, people, "{how}");

            // Whoever was let in comes back without being asked about, and gets only what's new.
            host.change();
            host.until("op");
            let mut lee = writan.join("lee", Some("lee"), has);
            assert_eq!(seqs(&lee.until("welcome")[0]["ops"]), [4], "{how}");
            // The change that was out when it stopped goes again. It's there already.
            lee.change();
            assert_eq!(lee.until("op")[0]["seq"], 1, "{how}");
            lee.change();
            assert_eq!(lee.until("op")[0]["seq"], 5, "{how}");
            // Whoever was removed doesn't.
            let mut bo = writan.join("bo", Some("bo"), json!({}));
            assert_eq!(bo.until("error")[0]["code"], "removed", "{how}");
            // Nor does anyone take the client id the host had.
            let mut thief = writan.join("host", Some("lee"), json!({ "clientKey": "x" }));
            assert_eq!(thief.until("error")[0]["code"], "bad-message", "{how}");

            // And again, as often as it takes.
            host.send(json!({ "t": "pause" }));
            lee.until("paused");
            assert_eq!(writan.resume("s1").saved, Some(1));
            let (host, welcome) = writan.host_again("host-3");
            assert_eq!(seqs(&welcome["ops"]), [1, 2, 3, 4, 5], "{how}");
            // Only stopping ends it.
            host.send(json!({ "t": "end" }));
            wait_for("the file to go", || !root.join("host-doc").exists());
            let mut late = writan.join("lee", Some("lee"), json!({}));
            assert_eq!(late.until("error")[0]["code"], "no-session", "{how}");
        }
    }

    /// The host's files were put back as they were a while ago, and other changes made since.
    #[test]
    fn a_copy_with_more_than_the_host_has_doesnt_go_on_from_it() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("collab");
        let writan = Writan::start(&root);
        let (mut host, mut lee, _bo) = writan.share();
        host.change();
        let one = last(&lee.until("op"));
        let log = root.join("host-doc").join("log");
        let earlier = std::fs::read(&log).unwrap();
        host.change();
        let two = last(&lee.until("op"));
        host.send(json!({ "t": "pause" }));
        lee.until("paused");
        drop(writan);
        wait_for("it to close", || {
            !matches!(store_look(&root), Left::NotOurs)
        });
        std::fs::write(&log, earlier).unwrap();

        let writan = Writan::start(&root);
        writan.resume("s0");
        let (mut host, _) = writan.host_again("host-2");
        let code = |has: &Value| {
            let mut lee = writan.join("lee", Some("lee"), has.clone());
            let heard = lee.until_any(&["welcome", "error"]);
            let refused = heard.iter().find_map(|m| m["code"].as_str());
            refused.unwrap_or("in").to_owned()
        };
        // It has a change the host lost.
        assert_eq!(code(&two), "resync-required");
        host.change();
        host.until("op");
        // Just as many now, but not the same.
        assert_eq!(code(&two), "resync-required");
        // From before changes had names, nobody could tell.
        assert_eq!(code(&json!({ "since": 1 })), "resync-required");
        // This one has nothing the host doesn't.
        assert_eq!(code(&one), "in");
    }

    fn store_look(root: &Path) -> Left {
        super::super::store::look(root, "doc")
    }

    #[test]
    fn a_session_without_a_file_ends_instead_of_pausing() {
        let tmp = tempfile::tempdir().unwrap();
        let writan = Writan::start(&tmp.path().join("collab"));
        let (mut host, mut lee, _bo) = writan.share();
        let state = &writan.server.state;
        state.lock().unwrap().unkept("doc", &StoreError::Full);
        host.until("unkept");
        host.send(json!({ "t": "pause" }));
        assert!(kinds(&lee.until("end")).ends_with(&["end", "close"]));
        // Only the host pauses.
        let writan = Writan::start(&tmp.path().join("other"));
        let (_host, mut lee, _bo) = writan.share();
        lee.send(json!({ "t": "pause" }));
        assert_eq!(lee.until("error").last().unwrap()["code"], "not-host");
    }

    /// The document was saved, and Writan stopped before it could note that.
    #[test]
    fn a_save_that_wasnt_noted_is_when_it_goes_on() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().join("collab");
        let writan = Writan::start(&root);
        let (mut host, mut lee, _bo) = writan.share();
        host.change();
        host.until("op");
        host.send(json!({ "t": "save", "id": 1, "seq": 1, "sha": "s1", "old": "s0" }));
        host.until("noted");
        host.send(json!({ "t": "pause" }));
        lee.until("paused");
        assert_eq!(writan.resume("s1").saved, Some(1));
        let (mut host, _) = writan.host_again("host-2");
        host.change();
        host.until("op");
        let c = read(&root, "doc");
        let on_disk = c.outline().on_disk(|p| p == "/a.docx", Some("s1"));
        assert_eq!(on_disk, OnDisk::Holds(1));
        // Nobody else can have it meanwhile.
        assert!(matches!(
            writan.server.resume("doc", None),
            Err(OpenError::Busy)
        ));
    }
}
