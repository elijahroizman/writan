//! Handing a session to someone in it, so that sharing goes on when its holder closes the document, and back to its
//! owner when they open it again. Whose it is in the end is in `turns.rs`; here is how a relay offers its turn and
//! passes it on. See `docs/internals/handing-over.md`.
//!
//! 1. The holder's page sends `hand-over`. The relay picks who's next and sends them an [`Offer`]. From then on
//!    nobody's change counts until it's known who has the session, the holder's own included.
//! 2. Their Writan writes the session down with that, and answers `ready` with its address, or `cannot`. An offer
//!    is over when they can't, are gone or take too long. Then someone else is asked, or it stays here.
//! 3. The holder's file says that the turn was passed. Once that's on disk, everyone hears `moved`: where to, a seat of
//!    their own for there, and the pass. Then they're closed.
//!
//! **Seats stay between a person and the host they got them from.** Whoever has the session next would learn them as
//! people come in, and could come to the owner as anyone. So each gets another for there, and whoever's next only
//! the hashes. The owner knows everyone by the seat they gave out, always: it's what people have in their list, and
//! someone can be away while the session goes to others and back.

use serde::{Deserialize, Serialize};

use super::*;
use crate::collab::errands::{went, Errand};
use crate::collab::random_text;
use crate::collab::store::{ways, Way};
use iroh::EndpointId;

use crate::collab::turns::{handed, Id, Keys, Known, Place, Signed, Step};

/// What someone needs of a session, besides their own copy of it, to have its next turn.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Offer {
    pub session: String,
    pub turn: u64,
    /// The hash of the pass, which they hear once it's theirs.
    pub lock: String,
    /// The last change, and its name: whoever hasn't got it can't go on from it.
    pub seq: u64,
    pub h: String,
    /// For the session there. Whoever it's offered to makes them up ([`Offer::at_home`]): with the key they'd stay its
    /// host for whoever offered it.
    #[serde(default)]
    pub token: String,
    #[serde(default)]
    pub host_key: String,
    /// The address it's offered from, and who passed it on to there since its owner did. That address signs this turn
    /// too, unless it's the owner's.
    #[serde(default)]
    pub from: Option<String>,
    #[serde(default)]
    pub signed: Vec<Signed>,
    /// Whoever it's offered to: what they're called, and their own address, which they add themselves.
    #[serde(default)]
    pub name: String,
    #[serde(default)]
    pub me: String,
    /// Who it's offered to: the hash of the seat the owner gave them. None for the owner.
    #[serde(default)]
    pub to: Option<String>,
    /// Who may come in, who was removed, who the client ids in the changes are, and whose document it
    /// is.
    pub notes: Vec<Note>,
}

impl Offer {
    /// Whether a copy is of the session that's offered, to the last change.
    pub fn fits(&self, copy: &Contents) -> bool {
        let last = copy.ops().next_back();
        let h = match last {
            Some(op) => Some(op.h.clone()),
            None => History::new(copy.head.epoch.clone()).name(0),
        };
        last.map_or(0, |op| op.seq) == self.seq && h.as_ref() == Some(&self.h)
    }

    /// With this computer's own address, and keys of its own.
    pub fn at_home(self, me: String) -> Offer {
        Offer {
            token: key(),
            host_key: key(),
            me,
            ..self
        }
    }

    /// Where the session is once a pass came with `signed`, or `None` when it isn't here with those. The lock is
    /// checked elsewhere ([`crate::collab::turns::Turns::opens`]). Anyone can bring it, so nothing else they say counts: with a
    /// wrong address or without the proof, the owner could never get it back.
    /// `owners` are the addresses of the document's owner.
    pub fn held(
        &self,
        pass: &str,
        signed: &[Signed],
        owners: Vec<EndpointId>,
        id: Id,
    ) -> Option<Place> {
        let place = Place {
            turn: self.turn,
            to: self.me.clone(),
            name: self.name.clone(),
            pass: pass.to_owned(),
            seat: String::new(),
            signed: self
                .from
                .as_ref()
                .map_or_else(Vec::new, |_| signed.to_vec()),
        };
        let Some(from) = &self.from else {
            return Some(place);
        };
        // Whoever offered it said who had it before.
        let before = signed.split_last().map(|(_, before)| before);
        let known = Known {
            owners,
            at: vec![(self.turn.checked_sub(1)?, id(from)?)],
            chain: Vec::new(),
        };
        let place = known.check(&self.session, &place, id)?;
        (before == Some(&self.signed)).then_some(place)
    }

    /// How people elsewhere have a way in.
    pub fn ways(&self) -> Ways {
        ways(&self.notes)
    }

    pub fn step(&self) -> Step {
        Step::Offered {
            turn: self.turn,
            lock: self.lock.clone(),
        }
    }

    /// Whether it's offered to the document's owner.
    pub fn is_owners(&self) -> bool {
        !self.notes.iter().any(|n| matches!(n, Note::Owner { .. }))
    }
}

/// A turn that this computer passed on.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Passed {
    /// Where to, with the seat there of whoever had it here.
    #[serde(flatten)]
    pub place: Place,
    /// The others' seats there, by the hash of the one they have here. Empty at the owner's, where it's the one they got
    /// first.
    #[serde(default)]
    pub seats: Vec<(String, String)>,
    /// Where those are for, when that's another place: whoever went on without this computer (`Place::hop`).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hop: Option<Place>,
}

impl Passed {
    /// Whether this computer knows the seats of those who come here for it.
    pub fn knows_seats(&self) -> bool {
        self.seats.iter().any(|(_, theirs)| !theirs.is_empty())
    }

    /// The place, for whoever has the seat here that this is the hash of.
    pub fn for_seat(&self, seat: &str) -> Option<Place> {
        let (_, theirs) = self.seats.iter().find(|(s, _)| s == seat)?;
        // With the proof, as they may be the first to bring the pass there.
        Some(Place {
            seat: theirs.clone(),
            ..self.hop.as_ref().unwrap_or(&self.place).clone()
        })
    }
}

/// An offer that isn't answered yet.
pub(super) struct Handing {
    /// Who has been asked, the last of them now.
    asked: Vec<String>,
    /// The host closes the document. If not, the owner asked, and it stays here when they can't have it.
    leaves: bool,
    conn: ConnId,
    lock: String,
    /// Where it goes, but for the address.
    place: Place,

    seats: Vec<(String, String)>,
    /// Its time has begun to run ([`Relay::asks_since`]).
    timed: bool,
}

impl Handing {
    pub(super) fn is_asking(&self, conn: ConnId) -> bool {
        self.conn == conn
    }
}

/// What whoever was asked answers. Without an address they can't have it.
#[derive(Deserialize)]
struct Ready {
    lock: String,
    #[serde(default)]
    to: String,
}

fn key() -> String {
    // Without random numbers nobody could have joined.
    random_text(16).unwrap_or_default()
}

/// The seat for the owner that whoever has their session tells them, wherever they are (`errands.rs`). It's the same each
/// time, and nobody else can work it out.
pub fn owners_seat(host_key: &str) -> String {
    hashed(&format!("owner {host_key}"))
}

impl Place {
    /// The same, as the document's owner has to know it.
    pub fn for_owner(&self, host_key: &str) -> Place {
        Place {
            pass: String::new(),
            seat: owners_seat(host_key),
            ..self.clone()
        }
    }
}

fn void(conn: ConnId, lock: &str) -> Outgoing {
    let text = serde_json::json!({ "t": "void", "lock": lock });
    Outgoing::Send(conn, json(&text))
}

impl Session {
    /// The hash of the seat someone got from the document's owner, by that of one they have here.
    pub(super) fn first_of<'a>(&'a self, seat: &'a str) -> &'a str {
        let first = self.seats.get(seat).and_then(|s| s.first.as_deref());
        first.unwrap_or(seat)
    }

    pub(super) fn is_owners(&self, seat: &str) -> bool {
        let owner = self.owner.as_deref();
        owner.is_some_and(|owner| self.first_of(owner) == self.first_of(seat))
    }

    pub(super) fn is_owner(&self, m: &Member) -> bool {
        let claim = self.claimed_clients.get(&m.client);
        claim
            .and_then(|c| c.seat.as_deref())
            .is_some_and(|seat| self.is_owners(seat))
    }

    /// This computer had the session before, and whoever was away since then only knows the seat they got here at the
    /// time. It's still theirs.
    pub(super) fn know_again(&mut self, before: HashMap<String, Seat>) {
        for (seat, who) in before {
            // (The owner's first one was the first they had anywhere.)
            let first = who.first.as_ref().unwrap_or(&seat);
            let same = |s: &&Seat| s.first.as_ref() == Some(first);
            let now = self.seats.values().find(same).cloned();
            if let Some(now) = now {
                self.seats.entry(seat).or_insert(now);
            }
        }
    }

    /// The owner can come with [`owners_seat`] too.
    pub(super) fn know_owner(&mut self) {
        let Some(owner) = self.owner.clone() else {
            return;
        };
        let first = Some(self.first_of(&owner).to_owned());
        let name = self.seats.get(&owner).map(|s| s.name.clone());
        let who = Seat {
            name: name.unwrap_or_default(),
            removed: false,
            first,
        };
        self.seats.insert(hashed(&owners_seat(&self.host_key)), who);
    }

    /// Who would have the session next: whoever is here and joined first, but the owner before anyone.
    fn next(&self, asked: &[String]) -> Option<&Member> {
        let fits =
            |m: &&Member| !m.host && m.agent.is_none() && m.can_host && !asked.contains(&m.client);
        let joined = |m: &&Member| {
            let claim = self.claimed_clients.get(&m.client);
            claim.map_or(u64::MAX, |c| c.nth)
        };
        let here = || self.members.iter().filter(fits);
        let owner = here().find(|m| self.is_owner(m));
        owner.or_else(|| here().min_by_key(joined))
    }

    /// What `next` needs to have the next turn.
    fn offer_to(&self, id: &str, next: &Member) -> (Offer, Handing) {
        let next_seat = self
            .claimed_clients
            .get(&next.client)
            .and_then(|c| c.seat.as_deref());
        let back = self.is_owner(next);
        let mut seats = Vec::new();
        let mut notes = Vec::new();
        let mut there: HashMap<&str, String> = HashMap::new();
        // Whoever hands it over comes back as someone who was let in, and as its owner when it's theirs.
        let own = if back { String::new() } else { key() };
        let mut own_there = hashed(&own);
        let owners = if back { String::new() } else { key() };
        // Someone can have more than one here (`know_again`), and has one there.
        let mut theirs_there: HashMap<&str, String> = HashMap::new();
        let mut all: Vec<_> = self.seats.iter().collect();
        all.sort_by_key(|(seat, _)| *seat);
        for (seat, who) in all {
            let first = self.first_of(seat);
            if self.is_owners(seat) {
                // (They have two here, and one there. At home none: they may only come here once more, not knowing yet that
                // they have it.)
                seats.push((seat.clone(), owners.clone()));
                there.insert(seat, hashed(&owners));
                continue;
            }
            let host = self.host_first.as_deref() == Some(first);
            let known = theirs_there.get(first).cloned();
            let is_new = known.is_none();
            let theirs = known.unwrap_or_else(|| match () {
                () if back => String::new(),
                () if host => own.clone(),
                () => key(),
            });
            theirs_there.insert(first, theirs.clone());
            let hash = if back {
                first.to_owned()
            } else {
                hashed(&theirs)
            };
            there.insert(seat, hash.clone());
            if host {
                own_there.clone_from(&hash);
            } else if !who.removed {
                seats.push((seat.clone(), theirs));
            }
            if !is_new {
                continue;
            }
            notes.push(Note::Guest {
                seat: hash,
                name: who.name.clone(),
                removed: who.removed,
                first: (!back).then(|| first.to_owned()),
            });
        }
        if !back {
            // The owner, who has it here themselves or comes for it one day.
            let (seat, first, name) = match self.owner.as_deref() {
                Some(owner) => {
                    let name = self.seats.get(owner).map(|s| s.name.as_str());
                    (hashed(&owners), Some(self.first_of(owner)), name)
                }
                None => {
                    let host = self.host_client.as_deref().unwrap_or_default();
                    (hashed(&own), None, self.name_of(host))
                }
            };
            notes.push(Note::Guest {
                seat: seat.clone(),
                name: name.unwrap_or_default().to_owned(),
                removed: false,
                first: first.map(str::to_owned),
            });
            notes.push(Note::Owner { seat });
        }
        let to = next_seat.filter(|_| !back);
        let to = to.map(|seat| self.first_of(seat).to_owned());
        let mut claims: Vec<_> = self.claimed_clients.iter().collect();
        // The last of the host's is the one who has it.
        claims.sort_by_key(|(client, c)| (back && **client == next.client, c.nth));
        for (client, c) in claims {
            let next = *client == next.client;
            // The owner's earlier copies, from each time they opened it.
            let earlier = back && c.seat.as_deref().is_some_and(|seat| self.is_owners(seat));
            let seat = match &c.seat {
                _ if next || earlier => String::new(),
                Some(seat) => there.get(seat.as_str()).cloned().unwrap_or_default(),
                None => own_there.clone(),
            };
            notes.push(Note::Claim {
                client: client.clone(),
                key: c.key.clone().unwrap_or_default(),
                seat,
                name: self.name_of(client).unwrap_or_default().to_owned(),
                agent: self.agent_of(client).map(str::to_owned),
                host: next || earlier,
            });
        }
        if self.ways.internet {
            notes.push(Note::Way { internet: true });
        }
        if self.ways.nearby {
            notes.push(Note::Way { internet: false });
        }
        // The owner knows where they pass it themselves, so the proof starts anew with each time they do.
        let signed = match self.owner {
            Some(_) => self.at.signed.clone(),
            None => Vec::new(),
        };
        let pass = key();
        let turn = self.at.turn + 1;
        let offer = Offer {
            session: id.to_owned(),
            turn,
            lock: hashed(&pass),
            seq: self.seq,
            h: self.history.name(self.seq).expect("the last change's"),
            token: String::new(),
            host_key: String::new(),
            from: self.here().map(str::to_owned),
            signed: signed.clone(),
            name: next.name.clone(),
            me: String::new(),
            to,
            notes,
        };
        let handing = Handing {
            asked: Vec::new(),
            leaves: true,
            conn: next.conn,
            lock: offer.lock.clone(),
            place: Place {
                turn,
                to: String::new(),
                name: next.name.clone(),
                pass,
                seat: own,
                signed,
            },

            seats,
            timed: false,
        };
        (offer, handing)
    }

    pub(super) fn name_of(&self, client: &str) -> Option<&str> {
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

    pub(super) fn agent_of(&self, client: &str) -> Option<&str> {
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
    /// What signs where a session goes from here.
    pub fn sign_with(&mut self, keys: Keys) {
        self.keys = Some(keys);
    }

    /// Asks whoever is next to have a session, or pauses it when nobody can. `conn` has to be the host's, or
    /// the owner's where someone has it for them, who then gets it back.
    pub(super) fn hand_over(&mut self, conn: ConnId) -> Vec<Outgoing> {
        let (id, host) = self.place(conn);
        let Some(session) = self.sessions.get_mut(&id) else {
            return Vec::new();
        };
        let owner = session.members.iter().find(|m| m.conn == conn);
        if !host && !owner.is_some_and(|m| session.is_owner(m)) {
            return vec![error(conn, "not-host", "Only the host hands it over.")];
        }
        if let Some(handing) = &mut session.handing {
            // Someone's at it. If they can't, whoever closes the document asks the next one.
            handing.leaves |= host;
            return Vec::new();
        }
        self.ask_next(&id, Vec::new(), host)
    }

    /// The owner or, when the host `leaves`, whoever is next that hasn't been `asked`.
    fn ask_next(&mut self, id: &str, mut asked: Vec<String>, leaves: bool) -> Vec<Outgoing> {
        let Some(session) = self.sessions.get_mut(id) else {
            return Vec::new();
        };
        // The owner can always have it. For anyone else there has to be a file here that says who does.
        let next = session.next(&asked);
        let next = next.filter(|m| session.is_owner(m) || leaves && session.kept);
        let next = next.filter(|_| handed(session.at.turn).is_some());
        let Some(next) = next else {
            return if leaves {
                self.pause(id)
            } else {
                self.release(id)
            };
        };
        let (offer, mut handing) = session.offer_to(id, next);
        asked.push(next.client.clone());
        (handing.asked, handing.leaves) = (asked, leaves);
        let mut text = serde_json::to_value(&offer).expect("relay messages always serialize");
        text["t"] = "offer".into();
        let out = Outgoing::Send(handing.conn, json(&text));
        // Nobody's change may count here from now on, as it may have gone by the time it's in.
        session.held.get_or_insert_default();
        session.handing = Some(handing);
        vec![out]
    }

    /// The offer that's out is over, and whoever has it is told if they're `here`. Someone else is asked, or it stays.
    /// `again`: they can be asked once more.
    fn over(&mut self, id: &str, here: bool, again: bool) -> Vec<Outgoing> {
        let session = self.sessions.get_mut(id);
        let Some(mut handing) = session.and_then(|s| s.handing.take()) else {
            return Vec::new();
        };
        if again {
            handing.asked.pop();
        }
        let mut out = Vec::new();
        if here {
            out.push(void(handing.conn, &handing.lock));
        }
        // When the owner can't have it back it stays here, and they ask again themselves.
        out.extend(if handing.leaves {
            self.ask_next(id, handing.asked, true)
        } else {
            self.release(id)
        });
        out
    }

    /// Whoever was asked is ready to have the session, or can't.
    pub(super) fn answered(&mut self, conn: ConnId, text: &str) -> Vec<Outgoing> {
        let (id, _) = self.place(conn);
        let Ok(ready) = serde_json::from_str::<Ready>(text) else {
            return vec![error(conn, "bad-message", "Bad answer to an offer.")];
        };
        let (session, keys) = (self.sessions.get_mut(&id), self.keys.clone());
        let Some(session) = session else {
            return Vec::new();
        };
        let asked = |h: &mut Handing| h.conn == conn && h.lock == ready.lock;
        if ready.to.is_empty() || !session.handing.as_mut().is_some_and(asked) {
            return match session.handing.as_mut().is_some_and(asked) {
                true => self.over(&id, false, false),
                // Too late: that offer is over.
                false => vec![void(conn, &ready.lock)],
            };
        }
        let mut handing = session.handing.take().expect("checked above");
        handing.place.to = ready.to;
        // Whoever passes it on says so, for the owner to believe it. And the owner does for everyone else, but they may not
        // know their own address yet.
        let (at, is_owner) = (session.here().unwrap_or_default(), session.owner.is_none());
        match keys.and_then(|k| k.passes(at, &id, handing.place.turn, &handing.place.to, is_owner))
        {
            Some(signed) => handing.place.signed.push(signed),
            None if session.owner.is_none() => {}
            None => {
                session.handing = Some(handing);
                return self.over(&id, true, false);
            }
        }
        let passed = Passed {
            place: handing.place,
            seats: handing.seats,
            hop: None,
        };
        self.leave_for(&id, passed)
    }

    /// Everyone hears where the session is now, once the file here says so too.
    pub(super) fn leave_for(&mut self, id: &str, passed: Passed) -> Vec<Outgoing> {
        let Some(session) = self.sessions.get_mut(id) else {
            return Vec::new();
        };
        let said = |place: &Place| {
            let mut text = serde_json::to_value(place).expect("relay messages always serialize");
            text["t"] = "moved".into();
            json(&text)
        };
        let mut out = vec![Outgoing::Note(Note::Passed(Box::new(passed.clone())))];
        for m in &session.members {
            // An agent leaves with the copy it joined through, and comes with it. Whoever is next has to have the proof.
            let claim = session.claimed_clients.get(&m.client);
            let seat = claim.and_then(|c| c.seat.as_deref()).unwrap_or_default();
            let theirs = match () {
                () if m.host || m.at.as_ref().is_some_and(|v| v.to == passed.place.to) => {
                    Some(passed.place.clone())
                }
                () => passed.for_seat(seat),
            };
            out.extend(theirs.map(|place| Outgoing::Send(m.conn, said(&place))));
        }
        let conns = self.conns.iter().filter(|(_, c)| c.session == id);
        out.extend(conns.map(|(c, _)| Outgoing::Close(*c)));
        let session = self.sessions.get_mut(id).expect("found above");
        session.leaving = Some(passed);
        out
    }

    /// Whoever was asked is gone.
    pub(super) fn left_while_asked(&mut self, id: &str, conn: ConnId) -> Vec<Outgoing> {
        let asked = self.sessions.get(id).and_then(|s| s.handing.as_ref());
        match asked.is_some_and(|h| h.conn == conn) {
            true => self.over(id, false, false),
            false => Vec::new(),
        }
    }

    /// Whoever was asked is back on another connection, and what they answered on the one before didn't come.
    pub(super) fn asked_anew(&mut self, id: &str) -> Vec<Outgoing> {
        self.over(id, false, true)
    }

    /// The offer that's out in a session, by its lock, the first time this is asked: its time runs from now on.
    pub fn asks_since(&mut self, session: &str) -> Option<String> {
        let handing = self.sessions.get_mut(session)?.handing.as_mut()?;
        (!std::mem::replace(&mut handing.timed, true)).then(|| handing.lock.clone())
    }

    #[cfg(test)]
    pub fn asks(&self, session: &str) -> Option<String> {
        let handing = self.sessions.get(session)?.handing.as_ref()?;
        Some(handing.lock.clone())
    }

    #[cfg(test)]
    pub fn holds_back(&self, session: &str) -> bool {
        self.sessions[session].held.is_some()
    }

    /// An offer wasn't answered in time.
    pub fn took_too_long(&mut self, session: &str, lock: &str) -> Vec<Outgoing> {
        let handing = self.sessions.get(session).and_then(|s| s.handing.as_ref());
        match handing.is_some_and(|h| h.lock == lock) {
            true => self.over(session, true, false),
            false => Vec::new(),
        }
    }

    /// The file here can't say where the session went, and nobody has heard. It ends then: once this Writan
    /// quits, nothing would know that there are changes elsewhere.
    pub fn cannot_leave(&mut self, id: &str) -> Vec<Outgoing> {
        if let Some(session) = self.sessions.get_mut(id) {
            session.leaving = None;
        }
        self.end_session(id)
    }

    /// A session goes on for whoever came to it (`RelayBridge::wake`), or someone here asked for it after all.
    pub fn is_alone(&mut self, id: &str, alone: bool) {
        if let Some(session) = self.sessions.get_mut(id) {
            session.alone = alone;
        }
    }

    /// Nobody here opened one that went on like that: it's handed on, as when its tab closes. Someone who did may not be in
    /// it yet.
    pub fn nobody_opened(&mut self, id: &str) -> Vec<Outgoing> {
        let session = self.sessions.get_mut(id);
        let Some(session) = session.filter(|s| s.alone) else {
            return Vec::new();
        };
        if let Some(handing) = &mut session.handing {
            handing.leaves = true;
            return Vec::new();
        }
        self.ask_next(id, Vec::new(), true)
    }

    /// A session's token and host key.
    pub fn local(&self, session: &str) -> Option<(String, String)> {
        let s = self.sessions.get(session)?;
        Some((s.token.clone(), s.host_key.clone()))
    }

    /// Where a session that's here is, in its turn.
    pub fn at(&self, session: &str) -> Option<&Place> {
        self.sessions.get(session).map(|s| &s.at)
    }

    /// Whether this person only has a session for its owner.
    pub fn is_others(&self, session: &str) -> bool {
        let session = self.sessions.get(session);
        session.is_some_and(|s| s.guest.is_some())
    }

    /// The sessions here that are someone else's, each with the way to them and where it is, as they need to know it.
    pub fn others(&self) -> Vec<(String, Way, Place)> {
        let others = self.sessions.iter().filter_map(|(id, s)| {
            let home = s.guest.as_ref()?.home.clone()?;
            (s.leaving.is_none()).then(|| (id.clone(), home, s.at.for_owner(&s.host_key)))
        });
        others.collect()
    }

    /// What others have to hear of the sessions that are here (`errands::went`).
    pub fn went(&self) -> Vec<Errand> {
        let here = self.sessions.iter().filter(|(_, s)| s.leaving.is_none());
        let id = |invite: &str| self.keys.as_ref()?.id(invite);
        let mut all = Vec::new();
        for (session, s) in here {
            let home = s.guest.as_ref().and_then(|g| g.home.as_ref());
            let owner = home.and_then(|home| id(&home.invite));
            all.extend(
                went(session, &s.at.signed, &s.at)
                    .into_iter()
                    .filter(|e| owner.is_none() || id(&e.to) != owner),
            );
        }
        all
    }

    /// Whether a session is over to someone else, and only waits for its file to say so.
    pub fn is_leaving(&self, session: &str) -> bool {
        self.sessions
            .get(session)
            .is_some_and(|s| s.leaving.is_some())
    }

    /// It does, and everyone has been told.
    ///
    /// Whoever connected meanwhile is closed, and hears it when they come again.
    pub fn has_left(&mut self, session: &str) -> Vec<Outgoing> {
        let leaving = self.sessions.get_mut(session).map(|s| s.leaving.take());
        let Some(passed) = leaving.flatten() else {
            return Vec::new();
        };
        self.paused.insert(session.to_owned());
        self.passed.insert(session.to_owned(), passed);
        self.close_quietly(session)
    }

    /// Where a session went from here, for someone who comes with the seat this is the hash of.
    pub fn moved_to(&self, session: &str, seat: &str) -> Option<Place> {
        self.passed.get(session)?.for_seat(seat)
    }

    /// The sessions in the files of an earlier run that were passed on.
    pub fn were_passed(&mut self, sessions: impl IntoIterator<Item = (String, Passed)>) {
        self.passed.extend(sessions);
    }

    /// One of those is this computer's again. Whoever comes for it waits until it's open.
    pub fn is_back(&mut self, session: &str) {
        self.paused.insert(session.to_owned());
        self.passed.remove(session);
    }
}

#[cfg(test)]
mod tests {
    use super::store::Record;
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

    fn relay() -> Relay {
        let mut r = Relay::new(Policy::Registered);
        // Who signs what is tried in `turns.rs`: here everyone has one address.
        let key = iroh::SecretKey::from_bytes(&[7; 32]);
        r.sign_with(Keys::new([key], |_| {
            Some(iroh::SecretKey::from_bytes(&[7; 32]).public())
        }));
        r
    }

    /// A session with a host and these guests, each connected as the number after the one before, and with
    /// their name as their seat.
    fn shared(guests: &[&str]) -> Relay {
        let mut r = relay();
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

    fn asked(out: &[Outgoing], conn: ConnId) -> Offer {
        serde_json::from_value(one(out, conn, "offer")).unwrap()
    }

    /// Whoever was asked can have it, at `to`.
    fn ready(r: &mut Relay, conn: ConnId, offer: &Offer, to: &str) -> Vec<Outgoing> {
        let ready = json!({ "t": "ready", "lock": offer.lock, "to": to });
        r.handle(conn, &ready.to_string())
    }

    fn cannot(r: &mut Relay, conn: ConnId, offer: &Offer) -> Vec<Outgoing> {
        let cannot = json!({ "t": "cannot", "lock": offer.lock });
        r.handle(conn, &cannot.to_string())
    }

    /// Where a session is now, as someone at `conn` was told.
    fn place(out: &[Outgoing], conn: ConnId) -> Place {
        serde_json::from_value(one(out, conn, "moved")).unwrap()
    }

    /// Whoever was asked opens the session once they know it's theirs, as their Writan and page do.
    fn held(offer: Offer, at: &Place, copy: Contents, client: &str) -> Relay {
        let (token, host_key) = (offer.token.clone(), offer.host_key.clone());
        assert!(offer.fits(&copy) && hashed(&at.pass) == offer.lock);
        let mut session = Contents {
            head: Head {
                session: S.into(),
                ..copy.head.clone()
            },
            ..copy
        };
        session
            .records
            .push(Record::Note(Note::Offer(Box::new(offer))));
        let held = Step::Held(at.clone());
        session.records.push(Record::Note(Note::Turn(held)));
        let mut r = relay();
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
        let offer = asked(&out, 2).at_home("me".into());
        let out = ready(&mut a, 2, &offer, "at mia's");
        let [owner, mia, tom] = [1, 2, 3].map(|c| place(&out, c));
        assert_eq!((tom.turn, &*tom.to, &*tom.name), (1, "at mia's", "mia"));
        assert!([1, 2, 3].iter().all(|c| out.contains(&Outgoing::Close(*c))));
        // It's in the file before anyone hears the pass.
        assert!(matches!(&out[0], Outgoing::Note(Note::Passed(p)) if p.place.pass == tom.pass));
        // Until it's on disk nothing else happens there.
        assert!(a.is_leaving(S) && op(&mut a, 3, "tom:9").is_empty());
        // Someone who comes just then doesn't wait for ever.
        a.connect_guest(9, S, Some(hashed("tom")));
        assert!(a.has_left(S).contains(&Outgoing::Close(9)));
        assert!(!a.has_session(S) && a.is_paused(S));
        assert_eq!(a.moved_to(S, &hashed("tom")), Some(tom.clone()));
        assert_eq!(a.moved_to(S, &hashed("someone")), None);
        assert_ne!(tom.seat, mia.seat);

        // Tom's old seat is worth nothing there, and his new one is.
        let token = offer.token.clone();
        let mut b = held(offer, &mia, kept, "mia");
        assert!(b.seat(S, &hashed("tom")).is_none());
        b.connect_guest(3, S, Some(hashed(&tom.seat)));
        let mut back = hello("tom", &token);
        (back["since"], back["h"]) = (json!(2), json!(b.changes(S, 1).next().unwrap().0));
        let welcome = one(&b.handle(3, &back.to_string()), 3, "welcome");
        assert_eq!(welcome["ops"], json!([]));
        assert_eq!(
            (&welcome["turn"], &welcome["peers"][0]["name"]),
            (&json!(1), &json!("mia"))
        );
        // A change he sent before he left isn't taken twice.
        assert_eq!(one(&op(&mut b, 3, "tom:1"), 3, "op")["seq"], 1);
        op(&mut b, 3, "tom:2");
        // Only its host and its owner hand it on.
        let out = b.handle(3, r#"{"t":"hand-over"}"#);
        assert_eq!(one(&out, 3, "error")["code"], "not-host");

        // The owner opens it again: they catch up, and get it back.
        enter(&mut b, 4, "owner2", &owner.seat, &token);
        let kept = copy(&b);
        let offer = asked(&b.handle(4, r#"{"t":"hand-over"}"#), 4).at_home("me".into());
        assert!(offer.is_owners());
        let out = ready(&mut b, 4, &offer, "home");
        let (home, back) = (place(&out, 4), place(&out, 3));
        assert_eq!((back.turn, &*back.to), (2, "home"));
        // The proof of where it was is for the owner, who may only hear of it later. Everyone else believes theirs.
        assert_eq!(home.signed.len(), 2);
        let token = offer.token.clone();
        let mut c = held(offer, &home, kept, "owner2");
        assert_eq!(c.changes(S, 0).count(), 3);
        // With the seat she gave him.
        assert_eq!(back.seat, "");
        enter(&mut c, 3, "tom", "tom", &token);
        // From here it's an ordinary session of the owner's again, and nobody else came or went.
        let session = &c.sessions[S];
        assert!(session.owner.is_none());
        assert_eq!(session.host_client.as_deref(), Some("owner2"));
        let gone = session.gone.iter().filter(|g| !g.host);
        assert_eq!(gone.map(|g| &g.name).collect::<Vec<_>>(), ["mia"]);
    }

    /// The session goes on at `client`'s, connected as `conn`, who has a seat `r` knows. Its token there.
    fn goes_on(r: &mut Relay, host: ConnId, conn: ConnId, client: &str) -> (String, Relay) {
        let kept = copy(r);
        let offer = asked(&r.handle(host, r#"{"t":"hand-over"}"#), conn).at_home("me".into());
        let at = place(&ready(r, conn, &offer, client), conn);
        r.has_left(S);
        (offer.token.clone(), held(offer, &at, kept, client))
    }

    /// The seat whoever passed it on has where it is now.
    fn own_seat(r: &Relay) -> String {
        r.passed[S].place.seat.clone()
    }

    #[test]
    fn someone_away_the_whole_time_comes_back_with_the_seat_they_got_first() {
        let mut a = shared(&["mia", "tom", "lee", "sam"]);
        // Tom and Sam are away while it goes from the owner to Mia, to Lee and back.
        a.disconnect(3);
        a.remove(S, &hashed("sam"));
        let file: Vec<_> = a.notes(S).into_iter().map(Record::Note).collect();
        let (token, mut b) = goes_on(&mut a, 1, 2, "mia");
        let tom = a.moved_to(S, &hashed("tom")).unwrap();
        assert_eq!(tom.to, "mia");
        let lee = a.moved_to(S, &hashed("lee")).unwrap().seat;
        enter(&mut b, 4, "lee", &lee, &token);
        let (token, mut c) = goes_on(&mut b, 1, 4, "lee");
        // Mia's knows him by the seat he had there, and where he has to go.
        let tom = b.moved_to(S, &hashed(&tom.seat)).unwrap();
        assert!(tom.to == "lee" && c.seat(S, &hashed(&tom.seat)).is_some());
        assert_eq!(c.seat(S, &hashed(&own_seat(&b))).unwrap().name, "mia");
        let owner = b.moved_to(S, &hashed(&own_seat(&a))).unwrap().seat;
        enter(&mut c, 5, "owner2", &owner, &token);

        let mut kept = copy(&c);
        let mut offer = asked(&c.handle(5, r#"{"t":"hand-over"}"#), 5).at_home("me".into());
        let home = place(&ready(&mut c, 5, &offer, "home"), 5);
        assert_eq!((home.turn, home.signed.len()), (3, 3));
        c.has_left(S);
        let tom = c.moved_to(S, &hashed(&tom.seat)).unwrap();
        assert_eq!((&*tom.to, &*tom.seat), ("home", ""));
        // Whoever had it can't let anyone in with it, or back in.
        for (seat, name) in [("eve", "eve"), ("sam", "sam")] {
            offer.notes.push(Note::Guest {
                seat: hashed(seat),
                name: name.into(),
                removed: false,
                first: None,
            });
        }
        kept.records.splice(0..0, file);
        let mut d = held(offer, &home, kept, "owner2");
        assert!(d.seat(S, &hashed("eve")).is_none());
        assert!(d.seat(S, &hashed("sam")).unwrap().removed);
        assert!(!d.seat(S, &hashed("tom")).unwrap().removed);
        // It goes out again, and he still finds it with that one seat.
        let token = d.local(S).unwrap().0;
        enter(&mut d, 2, "mia", "mia", &token);
        let (_, e) = goes_on(&mut d, 1, 2, "mia");
        let tom = d.moved_to(S, &hashed("tom")).unwrap();
        assert!(tom.to == "mia" && e.seat(S, &hashed(&tom.seat)).is_some());
        // The proof starts from the owner each time.
        assert_eq!((tom.turn, tom.signed.len()), (4, 1));
    }

    /// The owner is back at Mia's, connected as 4, with Tom there too as 3.
    fn owner_is_back() -> Relay {
        let mut a = shared(&["mia", "tom"]);
        let (token, mut b) = goes_on(&mut a, 1, 2, "mia");
        let tom = a.moved_to(S, &hashed("tom")).unwrap().seat;
        enter(&mut b, 3, "tom", &tom, &token);
        enter(&mut b, 4, "owner2", &own_seat(&a), &token);
        b
    }

    fn owner_asks(b: &mut Relay, conn: ConnId) -> Offer {
        asked(&b.handle(conn, r#"{"t":"hand-over"}"#), conn).at_home("me".into())
    }

    #[test]
    fn what_a_stand_in_types_while_the_owner_takes_it_back_waits() {
        let mut b = owner_is_back();
        let offer = owner_asks(&mut b, 4);
        // Or it would be here and not at the owner's, and everyone who has it couldn't follow.
        assert!(op(&mut b, 1, "mia:1").is_empty() && op(&mut b, 3, "tom:1").is_empty());
        // They can't have it after all: it goes on here, with that, and nobody else is asked.
        let out = cannot(&mut b, 4, &offer);
        let seqs = |conn| {
            let sent = to(&out, conn);
            sent.iter().map(|m| m["seq"].clone()).collect::<Vec<_>>()
        };
        assert_eq!(
            [1, 3, 4].map(seqs),
            [(); 3].map(|()| vec![json!(1), json!(2)])
        );
        // The same when they're gone, or it would go to Tom.
        owner_asks(&mut b, 4);
        op(&mut b, 1, "mia:2");
        let out = b.disconnect(4);
        assert_eq!(to(&out, 3).iter().filter(|m| m["t"] == "op").count(), 1);
        assert!(to(&out, 3).iter().all(|m| m["t"] != "offer") && b.has_session(S));
        assert_eq!(one(&op(&mut b, 3, "tom:2"), 1, "op")["seq"], 4);
    }

    #[test]
    fn whoever_reconnects_while_theyre_asked_is_asked_anew() {
        // The owner, who does it themselves. Until then nothing stays held.
        let mut b = owner_is_back();
        let offer = owner_asks(&mut b, 4);
        op(&mut b, 1, "mia:1");
        let (token, owner) = (b.local(S).unwrap().0, b.sessions[S].owner.clone());
        b.connect_guest(5, S, owner);
        let out = b.handle(5, &hello("owner2", &token).to_string());
        assert_eq!(one(&out, 3, "op")["seq"], 1);
        // What they said to the one before doesn't count any more.
        assert_eq!(
            one(&ready(&mut b, 5, &offer, "home"), 5, "void")["lock"],
            offer.lock
        );
        let offer = owner_asks(&mut b, 5);
        place(&ready(&mut b, 5, &offer, "home"), 3);
        // Someone the host asked as they close it.
        let mut a = shared(&["mia", "tom"]);
        asked(&a.handle(1, r#"{"t":"hand-over"}"#), 2);
        a.connect_guest(5, S, Some(hashed("mia")));
        let offer = asked(&a.handle(5, &hello("mia", "tok").to_string()), 5);
        place(&ready(&mut a, 5, &offer, "x"), 1);
    }

    #[test]
    fn an_offer_nobody_answers_is_over_after_a_while() {
        let mut a = shared(&["mia", "tom"]);
        let mia = asked(&a.handle(1, r#"{"t":"hand-over"}"#), 2);
        assert_eq!(a.asks_since(S).as_ref(), Some(&mia.lock));
        assert_eq!(a.asks_since(S), None, "its time runs once");
        assert!(a.took_too_long(S, "an earlier one").is_empty());
        let out = a.took_too_long(S, &mia.lock);
        assert_eq!(one(&out, 2, "void")["lock"], mia.lock);
        let tom = asked(&out, 3);
        assert_eq!(a.asks_since(S).as_ref(), Some(&tom.lock));
        assert_ne!(mia.lock, tom.lock);
        // Her answer comes after all.
        one(&ready(&mut a, 2, &mia, "x"), 2, "void");
        assert_eq!(place(&ready(&mut a, 3, &tom, "y"), 2).to, "y");
        // The owner's stays where it is, and nothing that was typed is held for longer.
        let mut b = owner_is_back();
        let offer = owner_asks(&mut b, 4);
        op(&mut b, 1, "mia:1");
        let out = b.took_too_long(S, &offer.lock);
        one(&out, 4, "void");
        assert_eq!(one(&out, 4, "op")["seq"], 1);
        // They ask again, and only their answer to that counts.
        let again = owner_asks(&mut b, 4);
        assert_eq!(
            one(&ready(&mut b, 4, &offer, "home"), 4, "void")["lock"],
            offer.lock
        );
        assert_eq!(place(&ready(&mut b, 4, &again, "home"), 3).turn, 2);
    }

    #[test]
    fn someone_who_was_in_a_later_turn_waits() {
        // As when an older copy of this computer's files was put back.
        let mut b = owner_is_back();
        let mut tom = hello("tom", &b.local(S).unwrap().0);
        let seat = b.seat_of(S, "tom").map(str::to_owned);
        for (turn, heard) in [(1, "welcome"), (2, "error")] {
            tom["turn"] = turn.into();
            b.connect_guest(7, S, seat.clone());
            let out = b.handle(7, &tom.to_string());
            assert!(
                one(&out, 7, heard)["code"]
                    == if turn == 2 {
                        json!("paused")
                    } else {
                        Value::Null
                    }
            );
        }
    }

    #[test]
    fn the_hosts_hold_and_someone_being_asked_each_hold_back_changes() {
        let mut b = owner_is_back();
        b.handle(1, r#"{"t":"hold","on":true}"#);
        let offer = owner_asks(&mut b, 4);
        op(&mut b, 3, "tom:1");
        // The stand-in doesn't close it after all, but the owner is still asked.
        assert!(b.handle(1, r#"{"t":"hold","on":false}"#).is_empty());
        assert!(op(&mut b, 1, "mia:1").is_empty());
        assert_eq!(to(&cannot(&mut b, 4, &offer), 1).len(), 2);
        // And the other way around.
        b.handle(1, r#"{"t":"hold","on":true}"#);
        let offer = owner_asks(&mut b, 4);
        op(&mut b, 3, "tom:2");
        assert!(cannot(&mut b, 4, &offer).is_empty());
        assert_eq!(to(&b.handle(1, r#"{"t":"hold","on":false}"#), 1).len(), 1);
    }

    #[test]
    fn a_stand_in_who_closes_it_while_the_owner_is_asked_waits_for_them() {
        let mut b = owner_is_back();
        let offer = owner_asks(&mut b, 4);
        assert!(b.handle(1, r#"{"t":"hand-over"}"#).is_empty());
        // Now it's the next one's.
        asked(&cannot(&mut b, 4, &offer), 3);
    }

    #[test]
    fn the_owner_gets_it_back_also_when_it_cant_be_kept_here() {
        let mut b = owner_is_back();
        b.set_kept(S, false);
        let offer = owner_asks(&mut b, 4);
        place(&ready(&mut b, 4, &offer, "home"), 3);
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
        let offer = asked(&b.handle(4, r#"{"t":"hand-over"}"#), 4);
        // They can't make up the owner's keys.
        assert!(offer.token.is_empty() && offer.host_key.is_empty());
        let offer = offer.at_home("me".into());
        let home = place(&ready(&mut b, 4, &offer, "home"), 4);
        b.has_left(S);
        let mut c = held(offer, &home, kept, "owner2");
        let (token, host_key) = c.local(S).unwrap();
        c.let_in(S, &hashed("mia"), "mia");
        c.connect_guest(9, S, Some(hashed("mia")));
        let mut hello = hello("mia", &token);
        hello["hostKey"] = host_key.into();
        let welcome = one(&c.handle(9, &hello.to_string()), 9, "welcome");
        assert_eq!(welcome["host"], false);
    }

    #[test]
    fn who_cant_have_it_is_passed_over_and_then_it_pauses() {
        let mut r = shared(&["mia", "tom", "lee"]);
        // Mia is in a browser, and an agent never has it.
        r.sessions.get_mut(S).unwrap().members[1].can_host = false;
        let tom = asked(&r.handle(1, r#"{"t":"hand-over"}"#), 3);
        // Someone who wasn't asked doesn't get it.
        one(&ready(&mut r, 4, &tom, "x"), 4, "void");
        asked(&cannot(&mut r, 3, &tom), 4);
        let out = r.disconnect(4);
        assert!(r.is_paused(S) && r.moved_to(S, &hashed("tom")).is_none());
        one(&out, 1, "paused");
        one(&out, 2, "paused");
    }

    #[test]
    fn someone_removed_doesnt_get_in_at_the_stand_ins() {
        let mut r = shared(&["mia", "tom"]);
        r.remove(S, &hashed("tom"));
        let (_, b) = goes_on(&mut r, 1, 2, "mia");
        assert!(r.moved_to(S, &hashed("tom")).is_none());
        // Their name stays with what they did.
        let tom = b.sessions[S].claimed_clients["tom"].seat.clone().unwrap();
        assert!(b.seat(S, &tom).unwrap().removed);
    }

    #[test]
    fn a_copy_that_lacks_a_change_cant_have_it() {
        let mut r = shared(&["mia"]);
        let before = copy(&r);
        op(&mut r, 1, "owner:1");
        let offer = asked(&r.handle(1, r#"{"t":"hand-over"}"#), 2);
        assert!(!offer.fits(&before));
        assert!(offer.fits(&copy(&r)));
    }

    #[test]
    fn a_file_made_anew_says_whose_it_is_too() {
        let b = owner_is_back();
        let mut session = copy(&b);
        session
            .records
            .extend(b.notes(S).into_iter().map(Record::Note));
        let turns = session.outline().turns();
        assert_eq!(turns.holds(), b.at(S));
        let mut again = relay();
        let local = b.local(S);
        again.resume(session);
        assert_eq!(again.local(S), local);
        let (was, is) = (&b.sessions[S], &again.sessions[S]);
        assert_eq!((&was.owner, &was.host_first), (&is.owner, &is.host_first));
        assert_eq!(was.seats, is.seats);
        assert_eq!(was.at, is.at);
    }
}
