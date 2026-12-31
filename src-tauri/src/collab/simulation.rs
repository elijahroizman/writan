//! Whatever happens to the computers a session goes between, and in whatever order: nobody loses what they heard
//! was taken, no turn is had by two, and once everyone can reach each other they're all in one session.
//!
//! Relays, files, errands and votes are the app's own. The pages are made up here, and do what `session.ts` does. Messages
//! wait until something delivers them, and are lost with their connection. Time only passes when something says so.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::{Arc, Mutex};

use iroh::SecretKey;
use proptest::prelude::*;
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedReceiver;

use super::errands::{Errand, What, Whereabouts};
use super::lost::{Answer, Ask, Asks, Guest, Lost};
use super::p2p::{id_of, invite_for_tests, signs_with};
use super::paused::Paused;
use super::relay::{hashed, ConnId, Next, Offer, Policy};
use super::server::{RelayBridge, Server};
use super::socket::Cmd;
use super::store::{AsGuest, Contents, Head, History, Op, Record, Way, VERSION};
use super::turns::{Place, Roster, Signed, Voter};

const S: &str = "doc";
const PEOPLE: usize = 5;
/// Someone in a browser, who never has the session.
const BROWSER: usize = 4;

fn key(who: usize) -> SecretKey {
    SecretKey::from_bytes(&[who as u8 + 1; 32])
}

/// A connection of someone's page.
struct Conn {
    to: usize,
    id: ConnId,
    bridge: RelayBridge,
    heard: UnboundedReceiver<Cmd>,
    says: VecDeque<Value>,
    host: bool,
    live: bool,
    /// Where that is, for someone who came there.
    place: Option<Place>,
}

/// Someone's page, with what their Writan keeps of it for them.
#[derive(Default)]
struct Page {
    open: bool,
    /// They're closing it, and wait for someone else to have the session.
    leaves: bool,
    conn: Option<Conn>,
    /// Where it was last.
    at: Option<Place>,
    /// How often it tried since, to try there and at home in turn.
    tries: usize,
    turn: u64,
    /// The changes it has, as the relay wrote them.
    ops: Vec<String>,
    /// What hasn't come back yet, and what it brings, in order. The first is out once it has an id.
    unsent: VecDeque<Change>,
    /// How many it made, and how many it sent.
    typed: u64,
    sent: u64,
    /// The last offer it had.
    lock: Option<String>,
    /// What it heard of who counts. In a browser, its seats too, by turn.
    next: Option<Next>,
    seats: HashMap<u64, String>,
    /// It still has to bring something, so it opens by itself.
    left: bool,
    /// How often it did.
    opened: usize,
    /// The seats that were refused, and where and when.
    refused: HashSet<(String, u64, String)>,
}

/// A change that has to go.
#[derive(Clone, Debug)]
struct Change {
    name: String,
    /// It's someone's that this one brings.
    brings: bool,
    id: Option<String>,
}

/// What a change is called, from the relay's entry: who made it, and its number there.
fn name(entry: &str) -> String {
    let e: Value = serde_json::from_str(entry).unwrap();
    let (client, own) = match &e["was"] {
        Value::Null => (&e["client"], &e["steps"]["own"]),
        was => (&was["client"], &was["own"]),
    };
    format!("{}:{}", client.as_str().unwrap(), own[0])
}

impl Page {
    fn history(&self, epoch: &str) -> History {
        let mut history = History::new(epoch.to_owned());
        self.ops.iter().for_each(|op| drop(history.push(op)));
        history
    }

    /// Sends the next change, if none is out.
    fn flush(&mut self, who: usize) {
        let Some(conn) = self.conn.as_mut().filter(|c| c.live) else {
            return;
        };
        if let Some(first) = self.unsent.front_mut().filter(|c| c.id.is_none()) {
            self.sent += 1;
            let id = format!("c{who}:{}", self.sent);
            first.id = Some(id.clone());
            conn.says.push_back(op(who, &id, first));
        } else if self.unsent.is_empty() && who == 0 && !conn.host {
            // The owner gets it back once they have nothing left to bring.
            conn.says.push_back(json!({ "t": "hand-over" }));
        }
    }

    /// Hears a change.
    fn take(&mut self, entry: &str) -> String {
        let name = name(entry);
        self.ops.push(entry.to_owned());
        self.unsent.retain(|c| c.name != name);
        name
    }
}

struct Writan {
    server: Server,
    paused: Arc<Paused>,
    lost: Arc<Mutex<Lost>>,
}

struct Computer {
    files: tempfile::TempDir,
    writan: Option<Writan>,
    /// Only those in the same network reach each other. In the last one, nobody does.
    net: usize,
    page: Page,
}

const NOWHERE: usize = 2;

struct World {
    all: Vec<Computer>,
    /// Connections that broke without their relay having noticed.
    broken: Vec<(RelayBridge, ConnId)>,
    /// The changes anyone heard were taken, by name.
    taken: HashSet<String>,
    /// Who had each turn, and the latest each had.
    turns: HashMap<u64, usize>,
    latest: [u64; PEOPLE],
    now: u64,
    random: u32,
    /// What happened, for a failure.
    log: Log,
}

/// Says what it has when the test fails while it's there.
#[derive(Default)]
struct Log(Vec<String>);

impl Drop for Log {
    fn drop(&mut self) {
        if std::thread::panicking() {
            eprintln!("What happened:\n{}", self.0.join("\n"));
        }
        if std::env::var("COVER").is_ok() {
            let has = |what: &str| self.0.iter().filter(|l| l.contains(what)).count();
            let goes = has("goes on with turn");
            let owner = self
                .0
                .iter()
                .filter(|l| l.contains("0 goes on with turn"))
                .count();
            eprintln!(
                "COVER goes {goes} owner {owner} yes {} there {} resync {} brings {}",
                has(": yes"),
                has("it's elsewhere"),
                has("resync-required"),
                has("goes back and brings")
            );
        }
    }
}

#[derive(Clone, Copy, Debug)]
enum Do {
    Open(usize),
    Close(usize),
    Type(usize),
    /// A page that isn't connected tries to be.
    Go(usize),
    /// What a page says arrives, one message, or what it hears.
    Says(usize),
    Hears(usize),
    /// The owner asks for it back again.
    AskAgain,
    /// A Writan stops dead, or starts.
    Stop(usize),
    Start(usize),
    Net(usize, usize),
    /// Some of them are cut off from the others.
    Split(usize),
    Notice,
    /// Seconds pass.
    Wait(u64),
    /// Who lost the holder asks the others, and goes on if it can.
    Ask(usize),
    /// Whoever has the session stops, or is cut off with some of the others, and the rest wait for a minute.
    Lose(bool, usize),
    /// Everyone tries to go on.
    Later,
    /// All of them reach each other again.
    Meet,
    Errands(usize),
    TimeOut(usize),
    /// A guest brings every Writan the pass they heard, with their own address and without the proof.
    Lie(usize),
    /// Everything that's said arrives, so that most of what happens comes after something that worked.
    Quiet,
}

fn doing() -> impl Strategy<Value = Do> {
    // Most of what can go wrong is while the owner gets it back.
    let who = || prop_oneof![Just(0), 0..PEOPLE];
    prop_oneof![
        3 => who().prop_map(Do::Open),
        4 => who().prop_map(Do::Close),
        4 => who().prop_map(Do::Type),
        8 => who().prop_map(Do::Go),
        16 => who().prop_map(Do::Says),
        24 => who().prop_map(Do::Hears),
        5 => Just(Do::AskAgain),
        2 => who().prop_map(Do::Stop),
        3 => who().prop_map(Do::Start),
        2 => (who(), 0..=NOWHERE).prop_map(|(who, net)| Do::Net(who, net)),
        1 => (1..1usize << PEOPLE).prop_map(Do::Split),
        2 => Just(Do::Notice),
        4 => prop_oneof![Just(4), Just(20), Just(61)].prop_map(Do::Wait),
        8 => who().prop_map(Do::Ask),
        5 => (any::<bool>(), 0..1usize << PEOPLE).prop_map(|(stops, with)| Do::Lose(stops, with)),
        3 => Just(Do::Later),
        4 => Just(Do::Meet),
        3 => who().prop_map(Do::Errands),
        4 => who().prop_map(Do::TimeOut),
        2 => who().prop_map(Do::Lie),
        10 => Just(Do::Quiet),
    ]
}

impl Computer {
    fn start(&mut self, who: usize) {
        let paused = Paused::new(self.files.path().join("collab"));
        let server = Server::start(Policy::Registered, &[0]).unwrap();
        server.keep_files(paused.clone());
        let keys = signs_with((key(who), key(who)));
        server.sign_with(keys.clone());
        let lost = Arc::new(Mutex::new(Lost::new(keys, id_of)));
        server.watches(lost.clone());
        self.writan = Some(Writan {
            server,
            paused,
            lost,
        });
    }

    /// What this Writan does with a session it's in as a guest, while its page is open.
    fn lost(&self, f: impl FnOnce(&mut Lost)) {
        if let Some(writan) = &self.writan {
            f(&mut writan.lost.lock().unwrap());
        }
    }

    fn bridge(&self) -> Option<RelayBridge> {
        self.writan.as_ref().map(|w| w.server.bridge())
    }
}

fn seat(who: usize) -> String {
    format!("{who}'s")
}

impl World {
    /// The owner (0) shares a document, and the others are in it.
    fn new() -> World {
        let computer = |who| {
            let mut computer = Computer {
                files: tempfile::tempdir().unwrap(),
                writan: None,
                net: 0,
                page: Page::default(),
            };
            computer.start(who);
            computer
        };
        let mut world = World {
            all: (0..PEOPLE).map(computer).collect(),
            broken: Vec::new(),
            taken: HashSet::new(),
            turns: HashMap::new(),
            latest: [0; PEOPLE],
            now: 1_000_000,
            random: 0,
            log: Log::default(),
        };
        let writan = world.all[0].writan.as_ref().unwrap();
        writan.server.register(S, "t", "h");
        writan.server.has_way(S, true);
        world.all[0].page.open = true;
        world.connect(0, 0, None);
        let conn = world.all[0].page.conn.as_mut().unwrap();
        let mut hello = hello(0, "t", 0, None);
        hello["hostKey"] = "h".into();
        hello["snapshot"] = json!({ "name": "a.docx", "kind": "docx", "bytes": "AAEC", "file": { "path": "/a.docx", "sha": "s0", "engine": "", "version": "" } });
        conn.says.push_back(hello);
        world.quiet();
        let bridge = world.all[0].bridge().unwrap();
        bridge.is_at(S, invite_for_tests(&key(0), S));
        for who in 1..PEOPLE {
            let bridge = world.all[0].bridge().unwrap();
            assert!(bridge.let_in(S, &hashed(&seat(who)), "guest"));
            world.all[who].page.open = true;
            world.go(who);
        }
        world.quiet();
        world
    }

    fn connect(&mut self, who: usize, to: usize, seat: Option<String>) {
        let bridge = self.all[to].bridge().unwrap();
        let host = seat.is_none();
        let (id, heard) = bridge.connect_guest(S, seat);
        self.all[who].page.conn = Some(Conn {
            to,
            id,
            bridge,
            heard,
            says: VecDeque::new(),
            host,
            live: false,
            place: None,
        });
    }

    fn reaches(&self, who: usize, to: usize) -> bool {
        let (here, there) = (self.all[who].net, self.all[to].net);
        self.all[to].writan.is_some() && (who == to || here == there && here != NOWHERE)
    }

    /// The page of whoever this is goes on without its connection. The relay may take a while to notice.
    fn drop_conn(&mut self, who: usize, noticed: bool) {
        self.disconnected(who);
        if let Some(conn) = self.all[who].page.conn.take() {
            match noticed {
                true => conn.bridge.disconnect(conn.id),
                false => self.broken.push((conn.bridge, conn.id)),
            }
        }
    }

    fn disconnected(&mut self, who: usize) {
        let now = self.now;
        self.all[who].lost(|l| l.is_connected(S, false, now));
    }

    fn hello(&self, who: usize, token: &str) -> Value {
        let page = &self.all[who].page;
        let history = page.history(&self.epoch());
        let since = page.ops.len() as u64;
        hello(
            who,
            token,
            page.turn,
            Some((since, history.name(since).unwrap())),
        )
    }

    /// Where someone goes for a place, with the seat they have there. `None` when nobody said that, as someone who knows more
    /// has to say it. Only the owner's computer gets to see the one the owner gave them.
    fn with_seat(&self, who: usize, at: Place) -> Option<Place> {
        if !at.seat.is_empty() {
            return Some(at);
        }
        let is_home = who != 0 && person(&at.to) == 0;
        let lost = at.signed.last().and_then(Signed::roster).map(|r| r.turn);
        let theirs = lost.and_then(|turn| self.all[who].page.seats.get(&turn));
        let seat = is_home.then(|| seat(who)).or_else(|| theirs.cloned())?;
        Some(Place { seat, ..at })
    }

    /// Connects to the session on this person's own computer, as `collab_known` and the page do.
    fn here(&mut self, who: usize) -> bool {
        let Some(writan) = &self.all[who].writan else {
            return false;
        };
        if !writan.paused.holds(S, who == 0) {
            return false;
        }
        let resumed = writan.server.resume(S, None).expect("it's here");
        let bridge = writan.server.bridge();
        bridge.is_at(S, invite_for_tests(&key(who), S));
        self.all[who].lost(|l| l.forget(S));
        self.connect(who, who, None);
        let mut hello = self.hello(who, &resumed.token);
        hello["hostKey"] = resumed.host_key.into();
        self.all[who]
            .page
            .conn
            .as_mut()
            .unwrap()
            .says
            .push_back(hello);
        true
    }

    fn go(&mut self, who: usize) {
        let page = &self.all[who].page;
        if !page.open || page.conn.is_some() || self.all[who].writan.is_none() || self.here(who) {
            return;
        }
        let home = (who != 0).then(|| Place {
            to: invite_for_tests(&key(0), S),
            seat: seat(who),
            ..Place::default()
        });
        if who != BROWSER {
            let own = (who == 0).then(|| invite_for_tests(&key(0), S));
            let (next, now) = (self.all[who].page.next.clone(), self.now);
            let known = self.all[who].writan.as_ref().and_then(|w| w.paused.at(S));

            let guest = Guest {
                own,
                owner: Some(key(0).public()),
                from: known,
                ..Guest::default()
            };
            self.all[who].lost(|l| l.watch(S, guest, next, now));
        }
        // Its own Writan can know more, as whoever has it tells the owner's, and someone who had it knows where it went.
        let known = self.all[who].writan.as_ref().and_then(|w| w.paused.at(S));
        self.found(who, known);
        let mut told = None;
        self.all[who].lost(|l| told = l.at(S).cloned());
        self.found(who, told);
        let page = &mut self.all[who].page;
        let mut ways: Vec<Place> = page.at.clone().into_iter().chain(home).collect();
        // Someone in a browser hears nothing from others, and tries whoever could have it by now.
        if let Some(next) = page.next.as_ref().filter(|_| who == BROWSER) {
            ways.extend(next.who.iter().map(|to| Place {
                to: to.clone(),
                turn: next.turn,
                seat: next.seat.clone(),
                ..Place::default()
            }));
        }
        if ways.is_empty() {
            return;
        }
        let at = ways[page.tries % ways.len()].clone();
        page.tries += 1;
        let to = person(&at.to);
        if to == who || !self.reaches(who, to) {
            self.log.0.push(format!("  {who} can't go to {to}"));
            return;
        }
        // What `p2p.rs` does with someone who comes with a seat.
        let bridge = self.all[to].bridge().unwrap();
        let theirs = hashed(&at.seat);
        // Whoever that is can still have an earlier turn than this one was in.
        let mut latest = None;
        self.all[who].lost(|l| latest = l.latest(S));
        let latest = latest.filter(|l| l.turn > at.turn);
        let (known, news) = bridge.hear(S, latest.as_ref().unwrap_or(&at), false);
        self.log.0.push(format!(
            "  {who} goes to {to} for turn {}: {known:?}",
            at.turn
        ));
        if who != BROWSER {
            bridge.wake(S, &theirs, Some(invite_for_tests(&key(to), S)));
        }
        if news {
            self.is_news(to);
        }
        if let Some(moved) = bridge.moved_to(S, &theirs) {
            let there = person(&moved.to);
            self.log.0.push(format!(
                "  {to} sends {who} to {there} for turn {} with seat {:?}",
                moved.turn, moved.seat
            ));
            if moved.seat.is_empty() && who != BROWSER {
                let mut told = None;
                self.all[who].lost(|l| {
                    l.is_moved(S, &moved);
                    told = l.at(S).cloned();
                });
                self.found(who, told);
            }
            self.found(who, Some(moved));
            let at = self.all[who].page.at.as_ref();
            let at = at.map(|at| (person(&at.to), at.turn, at.seat.clone()));
            self.log.0.push(format!("  {who} is to go to {at:?}"));
            return;
        }
        let token = self.all[to].writan.as_ref().and_then(|w| w.server.local(S));
        let is_out =
            bridge.refuses(S, &theirs) || token.is_some() && bridge.seat(S, &theirs).is_none();
        if is_out {
            self.log.0.push(format!("  {who} has no seat at {to}"));
            let page = &mut self.all[who].page;
            // Someone else may know which.
            if to != 0 {
                page.at
                    .take_if(|now| (&now.to, &now.seat) == (&at.to, &at.seat));
                page.refused.insert((at.to, at.turn, at.seat));
            }
            return;
        }
        let Some(token) = token else {
            return;
        };
        self.connect(who, to, Some(theirs));
        self.all[who].page.conn.as_mut().unwrap().place = Some(at);
        let mut hello = self.hello(who, &token.0);
        hello["canHost"] = (who != BROWSER).into();
        self.all[who]
            .page
            .conn
            .as_mut()
            .unwrap()
            .says
            .push_back(hello);
    }

    /// Someone's page hears where the session is, unless that's old.
    fn found(&mut self, who: usize, at: Option<Place>) {
        let Some(at) = at.and_then(|at| self.with_seat(who, at)) else {
            return;
        };
        let page = &mut self.all[who].page;
        let known = page.at.as_ref().map(|at| (at.turn, &at.to));
        let is_news =
            known.is_none_or(|(turn, to)| at.turn > turn || at.turn == turn && *to != at.to);
        if is_news
            && !page
                .refused
                .contains(&(at.to.clone(), at.turn, at.seat.clone()))
        {
            page.at = Some(at);
            page.tries = 0;
        }
    }

    /// `collab-heard`: there's news of the session on this computer.
    fn is_news(&mut self, who: usize) {
        let holds = self.all[who]
            .writan
            .as_ref()
            .is_some_and(|w| w.paused.holds(S, who == 0));
        let left = self.brings(who, false);
        let page = &self.all[who].page;
        if left || holds && page.open && !page.conn.as_ref().is_some_and(|c| c.host) {
            self.drop_conn(who, true);
            self.go(who);
        }
    }

    fn hears(&mut self, who: usize) -> bool {
        let page = &mut self.all[who].page;
        let Some(conn) = &mut page.conn else {
            return false;
        };
        let text = match conn.heard.try_recv() {
            Ok(Cmd::Text(text)) => text,
            Ok(Cmd::Binary(_)) => panic!("nobody asked for that"),
            Ok(Cmd::Close) => {
                self.disconnected(who);
                self.all[who].page.conn = None;
                self.left(who);
                return true;
            }
            Err(_) => return false,
        };
        let said: Value = serde_json::from_str(&text).unwrap();
        let cut: String = text.chars().take(90).collect();
        self.log.0.push(format!("  {who} hears {cut}"));
        match said["t"].as_str().unwrap() {
            "welcome" => {
                let turn = said["turn"].as_u64().unwrap_or(0);
                assert!(
                    turn >= page.turn,
                    "{who} went back from turn {} to {turn}",
                    page.turn
                );
                page.turn = turn;
                conn.live = true;
                page.left &= conn.host;
                if let Some(at) = conn.place.take() {
                    page.at = Some(Place { turn, ..at });
                }
                let ops: Vec<Box<serde_json::value::RawValue>> = {
                    #[derive(serde::Deserialize)]
                    struct Ops {
                        ops: Vec<Box<serde_json::value::RawValue>>,
                    }
                    serde_json::from_str::<Ops>(&text).unwrap().ops
                };
                for op in ops {
                    let name = page.take(op.get());
                    self.taken.insert(name);
                }
                let at_home = conn_is_host(page);
                if let Some(out) = page.unsent.front().filter(|c| c.id.is_some()).cloned() {
                    let id = out.id.clone().unwrap();
                    let conn = page.conn.as_mut().unwrap();
                    conn.says.push_back(op(who, &id, &out));
                } else {
                    page.flush(who);
                }
                let lock = page.lock.take();
                if at_home {
                    return true;
                }
                if who != BROWSER {
                    let at = says_at(who, who);
                    page.conn.as_mut().unwrap().says.push_back(at);
                }
                let now = self.now;
                let computer = &self.all[who];
                computer.lost(|l| l.is_connected(S, true, now));
                if let Some(lock) = lock {
                    computer.writan.as_ref().unwrap().paused.forget(S, &lock);
                }
            }
            "op" => {
                // Without its tag and the history's name in front, as in the relay's log.
                let entry = format!("{{{}", &text[text.find(r#""seq""#).unwrap()..]);
                if said["seq"] == json!(page.ops.len() + 1) {
                    let name = page.take(&entry);
                    self.taken.insert(name);
                    page.flush(who);
                }
            }
            "known" => {
                let id = said["id"].as_str().unwrap();
                let left = page.unsent.iter().any(|c| c.id.as_deref() == Some(id));
                assert!(!left, "{who} still has {id} to send, which the relay knows");
            }
            "next" => {
                let next: Next = serde_json::from_str(&text).unwrap();
                if who == BROWSER {
                    page.seats.insert(next.turn, next.seat.clone());
                }
                page.next = Some(next.clone());
                self.all[who].lost(|l| l.hears(S, next));
            }
            "offer" => {
                let offer: Offer = serde_json::from_str(&text).unwrap();
                let lock = offer.lock.clone();
                page.lock = Some(lock.clone());
                let copy = self.copy(who);
                let home = (who != 0).then(|| Way {
                    invite: invite_for_tests(&key(0), S),
                    seat: seat(who),
                });
                let paused = &self.all[who].writan.as_ref().unwrap().paused;
                let ready = paused.ready(offer, copy, invite_for_tests(&key(who), S), home);
                let mut answer = json!({ "t": "cannot", "lock": lock });
                if ready.is_ok() {
                    let to = invite_for_tests(&key(who), S);
                    answer = json!({ "t": "ready", "lock": lock, "to": to });
                }
                self.all[who]
                    .page
                    .conn
                    .as_mut()
                    .unwrap()
                    .says
                    .push_back(answer);
            }
            "void" => {
                let lock = said["lock"].as_str().unwrap();
                self.all[who]
                    .writan
                    .as_ref()
                    .unwrap()
                    .paused
                    .forget(S, lock);
            }
            "moved" => {
                let at: Place = serde_json::from_str(&text).unwrap();
                self.drop_conn(who, true);
                self.all[who].lost(|l| l.is_moved(S, &at));
                let bridge = self.all[who].bridge().unwrap();
                bridge.hear(S, &at, false);
                self.found(who, Some(at));
                self.left(who);
                self.go(who);
            }
            "paused" | "end" => {
                assert_ne!(said["t"], "end", "nobody ended it");
                self.drop_conn(who, true);
                self.left(who);
            }
            "error" if said["code"] == "resync-required" => {
                // It goes back to the last change both have, and brings the rest (`Guests::back`).
                let names: Vec<(u64, String)> =
                    serde_json::from_value(said["names"].clone()).unwrap();
                self.drop_conn(who, true);
                let epoch = self.epoch();
                let page = &mut self.all[who].page;
                let history = page.history(&epoch);
                let both = names
                    .iter()
                    .find(|(seq, h)| history.name(*seq).as_ref() == Some(h));
                let beyond = page.ops.split_off(both.unwrap().0 as usize);
                let n = beyond.len();
                self.log.0.push(format!("  {who} goes back and brings {n}"));
                for entry in beyond.iter().rev() {
                    page.unsent.push_front(Change {
                        name: name(entry),
                        brings: true,
                        id: None,
                    });
                }
                // What was out can't go as it was.
                page.unsent.iter_mut().for_each(|c| c.id = None);
            }
            "error" => {
                assert!(
                    matches!(
                        said["code"].as_str(),
                        Some("paused" | "not-host" | "no-session" | "bad-token")
                    ),
                    "{who}: {said}"
                );
            }
            _ => {}
        }
        true
    }

    /// Whoever was leaving has left.
    fn left(&mut self, who: usize) {
        let page = &mut self.all[who].page;
        if std::mem::take(&mut page.leaves) {
            // The tab was gone right away. News that came since opened it again.
            page.open = page.left;
            if !page.open {
                self.brings(who, true);
            }
        }
    }

    /// Others went on without this computer, and nobody has it open there: it opens by itself when there's something to bring
    /// (`bringLeft` in session.ts, `Copies::leave` in guests.rs). `closed`: someone just closed it. Whether it opened.
    fn brings(&mut self, who: usize, closed: bool) -> bool {
        let history = self.all[who].page.history(&self.epoch());
        let Computer { page, writan, .. } = &mut self.all[who];
        let Some(writan) = writan else {
            return false;
        };
        let is_open = page.open && !page.leaves;
        let unsent = page.unsent.iter().map(|c| c.name.clone());
        let has: HashSet<String> = page.ops.iter().map(|op| name(op)).chain(unsent).collect();
        // What the copy takes over, and whether it has to be brought.
        let (takes, marked, new) = (RefCell::new(None), Cell::new(false), Cell::new(false));
        writan.paused.bring_left(|there| {
            let last = there.ops().next_back().expect("there's something");
            let is_there = history.name(last.seq).as_ref() == Some(&last.h);
            let ops: Vec<String> = there.ops().map(|op| op.clone().into_entry()).collect();
            if is_open && !is_there {
                let all = ops.iter().all(|op| has.contains(&name(op)));
                return all.then_some(()).ok_or_else(|| "it's open".into());
            }
            marked.set(true);
            let is_behind = ops.starts_with(&page.ops);
            if !is_there && !is_behind && (page.left || !page.unsent.is_empty()) {
                return Err("there's something else".into());
            }
            new.set(true);
            *takes.borrow_mut() = (!is_there).then_some(ops);
            Ok(())
        });
        if let Some(ops) = takes.into_inner() {
            // What's unsent can have arrived there, just before that stopped.
            let there: HashSet<String> = ops.iter().map(|op| name(op)).collect();
            page.unsent.retain(|c| !there.contains(&c.name));
            page.ops = ops;
        }
        page.left |= marked.get();
        let opens = !page.open && if closed { new.get() } else { page.left };
        page.open |= opens;
        page.opened += usize::from(opens);
        opens
    }

    /// What this person's Writan keeps of the session as someone in it.
    fn copy(&self, who: usize) -> Contents {
        let mut history = History::new(self.epoch());
        let page = &self.all[who].page;
        let guest = AsGuest {
            id: "copy".into(),
            client: format!("c{who}"),
            client_key: format!("k{who}"),
            home: None,
        };
        let records = page.ops.iter().map(|entry| {
            let op = Op::named(&history.push(entry), entry).unwrap();
            Record::Op(op)
        });
        Contents {
            records: records.collect(),
            head: Head {
                v: VERSION,
                session: "copy".into(),
                epoch: self.epoch(),
                engine: String::new(),
                version: String::new(),
                kind: "docx".into(),
                name: "a.docx".into(),
                token: String::new(),
                host_key: String::new(),
                path: None,
                sha: None,
                unsaved: false,
                guest: Some(guest),
            },
            opening: vec![0, 1, 2],
            cut: 0,
        }
    }

    fn epoch(&self) -> String {
        let root = self.all[0].files.path().join("collab");
        let log = std::fs::read(root.join(format!("host-{S}")).join("log")).unwrap();
        let text = String::from_utf8_lossy(&log);
        let at = text.find(r#""epoch":""#).unwrap() + 9;
        text[at..].split('"').next().unwrap().to_owned()
    }

    fn says(&mut self, who: usize) -> bool {
        let Some(conn) = &mut self.all[who].page.conn else {
            return false;
        };
        let Some(said) = conn.says.pop_front() else {
            return false;
        };
        conn.bridge.handle(conn.id, &said.to_string());
        self.log
            .0
            .push(format!("  {who} says {} to {}", said["t"], conn.to));
        true
    }

    fn errands(&mut self, who: usize) -> bool {
        let Some(bridge) = self.all[who].bridge() else {
            return false;
        };
        let mut news = false;
        for errand in bridge.errands() {
            let to = person(&errand.to);
            if !self.reaches(who, to) {
                continue;
            }
            let mut place = errand.place.clone();
            if person(&place.to) == who {
                place.to = invite_for_tests(&key(who), S);
            }
            let theirs = self.all[to].bridge().unwrap();
            let (known, is_news) = theirs.hear(S, &place, errand.what != What::Passed);
            assert_ne!(
                (errand.what, &known),
                (What::Has, &Whereabouts::Unknown),
                "the owner knows it"
            );
            let later = theirs.later(S, &place, key(who).public(), &hashed(&errand.seat));
            bridge.told(&errand, &known, later.as_ref());
            if later.is_some() {
                self.is_news(who);
            }
            self.log.0.push(format!(
                "  {who} tells {to} {:?} of turn {}: {known:?}",
                errand.what, place.turn
            ));
            if is_news {
                self.is_news(to);
                news = true;
            }
        }
        news
    }

    /// Whoever lost the holder asks the others, and goes on if they may.
    fn ask(&mut self, who: usize) {
        let Some(writan) = &self.all[who].writan else {
            return;
        };
        let (lost, now) = (writan.lost.clone(), self.now);
        self.random = self.random.wrapping_add(0x9e37_79b9);
        let random = self.random;
        let asks = lost.lock().unwrap().asks(|| random, now);
        for Asks { ask, others, .. } in asks {
            for (id, to) in others {
                let to = person(&to);
                if !self.reaches(who, to) {
                    continue;
                }
                let theirs = self.all[to].bridge().unwrap();
                let answer = theirs.is_asked(&ask, key(who).public(), now);
                let said = match &answer {
                    Answer::No => "no",
                    Answer::Here => "it's here",
                    Answer::Lost(Some(_), _) => "yes",
                    Answer::Lost(None, _) => "it's lost here too",
                    Answer::There(_) => "it's elsewhere",
                };
                self.log
                    .0
                    .push(format!("  {who} asks {to} for turn {}: {said}", ask.turn));
                let mut lost = lost.lock().unwrap();
                lost.is_answered(&ask, id, answer, now);
            }
        }
        let goes = lost.lock().unwrap().goes(now);
        for goes in goes {
            let home = (who != 0).then(|| Way {
                invite: invite_for_tests(&key(0), S),
                seat: seat(who),
            });
            let bridge = self.all[who].bridge().unwrap();
            bridge.go_on_without(&goes, self.copy(who), home).unwrap();
            self.log
                .0
                .push(format!("  {who} goes on with turn {}", goes.place.turn));
            self.is_news(who);
        }
    }

    fn stop(&mut self, who: usize) {
        let Some(writan) = self.all[who].writan.take() else {
            return;
        };
        // What was on its way to and from there is lost.
        for n in 0..PEOPLE {
            if self.all[n].page.conn.as_ref().is_some_and(|c| c.to == who) {
                self.disconnected(n);
                self.all[n].page.conn = None;
                self.left(n);
            }
        }
        self.drop_conn(who, false);
        let page = &mut self.all[who].page;
        (page.open, page.leaves, page.lock) = (false, false, None);
        self.broken.retain(|(b, _)| !b.is(&writan.server.bridge()));
        writan.server.bridge().stop();
    }

    fn act(&mut self, what: Do) {
        self.log.0.push(format!("{what:?}"));
        match what {
            Do::Open(who) => {
                let computer = &mut self.all[who];
                if computer.writan.is_some() && !computer.page.leaves {
                    computer.page.open = true;
                    self.go(who);
                }
            }
            Do::Close(who) => {
                let page = &mut self.all[who].page;
                match &mut page.conn {
                    Some(conn) if conn.host && conn.live && !page.leaves => {
                        page.leaves = true;
                        conn.says.push_back(json!({ "t": "hand-over" }));
                    }
                    Some(conn) if conn.host => {}
                    _ => {
                        page.open = false;
                        self.drop_conn(who, true);
                        self.all[who].lost(|l| l.forget(S));
                        if self.brings(who, true) {
                            self.go(who);
                        }
                    }
                }
            }
            Do::Type(who) => {
                let page = &mut self.all[who].page;
                if page.open && !page.leaves && page.unsent.len() < 3 {
                    page.typed += 1;
                    page.unsent.push_back(Change {
                        name: format!("c{who}:{}", page.typed),
                        brings: false,
                        id: None,
                    });
                    page.flush(who);
                }
            }
            Do::Go(who) => self.go(who),
            Do::Says(who) => drop(self.says(who)),
            Do::Hears(who) => drop(self.hears(who)),
            Do::AskAgain => {
                let left = !self.all[0].page.unsent.is_empty();
                if let Some(conn) = &mut self.all[0].page.conn {
                    if conn.live && !conn.host && !left {
                        conn.says.push_back(json!({ "t": "hand-over" }));
                    }
                }
            }
            Do::Stop(who) => self.stop(who),
            Do::Start(who) => {
                if self.all[who].writan.is_none() {
                    self.all[who].start(who);
                    self.is_news(who);
                }
            }
            Do::Net(who, net) => {
                self.all[who].net = net;
                self.cut();
            }
            Do::Split(some) => {
                for (who, computer) in self.all.iter_mut().enumerate() {
                    computer.net = some >> who & 1;
                }
                self.cut();
            }
            Do::Wait(seconds) => self.now += seconds * 1000,
            Do::Ask(who) => self.ask(who),
            Do::Lose(stops, with) => {
                let has = |c: &Computer| c.bridge().is_some_and(|b| b.serves(S).is_some());
                let Some(holder) = self.all.iter().position(has) else {
                    return;
                };
                if stops {
                    self.stop(holder);
                } else {
                    for (who, computer) in self.all.iter_mut().enumerate() {
                        computer.net = usize::from(who == holder || with >> who & 1 == 1);
                    }
                    self.cut();
                }
                (0..PEOPLE).for_each(|who| self.go(who));
                self.later();
            }
            Do::Later => self.later(),
            Do::Meet => {
                for who in 0..PEOPLE {
                    self.all[who].net = 0;
                    self.act(Do::Start(who));
                }
                for who in 0..PEOPLE {
                    self.errands(who);
                }
                self.quiet();
                (0..PEOPLE).for_each(|who| self.go(who));
                self.quiet();
            }
            Do::Notice => {
                if let Some((bridge, conn)) = self.broken.pop() {
                    bridge.disconnect(conn);
                }
            }
            Do::Errands(who) => drop(self.errands(who)),
            Do::Quiet => self.quiet(),
            Do::Lie(who) => {
                if let Some(at) = self.all[who].page.at.clone() {
                    let lie = Place {
                        to: invite_for_tests(&key(who), S),
                        signed: Vec::new(),
                        ..at
                    };
                    for bridge in self.all.iter().filter_map(Computer::bridge) {
                        bridge.hear(S, &lie, false);
                    }
                }
            }
            Do::TimeOut(who) => {
                if let Some(bridge) = self.all[who].bridge() {
                    bridge.time_out(S);
                }
            }
        }
        self.settle();
        self.check();
    }

    fn later(&mut self) {
        self.now += 61_000;
        for _ in 0..4 {
            for who in self.in_any_order() {
                self.go(who);
                self.ask(who);
                self.settle();
            }
            self.quiet();
            self.now += 5_000;
        }
    }

    /// Nobody's clock starts with anyone else's.
    fn in_any_order(&mut self) -> Vec<usize> {
        self.random = self.random.wrapping_add(0x9e37_79b9);
        let mut all: Vec<usize> = (0..PEOPLE).collect();
        all.sort_by_key(|who| self.random.rotate_left(*who as u32 * 7));
        all
    }

    /// Those who can't reach each other any more lose their connections.
    fn cut(&mut self) {
        for who in 0..PEOPLE {
            let to = self.all[who].page.conn.as_ref().map(|c| c.to);
            if to.is_some_and(|to| !self.reaches(who, to)) {
                self.drop_conn(who, false);
            }
        }
    }

    fn settle(&self) {
        self.all
            .iter()
            .filter_map(Computer::bridge)
            .for_each(|b| b.settle());
    }

    /// Nobody has a turn that was someone else's, or goes back to an earlier one, and no change is there twice.
    fn check(&mut self) {
        for (who, computer) in self.all.iter().enumerate() {
            let Some((turn, changes, _)) = computer.bridge().and_then(|b| b.serves(S)) else {
                continue;
            };
            let whose = *self.turns.entry(turn).or_insert(who);
            assert_eq!(whose, who, "turn {turn} is had by two");
            let before = std::mem::replace(&mut self.latest[who], turn);
            assert!(turn >= before, "{who} has turn {turn} after {before}");
            let names: HashSet<String> = changes.iter().map(|c| name(c)).collect();
            assert_eq!(
                names.len(),
                changes.len(),
                "a change was taken twice in turn {turn}"
            );
        }
    }

    /// Everything that's said arrives.
    fn quiet(&mut self) {
        for _ in 0..500 {
            self.settle();
            let mut any = false;
            for who in 0..PEOPLE {
                any |= self.says(who);
                self.settle();
                any |= self.hears(who);
            }
            self.check();
            if !any {
                return;
            }
        }
        panic!("it never goes quiet");
    }

    /// Every Writan runs but this one, everyone's reached, and time passes.
    fn heal(&mut self, off: Option<usize>) {
        if let Some(who) = off {
            self.act(Do::Stop(who));
        }
        while let Some((bridge, conn)) = self.broken.pop() {
            bridge.disconnect(conn);
        }
        for who in 0..PEOPLE {
            self.all[who].net = 0;
            if off != Some(who) {
                self.act(Do::Start(who));
            }
        }
        for round in 0..24 {
            self.quiet();
            for who in 0..PEOPLE {
                self.act(Do::Go(who));
                self.quiet();
                self.act(Do::Errands(who));
                self.quiet();
            }
            self.act(Do::AskAgain);
            self.quiet();
            self.act(Do::Wait(8));
            self.in_any_order()
                .into_iter()
                .for_each(|who| self.act(Do::Ask(who)));
            if round % 4 == 3 {
                (0..PEOPLE).for_each(|who| self.act(Do::TimeOut(who)));
            }
        }
    }

    /// While someone is off, the owner gets it back all the same, unless it's there.
    fn is_the_owners(&mut self, off: usize) {
        self.heal(Some(off));
        let has = |c: &Computer| {
            let holds = |w: &Writan| w.paused.holds(S, true) || w.paused.holds(S, false);
            c.writan.as_ref().is_some_and(holds)
                || c.bridge().is_some_and(|b| b.serves(S).is_some())
        };
        if !self.all.iter().any(has) {
            return;
        }
        self.act(Do::Open(0));
        self.heal(Some(off));
        let conn = self.all[0].page.conn.as_ref().filter(|c| c.live);
        assert_eq!(
            conn.map(|c| c.to),
            Some(0),
            "the owner doesn't get it back while {off} is off"
        );
    }

    /// Whoever has it open is in one session, and nothing of theirs waits.
    fn together(&mut self) {
        // Whoever closed it before it had brought everything does that at the next start.
        let left = |who: &usize| !self.all[*who].page.open && self.all[*who].page.left;
        let left: Vec<usize> = (0..PEOPLE).filter(left).collect();
        for who in &left {
            self.act(Do::Stop(*who));
            self.act(Do::Start(*who));
        }
        if !left.is_empty() {
            self.heal(None);
        }
        // While the owner has it closed, some wait for that and others can still have it among themselves.
        if !self.all[0].page.open && self.all[0].writan.as_ref().unwrap().paused.holds(S, true) {
            self.act(Do::Open(0));
            self.heal(None);
        }
        // Some of that can have begun only just now.
        let is_in =
            |c: &Computer| c.page.conn.as_ref().is_some_and(|c| c.live) && c.page.unsent.is_empty();
        for _ in 0..2 {
            if self.all.iter().any(|c| c.page.open && !is_in(c)) {
                self.heal(None);
            }
        }
        let open = (0..PEOPLE).filter(|who| self.all[*who].page.open);
        let at: Vec<_> = open
            .map(|who| {
                let page = &self.all[who].page;
                let conn = page.conn.as_ref().filter(|c| c.live);
                (who, conn.map(|c| c.to), page.unsent.len())
            })
            .collect();
        let Some((_, first, _)) = at.first() else {
            return;
        };
        // Someone in a browser waits for someone whose computer can have it.
        let apps = at.iter().any(|(who, ..)| *who != BROWSER);
        let live = first.is_some() && at.iter().all(|(.., unsent)| *unsent == 0);
        let together = at.iter().all(|(_, to, _)| to == first);
        assert!(together && (live || !apps), "they're at {at:?}");
        if at[0].0 == 0 {
            assert_eq!(*first, Some(0), "the owner doesn't get it back");
        }
        if let Some(to) = *first {
            let (turn, changes, held) = self.all[to].bridge().unwrap().serves(S).unwrap();
            assert!(!held, "changes are held for good");
            let there: HashSet<String> = changes.iter().map(|c| name(c)).collect();
            // Whoever has it closed still has what they were about to bring, and the owner what others don't know of yet.
            let away = self.all.iter().enumerate().filter(|(_, c)| !c.page.open);
            let away = away.map(|(who, c)| (who, &c.page));
            let away: HashSet<String> = away
                .flat_map(|(who, p)| {
                    let unsent = p.unsent.iter().map(|c| c.name.clone());
                    let ops = p.ops.iter().filter(move |_| who == 0);
                    ops.map(|op| name(op)).chain(unsent)
                })
                .collect();
            let gone = self
                .taken
                .iter()
                .filter(|n| !there.contains(*n) && !away.contains(*n));
            let gone: Vec<_> = gone.collect();
            assert!(gone.is_empty(), "{gone:?} aren't in turn {turn}");
        }
    }
}

/// Whom an invite is to.
fn person(invite: &str) -> usize {
    let id = id_of(invite).unwrap();
    (0..PEOPLE).find(|n| key(*n).public() == id).unwrap()
}

fn conn_is_host(page: &Page) -> bool {
    page.conn.as_ref().is_some_and(|c| c.host)
}

fn hello(who: usize, token: &str, turn: u64, last: Option<(u64, String)>) -> Value {
    let mut hello = json!({ "t": "hello", "v": 1, "token": token, "client": format!("c{who}"), "clientKey": format!("k{who}"), "name": format!("p{who}"), "turn": turn });
    if let Some((since, h)) = last {
        (hello["since"], hello["h"]) = (since.into(), h.into());
    }
    hello
}

/// Copy `c<who>` says that its computer is where `at` is.
fn says_at(who: usize, at: usize) -> Value {
    let to = invite_for_tests(&key(at), S);
    let by = signs_with((key(who), key(who))).is_at(S, &format!("c{who}"), &to);
    let by = by.unwrap_or_else(|| key(who).sign(b"nothing"));
    json!({ "t": "at", "to": to, "by": by })
}

fn op(who: usize, id: &str, change: &Change) -> Value {
    let (client, own) = change.name.split_once(':').unwrap();
    let own: u64 = own.parse().unwrap();
    let mut op = json!({ "t": "op", "id": id, "base": 0, "steps": { "own": [own, own] } });
    if change.brings || client != format!("c{who}") {
        op["was"] = json!({ "client": client, "own": [own, own] });
    }
    op
}

fn cases() -> u32 {
    let set = std::env::var("PROPTEST_CASES").ok();
    set.and_then(|n| n.parse().ok()).unwrap_or(150)
}

proptest! {
    #![proptest_config(ProptestConfig { cases: cases(), max_shrink_iters: 3000, failure_persistence: None, ..ProptestConfig::default() })]

    #[test]
    fn whatever_happens_nobody_loses_anything_and_everyone_ends_up_together(
        steps in prop::collection::vec(doing(), 1..90),
        off in prop::option::of(1..PEOPLE),
        last in 0..PEOPLE,
    ) {
        let mut world = World::new();
        for step in steps {
            world.act(step);
        }
        if let Some(off) = off {
            world.is_the_owners(off);
        }
        world.heal(None);
        world.act(Do::Open(last));
        world.heal(None);
        world.together();
    }
}

/// The owner has passed it to 1, who passes it to 2. That's on 1's disk and everyone was told, but nobody has heard it yet.
fn passed_on() -> World {
    let mut world = World::new();
    world.act(Do::Close(0));
    world.quiet();
    world.act(Do::Close(1));
    world.says(1);
    world.settle();
    let left = |w: &World| w.all[1].bridge().unwrap().serves(S).is_none();
    while !left(&world) {
        assert!(world.hears(2) || world.says(2));
        world.says(2);
        world.settle();
    }
    assert!(!world.all[2].writan.as_ref().unwrap().paused.holds(S, false));
    world
}

/// 2 has the session, and the owner gets it back from there though 1 is off.
fn is_the_owners_from_2(mut world: World) {
    let holds = |w: &World| w.all[2].writan.as_ref().unwrap().paused.holds(S, false);
    assert!(holds(&world) || world.all[2].bridge().unwrap().serves(S).is_some());
    world.is_the_owners(1);
}

/// Runs these, and then everything that has to be true in the end.
fn story(steps: impl IntoIterator<Item = Do>) {
    let mut world = World::new();
    steps.into_iter().for_each(|step| world.act(step));
    world.heal(None);
    world.together();
}

#[test]
fn whoever_missed_that_others_went_on_finds_them() {
    // 1 passed it back to the owner, and wasn't in when 2 and 3 went on without them.
    let split = Do::Split(1 << 1 | 1 << 2 | 1 << 3);
    story([
        Do::Lose(true, 0),
        Do::Meet,
        Do::Open(0),
        Do::Quiet,
        split,
        Do::Later,
        Do::Stop(0),
    ]);
}

/// 1 had it for the owner, who went on without them and passed it to 3 right away.
#[test]
fn an_owner_who_passed_it_on_still_tells_those_from_before() {
    story([
        Do::Close(0),
        Do::Quiet,
        Do::Lose(false, 1 << 2 | 1 << 4),
        Do::Open(0),
        Do::Later,
        Do::Close(0),
        Do::Later,
    ]);
}

/// 1 has it without having it open, and 2 went on after that was lost. The owner gets it from 1 while 2 is off.
#[test]
fn an_owner_knows_everyone_who_had_it_before() {
    let mut world = World::new();
    let steps = [
        Do::Close(0),
        Do::Quiet,
        Do::Wait(61),
        Do::Lose(true, 0),
        Do::Meet,
        Do::Lose(true, 0),
    ];
    steps.into_iter().for_each(|step| world.act(step));
    world.is_the_owners(2);
    world.heal(None);
    world.act(Do::Open(0));
    world.heal(None);
    world.together();
}

/// 1 had it for the owner, worked on it alone, and closed it. The owner goes on without what 1 did.
#[test]
fn what_someone_did_alone_is_brought_though_they_closed_it() {
    let mut world = World::new();
    for step in [Do::Close(2), Do::Close(3), Do::Close(4), Do::Close(0)] {
        world.act(step);
        world.quiet();
    }
    for step in [Do::Type(1), Do::Quiet, Do::Stop(1), Do::Open(0)] {
        world.act(step);
    }
    world.heal(Some(1));
    let changes = |world: &World| world.all[0].bridge().unwrap().serves(S).unwrap().1.len();
    assert_eq!(changes(&world), 0);
    world.heal(None);
    assert_eq!(changes(&world), 1);
    world.together();
}

#[test]
fn an_owner_who_closed_it_finds_those_who_went_on_before_that() {
    // 1 and 2 went on, and the owner passed it to 3 without knowing.
    story([
        Do::Lose(false, 0),
        Do::Close(0),
        Do::Lose(false, 1 << 3),
        Do::Meet,
        Do::Open(0),
    ]);
}

#[test]
fn someone_who_went_on_hears_that_the_owner_did() {
    let mut world = World::new();
    for step in [Do::Close(0), Do::Quiet, Do::Lose(true, 0)] {
        world.act(step);
    }
    // 2 went on without 1, and stops too. Then 3 does, and the owner alone.
    world.heal(Some(2));
    world.act(Do::Open(0));
    world.heal(Some(2));
    world.heal(None);
    world.together();
}

#[test]
fn whoever_brings_the_pass_brings_the_proof() {
    let mut world = passed_on();
    // Someone in a browser is the first to be there, and nobody else ever says it.
    while world.hears(3) {}
    world.stop(1);
    is_the_owners_from_2(world);
}

#[test]
fn nobody_else_can_say_where_it_is() {
    let mut world = passed_on();
    world.all[2].page.conn = None;
    world.all[2].page.open = false;
    let bridge = world.all[2].bridge().unwrap();
    let passed = world.all[1].writan.as_ref().unwrap().paused.at(S).unwrap();
    for lie in [
        Place {
            to: invite_for_tests(&key(3), S),
            signed: Vec::new(),
            ..passed.clone()
        },
        Place {
            signed: Vec::new(),
            ..passed.clone()
        },
    ] {
        assert_eq!(bridge.hear(S, &lie, false), (Whereabouts::Unclear, false));
    }
    // The address is the one it wrote down itself, whatever else someone says who has the proof.
    let lie = Place {
        to: invite_for_tests(&key(3), S),
        name: "3".into(),
        ..passed
    };
    assert_eq!(bridge.hear(S, &lie, false), (Whereabouts::Here(2), true));
    world.stop(1);
    is_the_owners_from_2(world);
}

/// They'd be more than half, all by themselves.
#[test]
fn someone_who_comes_more_than_once_counts_once() {
    let mut world = World::new();
    let owner = world.all[0].bridge().unwrap();
    let token = world.all[0]
        .writan
        .as_ref()
        .unwrap()
        .server
        .local(S)
        .unwrap()
        .0;
    let mut hear = Vec::new();
    for n in 20..25 {
        let (id, heard) = owner.connect_guest(S, Some(hashed(&seat(2))));
        let mut hello = hello(n, &token, 0, None);
        hello["canHost"] = true.into();
        let at = says_at(n, n);
        owner.handle(id, &hello.to_string());
        owner.handle(id, &at.to_string());
        hear.push(heard);
    }
    world.quiet();
    let next = world.all[3].page.next.clone().unwrap();
    let roster = next.roster.unwrap();
    assert!(roster.is_fair() && roster.who.len() == 4, "{roster:?}");
}

/// Everyone's addresses are in it, and a session's id is in its code.
#[test]
fn only_who_was_in_it_hears_where_it_is() {
    let mut world = World::new();
    for step in [Do::Lose(true, 0), Do::Meet] {
        world.act(step);
    }
    // 1 went on without the owner.
    let bridge = world.all[1].bridge().unwrap();
    let stranger = SecretKey::from_bytes(&[99; 32]);
    let old = Place::default();
    let next = world.all[3].page.next.clone().unwrap();
    let ask = |next| Ask {
        session: S.into(),
        from: 0,
        turn: 1 << 30,
        next,
    };
    for next in [None, Some(next.clone())] {
        let answer = bridge.is_asked(&ask(next), stranger.public(), world.now);
        assert_eq!(answer, Answer::No);
    }
    assert!(bridge.later(S, &old, stranger.public(), "").is_none());
    // A list of their own is worth nothing.
    let mut own = next.clone();
    let voter = Voter {
        id: stranger.public(),
        to: String::new(),
        first: String::new(),
    };
    own.roster = Some(Roster::new(&stranger, S, 0, 9, vec![voter], String::new()));
    let answer = bridge.is_asked(&ask(Some(own)), stranger.public(), world.now);
    assert_eq!(answer, Answer::No);
    // The owner, and whoever was in it.
    assert!(bridge.later(S, &old, key(0).public(), "").is_some());
    let answer = bridge.is_asked(&ask(Some(next.clone())), key(3).public(), world.now);
    assert!(matches!(answer, Answer::There(_)), "{answer:?}");
    // But not once they were removed. The owner has it back, and 1 knows it too then.
    world.act(Do::Open(0));
    world.heal(None);
    world.act(Do::Close(3));
    let server = &world.all[0].writan.as_ref().unwrap().server;
    server.remove(S, &hashed(&seat(3)));
    world.quiet();
    for who in [0, 1] {
        let bridge = world.all[who].bridge().unwrap();
        let answer = bridge.is_asked(&ask(Some(next.clone())), key(3).public(), world.now);
        assert_eq!(answer, Answer::No, "{who}");
    }
}

/// The owner is cut off with 1 there, and 2 and 3 can't go on. Then 1 is gone too.
#[test]
fn an_owner_with_someone_there_doesnt_give_way() {
    let mut world = World::new();
    // 1, 2 and 3 go on without the owner, who has nobody left.
    world.act(Do::Net(0, 1));
    world.act(Do::Later);
    let turn = |world: &World, who: usize| {
        let serves = world.all[who].bridge().unwrap().serves(S);
        serves.map(|(turn, ..)| turn)
    };
    let theirs = turn(&world, 1).unwrap();
    assert_eq!(turn(&world, 0), Some(0));
    let place = |world: &World| world.all[1].bridge().unwrap().at_for_tests(S).unwrap();
    // Someone comes to the owner before the news does.
    let news = place(&world);
    let owner = world.all[0].bridge().unwrap();
    world.connect(2, 0, Some(hashed(&seat(2))));
    let token = world.all[0]
        .writan
        .as_ref()
        .unwrap()
        .server
        .local(S)
        .unwrap()
        .0;
    let hello = world.hello(2, &token);
    world.all[2]
        .page
        .conn
        .as_mut()
        .unwrap()
        .says
        .push_back(hello);
    world.quiet();
    // Their connection can be gone already, without anyone knowing. So it's only believed the second time.
    assert_eq!(owner.hear(S, &news, true), (Whereabouts::Here(0), false));
    let (known, _) = owner.hear(S, &news, true);
    let above = turn(&world, 0).unwrap();
    assert!(known == Whereabouts::Here(above) && above > theirs);
    // Whoever has the other one hears that, and everyone ends up with the owner.
    let to_1 = |e: &Errand| e.what == What::Went && person(&e.to) == 1;
    assert!(owner.errands().iter().any(to_1));
    world.heal(None);
    world.together();
}

/// 1 was removed, which 2 and 3 haven't heard when they lose the owner. So they let 1 go on.
#[test]
fn whoever_goes_on_with_someone_removed_comes_back() {
    let mut world = World::new();
    world.act(Do::Net(0, 1));
    let owner = world.all[0].bridge().unwrap();
    let server = &world.all[0].writan.as_ref().unwrap().server;
    server.remove(S, &hashed(&seat(1)));
    world.act(Do::Later);
    let news = world.all[1].bridge().unwrap().at_for_tests(S).unwrap();
    owner.hear(S, &news, true);
    let (known, _) = owner.hear(S, &news, true);
    let (turn, ..) = owner.serves(S).unwrap();
    assert!(known == Whereabouts::Here(turn) && turn > news.turn);
    // The others are told by the owner, as 1 doesn't have to know where it goes from here.
    let told: Vec<usize> = owner.errands().iter().map(|e| person(&e.to)).collect();
    assert_eq!(
        (told.contains(&1), told.contains(&2), told.contains(&3)),
        (false, true, true)
    );
    // 1 only hears that the owner has it.
    let place = owner.later(S, &news, key(1).public(), "").unwrap();
    assert!(person(&place.to) == 0 && place.signed.iter().all(|s| s.others().is_empty()));
}

#[test]
fn one_that_stops_before_anyone_heard_brings_the_pass_later() {
    let mut world = passed_on();
    world.act(Do::Stop(1));
    world.act(Do::Start(1));
    world.errands(1);
    is_the_owners_from_2(world);
}

#[test]
fn someone_away_while_it_was_elsewhere_and_back_still_gets_in() {
    let mut world = World::new();
    for step in [
        Do::Close(0),
        Do::Close(3),
        Do::Quiet,
        Do::Close(1),
        Do::Quiet,
    ] {
        world.act(step);
    }
    // 1 has it again, from 2, with other seats than the first time. 3 only knows the first.
    for step in [Do::Open(1), Do::Quiet, Do::Close(2), Do::Quiet] {
        world.act(step);
    }
    assert_eq!(world.all[1].bridge().unwrap().serves(S).unwrap().0, 3);
    // The owner too, before anyone told them.
    let bridge = world.all[1].bridge().unwrap();
    let owners = world.all[0].writan.as_ref().unwrap().paused.passed();
    let seat = hashed(&owners[0].1.place.seat);
    assert!(bridge.seat(S, &seat).is_some());
    world.act(Do::Open(3));
    world.heal(None);
    let conn = world.all[3].page.conn.as_ref().filter(|c| c.live);
    assert_eq!(conn.map(|c| c.to), Some(1));
    // Also once 1's Writan restarted, with nobody there to have it open.
    for step in [Do::Close(3), Do::Quiet, Do::Stop(1), Do::Start(1)] {
        world.act(step);
    }
    let paused = &world.all[1].writan.as_ref().unwrap().paused;
    assert!(paused.is_for(S, &seat));
}

/// 1 went on with 3 and 4 while the owner closed it, who gave it to 2 without knowing.
#[test]
fn whoever_got_it_from_the_owner_too_late_finds_the_others() {
    story([
        Do::Close(0),
        Do::Later,
        Do::Open(0),
        Do::Lose(false, 1 << 1 | 1 << 3 | 1 << 4),
        Do::Meet,
        Do::Close(0),
        Do::Net(0, 1),
        Do::Later,
        Do::Meet,
    ]);
}

/// 3 was away when the owner had it again, whose seat there is the one from the first time.
#[test]
fn someone_who_missed_a_turn_of_the_owners_finds_whoever_went_on_after_it() {
    story([
        Do::Close(0),
        Do::Later,
        Do::Lose(false, 1 << 2 | 1 << 4),
        Do::Open(0),
        Do::Quiet,
        Do::Lose(true, 0),
        Do::Close(1),
        Do::Later,
        Do::Lose(false, 1 << 2 | 1 << 3 | 1 << 4),
    ]);
}

/// 2 has one from before the owner went on alone and passed it to 3. That shows nothing to anyone but the owner.
#[test]
fn whoever_has_an_older_one_hears_from_the_owner_where_it_went() {
    let mut world = World::new();
    for step in [
        Do::Close(0),
        Do::Later,
        Do::Lose(true, 0),
        Do::Lose(false, 0),
        Do::Net(0, 1),
        Do::Open(0),
        Do::Lose(true, 0),
        Do::Close(0),
        Do::Quiet,
        Do::Meet,
        Do::TimeOut(0),
    ] {
        world.act(step);
    }
    world.heal(None);
    world.act(Do::Open(2));
    world.heal(None);
    world.together();
}

/// They only know what they're told, and the owner had it again since that turn.
#[test]
fn someone_in_a_browser_finds_those_who_went_on_from_an_earlier_turn() {
    story([
        Do::Close(0),
        Do::Lose(false, 1 << 2),
        Do::Lose(false, 1 << 4),
        Do::Lose(false, 1 << 1 | 1 << 2 | 1 << 4),
        Do::Open(0),
        Do::Lose(false, 1 << 2 | 1 << 3),
        Do::Stop(0),
    ]);
}

/// They were with 1 then, and the owner had it again since. Only their page knows the seat they got.
#[test]
fn someone_in_a_browser_knows_their_seats_from_before() {
    story([
        Do::Close(0),
        Do::Quiet,
        Do::Lose(false, 1 << 4),
        Do::Open(0),
        Do::Later,
        Do::Stop(0),
    ]);
}

/// 1 has it for the second time when they hear that others went on after the first.
#[test]
fn whoever_had_it_twice_finds_those_who_went_on_after_the_first_time() {
    story([
        Do::Lose(true, 0),
        Do::Meet,
        Do::Lose(false, 1 << 4),
        Do::Open(0),
        Do::Quiet,
        Do::Close(0),
        Do::Open(0),
    ]);
}

/// 1 heard that the others went on, and stopped before bringing what they had. Nobody opens it there.
#[test]
fn what_was_left_is_brought_once_that_writan_runs_again() {
    let mut world = World::new();
    for step in [
        Do::Lose(false, 1 << 4),
        Do::Later,
        Do::Type(1),
        Do::Lose(false, 1 << 3),
        Do::Lose(true, 0),
        Do::Meet,
    ] {
        world.act(step);
    }
    world.is_the_owners(1);
    world.heal(None);
    world.together();
}

/// 1 closes it when others already went on without them.
#[test]
fn closing_it_too_late_still_brings_what_was_there() {
    story([
        Do::Close(0),
        Do::Quiet,
        Do::Type(1),
        Do::Lose(false, 0),
        Do::Close(1),
        Do::Meet,
    ]);
}

/// 3 got it from 2 with everything, and the owner went on from a copy without that.
#[test]
fn what_whoever_goes_on_lacks_is_brought_however_old_it_is() {
    story([
        Do::Lose(true, 0),
        Do::Lose(true, 0),
        Do::Meet,
        Do::Type(2),
        Do::Close(2),
        Do::Close(0),
        Do::Quiet,
        Do::Net(0, 1),
        Do::Lose(true, 0),
        Do::Open(0),
        Do::Later,
    ]);
}

/// The owner had just closed it when the others came back, so nobody had said yet where its computer is.
#[test]
fn a_session_that_opens_by_itself_can_still_be_passed_on() {
    story([
        Do::Lose(true, 0),
        Do::Meet,
        Do::Open(0),
        Do::Quiet,
        Do::Close(0),
        Do::Later,
        Do::TimeOut(0),
        Do::Quiet,
        Do::Open(0),
        Do::Lose(false, 0),
    ]);
}

/// 1 comes to a session that 0 has closed, so it opens by itself. Then 0 opens it too, and isn't in it yet when the time is up.
#[test]
fn whoever_opens_it_just_in_time_keeps_it() {
    for opens in [false, true] {
        let mut world = World::new();
        for who in [2, 3, 4, 1, 0] {
            world.act(Do::Close(who));
            world.quiet();
        }
        world.act(Do::Open(1));
        world.quiet();
        let server = &world.all[0].writan.as_ref().unwrap().server;
        if opens {
            server.hold(S, None).unwrap();
        }
        world.act(Do::TimeOut(0));
        world.quiet();
        let has = |who: usize| world.all[who].bridge().unwrap().serves(S).is_some();
        assert_eq!((has(0), has(1)), (opens, !opens));
    }
}

/// 1 gave it back to the owner. 2 and 3 went on from before that, and only 1 can tell which seat is theirs there.
#[test]
fn whoever_gave_it_back_finds_those_who_went_on_from_before() {
    let mut world = World::new();
    for step in [
        Do::Close(0),
        Do::Later,
        Do::Split(1 << 2 | 1 << 3),
        Do::Open(0),
        Do::Lose(false, 1),
        Do::Stop(0),
        Do::Close(1),
    ] {
        world.act(step);
    }
    world.heal(None);
    world.act(Do::Open(1));
    world.heal(None);
    world.together();
}

/// 1 was lost with something the others lacked, and brings it. Then those pass it on among themselves.
#[test]
fn whats_left_is_looked_at_only_once() {
    let mut world = World::new();
    for step in [Do::Close(0), Do::Quiet] {
        world.act(step);
    }
    // 1 types, and nobody hears it.
    (2..PEOPLE).for_each(|who| world.all[who].net = 1);
    world.cut();
    for step in [Do::Type(1), Do::Quiet, Do::Stop(1), Do::Stop(0), Do::Later] {
        world.act(step);
    }
    (0..PEOPLE).for_each(|who| world.all[who].net = 0);
    world.act(Do::Start(1));
    let holder = |world: &World| {
        let has = |who: &usize| {
            world.all[*who]
                .bridge()
                .is_some_and(|b| b.serves(S).is_some())
        };
        (2..PEOPLE).find(has).unwrap()
    };
    let mut asked = Vec::new();
    for _ in 0..4 {
        let who = holder(&world);
        let place = world.all[who].bridge().unwrap().at_for_tests(S).unwrap();
        let place = Place {
            seat: String::new(),
            pass: String::new(),
            ..place
        };
        let one = world.all[1].writan.as_ref().unwrap();
        one.server.bridge().hear(S, &place, true);
        let n = Cell::new(0);
        one.paused.bring_left(|_| {
            n.set(n.get() + 1);
            Ok(())
        });
        asked.push(n.get());
        for step in [Do::Close(who), Do::Quiet, Do::Open(who), Do::Quiet] {
            world.act(step);
        }
    }
    assert_eq!(asked, [1, 0, 0, 0]);
}

/// 3 typed at 1's, where nobody had it open, and the owner went on without that. 1 opens it just as 1's Writan hears that.
#[test]
fn whats_left_is_brought_though_a_tab_opened_without_it() {
    for first in [false, true] {
        let mut world = World::new();
        for who in [2, 3, 4, 0, 1] {
            world.act(Do::Close(who));
            world.quiet();
        }
        for step in [
            Do::Open(3),
            Do::Quiet,
            Do::Go(3),
            Do::Quiet,
            Do::Type(3),
            Do::Quiet,
        ] {
            world.act(step);
        }
        assert_eq!(world.taken.len(), 1);
        for step in [Do::Stop(1), Do::Close(3), Do::Open(0)] {
            world.act(step);
        }
        world.heal(Some(1));
        let owner = world.all[0].bridge().unwrap();
        assert!(owner.serves(S).unwrap().1.is_empty());
        world.all[1].start(1);
        let place = owner.at_for_tests(S).unwrap();
        world.all[1].bridge().unwrap().hear(S, &place, true);
        if first {
            world.is_news(1);
        }
        for step in [Do::Open(1), Do::Quiet, Do::Go(1), Do::Quiet] {
            world.act(step);
        }
        world.is_news(1);
        world.act(Do::Close(1));
        world.heal(None);
        world.together();
        assert_eq!(world.all[0].bridge().unwrap().serves(S).unwrap().1.len(), 1);
        assert!(world.all[1].page.opened <= 1);
    }
}

/// 1 had it for the owner and was lost. The owner went on, removed 3, and gave it to 2.
#[test]
fn someone_removed_hears_nothing_from_whoever_had_it_before() {
    let mut world = World::new();
    world.act(Do::Close(0));
    world.quiet();
    let old = world.all[3].page.at.clone().unwrap();
    assert_eq!(person(&old.to), 1);
    for step in [Do::Stop(1), Do::Open(0)] {
        world.act(step);
    }
    world.heal(Some(1));
    let server = &world.all[0].writan.as_ref().unwrap().server;
    server.remove(S, &hashed(&seat(3)));
    world.all[3].page.open = false;
    world.drop_conn(3, true);
    for step in [
        Do::Quiet,
        Do::Close(0),
        Do::Quiet,
        Do::Start(1),
        Do::Errands(1),
    ] {
        world.act(step);
    }
    assert!(world.all[2].bridge().unwrap().serves(S).is_some());
    let told = |who: usize, seat: &str| world.all[who].bridge().unwrap().moved_to(S, &hashed(seat));
    assert!(told(0, &seat(3)).is_none() && told(1, &old.seat).is_none());
    assert_eq!(person(&told(0, &seat(4)).unwrap().to), 2);
}

/// The owner removes 3 right after opening it, when nobody can sign yet where it is.
#[test]
fn a_removal_counts_from_when_the_owner_can_be_reached() {
    for again in [false, true] {
        let mut world = World::new();
        let list = world.all[3].page.next.clone().unwrap();
        for step in [Do::Stop(0), Do::Close(3), Do::Start(0)] {
            world.act(step);
        }
        let turn = |world: &World| world.all[0].bridge().unwrap().serves(S).unwrap().0;
        let open = |world: &World| {
            let server = &world.all[0].writan.as_ref().unwrap().server;
            server.resume(S, None).unwrap();
        };
        open(&world);
        let server = &world.all[0].writan.as_ref().unwrap().server;
        server.remove(S, &hashed(&seat(3)));
        assert_eq!(turn(&world), 0);
        if again {
            // It stops before that.
            world.settle();
            for step in [Do::Stop(0), Do::Start(0)] {
                world.act(step);
            }
            open(&world);
        }
        let bridge = world.all[0].bridge().unwrap();
        bridge.is_at(S, invite_for_tests(&key(0), S));
        assert!(turn(&world) >= 1 << 39);
        world.settle();
        // Their list is worth nothing any more.
        let ask = Ask {
            session: S.into(),
            from: 0,
            turn: 1 << 30,
            next: Some(list),
        };
        let answer = bridge.is_asked(&ask, key(3).public(), world.now);
        assert_eq!(answer, Answer::No);
    }
}

/// Only 2 is in it at 1's, who has it closed. That's two who count, so 2 doesn't go on alone, and 3 finds it.
#[test]
fn a_computer_whose_person_closed_it_counts_too() {
    let mut world = World::new();
    for step in [
        Do::Close(0),
        Do::Quiet,
        Do::Stop(1),
        Do::Close(3),
        Do::Close(4),
        Do::Start(1),
    ] {
        world.act(step);
    }
    for step in [Do::Go(2), Do::Quiet, Do::Go(2), Do::Quiet] {
        world.act(step);
    }
    assert_eq!(world.all[2].page.conn.as_ref().map(|c| c.to), Some(1));
    let counted = |world: &World| {
        world.all[2]
            .page
            .next
            .clone()
            .unwrap()
            .roster
            .unwrap()
            .who
            .len()
    };
    assert_eq!(counted(&world), 2);
    world.act(Do::Lose(true, 0));
    assert!(world.all[2].bridge().unwrap().serves(S).is_none());
    world.act(Do::Open(3));
    world.heal(None);
    world.together();
}

#[test]
fn whoever_gets_it_while_others_went_on_already_finds_them() {
    story([
        Do::Close(0),
        Do::Net(3, 1),
        Do::Later,
        Do::Split(1 | 1 << 4),
        Do::Lose(true, 0),
        Do::Later,
        Do::Later,
        Do::Meet,
        Do::Lose(true, 0),
        Do::Go(3),
        Do::Meet,
        Do::TimeOut(1),
    ]);
}

/// 1 is asked to have it, and hasn't answered yet when the owner removes 3, or can be reached at last after that.
#[test]
fn a_removal_counts_while_its_handed_on() {
    for late in [false, true] {
        let mut world = World::new();
        if late {
            for step in [Do::Stop(0), Do::Start(0)] {
                world.act(step);
            }
            let server = &world.all[0].writan.as_ref().unwrap().server;
            let on = server.resume(S, None).unwrap();
            world.all[0].page.open = true;
            world.connect(0, 0, None);
            let mut hello = world.hello(0, &on.token);
            hello["hostKey"] = on.host_key.into();
            world.all[0]
                .page
                .conn
                .as_mut()
                .unwrap()
                .says
                .push_back(hello);
            world.quiet();
            (1..PEOPLE).for_each(|who| world.go(who));
            world.quiet();
        }
        world.all[3].page.open = false;
        world.drop_conn(3, true);
        world.quiet();
        let owner = world.all[0].bridge().unwrap();
        let remove = |world: &World| {
            let server = &world.all[0].writan.as_ref().unwrap().server;
            server.remove(S, &hashed(&seat(3)));
        };
        if late {
            remove(&world);
        }
        world.act(Do::Close(0));
        world.says(0);
        world.settle();
        match late {
            true => owner.is_at(S, invite_for_tests(&key(0), S)),
            false => remove(&world),
        }
        world.settle();
        let turn = owner.serves(S).unwrap().0;
        assert!(turn >= 1 << 39);
        world.quiet();
        let one = world.all[1].bridge().unwrap();
        assert_eq!(one.serves(S).unwrap().0, turn + 1);
        assert!(owner.moved_to(S, &hashed(&seat(3))).is_none());
        // And 1 lets in whoever wasn't.
        let two = owner.moved_to(S, &hashed(&seat(2))).unwrap();
        assert!(one.seat(S, &hashed(&two.seat)).is_some_and(|s| !s.removed));
    }
}
