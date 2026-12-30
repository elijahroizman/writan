//! Whatever happens to the computers a session goes between, and in whatever order: nobody loses what they heard
//! was taken, there's one session, and once everyone can reach each other they're all in it.
//!
//! Relays, files and errands are the app's own. The pages are made up here, and do what `session.ts` does. Messages wait
//! until something delivers them, and are lost with their connection.

use std::collections::{HashSet, VecDeque};
use std::sync::Arc;

use iroh::SecretKey;
use proptest::prelude::*;
use serde_json::{json, Value};
use tokio::sync::mpsc::UnboundedReceiver;

use super::errands::{What, Whereabouts};
use super::p2p::{invite_for_tests, parse_invite, signs_with};
use super::paused::Paused;
use super::relay::{hashed, ConnId, Offer, Policy};
use super::server::{RelayBridge, Server};
use super::socket::Cmd;
use super::store::{AsGuest, Contents, Head, Op, Record, Way, VERSION};
use super::turns::Place;

const S: &str = "doc";
const PEOPLE: usize = 4;
/// Someone in a browser, who never has the session.
const BROWSER: usize = 3;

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
    ops: Vec<Value>,
    /// What they typed that hasn't come back yet.
    unsent: Option<String>,
    typed: u64,
    /// The last offer it had.
    lock: Option<String>,
}

struct Writan {
    server: Server,
    paused: Arc<Paused>,
}

struct Computer {
    files: tempfile::TempDir,
    writan: Option<Writan>,
    online: bool,
    page: Page,
}

struct World {
    all: Vec<Computer>,
    /// Connections that broke without their relay having noticed.
    broken: Vec<(RelayBridge, ConnId)>,
    /// The changes anyone heard were taken.
    taken: HashSet<String>,
    /// The latest turn that was served.
    turn: u64,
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
    Net(usize),
    Notice,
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
        2 => who().prop_map(Do::Net),
        2 => Just(Do::Notice),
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
        server.sign_with(signs_with((key(who), key(who))));
        self.writan = Some(Writan { server, paused });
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
                online: true,
                page: Page::default(),
            };
            computer.start(who);
            computer
        };
        let mut world = World {
            all: (0..PEOPLE).map(computer).collect(),
            broken: Vec::new(),
            taken: HashSet::new(),
            turn: 0,
            log: Log::default(),
        };
        let writan = world.all[0].writan.as_ref().unwrap();
        writan.server.register(S, "t", "h");
        writan.server.has_way(S, true);
        world.all[0].page.open = true;
        world.connect(0, 0, None);
        let conn = world.all[0].page.conn.as_mut().unwrap();
        let mut hello = hello(0, "t", 0);
        hello["hostKey"] = "h".into();
        hello["snapshot"] = json!({ "name": "a.docx", "kind": "docx", "bytes": "AAEC", "file": { "path": "/a.docx", "sha": "s0", "engine": "", "version": "" } });
        conn.says.push_back(hello);
        world.quiet();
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
        });
    }

    fn reaches(&self, who: usize, to: usize) -> bool {
        self.all[to].writan.is_some() && (who == to || self.all[who].online && self.all[to].online)
    }

    /// The page of whoever this is goes on without its connection. The relay may take a while to notice.
    fn drop_conn(&mut self, who: usize, noticed: bool) {
        if let Some(conn) = self.all[who].page.conn.take() {
            match noticed {
                true => conn.bridge.disconnect(conn.id),
                false => self.broken.push((conn.bridge, conn.id)),
            }
        }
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
        self.connect(who, who, None);
        let turn = self.all[who].page.turn;
        let mut hello = hello(who, &resumed.token, turn);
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
        // Its own Writan can know more, as whoever has it tells the owner's, and someone who had it knows where it went.
        let known = self.all[who].writan.as_ref().and_then(|w| w.paused.at(S));
        self.found(who, known);
        let page = &mut self.all[who].page;
        let ways: Vec<Place> = page.at.clone().into_iter().chain(home).collect();
        if ways.is_empty() {
            return;
        }
        let at = ways[page.tries % ways.len()].clone();
        page.tries += 1;
        let turn = page.turn;
        let to = parse_invite(&at.to).unwrap().addr.id;
        let to = (0..PEOPLE).find(|n| key(*n).public() == to).unwrap();
        if !self.reaches(who, to) {
            return;
        }
        // What `p2p.rs` does with someone who comes with a seat.
        let bridge = self.all[to].bridge().unwrap();
        let theirs = hashed(&at.seat);
        let (known, news) = bridge.hear(S, &at, false);
        self.log.0.push(format!(
            "  {who} goes to {to} for turn {}: {known:?}",
            at.turn
        ));
        if who != BROWSER {
            bridge.wake(S, &theirs);
        }
        if news {
            self.is_news(to);
        }
        if let Some(moved) = bridge.moved_to(S, &theirs) {
            return self.found(who, Some(moved));
        }
        let Some(token) = self.all[to].writan.as_ref().and_then(|w| w.server.local(S)) else {
            return;
        };
        if bridge.seat(S, &theirs).is_none() {
            return;
        }
        self.connect(who, to, Some(theirs));
        let mut hello = hello(who, &token.0, turn);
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
        let page = &mut self.all[who].page;
        let Some(mut at) = at else { return };
        if at.seat.is_empty() && who != 0 {
            at.seat = seat(who);
        }
        let known = page.at.as_ref().map(|at| (at.turn, &at.to));
        if known.is_none_or(|(turn, to)| at.turn > turn || at.turn == turn && *to != at.to) {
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
        let page = &self.all[who].page;
        if holds && page.open && !page.conn.as_ref().is_some_and(|c| c.host) {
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
                page.conn = None;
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
                let ops = said["ops"].as_array().unwrap().clone();
                assert!(
                    ops.len() >= page.ops.len() && ops[..page.ops.len()] == page.ops[..],
                    "{who} has changes that aren't in turn {turn}"
                );
                let unsent = page
                    .unsent
                    .take_if(|id| ops.iter().any(|o| o["id"] == **id));
                self.taken.extend(unsent);
                page.ops = ops;
                if let Some(id) = &page.unsent {
                    conn.says.push_back(op(id));
                }
                if who == 0 && !conn.host {
                    conn.says.push_back(json!({ "t": "hand-over" }));
                }
                if let (Some(lock), false) = (page.lock.take(), conn.host) {
                    self.all[who]
                        .writan
                        .as_ref()
                        .unwrap()
                        .paused
                        .forget(S, &lock);
                }
            }
            "op" => {
                let id = said["id"].as_str().unwrap().to_owned();
                if said["seq"] == json!(page.ops.len() + 1) {
                    let keep = ["seq", "client", "id", "base", "steps"];
                    let entry = keep.map(|k| (k.to_owned(), said[k].clone()));
                    page.ops.push(entry.into_iter().collect());
                }
                page.unsent.take_if(|u| *u == id);
                self.taken.insert(id);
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
            page.open = false;
        }
    }

    /// What this person's Writan keeps of the session as someone in it.
    fn copy(&self, who: usize) -> Contents {
        let mut history = super::store::History::new(self.epoch());
        let page = &self.all[who].page;
        let guest = AsGuest {
            id: "copy".into(),
            client: format!("c{who}"),
            client_key: format!("k{who}"),
            home: None,
        };
        let records = page.ops.iter().map(|op| {
            // As the relay writes it.
            let entry = format!(
                r#"{{"seq":{},"client":{},"id":{},"base":{},"steps":{}}}"#,
                op["seq"], op["client"], op["id"], op["base"], op["steps"]
            );
            Record::Op(Op::named(&history.push(&entry), &entry).unwrap())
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
            let to = parse_invite(&errand.to).unwrap().addr.id;
            let to = (0..PEOPLE).find(|n| key(*n).public() == to).unwrap();
            if !self.reaches(who, to) {
                continue;
            }
            let mut place = errand.place.clone();
            if errand.what == What::Has {
                place.to = invite_for_tests(&key(who), S);
            }
            let theirs = self.all[to].bridge().unwrap();
            let (known, is_news) = theirs.hear(S, &place, errand.what == What::Has);
            assert_ne!(
                (errand.what, &known),
                (What::Has, &Whereabouts::Unknown),
                "the owner knows it"
            );
            bridge.told(&errand, &known);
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

    fn stop(&mut self, who: usize) {
        let Some(writan) = self.all[who].writan.take() else {
            return;
        };
        // What was on its way to and from there is lost.
        for n in 0..PEOPLE {
            if self.all[n].page.conn.as_ref().is_some_and(|c| c.to == who) {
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
                    }
                }
            }
            Do::Type(who) => {
                let page = &mut self.all[who].page;
                if page.open && !page.leaves && page.unsent.is_none() {
                    page.typed += 1;
                    let id = format!("c{who}:{}", page.typed);
                    if let Some(conn) = page.conn.as_mut().filter(|c| c.live) {
                        conn.says.push_back(op(&id));
                    }
                    page.unsent = Some(id);
                }
            }
            Do::Go(who) => self.go(who),
            Do::Says(who) => drop(self.says(who)),
            Do::Hears(who) => drop(self.hears(who)),
            Do::AskAgain => {
                if let Some(conn) = &mut self.all[0].page.conn {
                    if conn.live && !conn.host {
                        conn.says.push_back(json!({ "t": "hand-over" }));
                    }
                }
            }
            Do::Stop(who) => self.stop(who),
            Do::Start(who) => {
                if self.all[who].writan.is_none() {
                    self.all[who].start(who);
                }
            }
            Do::Net(who) => {
                self.all[who].online = !self.all[who].online;
                if !self.all[who].online {
                    for n in 0..PEOPLE {
                        let to = self.all[n].page.conn.as_ref().map(|c| c.to);
                        if to.is_some_and(|to| to != n && (to == who || n == who)) {
                            self.drop_conn(n, false);
                        }
                    }
                }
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

    fn settle(&self) {
        self.all
            .iter()
            .filter_map(Computer::bridge)
            .for_each(|b| b.settle());
    }

    /// One computer has the session, the last one it went to, with everything that anyone heard was taken.
    fn check(&mut self) {
        let mut serving = Vec::new();
        for (who, computer) in self.all.iter().enumerate() {
            let serves = computer.bridge().and_then(|b| b.serves(S));
            serving.extend(serves.map(|s| (who, s)));
        }
        assert!(
            serving.len() <= 1,
            "{:?} have it at once",
            serving
                .iter()
                .map(|(who, (turn, ..))| (who, turn))
                .collect::<Vec<_>>()
        );
        for (who, (turn, changes, _)) in serving {
            assert!(
                turn >= self.turn,
                "{who} has turn {turn} after {}",
                self.turn
            );
            self.turn = turn;
            let ids: Vec<Value> = changes
                .iter()
                .map(|c| serde_json::from_str(c).unwrap())
                .collect();
            let has: HashSet<&str> = ids.iter().map(|c| c["id"].as_str().unwrap()).collect();
            assert_eq!(has.len(), ids.len(), "a change was taken twice");
            let lost: Vec<_> = self
                .taken
                .iter()
                .filter(|id| !has.contains(id.as_str()))
                .collect();
            assert!(lost.is_empty(), "{lost:?} aren't in turn {turn}");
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
            self.all[who].online = true;
            if off != Some(who) {
                self.act(Do::Start(who));
            }
        }
        for round in 0..12 {
            self.quiet();
            for who in 0..PEOPLE {
                self.act(Do::Go(who));
                self.quiet();
                self.act(Do::Errands(who));
                self.quiet();
            }
            self.act(Do::AskAgain);
            self.quiet();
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
    fn together(&self) {
        let open = (0..PEOPLE).filter(|who| self.all[*who].page.open);
        let at: Vec<_> = open
            .map(|who| {
                let page = &self.all[who].page;
                let conn = page.conn.as_ref().filter(|c| c.live);
                (who, conn.map(|c| c.to), page.unsent.clone())
            })
            .collect();
        let Some((_, first, _)) = at.first() else {
            return;
        };
        // While the owner has it closed they wait, and so does one in a browser for someone whose computer can have it.
        let waits = at[0].0 != 0 && self.all[0].writan.as_ref().unwrap().paused.holds(S, true);
        let apps = at.iter().any(|(who, ..)| *who != BROWSER);
        let live = first.is_some() && at.iter().all(|(.., unsent)| unsent.is_none());
        let together = at.iter().all(|(_, to, _)| to == first);
        assert!(together && (live || waits || !apps), "they're at {at:?}");
        if at[0].0 == 0 {
            assert_eq!(*first, Some(0), "the owner doesn't get it back");
        }
        if let Some(to) = *first {
            let (.., held) = self.all[to].bridge().unwrap().serves(S).unwrap();
            assert!(!held, "changes are held for good");
        }
    }
}

fn hello(who: usize, token: &str, turn: u64) -> Value {
    json!({ "t": "hello", "v": 1, "token": token, "client": format!("c{who}"), "clientKey": format!("k{who}"), "name": format!("p{who}"), "turn": turn })
}

fn op(id: &str) -> Value {
    json!({ "t": "op", "id": id, "base": 0, "steps": {} })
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
