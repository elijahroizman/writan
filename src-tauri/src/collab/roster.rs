//! What everyone in a session has beforehand, in case its holder is gone without a word: who counts, what whoever goes on
//! needs of it, and a seat of their own there. How others go on with that is in `lost.rs`. See
//! `docs/internals/going-on.md`.
//!
//! The holder tells it anew each time someone comes, goes, or can be reached. Whoever's connection was lost counts for a
//! while more ([`AWAY`]): with half the people cut off at once, the other half mustn't think that they're all there are.

use std::collections::HashSet;
use std::time::Duration;

use iroh::{EndpointId, Signature};
use serde::{Deserialize, Serialize};

use super::*;
use crate::collab::turns::{is_at, owners_turn, Keys, Known, Place, Roster, Signed, Step, Voter};

/// How long someone counts whose connection was lost.
pub const AWAY: Duration = Duration::from_secs(if cfg!(test) { 3600 } else { 60 });

/// It, as one person has it.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Next {
    pub turn: u64,
    /// The holder's invite. They're only in the list when they have it open.
    #[serde(default)]
    pub to: String,
    /// Their seat with whoever goes on.
    pub seat: String,
    /// The invites of those who could.
    pub who: Vec<String>,
    /// For someone who could themselves.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub roster: Option<Roster>,
    /// Who may come in, and so on, as in an [`Offer`]. The roster has their hash.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notes: Vec<Note>,
    /// Who passed it on to the holder, since the owner did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signed: Vec<Signed>,
}

/// How it starts when everyone hears it.
pub const NEXT: &str = r#"{"t":"next","#;

impl Next {
    /// From what the relay says.
    pub fn read(said: &str) -> Option<Next> {
        let next = said.starts_with(NEXT).then_some(said)?;
        serde_json::from_str(next).ok()
    }

    fn said(&self) -> String {
        let next = serde_json::to_string(self).expect("relay messages always serialize");
        format!("{NEXT}{}", &next[1..])
    }

    /// Whether the holder says all of it.
    pub fn is_signed(&self, session: &str) -> bool {
        let of = |r: &Roster| {
            r.turn == self.turn && r.notes == hash_of(&self.notes) && r.is_signed(session)
        };
        self.roster.as_ref().is_some_and(of)
    }

    /// This one, as whoever has it told someone else later. That has their seat in it, and they can have put anything for the
    /// proof, which nobody signed as a whole.
    pub fn newer(&self, theirs: &Next) -> Next {
        Next {
            seat: self.seat.clone(),
            signed: self.signed.clone(),
            ..theirs.clone()
        }
    }

    /// What someone is called, by the hash of the seat the owner gave them.
    pub fn name_of(&self, whose: &str) -> String {
        let named = self.notes.iter().find_map(|n| match n {
            Note::Guest {
                seat, name, first, ..
            } if first.as_ref().unwrap_or(seat) == whose => Some(name.clone()),
            _ => None,
        });
        named.unwrap_or_default()
    }

    /// Whether someone was removed, by the hash of the seat the owner gave them.
    pub fn is_removed(&self, first: &str) -> bool {
        self.notes.iter().any(|n| is_removed(n, first))
    }

    /// What `me`, whose copy is `client` and ends with change `seq`, named `h`, goes on with.
    pub fn offer(
        &self,
        session: &str,
        turn: u64,
        me: &Voter,
        client: &str,
        (seq, h): (u64, String),
    ) -> Offer {
        let mut notes = self.notes.clone();
        for note in &mut notes {
            if let Note::Claim {
                client: c,
                seat,
                host,
                ..
            } = note
            {
                if c == client {
                    (*seat, *host) = (String::new(), true);
                }
            }
        }
        Offer {
            session: session.to_owned(),
            turn,
            lock: String::new(),
            seq,
            h,
            token: String::new(),
            host_key: String::new(),
            from: None,
            signed: Vec::new(),
            name: String::new(),
            me: String::new(),
            to: Some(me.first.clone()),
            notes,
        }
    }
}

/// Whether a note says that someone was removed, by the hash of the seat the owner gave them.
pub fn is_removed(note: &Note, whose: &str) -> bool {
    matches!(note, Note::Guest { seat, removed: true, first, .. } if first.as_ref().unwrap_or(seat) == whose)
}

fn hash_of(notes: &[Note]) -> String {
    hashed(&serde_json::to_string(notes).expect("notes always serialize"))
}

/// Whose connection was lost.
pub(super) struct Missing {
    client: String,
    voter: Voter,
    /// Their time has begun to run.
    timed: bool,
}

/// What everyone was told last.
pub(super) struct Said {
    n: u64,
    roster: Roster,
    notes: Vec<Note>,
}

impl Missing {
    pub(super) fn is(&self, client: &str) -> bool {
        self.client == client
    }
}

impl Session {
    /// Where this computer can be reached for it.
    pub(super) fn here(&self) -> Option<&str> {
        // The one that whoever had it before named is what the next signature has to be of.
        let to = Some(&*self.at.to)
            .filter(|to| !to.is_empty())
            .or(self.to.as_deref())?;
        Some(to).filter(|to| !to.is_empty())
    }

    /// The hash of the seat the owner gave someone, by their copy's id. For someone on this computer it's its own person's,
    /// which is empty for the owner, who has none.
    fn first_by_client(&self, client: &str) -> String {
        let seat = self
            .claimed_clients
            .get(client)
            .and_then(|c| c.seat.as_deref());
        let own = || self.host_first.as_deref().unwrap_or_default();
        seat.map_or_else(own, |s| self.first_of(s)).to_owned()
    }

    /// In the order they joined. One person counts once, however many copies they come with: the last that said where it is,
    /// or whoever is here rather than one whose connection is gone.
    fn who_counts(&self, here: &Voter) -> Vec<Voter> {
        let mut all: Vec<(u64, Voter)> = Vec::new();
        let nth = |client: &str| self.claimed_clients.get(client).map_or(u64::MAX, |c| c.nth);
        for m in self.members.iter().filter(|m| m.agent.is_none()) {
            let voter = if m.host {
                Some(here.clone())
            } else {
                m.at.clone()
            };
            all.extend(voter.map(|v| (nth(&m.client), v)));
        }
        let missing = self.missing.iter();
        all.splice(0..0, missing.map(|m| (nth(&m.client), m.voter.clone())));
        // Its person can have it closed, and it's still the one that would be lost.
        if !self.members.iter().any(|m| m.host) {
            all.push((0, here.clone()));
        }
        let mut once: Vec<(u64, Voter)> = Vec::new();
        for (nth, voter) in all {
            let same = |(_, v): &&mut (u64, Voter)| v.first == voter.first || v.id == voter.id;
            match once.iter_mut().find(same) {
                Some(before) => *before = (nth.min(before.0), voter),
                None => once.push((nth, voter)),
            }
        }
        once.sort_by_key(|(nth, _)| *nth);
        let mut there = HashSet::new();
        let once = once.into_iter().map(|(_, v)| v);
        once.filter(|v| there.insert(v.id)).collect()
    }

    /// What whoever goes on needs, whoever that is.
    fn notes_for_anyone(&self, id: &str, keys: &Keys) -> Vec<Note> {
        let there = |first: &str| hashed(&keys.seat_there(id, self.at.turn, first));
        let mut notes = Vec::new();
        let mut seats: Vec<_> = self.seats.iter().collect();
        seats.sort_by_key(|(seat, _)| *seat);
        let mut known = HashSet::new();
        for (seat, who) in seats {
            let first = self.first_of(seat);
            if self.is_owners(seat) || !known.insert(first) {
                continue;
            }
            notes.push(Note::Guest {
                seat: there(first),
                name: who.name.clone(),
                removed: who.removed,
                first: Some(first.to_owned()),
            });
        }
        let owner = self
            .owner
            .as_deref()
            .map(|o| (self.first_of(o), self.seats.get(o)));
        let host = self.host_client.as_deref().unwrap_or_default();
        let owners = there(owner.map_or("", |(first, _)| first));
        notes.push(Note::Guest {
            seat: owners.clone(),
            name: match owner {
                Some((_, who)) => who.map(|s| s.name.clone()).unwrap_or_default(),
                None => self.name_of(host).unwrap_or_default().to_owned(),
            },
            removed: false,
            first: owner.map(|(first, _)| first.to_owned()),
        });
        notes.push(Note::Owner {
            seat: owners.clone(),
        });
        let mut claims: Vec<_> = self.claimed_clients.iter().collect();
        claims.sort_by_key(|(_, c)| c.nth);
        for (client, c) in claims {
            let is_owners = match c.seat.as_deref() {
                Some(seat) => self.is_owners(seat),
                None => self.owner.is_none(),
            };
            notes.push(Note::Claim {
                client: client.clone(),
                key: c.key.clone().unwrap_or_default(),
                seat: if is_owners {
                    owners.clone()
                } else {
                    there(&self.first_by_client(client))
                },
                name: self.name_of(client).unwrap_or_default().to_owned(),
                agent: self.agent_of(client).map(str::to_owned),
                host: false,
            });
        }
        let ways = [(self.ways.internet, true), (self.ways.nearby, false)];
        let ways = ways.into_iter().filter(|(has, _)| *has);
        notes.extend(ways.map(|(_, internet)| Note::Way { internet }));
        notes
    }
}

impl Relay {
    /// Where this computer can be reached for a session that's here.
    pub fn is_at(&mut self, session: &str, to: String) -> Vec<Outgoing> {
        let Some(s) = self.sessions.get_mut(session) else {
            return Vec::new();
        };
        s.to = Some(to);
        let keys = self.keys.as_ref().filter(|_| s.is_due && s.owner.is_none());
        let held = keys.and_then(|keys| s.turn_after_removal(session, keys));
        let Some(mut out) = held else {
            return Vec::new();
        };
        out.extend(self.asked_anew(session));
        out
    }

    /// Someone in it says where they can be reached.
    pub(super) fn says_where(&mut self, conn: ConnId, text: &str) -> Vec<Outgoing> {
        #[derive(Deserialize)]
        struct At {
            to: String,
            by: Signature,
        }
        let (id, host) = self.place(conn);
        let at = serde_json::from_str::<At>(text).ok();
        let at = at.and_then(|at| Some((self.keys.as_ref()?.id(&at.to)?, at)));
        let session = self.sessions.get_mut(&id).filter(|_| !host);
        if let (Some((key, At { to, by })), Some(session)) = (at, session) {
            let client = session
                .members
                .iter()
                .find(|m| m.conn == conn && m.can_host);
            let client = client.map(|m| m.client.clone());
            let client = client.filter(|client| is_at(&key, &by, &id, client, &to));
            if let Some(client) = client {
                let first = session.first_by_client(&client);
                let m = session.members.iter_mut().find(|m| m.conn == conn);
                m.expect("found above").at = Some(Voter { id: key, to, first });
            }
        }
        Vec::new()
    }

    /// Everyone hears who counts, when that's news to them.
    pub fn tell_next(&mut self, id: &str) -> Vec<Outgoing> {
        // Nothing of it changes with what people type.
        if std::mem::take(&mut self.only_typed) {
            return Vec::new();
        }
        let (keys, session) = (self.keys.as_ref(), self.sessions.get_mut(id));
        let Some((keys, session)) = keys.zip(session) else {
            return Vec::new();
        };
        if session.handing.is_some() || session.leaving.is_some() || session.snapshot.is_none() {
            return Vec::new();
        }
        let here = session
            .here()
            .and_then(|to| Some((keys.of(&keys.id(to)?)?, to.to_owned())));
        let Some((key, to)) = here else {
            return Vec::new();
        };
        let first = session.host_first.clone().unwrap_or_default();
        let who = session.who_counts(&Voter {
            id: key.public(),
            to: to.clone(),
            first,
        });
        let notes = session.notes_for_anyone(id, keys);
        let same =
            |s: &Said| s.roster.who == who && s.notes == notes && s.roster.turn == session.at.turn;
        if !session.said.as_ref().is_some_and(same) {
            let n = session.said.as_ref().map_or(session.started, |s| s.n) + 1;
            let roster = Roster::new(key, id, session.at.turn, n, who, hash_of(&notes));
            let roster = roster.owners(keys.pair().filter(|_| session.owner.is_none()));
            session.said = Some(Said { n, roster, notes });
        }
        let said = session.said.as_ref().expect("set above");
        // The owner knows where they passed it themselves.
        let signed = session
            .owner
            .as_ref()
            .map_or(&[][..], |_| &session.at.signed);
        let who: Vec<String> = said.roster.who.iter().map(|v| v.to.clone()).collect();
        let mut out = Vec::new();
        let told: Vec<ConnId> = session
            .members
            .iter()
            .filter(|m| !m.host && m.agent.is_none() && m.told < said.n)
            .map(|m| {
                let could = m.at.is_some();
                let next = Next {
                    turn: session.at.turn,
                    to: to.clone(),
                    seat: keys.seat_there(id, session.at.turn, &session.first_by_client(&m.client)),
                    who: who.clone(),
                    roster: could.then(|| said.roster.clone()),
                    notes: if could {
                        said.notes.clone()
                    } else {
                        Vec::new()
                    },
                    signed: if could { signed.to_vec() } else { Vec::new() },
                };
                out.push(Outgoing::Send(m.conn, next.said().into()));
                m.conn
            })
            .collect();
        let n = said.n;
        for m in session
            .members
            .iter_mut()
            .filter(|m| told.contains(&m.conn))
        {
            m.told = n;
        }
        out
    }

    /// Someone's connection ended, and they didn't say why.
    pub(super) fn is_missing(session: &mut Session, m: &Member) {
        if let Some(voter) = &m.at {
            session.missing.retain(|other| other.client != m.client);
            session.missing.push(Missing {
                client: m.client.clone(),
                voter: voter.clone(),
                timed: false,
            });
        }
    }

    /// Those whose time to count runs from now on.
    pub fn missing_since(&mut self, session: &str) -> Vec<String> {
        let session = self.sessions.get_mut(session);
        let missing = session.into_iter().flat_map(|s| s.missing.iter_mut());
        let new = missing.filter_map(|m| {
            let is_new = !std::mem::replace(&mut m.timed, true);
            is_new.then(|| m.client.clone())
        });
        new.collect()
    }

    /// Someone has been away for long enough.
    pub fn is_gone(&mut self, session: &str, client: &str) -> Vec<Outgoing> {
        if let Some(session) = self.sessions.get_mut(session) {
            session.missing.retain(|m| m.client != client);
        }
        Vec::new()
    }

    /// What's known here of where it was.
    pub fn knows(&self, id: &str) -> Known {
        let (session, keys) = (self.sessions.get(id), self.keys.as_ref());
        let Some((session, keys)) = session.zip(keys) else {
            return Known::default();
        };
        session.knows(keys)
    }

    /// The owner's word that a session is here, for anyone who doesn't know its turn.
    pub fn says_its_here(&self, id: &str) -> Option<Place> {
        let keys = self.keys.as_ref()?;
        let session = self
            .sessions
            .get(id)
            .filter(|s| s.guest.is_none() && s.leaving.is_none())?;
        let (to, turn) = (session.here()?.to_owned(), session.at.turn);
        let key = keys.of(&keys.id(&to)?)?;
        Some(Place {
            turn,
            signed: vec![Signed::owners(key, id, turn, Vec::new(), keys.pair())],
            to,
            ..Place::default()
        })
    }

    /// Someone says where a session that's open here is by now. When others went on without this computer, in a later turn,
    /// and that's proven (`turns.rs`), it's over here, as if this one had passed it on itself. `None` when nothing changes for
    /// those here.
    ///
    /// Its owner only gives way when nobody else is here, and more than half of their own last list went on. Otherwise
    /// they're the one everyone else comes to, in a turn of their own above that one.
    pub fn is_elsewhere(&mut self, id: &str, place: &Place) -> Option<Vec<Outgoing>> {
        let keys = self.keys.as_ref()?;
        let session = self.sessions.get_mut(id).filter(|s| s.leaving.is_none())?;
        let place = session.knows(keys).check(id, place, keys.how());
        let place = place.filter(|p| p.turn > session.at.turn)?;
        let home = session.guest.as_ref().map(|g| g.home.as_ref());
        let owner = home.flatten().and_then(|home| keys.id(&home.invite));
        if session.guest.is_none() {
            if session.handing.is_some() {
                // It's heard of again.
                return None;
            }
            let own = Known {
                at: keys.ids().map(|id| (session.at.turn, id)).collect(),
                ..Known::default()
            };
            let is_alone = session.members.iter().all(|m| m.host || m.agent.is_some());
            if !is_alone || own.check(id, &place, keys.how()).is_none() {
                // The others here can be gone without anyone knowing yet, as after a sleep. They're heard of again soon.
                let is_sure = is_alone || std::mem::replace(&mut session.claimed, true);
                return is_sure
                    .then(|| session.goes_above(id, &place, keys))
                    .flatten();
            }
        }
        let passed = session.passed_to(id, &place, owner, keys);
        session.handing = None;
        Some(self.leave_for(id, passed))
    }
}

impl Session {
    /// What's known here of where it was.
    fn knows(&self, keys: &Keys) -> Known {
        let home = self.guest.as_ref();
        let home = home.map(|g| g.home.as_ref().map_or("", |home| &*home.invite));
        known(home, &self.at, keys)
    }

    /// The owner goes on here in a turn above one that others have. Those hear of it by errand, and come.
    fn goes_above(&mut self, id: &str, theirs: &Place, keys: &Keys) -> Option<Vec<Outgoing>> {
        let others = self.others(&theirs.signed, Some(&theirs.to), None);
        self.claimed = false;
        self.own_turn(id, theirs.turn, others, keys)
    }

    /// Someone was removed. What they had from before is worth nothing in another turn of the owner's. The others who counted
    /// hear of that, as some of them can be connected to that person by now.
    pub(super) fn turn_after_removal(&mut self, id: &str, keys: &Keys) -> Option<Vec<Outgoing>> {
        let said = self.said.as_ref().map(|s| &s.roster);
        let others = self.others(&self.at.signed, None, said);
        let held = self.own_turn(id, self.at.turn, others, keys);
        // Without an address it can't sign that yet ([`Relay::is_at`]).
        self.is_due = held.is_none();
        held
    }

    /// The invites of everyone in these who wasn't removed. Those who were may not hear where it goes from here.
    fn others(&self, signed: &[Signed], to: Option<&str>, said: Option<&Roster>) -> Vec<String> {
        let gone = |first: &str| {
            let mut seats = self.seats.iter();
            seats.any(|(seat, who)| who.removed && self.first_of(seat) == first)
        };
        let lists = signed.iter().filter_map(Signed::roster).chain(said);
        let counted: Vec<&Voter> = lists.flat_map(|r| &r.who).collect();
        let (out, there): (Vec<&Voter>, Vec<&Voter>) =
            counted.into_iter().partition(|v| gone(&v.first));
        let out: HashSet<&str> = out.into_iter().map(|v| &*v.to).collect();
        let before = signed.iter().filter(|s| s.roster().is_none());
        let before = before.flat_map(Signed::others).chain(to);
        let all = there.into_iter().map(|v| &*v.to).chain(before);
        all.filter(|to| !out.contains(to))
            .map(str::to_owned)
            .collect()
    }

    fn own_turn(
        &mut self,
        id: &str,
        after: u64,
        mut others: Vec<String>,
        keys: &Keys,
    ) -> Option<Vec<Outgoing>> {
        let to = self.here()?.to_owned();
        let (turn, key) = (owners_turn(after)?, keys.of(&keys.id(&to)?)?);
        others.sort_unstable();
        others.dedup();
        others.retain(|other| *other != to);
        let last = (self.history.last(), self.history.last_name());
        self.at = Place {
            turn,
            signed: vec![Signed::owners(key, id, turn, others, keys.pair()).after(last)],
            to,
            ..Place::default()
        };
        let held = Note::Turn(Step::Held(self.at.clone()));
        Some(vec![Outgoing::Note(held)])
    }

    /// Where people here go once others went on without this computer.
    fn passed_to(&self, id: &str, place: &Place, owner: Option<EndpointId>, keys: &Keys) -> Passed {
        let (_, hop) = place.hop(owner);
        // Everyone has a seat there from whoever was lost, which can be this computer or someone before.
        let lost = hop.signed.last().and_then(Signed::roster);
        let mine = lost.filter(|r| keys.of(&r.of).is_some());
        let seat =
            |first: &str| mine.map_or_else(String::new, |r| keys.seat_there(id, r.turn, first));
        // Someone can have been removed since, which only the owner knows. So without a seat nobody else says where it is.
        let says = mine.is_some() || self.owner.is_none();
        let seats = self.seats.iter().filter(|(_, who)| says && !who.removed);
        let seats = seats.map(|(s, _)| (s.clone(), seat(self.first_of(s))));
        // Whoever has it says it to the owner with a seat of their own.
        let own = Place {
            pass: String::new(),
            ..place.clone()
        };
        let own = Some(own).filter(|p| !p.seat.is_empty());
        Passed {
            seats: seats.collect(),
            place: own.unwrap_or_else(|| Place {
                seat: seat(self.host_first.as_deref().unwrap_or_default()),
                ..hop.clone()
            }),
            hop: Some(hop),
        }
    }
}

/// What a computer that has a session, or had it last, knows of where it was. `home` is the invite to its owner, for someone
/// else's.
pub fn known(home: Option<&str>, at: &Place, keys: &Keys) -> Known {
    let mut all = at.known(keys.how());
    if at.to.is_empty() {
        // The first turn has no address, as nobody had to find it.
        all.extend(keys.ids().map(|id| (at.turn, id)));
    }
    let owner = home.map(|home| keys.id(home).into_iter().collect());
    Known {
        owners: owner.unwrap_or_else(|| keys.ids().collect()),
        at: all,
        chain: at.signed.clone(),
    }
}

/// [`Relay::is_elsewhere`] for a session that isn't open: what its file has to say.
pub fn passed_from(
    kept: &crate::collab::store::Outline,
    place: &Place,
    owner: Option<EndpointId>,
    keys: &Keys,
) -> Passed {
    let mut session = Session::new(kept.head.token.clone(), kept.head.host_key.clone());
    kept.notes.iter().for_each(|n| session.take_note(n.clone()));
    session.passed_to(&kept.head.session, place, owner, keys)
}
