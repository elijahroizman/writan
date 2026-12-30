//! Handing a session to someone in it, so that sharing goes on when its host closes the document, and
//! back when they open it again. See `docs/internals/collaboration-connections.md` ("Handing over").
//!
//! The relay that has the session decides all of it, under its one lock, so there's never a moment
//! with two hosts or none that people could go to:
//!
//! 1. The host's page sends `hand-over`, once everyone's changes are in and it holds back later ones.
//!    The relay picks who's next and sends them the [`HandOver`] as `stand-in`.
//! 2. Their Writan opens the session from the copy it keeps, and answers `standing-in` with its
//!    address, or `cannot`. Then the one after them is asked.
//! 3. Everyone hears `moved`, with that address and a key of their own that only works there, and is
//!    closed. From here on the session is over there.
//!
//! **Seats stay between a person and the host they got them from.** Whoever stands in would learn them
//! as people come in, and could come to the owner as anyone. So each gets another for there, and the
//! stand-in only the hashes. The owner knows everyone by the seat they gave out, always: it's what people
//! have in their list, and someone can be away while the session goes to others and back.

use serde::{Deserialize, Serialize};

use super::*;
use crate::collab::random_text;
#[cfg(test)]
use crate::collab::store::Record;

/// What the next host needs of a session that isn't in their own copy of it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct HandOver {
    pub session: String,
    /// The last change, and its name: whoever hasn't got it can't go on from it.
    pub seq: u64,
    pub h: String,
    /// For the session there. Whoever gets it makes them up ([`HandOver::at_home`]): with the key they'd stay its
    /// host for whoever handed it over.
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub host_key: String,
    /// Who it's handed to: the hash of the seat the owner gave them. None for the owner.
    #[serde(default)]
    pub to: Option<String>,
    /// Who may come in, who was removed, who the client ids in the changes are, and whose document it
    /// is.
    pub notes: Vec<Note>,
}

impl HandOver {
    /// Whether a copy is of the session that's handed over, to the last change.
    pub fn fits(&self, copy: &Contents) -> bool {
        let last = copy.ops().next_back();
        let h = match last {
            Some(op) => Some(op.h.clone()),
            None => History::new(copy.head.epoch.clone()).name(0),
        };
        last.map_or(0, |op| op.seq) == self.seq && h.as_ref() == Some(&self.h)
    }

    /// With keys of this computer's own.
    pub fn at_home(self) -> HandOver {
        HandOver {
            token: key(),
            host_key: key(),
            ..self
        }
    }
}

/// Where a session went, which is kept with it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Moved {
    /// An invite, whose key lets nobody in.
    pub to: String,
    /// The stand-in's name.
    pub name: String,
    /// What the one who handed it over comes in with there. Empty at the owner's, where it's the seat they
    /// got first.
    pub seat: String,
    /// The others', by the hash of the seat they have here. For those who weren't here to hear it.
    #[serde(default)]
    pub seats: Vec<(String, String)>,
}

/// A handover on its way.
pub(super) struct Handing {
    /// Who has been asked, the last of them now.
    asked: Vec<String>,
    /// The host closes the document. If not, the owner asked, and it stays here when they can't have it.
    leaves: bool,
    conn: ConnId,
    seat: String,
    seats: Vec<(String, String)>,
}

impl Handing {
    pub(super) fn is_asking(&self, conn: ConnId) -> bool {
        self.conn == conn
    }
}

/// What the stand-in's Writan answers.
#[derive(Deserialize)]
struct StandingIn {
    to: String,
}

fn key() -> String {
    // Without random numbers nobody could have joined.
    random_text(16).unwrap_or_default()
}

impl Session {
    /// Whether it's someone standing in for its owner who has it.
    fn stands_in(&self) -> bool {
        self.owner.is_some()
    }

    fn is_owner(&self, m: &Member) -> bool {
        let claim = self.claimed_clients.get(&m.client);
        self.owner.is_some() && claim.is_some_and(|c| c.seat == self.owner)
    }

    /// Who would have the session next: whoever is here and joined first, but the owner before anyone.
    fn next(&self, asked: &[String]) -> Option<&Member> {
        let fits =
            |m: &&Member| !m.host && m.agent.is_none() && m.can_host && !asked.contains(&m.client);
        let owner = self.members.iter().filter(fits).find(|m| self.is_owner(m));
        let joined = |m: &&Member| {
            self.claimed_clients
                .get(&m.client)
                .map_or(u64::MAX, |c| c.nth)
        };
        owner.or_else(|| self.members.iter().filter(fits).min_by_key(joined))
    }

    /// What `next` needs.
    fn hand_to(&self, id: &str, next: &Member) -> (HandOver, Handing) {
        let next_seat = self
            .claimed_clients
            .get(&next.client)
            .and_then(|c| c.seat.as_ref());
        let back = self.owner.is_some() && next_seat == self.owner.as_ref();
        let first = |seat: &str, who: &Seat| who.first.clone().unwrap_or_else(|| seat.to_owned());
        let mut seats = Vec::new();
        let mut notes = Vec::new();
        let mut there: HashMap<&str, String> = HashMap::new();
        // Whoever hands it over comes back as someone who was let in, and as its owner when it's theirs.
        let own = if back { String::new() } else { key() };
        let mut own_there = hashed(&own);
        let mut all: Vec<_> = self.seats.iter().collect();
        all.sort_by_key(|(seat, _)| *seat);
        for (seat, who) in all {
            if back && Some(seat) == self.owner.as_ref() {
                // They may come here once more, not knowing yet that they have it.
                seats.push((seat.clone(), String::new()));
                continue;
            }
            let first = first(seat, who);
            let host = self.host_first.as_ref() == Some(&first);
            let theirs = match () {
                () if back => String::new(),
                () if host => own.clone(),
                () => key(),
            };
            let hash = if back { first.clone() } else { hashed(&theirs) };
            there.insert(seat, hash.clone());
            if host {
                own_there.clone_from(&hash);
            } else if !who.removed {
                seats.push((seat.clone(), theirs));
            }
            notes.push(Note::Guest {
                seat: hash,
                name: who.name.clone(),
                removed: who.removed,
                first: (!back).then_some(first),
            });
        }
        if !self.stands_in() {
            let host = self.host_client.as_deref().unwrap_or_default();
            notes.push(Note::Guest {
                seat: hashed(&own),
                name: self.name_of(host).unwrap_or_default().to_owned(),
                removed: false,
                first: None,
            });
        }
        let owner = match &self.owner {
            Some(owner) => there.get(owner.as_str()).cloned(),
            None => Some(hashed(&own)),
        };
        if let Some(seat) = owner.filter(|_| !back) {
            notes.push(Note::Owner { seat });
        }
        let to = next_seat.filter(|_| !back);
        let to = to.and_then(|seat| Some(first(seat, self.seats.get(seat)?)));
        let mut claims: Vec<_> = self.claimed_clients.iter().collect();
        // The last of the host's is the one who has it.
        claims.sort_by_key(|(client, c)| (back && **client == next.client, c.nth));
        for (client, c) in claims {
            let next = *client == next.client;
            // The owner's earlier copies, from each time they opened it.
            let owners = back && c.seat == self.owner;
            let seat = match &c.seat {
                _ if next => String::new(),
                Some(seat) => there.get(seat.as_str()).cloned().unwrap_or_default(),
                None => own_there.clone(),
            };
            notes.push(Note::Claim {
                client: client.clone(),
                key: c.key.clone().unwrap_or_default(),
                seat,
                name: self.name_of(client).unwrap_or_default().to_owned(),
                agent: self.agent_of(client).map(str::to_owned),
                host: next || owners,
            });
        }
        if self.ways.internet {
            notes.push(Note::Way { internet: true });
        }
        if self.ways.nearby {
            notes.push(Note::Way { internet: false });
        }
        let give = HandOver {
            session: id.to_owned(),
            seq: self.seq,
            h: self.history.name(self.seq).expect("the last change's"),
            token: String::new(),
            host_key: String::new(),
            to,
            notes,
        };
        (
            give,
            Handing {
                asked: Vec::new(),
                leaves: true,
                conn: next.conn,
                seat: own,
                seats,
            },
        )
    }

    fn name_of(&self, client: &str) -> Option<&str> {
        let here = self
            .members
            .iter()
            .find(|m| m.client == client)
            .map(|m| m.name.as_str());
        here.or_else(|| {
            self.gone
                .iter()
                .find(|g| g.client == client)
                .map(|g| g.name.as_str())
        })
    }

    fn agent_of(&self, client: &str) -> Option<&str> {
        let here = self
            .members
            .iter()
            .find(|m| m.client == client)
            .map(|m| m.agent.as_deref());
        here.or_else(|| {
            self.gone
                .iter()
                .find(|g| g.client == client)
                .map(|g| g.agent.as_deref())
        })
        .flatten()
    }
}

impl Relay {
    /// Asks whoever is next to have a session, or pauses it when nobody can. `conn` has to be the host's, or
    /// the owner's where someone stands in for them, who then gets it back.
    pub(super) fn hand_over(&mut self, conn: ConnId) -> Vec<Outgoing> {
        let (id, host) = self.place(conn);
        let Some(session) = self.sessions.get(&id) else {
            return Vec::new();
        };
        let client = self.conns[&conn].joined.as_ref().map(|j| &j.client);
        let seat = client.and_then(|c| session.claimed_clients.get(c)?.seat.as_ref());
        let owner = session.stands_in() && seat == session.owner.as_ref();
        if !host && !owner {
            return vec![error(conn, "not-host", "Only the host hands it over.")];
        }
        let session = self.sessions.get_mut(&id).expect("found above");
        if let Some(handing) = &mut session.handing {
            // Someone's at it. If they can't, whoever closes the document asks the next one.
            handing.leaves |= host;
            return Vec::new();
        }
        self.ask_next(&id, host)
    }

    /// The owner or, when the host `leaves`, whoever is next.
    fn ask_next(&mut self, id: &str, leaves: bool) -> Vec<Outgoing> {
        let Some(session) = self.sessions.get_mut(id) else {
            return Vec::new();
        };
        let mut asked = session.handing.take().map(|h| h.asked).unwrap_or_default();
        if !leaves && !asked.is_empty() {
            return self.release(id);
        }
        // The owner can always have it. For anyone else there has to be a file here that says who does.
        let next = session.next(&asked);
        let next = next.filter(|m| session.is_owner(m) || leaves && session.kept);
        let Some(next) = next else {
            return if leaves {
                self.pause(id)
            } else {
                self.release(id)
            };
        };
        let (give, mut handing) = session.hand_to(id, next);
        asked.push(next.client.clone());
        (handing.asked, handing.leaves) = (asked, leaves);
        let mut text = serde_json::to_value(&give).expect("relay messages always serialize");
        text["t"] = "stand-in".into();
        let out = Outgoing::Send(handing.conn, json(&text));
        // Nobody's change may count here from now on, as it may have gone by the time it's in.
        session.held.get_or_insert_default();
        session.handing = Some(handing);
        vec![out]
    }

    /// Whoever was asked has the session now (`to`), or can't.
    pub(super) fn standing_in(&mut self, conn: ConnId, text: Option<&str>) -> Vec<Outgoing> {
        let (id, _) = self.place(conn);
        let Some(session) = self.sessions.get_mut(&id) else {
            return Vec::new();
        };
        if session.handing.as_ref().is_none_or(|h| h.conn != conn) {
            // They were too late, and have to know: someone else has it, or it's here again.
            return vec![Outgoing::Send(
                conn,
                Utf8Bytes::from_static(r#"{"t":"not-needed"}"#),
            )];
        }
        let Some(StandingIn { to }) = text.and_then(|t| serde_json::from_str(t).ok()) else {
            let leaves = session.handing.as_ref().is_some_and(|h| h.leaves);
            return self.ask_next(&id, leaves);
        };
        let handing = session.handing.take().expect("checked above");
        let name = session
            .members
            .iter()
            .find(|m| m.conn == conn)
            .map(|m| m.name.clone())
            .unwrap_or_default();
        let moved = Moved {
            to,
            name,
            seat: handing.seat,
            seats: handing.seats,
        };
        let said = |seat: &str| {
            json(
                &serde_json::json!({ "t": "moved", "to": moved.to, "name": moved.name, "seat": seat }),
            )
        };
        let mut out = vec![Outgoing::Note(Note::Moved(moved.clone()))];
        for m in &session.members {
            // An agent leaves with the copy it joined through, and comes with it.
            let theirs = session
                .claimed_clients
                .get(&m.client)
                .and_then(|c| c.seat.as_ref());
            let seat = match theirs {
                _ if m.host => moved.seat.as_str(),
                Some(theirs) => moved
                    .seats
                    .iter()
                    .find(|(seat, _)| seat == theirs)
                    .map_or("", |(_, s)| s),
                None => "",
            };
            out.push(Outgoing::Send(m.conn, said(seat)));
        }
        out.extend(
            self.conns
                .iter()
                .filter(|(_, c)| c.session == id)
                .map(|(c, _)| Outgoing::Close(*c)),
        );
        let session = self.sessions.get_mut(&id).expect("found above");
        session.leaving = Some(moved);
        out
    }

    /// Someone else has the session that was handed over to the person here: it's where it was, or of no use
    /// here any more.
    pub fn stand_down(&mut self, id: &str) -> Vec<Outgoing> {
        let Some(session) = self.sessions.get_mut(id) else {
            return Vec::new();
        };
        let nowhere = Moved {
            to: String::new(),
            name: String::new(),
            seat: String::new(),
            seats: Vec::new(),
        };
        let was = session.was.take().unwrap_or(nowhere);
        session.leaving = Some(was.clone());
        let conns = self.conns.iter().filter(|(_, c)| c.session == id);
        let close = conns.map(|(c, _)| Outgoing::Close(*c));
        [Outgoing::Note(Note::Moved(was))]
            .into_iter()
            .chain(close)
            .collect()
    }

    /// A session as if it was handed over to whoever has it already.
    pub fn own(&mut self, id: &str) -> Option<HandOver> {
        self.sessions.get_mut(id)?.unsure = true;
        let s = self.sessions.get(id)?;
        let way = |internet| Note::Way { internet };
        let ways = [(s.ways.internet, true), (s.ways.nearby, false)];
        let ways = ways
            .into_iter()
            .filter(|(has, _)| *has)
            .map(|(_, internet)| way(internet));
        Some(HandOver {
            session: id.to_owned(),
            seq: s.seq,
            h: s.history.name(s.seq).expect("the last change's"),
            token: s.token.clone(),
            host_key: s.host_key.clone(),
            to: None,
            notes: self.notes(id).into_iter().chain(ways).collect(),
        })
    }

    pub fn local(&self, session: &str) -> Option<(String, String)> {
        let s = self.sessions.get(session)?;
        Some((s.token.clone(), s.host_key.clone()))
    }

    pub fn has_company(&self, session: &str) -> bool {
        self.sessions
            .get(session)
            .is_some_and(|s| !s.members.is_empty())
    }

    /// Whether a session is over to someone else, and only waits for its file to say so.
    pub fn is_leaving(&self, session: &str) -> bool {
        self.sessions
            .get(session)
            .is_some_and(|s| s.leaving.is_some())
    }

    /// It does, and everyone has been told.
    pub fn has_left(&mut self, session: &str) {
        if let Some(moved) = self
            .sessions
            .get_mut(session)
            .and_then(|s| s.leaving.take())
        {
            self.paused.insert(session.to_owned());
            self.moved.insert(session.to_owned(), moved);
            self.close_quietly(session);
        }
    }

    /// Whoever was asked is gone: the next one is.
    pub(super) fn left_while_asked(&mut self, id: &str, conn: ConnId) -> Vec<Outgoing> {
        let asked = self.sessions.get(id).and_then(|s| s.handing.as_ref());
        match asked.filter(|h| h.conn == conn).map(|h| h.leaves) {
            Some(leaves) => self.ask_next(id, leaves),
            None => Vec::new(),
        }
    }

    /// Whoever was asked is back on another connection, and what they answered on the one before didn't come. The
    /// owner asks again themselves.
    pub(super) fn asked_anew(&mut self, id: &str) -> Vec<Outgoing> {
        let session = self.sessions.get_mut(id);
        let Some(handing) = session.and_then(|s| s.handing.as_mut()) else {
            return Vec::new();
        };
        if handing.leaves {
            handing.asked.pop();
        }
        let leaves = handing.leaves;
        self.ask_next(id, leaves)
    }

    /// Whether someone came to a session here since it was handed over.
    pub fn is_sure(&self, session: &str) -> bool {
        self.sessions.get(session).is_some_and(|s| !s.unsure)
    }

    /// The file here can't say where the session went, and nobody has heard. It ends then: once this Writan
    /// quits, nothing would know that there are changes elsewhere.
    pub fn cannot_leave(&mut self, id: &str) -> Vec<Outgoing> {
        if let Some(session) = self.sessions.get_mut(id) {
            session.leaving = None;
        }
        self.end_session(id)
    }

    /// Where a session went, for someone who comes here with the seat this is the hash of: that address and
    /// their seat there.
    pub fn moved_to(&self, session: &str, seat: &str) -> Option<(String, String)> {
        let moved = self.moved.get(session)?;
        let (_, theirs) = moved.seats.iter().find(|(s, _)| s == seat)?;
        Some((moved.to.clone(), theirs.clone()))
    }

    /// Where a session went from here, for whoever handed it on: that address and their seat there.
    pub fn went_to(&self, session: &str) -> Option<(String, String)> {
        let moved = self.moved.get(session)?;
        Some((moved.to.clone(), moved.seat.clone()))
    }

    /// The sessions in the files of an earlier run that are somewhere else.
    pub fn were_moved(&mut self, sessions: impl IntoIterator<Item = (String, Moved)>) {
        self.moved.extend(sessions);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{json, Value};

    const S: &str = "sess";

    /// What a connection was sent.
    fn to(out: &[Outgoing], conn: ConnId) -> Vec<Value> {
        let sent = |o: &Outgoing| match o {
            Outgoing::Send(c, text) if *c == conn => Some(serde_json::from_str(text).unwrap()),
            _ => None,
        };
        out.iter().filter_map(sent).collect()
    }

    fn one(out: &[Outgoing], conn: ConnId, t: &str) -> Value {
        let found = to(out, conn).into_iter().find(|m| m["t"] == t);
        found.unwrap_or_else(|| panic!("{conn} hears no {t}: {out:?}"))
    }

    fn hello(client: &str, token: &str) -> Value {
        json!({ "t": "hello", "v": 1, "token": token, "client": client, "clientKey": format!("{client}-key"), "name": client, "color": "#0f0", "canHost": true })
    }

    /// A session with a host and these guests, each connected as the number after the one before, and with
    /// their name as their seat.
    fn shared(guests: &[&str]) -> Relay {
        let mut r = Relay::new(Policy::Registered);
        r.register(S, "tok", "hk");
        r.connect(1, S);
        let mut host = hello("owner", "tok");
        host["hostKey"] = "hk".into();
        host["snapshot"] = json!({ "name": "Report.docx", "kind": "docx", "bytes": "AAAA" });
        r.handle(1, &host.to_string());
        r.set_kept(S, true);
        r.has_way(S, true);
        for (i, guest) in guests.iter().enumerate() {
            enter(&mut r, i as u64 + 2, guest, guest, "tok");
        }
        r
    }

    fn enter(r: &mut Relay, conn: ConnId, client: &str, seat: &str, token: &str) -> Vec<Outgoing> {
        if r.seat(S, &hashed(seat)).is_none() {
            r.let_in(S, &hashed(seat), client);
        }
        r.connect_guest(conn, S, Some(hashed(seat)));
        r.handle(conn, &hello(client, token).to_string())
    }

    fn op(r: &mut Relay, conn: ConnId, id: &str) -> Vec<Outgoing> {
        let op = json!({ "t": "op", "id": id, "base": 0, "steps": {} });
        r.handle(conn, &op.to_string())
    }

    /// A copy of the session as someone in it keeps it.
    fn copy(r: &Relay) -> Contents {
        let (head, opening) = r.head(S).unwrap();
        let op = |(h, entry): (String, &RawValue)| {
            Record::Op(store::Op::named(&h, entry.get()).unwrap())
        };
        let records = r.changes(S, 0).map(op).collect();
        Contents {
            head: Head {
                token: String::new(),
                host_key: String::new(),
                ..head
            },
            opening: opening.to_vec(),
            records,
            cut: 0,
        }
    }

    fn asked(out: &[Outgoing], conn: ConnId) -> HandOver {
        serde_json::from_value(one(out, conn, "stand-in")).unwrap()
    }

    /// Whoever was asked opens the session, as their Writan and page do.
    fn stand_in(give: HandOver, copy: Contents, client: &str) -> Relay {
        let (token, host_key) = (give.token.clone(), give.host_key.clone());
        assert!(give.fits(&copy));
        let mut session = Contents {
            head: Head {
                session: S.into(),
                ..copy.head.clone()
            },
            ..copy
        };
        session.records.push(Record::Note(Note::Given(give)));
        let mut r = Relay::new(Policy::Registered);
        r.resume(session);
        r.connect(1, S);
        let mut hello = hello(client, &token);
        hello["hostKey"] = host_key.into();
        one(&r.handle(1, &hello.to_string()), 1, "welcome");
        r
    }

    #[test]
    fn a_session_goes_to_who_joined_first_and_back_to_its_owner() {
        let mut a = shared(&["mia", "tom"]);
        op(&mut a, 3, "tom:1");
        op(&mut a, 1, "owner:1");
        let kept = copy(&a);

        // The owner closes the document.
        let out = a.handle(1, r#"{"t":"hand-over"}"#);
        assert!(to(&out, 3).is_empty());
        let give = asked(&out, 2).at_home();
        let out = a.handle(2, r#"{"t":"standing-in","to":"at mia's"}"#);
        let [owner, mia, tom] = [1, 2, 3].map(|c| one(&out, c, "moved"));
        assert_eq!(
            (&tom["to"], &tom["name"]),
            (&json!("at mia's"), &json!("mia"))
        );
        assert!([1, 2, 3].iter().all(|c| out.contains(&Outgoing::Close(*c))));
        // Until that's on disk nothing else happens there.
        assert!(a.is_leaving(S) && op(&mut a, 3, "tom:9").is_empty());
        a.has_left(S);
        assert!(!a.has_session(S) && a.is_paused(S));
        assert_eq!(
            a.moved_to(S, &hashed("tom")),
            Some(("at mia's".into(), tom["seat"].as_str().unwrap().into()))
        );
        assert_eq!(a.moved_to(S, &hashed("someone")), None);
        assert_ne!(tom["seat"], mia["seat"]);

        // Tom's old seat is worth nothing there, and his new one is.
        let token = give.token.clone();
        let mut b = stand_in(give, kept, "mia");
        assert!(b.seat(S, &hashed("tom")).is_none());
        let theirs = tom["seat"].as_str().unwrap();
        b.connect_guest(3, S, Some(hashed(theirs)));
        let mut back = hello("tom", &token);
        (back["since"], back["h"]) = (json!(2), json!(b.changes(S, 1).next().unwrap().0));
        let welcome = one(&b.handle(3, &back.to_string()), 3, "welcome");
        assert_eq!(welcome["ops"], json!([]));
        assert_eq!(welcome["peers"][0]["name"], "mia");
        // A change he sent before he left isn't taken twice.
        assert_eq!(one(&op(&mut b, 3, "tom:1"), 3, "op")["seq"], 1);
        op(&mut b, 3, "tom:2");
        // Only its host and its owner hand it on.
        assert_eq!(
            one(&b.handle(3, r#"{"t":"hand-over"}"#), 3, "error")["code"],
            "not-host"
        );

        // The owner opens it again: they catch up, and get it back.
        let seat = owner["seat"].as_str().unwrap();
        b.connect_guest(4, S, Some(hashed(seat)));
        one(
            &b.handle(4, &hello("owner2", &token).to_string()),
            4,
            "welcome",
        );
        let kept = copy(&b);
        let give = asked(&b.handle(4, r#"{"t":"hand-over"}"#), 4).at_home();
        assert!(!give.notes.iter().any(|n| matches!(n, Note::Owner { .. })));
        let out = b.handle(4, r#"{"t":"standing-in","to":"home"}"#);
        assert_eq!(one(&out, 3, "moved")["to"], "home");
        let token = give.token.clone();
        let mut c = stand_in(give, kept, "owner2");
        assert_eq!(c.changes(S, 0).count(), 3);
        // With the seat she gave him.
        assert_eq!(one(&out, 3, "moved")["seat"], "");
        c.connect_guest(3, S, Some(hashed("tom")));
        one(
            &c.handle(3, &hello("tom", &token).to_string()),
            3,
            "welcome",
        );
        // From here it's an ordinary session of the owner's again, and nobody else came or went.
        let session = &c.sessions[S];
        assert!(session.owner.is_none());
        assert_eq!(session.host_client.as_deref(), Some("owner2"));
        let gone = session.gone.iter().filter(|g| !g.host);
        assert_eq!(gone.map(|g| &g.name).collect::<Vec<_>>(), ["mia"]);
    }

    /// The session goes on at `client`'s, connected as `conn`, who has a seat `r` knows.
    fn goes_on(r: &mut Relay, host: ConnId, conn: ConnId, client: &str) -> (HandOver, Relay) {
        let kept = copy(r);
        let give = asked(&r.handle(host, r#"{"t":"hand-over"}"#), conn).at_home();
        let to = json!({ "t": "standing-in", "to": client });
        r.handle(conn, &to.to_string());
        r.has_left(S);
        (give.clone(), stand_in(give, kept, client))
    }

    #[test]
    fn someone_away_the_whole_time_comes_back_with_the_seat_they_got_first() {
        let mut a = shared(&["mia", "tom", "lee", "sam"]);
        // Tom and Sam are away while it goes from the owner to Mia, to Lee and back.
        a.disconnect(3);
        a.remove(S, &hashed("sam"));
        let file: Vec<_> = a.notes(S).into_iter().map(Record::Note).collect();
        let (give, mut b) = goes_on(&mut a, 1, 2, "mia");
        let (there, tom) = a.moved_to(S, &hashed("tom")).unwrap();
        assert_eq!(there, "mia");
        let lee = a.moved_to(S, &hashed("lee")).unwrap().1;
        enter(&mut b, 4, "lee", &lee, &give.token);
        let (give, mut c) = goes_on(&mut b, 1, 4, "lee");
        // Mia's knows him by the seat he had there, and where he has to go.
        let (there, tom) = b.moved_to(S, &hashed(&tom)).unwrap();
        assert!(there == "lee" && c.seat(S, &hashed(&tom)).is_some());
        let mia = b.went_to(S).unwrap().1;
        assert_eq!(c.seat(S, &hashed(&mia)).unwrap().name, "mia");
        let owner = a.went_to(S).unwrap().1;
        let owner = b.moved_to(S, &hashed(&owner)).unwrap().1;
        enter(&mut c, 5, "owner2", &owner, &give.token);

        let mut kept = copy(&c);
        let mut give = asked(&c.handle(5, r#"{"t":"hand-over"}"#), 5).at_home();
        c.handle(5, r#"{"t":"standing-in","to":"home"}"#);
        c.has_left(S);
        assert_eq!(
            c.moved_to(S, &hashed(&tom)),
            Some(("home".into(), String::new()))
        );
        // Whoever had it can't let anyone in with it, or back in.
        for (seat, name) in [("eve", "eve"), ("sam", "sam")] {
            give.notes.push(Note::Guest {
                seat: hashed(seat),
                name: name.into(),
                removed: false,
                first: None,
            });
        }
        kept.records.splice(0..0, file);
        let mut d = stand_in(give, kept, "owner2");
        assert!(d.seat(S, &hashed("eve")).is_none());
        assert!(d.seat(S, &hashed("sam")).unwrap().removed);
        assert!(!d.seat(S, &hashed("tom")).unwrap().removed);
        // It goes out again, and he still finds it with that one seat.
        let token = d.local(S).unwrap().0;
        enter(&mut d, 2, "mia", "mia", &token);
        let (_, e) = goes_on(&mut d, 1, 2, "mia");
        let (there, tom) = d.moved_to(S, &hashed("tom")).unwrap();
        assert!(there == "mia" && e.seat(S, &hashed(&tom)).is_some());
    }

    /// The owner is back at Mia's, connected as 4, with Tom there too as 3.
    fn owner_is_back() -> Relay {
        let mut a = shared(&["mia", "tom"]);
        let (give, mut b) = goes_on(&mut a, 1, 2, "mia");
        let tom = a.moved_to(S, &hashed("tom")).unwrap().1;
        enter(&mut b, 3, "tom", &tom, &give.token);
        let owner = a.went_to(S).unwrap().1;
        enter(&mut b, 4, "owner2", &owner, &give.token);
        b
    }

    #[test]
    fn what_a_stand_in_types_while_the_owner_takes_it_back_waits() {
        let mut b = owner_is_back();
        asked(&b.handle(4, r#"{"t":"hand-over"}"#), 4);
        // Or it would be here and not at the owner's, and everyone who has it couldn't follow.
        assert!(op(&mut b, 1, "mia:1").is_empty() && op(&mut b, 3, "tom:1").is_empty());
        // They can't have it after all: it goes on here, with that, and nobody else is asked.
        let out = b.handle(4, r#"{"t":"cannot"}"#);
        let seqs = |conn| {
            to(&out, conn)
                .iter()
                .map(|m| m["seq"].clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(
            [1, 3, 4].map(seqs),
            [(); 3].map(|()| vec![json!(1), json!(2)])
        );
        // The same when they're gone, or it would go to Tom.
        asked(&b.handle(4, r#"{"t":"hand-over"}"#), 4);
        op(&mut b, 1, "mia:2");
        let out = b.disconnect(4);
        assert_eq!(to(&out, 3).iter().filter(|m| m["t"] == "op").count(), 1);
        assert!(to(&out, 3).iter().all(|m| m["t"] != "stand-in") && b.has_session(S));
        assert_eq!(one(&op(&mut b, 3, "tom:2"), 1, "op")["seq"], 4);
    }

    #[test]
    fn whoever_reconnects_while_theyre_asked_is_asked_anew() {
        // The owner, who does it themselves. Until then nothing stays held.
        let mut b = owner_is_back();
        asked(&b.handle(4, r#"{"t":"hand-over"}"#), 4);
        op(&mut b, 1, "mia:1");
        let (token, owner) = (b.local(S).unwrap().0, b.sessions[S].owner.clone());
        b.connect_guest(5, S, owner);
        let out = b.handle(5, &hello("owner2", &token).to_string());
        assert_eq!(one(&out, 3, "op")["seq"], 1);
        one(
            &b.handle(5, r#"{"t":"standing-in","to":"home"}"#),
            5,
            "not-needed",
        );
        asked(&b.handle(5, r#"{"t":"hand-over"}"#), 5);
        one(
            &b.handle(5, r#"{"t":"standing-in","to":"home"}"#),
            3,
            "moved",
        );
        // Someone the host asked as they close it.
        let mut a = shared(&["mia", "tom"]);
        asked(&a.handle(1, r#"{"t":"hand-over"}"#), 2);
        a.connect_guest(5, S, Some(hashed("mia")));
        asked(&a.handle(5, &hello("mia", "tok").to_string()), 5);
        one(&a.handle(5, r#"{"t":"standing-in","to":"x"}"#), 1, "moved");
    }

    #[test]
    fn the_hosts_hold_and_someone_being_asked_each_hold_back_changes() {
        let mut b = owner_is_back();
        b.handle(1, r#"{"t":"hold","on":true}"#);
        asked(&b.handle(4, r#"{"t":"hand-over"}"#), 4);
        op(&mut b, 3, "tom:1");
        // The stand-in doesn't close it after all, but the owner is still asked.
        assert!(b.handle(1, r#"{"t":"hold","on":false}"#).is_empty());
        assert!(op(&mut b, 1, "mia:1").is_empty());
        let out = b.handle(4, r#"{"t":"cannot"}"#);
        assert_eq!(to(&out, 1).len(), 2);
        // And the other way around.
        b.handle(1, r#"{"t":"hold","on":true}"#);
        asked(&b.handle(4, r#"{"t":"hand-over"}"#), 4);
        op(&mut b, 3, "tom:2");
        assert!(b.handle(4, r#"{"t":"cannot"}"#).is_empty());
        assert_eq!(to(&b.handle(1, r#"{"t":"hold","on":false}"#), 1).len(), 1);
    }

    #[test]
    fn the_owners_takes_nobody_in_before_its_certain_that_its_there() {
        let mut b = owner_is_back();
        let kept = copy(&b);
        let give = asked(&b.handle(4, r#"{"t":"hand-over"}"#), 4).at_home();
        let mut session = kept;
        session
            .records
            .push(Record::Note(Note::Given(give.clone())));
        let mut c = Relay::new(Policy::Registered);
        c.resume(session);
        // Tom only tries there. The stand-in may have gone on, or paused it.
        c.connect_guest(3, S, Some(hashed("tom")));
        let mut tom = hello("tom", &give.token);
        assert_eq!(
            one(&c.handle(3, &tom.to_string()), 3, "error")["code"],
            "paused"
        );
        assert!(!c.is_sure(S));
        // Or they said so.
        c.connect_guest(3, S, Some(hashed("tom")));
        tom["told"] = json!(true);
        let out = c.handle(3, &tom.to_string());
        one(&out, 3, "welcome");
        assert!(out.contains(&Outgoing::Note(Note::Stands)) && c.is_sure(S));
    }

    #[test]
    fn a_stand_in_who_closes_it_while_the_owner_is_asked_waits_for_them() {
        let mut b = owner_is_back();
        asked(&b.handle(4, r#"{"t":"hand-over"}"#), 4);
        assert!(b.handle(1, r#"{"t":"hand-over"}"#).is_empty());
        // Now it's the next one's.
        asked(&b.handle(4, r#"{"t":"cannot"}"#), 3);
    }

    #[test]
    fn the_owner_gets_it_back_also_when_it_cant_be_kept_here() {
        let mut b = owner_is_back();
        b.set_kept(S, false);
        asked(&b.handle(4, r#"{"t":"hand-over"}"#), 4);
        one(
            &b.handle(4, r#"{"t":"standing-in","to":"home"}"#),
            3,
            "moved",
        );
        // Someone else can't, as nothing here would say so later.
        let mut b = owner_is_back();
        b.set_kept(S, false);
        b.disconnect(4);
        one(&b.handle(1, r#"{"t":"hand-over"}"#), 3, "end");
    }

    #[test]
    fn whoever_had_it_is_a_guest_like_anyone_afterwards() {
        let mut b = owner_is_back();
        let kept = copy(&b);
        let give = asked(&b.handle(4, r#"{"t":"hand-over"}"#), 4);
        // They can't make up the owner's keys.
        assert!(give.token.is_empty() && give.host_key.is_empty());
        b.handle(4, r#"{"t":"standing-in","to":"home"}"#);
        b.has_left(S);
        // The owner's Writan stopped before anyone came to it there, and asks here again where it is.
        let owner = b.moved.get(S).unwrap().seats.iter();
        assert!(owner.filter(|(_, there)| there.is_empty()).count() == 2);
        let mut c = stand_in(give.at_home(), kept, "owner2");
        let (token, host_key) = c.local(S).unwrap();
        c.let_in(S, &hashed("mia"), "mia");
        c.connect_guest(9, S, Some(hashed("mia")));
        let mut hello = hello("mia", &token);
        hello["hostKey"] = host_key.into();
        assert_eq!(
            one(&c.handle(9, &hello.to_string()), 9, "welcome")["host"],
            false
        );
    }

    #[test]
    fn who_cant_have_it_is_passed_over_and_then_it_pauses() {
        let mut r = shared(&["mia", "tom", "lee"]);
        // Mia is in a browser, and an agent never has it.
        r.sessions.get_mut(S).unwrap().members[1].can_host = false;
        let out = r.handle(1, r#"{"t":"hand-over"}"#);
        asked(&out, 3);
        // Someone who wasn't asked doesn't get it.
        one(
            &r.handle(4, r#"{"t":"standing-in","to":"x"}"#),
            4,
            "not-needed",
        );
        let out = r.handle(3, r#"{"t":"cannot"}"#);
        asked(&out, 4);
        // Too late.
        one(
            &r.handle(3, r#"{"t":"standing-in","to":"x"}"#),
            3,
            "not-needed",
        );
        let out = r.disconnect(4);
        assert!(r.is_paused(S) && r.moved_to(S, &hashed("tom")).is_none());
        one(&out, 1, "paused");
        one(&out, 2, "paused");
    }

    #[test]
    fn someone_removed_doesnt_get_in_at_the_stand_ins() {
        let mut r = shared(&["mia", "tom"]);
        r.remove(S, &hashed("tom"));
        let kept = copy(&r);
        let give = asked(&r.handle(1, r#"{"t":"hand-over"}"#), 2);
        r.handle(2, r#"{"t":"standing-in","to":"x"}"#);
        r.has_left(S);
        assert!(r.moved_to(S, &hashed("tom")).is_none());
        let b = stand_in(give, kept, "mia");
        // Their name stays with what they did.
        let tom = b.sessions[S].claimed_clients["tom"].seat.clone().unwrap();
        assert!(b.seat(S, &tom).unwrap().removed);
    }

    #[test]
    fn a_copy_that_lacks_a_change_cant_have_it() {
        let mut r = shared(&["mia"]);
        let before = copy(&r);
        op(&mut r, 1, "owner:1");
        let give = asked(&r.handle(1, r#"{"t":"hand-over"}"#), 2);
        assert!(!give.fits(&before));
        assert!(give.fits(&copy(&r)));
    }
}
