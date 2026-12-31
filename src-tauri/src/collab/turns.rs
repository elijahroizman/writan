//! Whose turn it is to have a session that goes from one computer to another (`handover.rs`).
//!
//! A session starts with its owner, in turn 0. Whoever **holds** a turn serves the session, and nobody else
//! does. To hand it on they offer the next turn to someone, with a **lock**: the hash of a **pass** they keep to
//! themselves. That one writes it down, and is **ready**, but serves nobody. Then the holder writes down that they
//! **passed** the turn on, and only after that does anyone hear the pass. With it, whoever is ready holds the next turn.
//!
//! So nobody works out from what others do whether it's theirs, there's never a moment with two holders, and a
//! computer that stops finds in its own file what it was: [`Turns`] is nothing but what the [`Step`]s in it add up to.
//!
//! The owner has to find the session however often it was passed on, and hears from whoever holds it. Anyone who was let
//! in could say that. So each who passes it on signs where to, with the key of their own address ([`Signed`]), and the
//! owner follows those from the address they passed it to themselves.
//!
//! **When the holder is lost,** someone can go on without them (`lost.rs`): with the votes of more than half of those in the
//! holder's last [`Roster`], or as the document's owner. That can happen on two sides at once, and the holder can still be
//! there. Whichever turn is later counts, and the others end once they hear of it, with the proof.

use std::collections::HashSet;
use std::sync::Arc;

use iroh::{EndpointId, SecretKey, Signature};
use serde::{Deserialize, Serialize};

use super::relay::hashed;

/// Where a session is in a turn.
#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct Place {
    pub turn: u64,
    /// An invite, whose key lets nobody in.
    pub to: String,
    /// Whose computer it is.
    #[serde(default)]
    pub name: String,
    /// What opens the lock of the one it was offered to.
    #[serde(default)]
    pub pass: String,
    /// The seat there of whoever is told this.
    #[serde(default)]
    pub seat: String,
    /// Who passed it on to where, since the owner did.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub signed: Vec<Signed>,
}

/// That a turn of a session is at an address, signed with the key of the address it was at before.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Signed {
    pub turn: u64,
    pub to: EndpointId,
    by: Signature,
    /// Not by that key, as nobody could ask whoever had it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    without: Option<Box<Without>>,
    /// The number and name of the last change they had then. Nobody signs that: it only says what others still have to bring.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    last: Option<(u64, String)>,
    /// The document's owner's, when they signed it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pair: Option<Pair>,
}

// A turn has 53 bits, which JavaScript can count to: how often the owner took a new one, how often others went on alone since,
// and how often it was handed over since. So the owner's next is later than any that others can have.
const OWNERS: u32 = 39;
const OTHERS: u32 = 30;
const LAST_OF_OWNERS: u64 = 0x3fff;
const LAST_OF_OTHERS: u64 = 0x1ff;
const LAST_HANDED: u64 = (1 << OTHERS) - 1;

/// The turn after this one, when it's handed over. `None` when there are no more.
pub fn handed(turn: u64) -> Option<u64> {
    (turn & LAST_HANDED != LAST_HANDED).then_some(turn + 1)
}

/// The turn of others who go on without whoever had this one. Two groups never have the same, as `random` differs.
pub fn others_turn(turn: u64, random: u32) -> Option<u64> {
    let is_last = turn >> OTHERS & LAST_OF_OTHERS == LAST_OF_OTHERS;
    (!is_last).then_some(((turn >> OTHERS) + 1) << OTHERS | u64::from(random >> 3))
}

/// Whether that's such a turn, whoever has it.
pub fn is_others_turn(after: u64, turn: u64) -> bool {
    others_turn(after, 0).is_some_and(|next| next >> OTHERS == turn >> OTHERS)
}

/// The next turn that's the owner's own.
pub fn owners_turn(turn: u64) -> Option<u64> {
    (part(turn) < LAST_OF_OWNERS).then_some((part(turn) + 1) << OWNERS)
}

/// How often the owner took a new turn. They do when they go on alone, and when they remove someone, so whatever was signed
/// before that is just old: nobody needs to know who was removed to judge it.
fn part(turn: u64) -> u64 {
    turn >> OWNERS
}

fn text(session: &str, turn: u64, to: &EndpointId) -> Vec<u8> {
    // The session comes last: it's the only one that could have a space in it.
    format!("writan turn {turn} {to} {session}").into_bytes()
}

fn vote_text(session: &str, from: u64, turn: u64, to: &EndpointId) -> Vec<u8> {
    format!("writan vote {from} {turn} {to} {session}").into_bytes()
}

fn at_text(session: &str, client: &str, invite: &str) -> Vec<u8> {
    let client = hashed(client);
    format!("writan at {client} {invite} {session}").into_bytes()
}

/// That two addresses are one computer's, for the internet and the network. Both signed it. Someone may know a document's
/// owner by the other one.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Pair {
    ids: [EndpointId; 2],
    by: [Signature; 2],
}

impl Pair {
    fn text(ids: &[EndpointId; 2]) -> Vec<u8> {
        format!("writan pair {} {}", ids[0], ids[1]).into_bytes()
    }

    fn new(keys: &[SecretKey]) -> Option<Pair> {
        let [one, two] = keys else { return None };
        let ids = [one.public(), two.public()];
        let text = Pair::text(&ids);
        Some(Pair {
            ids,
            by: [one.sign(&text), two.sign(&text)],
        })
    }

    fn is_good(&self) -> bool {
        let text = Pair::text(&self.ids);
        let mut both = self.ids.iter().zip(&self.by);
        both.all(|(id, by)| id.verify(&text, by).is_ok())
    }
}

/// Whether `id` is an address of someone known as `whose`, which this pair can show.
fn is_same(id: EndpointId, whose: EndpointId, pair: Option<&Pair>) -> bool {
    let both = |p: &Pair| p.ids.contains(&id) && p.ids.contains(&whose) && p.is_good();
    id == whose || pair.is_some_and(both)
}

/// The keys of this computer's addresses, for the internet and the network.
#[derive(Clone)]
pub struct Keys {
    keys: Arc<[SecretKey]>,
    id: Id,
    pair: Option<Pair>,
}

impl Keys {
    pub fn new(keys: impl IntoIterator<Item = SecretKey>, id: Id) -> Keys {
        let keys: Arc<[SecretKey]> = keys.into_iter().collect();
        let pair = Pair::new(&keys);
        Keys { keys, id, pair }
    }

    /// That of one of its addresses.
    pub fn of(&self, id: &EndpointId) -> Option<&SecretKey> {
        self.keys.iter().find(|k| k.public() == *id)
    }

    /// How an address is read from an invite.
    pub fn how(&self) -> Id {
        self.id
    }

    /// The address an invite is to.
    pub fn id(&self, invite: &str) -> Option<EndpointId> {
        (self.id)(invite)
    }

    pub fn ids(&self) -> impl Iterator<Item = EndpointId> + '_ {
        self.keys.iter().map(SecretKey::public)
    }

    /// For what an owner signs.
    pub fn pair(&self) -> Option<Pair> {
        self.pair.clone()
    }

    /// The seat someone has with whoever goes on without this computer, which had that session in `turn`. `first` is the hash of
    /// the one the document's owner gave them. This computer can always work it out again, for each turn it ever had, and
    /// nobody else can.
    pub fn seat_there(&self, session: &str, turn: u64, first: &str) -> String {
        let text = format!("writan seat {session} {turn} {first}");
        let signed = self.keys.first().map(|key| key.sign(text.as_bytes()));
        hashed(&signed.map(|s| s.to_string()).unwrap_or_default())
    }

    /// Signs that a turn of a session is at another address (`to`), with the key of this computer's (`at`). Both are invites.
    /// `is_owner`: of the document.
    pub fn passes(
        &self,
        at: &str,
        session: &str,
        turn: u64,
        to: &str,
        is_owner: bool,
    ) -> Option<Signed> {
        let (at, to) = (self.id(at)?, self.id(to)?);
        let pair = self.pair().filter(|_| is_owner);
        Some(Signed::new(self.of(&at)?, session, turn, to, pair))
    }

    /// Signs that a copy's computer is reached at `invite`, for whoever has the session.
    pub fn is_at(&self, session: &str, client: &str, invite: &str) -> Option<Signature> {
        let key = self.of(&self.id(invite)?)?;
        Some(key.sign(&at_text(session, client, invite)))
    }
}

/// Whether whoever has the address `id` signed that this copy's computer is there. Otherwise someone could say it of anyone.
pub fn is_at(id: &EndpointId, by: &Signature, session: &str, client: &str, invite: &str) -> bool {
    id.verify(&at_text(session, client, invite), by).is_ok()
}

/// Someone whose Writan could have the session.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Voter {
    pub id: EndpointId,
    /// Their invite.
    pub to: String,
    /// The hash of the seat the document's owner gave them. Empty for the owner.
    #[serde(default)]
    pub first: String,
}

/// Who counts when the holder of a turn is lost, in the order they joined, and the holder too. Everyone in the session has
/// the last one there was.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Roster {
    pub turn: u64,
    /// Goes up with each in a turn.
    pub n: u64,
    /// The holder.
    pub of: EndpointId,
    pub who: Vec<Voter>,
    /// The hash of what whoever goes on needs besides (`handover::Next`).
    pub notes: String,
    by: Signature,
    /// The document's owner's, when they're the holder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pair: Option<Pair>,
}

impl Roster {
    fn text(&self, session: &str) -> Vec<u8> {
        let who = serde_json::to_string(&self.who).expect("a list of names");
        let all = hashed(&format!("{who} {}", self.notes));
        let (turn, n) = (self.turn, self.n);
        format!("writan roster {turn} {n} {all} {session}").into_bytes()
    }

    pub fn new(
        key: &SecretKey,
        session: &str,
        turn: u64,
        n: u64,
        who: Vec<Voter>,
        notes: String,
    ) -> Roster {
        let mut roster = Roster {
            turn,
            n,
            of: key.public(),
            who,
            notes,
            by: key.sign(b""),
            pair: None,
        };
        roster.by = key.sign(&roster.text(session));
        roster
    }

    /// The document's owner has it, who can have another address too.
    pub fn owners(self, pair: Option<Pair>) -> Roster {
        Roster { pair, ..self }
    }

    /// Whether whoever it says held the turn signed it.
    pub fn is_signed(&self, session: &str) -> bool {
        self.of.verify(&self.text(session), &self.by).is_ok()
    }

    /// How many votes it takes to go on: more than half of who counts.
    pub fn needs(&self) -> usize {
        self.who.len() / 2 + 1
    }

    /// Whether everyone counts once in it: one person can come with more than one copy.
    pub fn is_fair(&self) -> bool {
        let ids: HashSet<_> = self.who.iter().map(|v| v.id).collect();
        let firsts: HashSet<_> = self.who.iter().map(|v| &*v.first).collect();
        ids.len() == self.who.len() && firsts.len() == self.who.len()
    }

    /// The place of someone in it, but not the holder's.
    pub fn place_of(&self, id: &EndpointId) -> Option<usize> {
        self.who.iter().position(|v| v.id == *id && *id != self.of)
    }

    /// Where it was then.
    pub fn had(&self) -> Had {
        (self.turn, self.of)
    }
}

/// How a turn came to be without whoever had the one before.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
enum Without {
    /// It's the document's owner. With the invites of those who may be somewhere else with it, and have to hear of this.
    Owner(Vec<String>),
    /// These voted for it, besides whoever has it.
    Votes(Box<Roster>, Vec<(EndpointId, Signature)>),
}

/// A vote for `to`, to go on from the turn `from` with another.
pub fn vote(key: &SecretKey, session: &str, from: u64, turn: u64, to: &EndpointId) -> Signature {
    key.sign(&vote_text(session, from, turn, to))
}

/// Whether that's the vote of `whose`.
pub fn is_vote(
    vote: &Signature,
    whose: &EndpointId,
    session: &str,
    from: u64,
    turn: u64,
    to: &EndpointId,
) -> bool {
    whose
        .verify(&vote_text(session, from, turn, to), vote)
        .is_ok()
}

impl Signed {
    /// `pair` is the document's owner's, when they sign it.
    pub fn new(
        key: &SecretKey,
        session: &str,
        turn: u64,
        to: EndpointId,
        pair: Option<Pair>,
    ) -> Signed {
        Signed {
            turn,
            to,
            by: key.sign(&text(session, turn, &to)),
            without: None,
            last: None,
            pair,
        }
    }

    /// The owner goes on.
    pub fn owners(
        key: &SecretKey,
        session: &str,
        turn: u64,
        others: Vec<String>,
        pair: Option<Pair>,
    ) -> Signed {
        Signed {
            without: Some(Box::new(Without::Owner(others))),
            ..Signed::new(key, session, turn, key.public(), pair)
        }
    }

    /// Someone goes on with the votes of others.
    pub fn voted(
        key: &SecretKey,
        session: &str,
        turn: u64,
        roster: Roster,
        votes: Vec<(EndpointId, Signature)>,
    ) -> Signed {
        let to = key.public();
        Signed {
            turn,
            to,
            by: vote(key, session, roster.turn, turn, &to),
            without: Some(Box::new(Without::Votes(Box::new(roster), votes))),
            last: None,
            pair: None,
        }
    }

    /// The same, with the last change there was.
    pub fn after(self, last: (u64, String)) -> Signed {
        Signed {
            last: Some(last),
            ..self
        }
    }

    /// Who it was lost from, and who counted then.
    pub fn roster(&self) -> Option<&Roster> {
        match self.without.as_deref()? {
            Without::Votes(roster, _) => Some(roster),
            Without::Owner(_) => None,
        }
    }

    /// The invites of those who have to hear of it, as they may still be somewhere else with it.
    pub fn others(&self) -> Vec<&str> {
        match self.without.as_deref() {
            Some(Without::Votes(roster, _)) => roster.who.iter().map(|v| &*v.to).collect(),
            Some(Without::Owner(others)) => others.iter().map(|to| &**to).collect(),
            None => Vec::new(),
        }
    }

    /// Whether the document's owner says so, which counts whatever was before. They passed it on, or have it themselves.
    fn is_owners(&self, session: &str, owner: Option<EndpointId>) -> bool {
        let Some(owner) = owner.filter(|_| self.roster().is_none()) else {
            return false;
        };
        let text = text(session, self.turn, &self.to);
        let other = self.pair.iter().flat_map(|p| p.ids);
        let mut ids = [owner].into_iter().chain(other);
        ids.any(|id| id.verify(&text, &self.by).is_ok() && is_same(id, owner, self.pair.as_ref()))
    }

    /// Whether it says where a session went from `at`, which had it in turn `from`.
    fn goes_on(&self, session: &str, (from, at): Had) -> bool {
        let Some(without) = self.without.as_deref() else {
            let text = text(session, self.turn, &self.to);
            return handed(from) == Some(self.turn) && at.verify(&text, &self.by).is_ok();
        };
        let Without::Votes(roster, votes) = without else {
            return false;
        };
        let is_next = (from >> OTHERS) + 1 == self.turn >> OTHERS && part(from) == part(self.turn);
        let theirs = (roster.turn, roster.of) == (from, at) && roster.is_signed(session);
        let own = (self.to, self.by);
        let voted = votes.iter().chain([&own]).filter(|(id, by)| {
            let counts = roster.place_of(id).is_some();
            counts && is_vote(by, id, session, from, self.turn, &self.to)
        });
        let voted: HashSet<EndpointId> = voted.map(|(id, _)| *id).collect();
        let enough = voted.contains(&self.to) && voted.len() >= roster.needs();
        is_next && theirs && roster.is_fair() && enough
    }
}

/// The address an invite is to.
pub type Id = fn(&str) -> Option<EndpointId>;

/// A turn, and the address that had it.
pub type Had = (u64, EndpointId);

/// What a computer knows of a session itself, to judge what someone says about it.
#[derive(Clone, Debug, Default)]
pub struct Known {
    /// An address of the document's owner, or both when that's this computer.
    pub owners: Vec<EndpointId>,
    /// Who had it, as far as this computer knows. It was told by them, or checked it.
    pub at: Vec<Had>,
    /// The links from the owner to where it knows of, which it checked too.
    pub chain: Vec<Signed>,
}

impl Known {
    pub fn add(&mut self, other: Known) {
        self.owners.extend(other.owners);
        self.at.extend(other.at);
    }

    /// The newest part of the owner's this computer knows of.
    fn newest(&self) -> u64 {
        self.at
            .iter()
            .map(|(turn, _)| part(*turn))
            .max()
            .unwrap_or(0)
    }

    /// Whether that's an address of the document's owner, who may show that with a pair.
    fn is_owner(&self, id: EndpointId, pair: Option<&Pair>) -> bool {
        self.owners.iter().any(|o| is_same(id, *o, pair))
    }

    /// The place that someone says a session is at, when that's proven. With only the links that show it: the others can say
    /// anything, so nothing may be made of them. `id` is that of an invite.
    ///
    /// It has to lead there from the owner's signature, or from someone known, in the newest part of the owner's that's known.
    pub fn check(&self, session: &str, place: &Place, id: Id) -> Option<Place> {
        let to = id(&place.to)?;
        let is_new = |turn: u64| part(turn) >= self.newest();
        let from = |start: Had, mut links: Vec<Signed>| {
            let mut now = start;
            for s in place.signed.iter().filter(|s| s.turn > start.0) {
                if !s.goes_on(session, now) {
                    return None;
                }
                now = (s.turn, s.to);
                links.push(s.clone());
            }
            let there = is_new(start.0) && now == (place.turn, to);
            there.then(|| Place {
                signed: links,
                ..place.clone()
            })
        };
        let owned = |s: &&Signed| self.owners.iter().any(|o| s.is_owners(session, Some(*o)));
        let links = || place.signed.iter().rev();
        let owners = links().filter(owned);
        if let Some(found) = { owners }.find_map(|s| from((s.turn, s.to), vec![s.clone()])) {
            return Some(found);
        }
        // They had a turn whose list they signed, which `goes_on` checks.
        let lists = links().filter_map(Signed::roster);
        let lists = lists.filter(|r| self.is_owner(r.of, r.pair.as_ref()));
        if let Some(found) = { lists }.find_map(|r| from(r.had(), Vec::new())) {
            return Some(found);
        }
        let mut known = self.at.clone();
        known.sort_unstable_by_key(|(turn, _)| std::cmp::Reverse(*turn));
        known.into_iter().find_map(|had| {
            // The way to there is one that this computer checked before.
            let before = self.chain.iter().position(|s| (s.turn, s.to) == had);
            from(
                had,
                before.map_or_else(Vec::new, |n| self.chain[..=n].to_vec()),
            )
        })
    }

    /// Whether whoever has the address `from` was in a session, as they show with what they know themselves: where it was,
    /// with the proof, or who counted. Only they may hear where it is, as everyone's addresses are in that. Nobody who was
    /// removed has anything to show from after that.
    pub fn was_in(
        &self,
        session: &str,
        from: EndpointId,
        place: Option<&Place>,
        roster: Option<&Roster>,
        id: Id,
    ) -> bool {
        let is_in = |r: &Roster| r.who.iter().any(|v| v.id == from);
        let counted = |r: &Roster| {
            let is_known = self.at.contains(&r.had()) || self.is_owner(r.of, r.pair.as_ref());
            is_in(r) && is_known && part(r.turn) >= self.newest() && r.is_signed(session)
        };
        let was_there = |p: &Place| {
            let had = p.known(id).iter().any(|(_, who)| *who == from);
            had || p.signed.iter().filter_map(Signed::roster).any(is_in)
        };
        self.owners.contains(&from)
            || roster.is_some_and(counted)
            || place
                .and_then(|p| self.check(session, p, id))
                .is_some_and(|p| was_there(&p))
    }
}

impl Place {
    /// Whether it can lack something that a computer has which had the session in `turn`, with `last` as its last change. Others
    /// went on without that computer, from a copy of their own.
    pub fn lacks(&self, turn: u64, last: &(u64, String)) -> bool {
        if last.0 == 0 {
            return false;
        }
        // Whether everything that was there is known to have come along so far.
        let mut has_it = false;
        for s in self.signed.iter().filter(|s| s.turn > turn) {
            let Some(from) = &s.last else {
                // It was handed over with everything, once someone had that.
                if !has_it {
                    return true;
                }
                continue;
            };
            // Later ones went on from there, so they have it up to some change too.
            has_it = from == last || has_it && s.roster().is_some() && from.0 >= last.0;
            if !has_it {
                return true;
            }
        }
        !has_it
    }

    /// Where someone goes who only knows this from others: whoever went on last without the one before knows everyone who
    /// was there, and says where it went since. And the turn that was lost then, for which they have a seat there. Not when
    /// it's at the document's owner (`owner`), where everyone has the seat they got first.
    pub fn hop(&self, owner: Option<EndpointId>) -> (Option<u64>, Place) {
        let place = Place {
            pass: String::new(),
            seat: String::new(),
            ..self.clone()
        };
        let is_owners = owner.is_some() && self.signed.last().map(|s| s.to) == owner;
        let voted = |s: &Signed| s.roster().is_some();
        // Since the owner had it last, who knows everyone too.
        let from_owner = self.signed.iter().rposition(|s| Some(s.to) == owner);
        let since = from_owner.map_or(0, |n| n + 1);
        let last = self
            .signed
            .iter()
            .rposition(voted)
            .filter(|n| !is_owners && *n >= since);
        let Some((n, roster)) = last.and_then(|n| Some((n, self.signed[n].roster()?))) else {
            return (None, place);
        };
        let link = &self.signed[n];
        let to = roster.who.iter().find(|v| v.id == link.to);
        let hop = Place {
            turn: link.turn,
            to: to.map(|v| v.to.clone()).unwrap_or_default(),
            name: match n + 1 == self.signed.len() {
                true => self.name.clone(),
                false => String::new(),
            },
            signed: self.signed[..=n].to_vec(),
            ..place
        };
        (Some(roster.turn), hop)
    }

    /// Who this says had a session, which is proven when it was checked ([`Known::check`]).
    pub fn known(&self, id: Id) -> Vec<Had> {
        let here = id(&self.to).map(|to| (self.turn, to));
        let on_the_way = self.signed.iter().flat_map(|s| {
            let lost = s.roster().map(Roster::had);
            [Some((s.turn, s.to)), lost].into_iter().flatten()
        });
        here.into_iter().chain(on_the_way).collect()
    }
}

/// What a session's file says about it, in order.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Step {
    /// The turn was offered to this computer. It's ready for it.
    Offered { turn: u64, lock: String },
    /// This computer holds it: this is where it is, as whoever passed it on said it.
    Held(Place),
    /// This one passed it on, or others went on without it. It never serves an earlier one again.
    Passed(Place),
    /// Whoever it was passed to holds it, so they needn't be brought the pass any more.
    Known,
    /// It's in a later turn by now. Only the owner needs to know, and it was proven ([`leads`]).
    Heard(Place),
    /// The offer with this lock never counted.
    Forgot { lock: String },
    /// This person's own copy has everything from when it was here, for the others who went on without it.
    Left,
}

/// What this computer does with a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Turns {
    /// Where it is, when this computer holds it.
    holds: Option<Place>,
    /// The turn it's ready for, and its lock.
    ready: Option<(u64, String)>,
    /// The latest place it knows of, when it's somewhere else.
    at: Option<Place>,
    /// It passed that turn itself, and whoever it passed it to may not have the pass yet.
    brings: bool,
}

impl Turns {
    /// The owner holds the first turn, and nobody else has had one yet.
    pub fn new(owner: bool) -> Turns {
        Turns {
            holds: owner.then(Place::default),
            ready: None,
            at: None,
            brings: false,
        }
    }

    pub fn of<'a>(owner: bool, steps: impl IntoIterator<Item = &'a Step>) -> Turns {
        let mut turns = Turns::new(owner);
        steps.into_iter().for_each(|s| turns.take(s));
        turns
    }

    pub fn take(&mut self, step: &Step) {
        match step {
            Step::Offered { turn, lock } => self.ready = Some((*turn, lock.clone())),
            Step::Held(place) => {
                *self = Turns {
                    holds: Some(place.clone()),
                    ready: None,
                    at: None,
                    brings: false,
                }
            }
            Step::Passed(place) => {
                *self = Turns {
                    holds: None,
                    ready: None,
                    at: Some(place.clone()),
                    brings: true,
                }
            }
            Step::Known => self.brings = false,
            Step::Heard(place) => {
                self.ready.take_if(|(turn, _)| *turn <= place.turn);
                self.at = Some(place.clone());
                self.brings = false;
            }
            Step::Forgot { lock } => drop(self.ready.take_if(|(_, l)| l == lock)),
            Step::Left => {}
        }
    }

    /// Where the session is, when this computer holds it: it serves the session, and only then.
    pub fn holds(&self) -> Option<&Place> {
        self.holds.as_ref()
    }

    /// The turn this computer is ready for, and its lock.
    pub fn ready(&self) -> Option<(u64, &str)> {
        self.ready.as_ref().map(|(turn, lock)| (*turn, &**lock))
    }

    /// Where the session is, as far as this computer knows, when that's somewhere else.
    pub fn at(&self) -> Option<&Place> {
        self.at.as_ref()
    }

    /// Whom this computer has to bring the pass, as they may not know that they hold the session.
    pub fn brings(&self) -> Option<&Place> {
        self.at.as_ref().filter(|_| self.brings)
    }

    /// Whether a pass is for this computer, so that it holds the turn once it has written that down.
    pub fn opens(&self, turn: u64, pass: &str) -> bool {
        let fits = |(ready, lock): &(u64, String)| *ready == turn && hashed(pass) == *lock;
        self.holds.is_none() && !pass.is_empty() && self.ready.as_ref().is_some_and(fits)
    }

    /// Whether a place is further on than what this computer knows of a session, also when it holds that.
    pub fn is_news(&self, place: &Place) -> bool {
        let known = self.holds.as_ref().or(self.at.as_ref());
        known.is_none_or(|at| place.turn > at.turn)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn key(who: usize) -> SecretKey {
        SecretKey::from_bytes(&[who as u8 + 1; 32])
    }

    /// In these tests an address is only the id.
    fn id(to: &str) -> Option<EndpointId> {
        to.parse().ok()
    }

    fn place(turn: u64, to: usize, pass: &str) -> Place {
        Place {
            turn,
            to: key(to).public().to_string(),
            pass: pass.into(),
            ..Place::default()
        }
    }

    fn signed(by: usize, turn: u64, to: usize) -> Signed {
        Signed::new(&key(by), "s", turn, key(to).public(), None)
    }

    fn had(turn: u64, who: usize) -> Had {
        (turn, key(who).public())
    }

    #[test]
    fn a_ready_computer_holds_the_turn_only_with_its_pass() {
        let mut mia = Turns::new(false);
        let lock = hashed("yes");
        mia.take(&Step::Offered {
            turn: 1,
            lock: lock.clone(),
        });
        assert!(mia.holds().is_none() && mia.ready() == Some((1, &*lock)));
        assert!(!mia.opens(1, "other") && !mia.opens(2, "yes") && !mia.opens(1, ""));
        assert!(mia.opens(1, "yes"));
        // Nor with that once the offer is over.
        let mut late = mia.clone();
        late.take(&Step::Forgot { lock });
        assert!(!late.opens(1, "yes"));
        mia.take(&Step::Held(place(1, 1, "yes")));
        assert!(mia.holds().unwrap().turn == 1 && mia.at().is_none() && mia.ready().is_none());
        assert!(mia.is_news(&place(3, 0, "")) && !mia.is_news(&place(1, 0, "")));
    }

    #[test]
    fn whoever_passed_it_on_brings_the_pass_until_its_known() {
        let mut owner = Turns::new(true);
        assert_eq!(owner.holds().unwrap().turn, 0);
        owner.take(&Step::Passed(place(1, 1, "a")));
        assert_eq!(owner.brings().unwrap().turn, 1);
        // While it's asked for back it still knows where that is.
        let mut asks = owner.clone();
        asks.take(&Step::Offered {
            turn: 2,
            lock: hashed("b"),
        });
        assert!(asks.at().unwrap().turn == 1 && asks.ready().is_some() && asks.holds().is_none());
        owner.take(&Step::Known);
        assert!(owner.brings().is_none() && owner.at().unwrap().turn == 1);
        assert!(owner.is_news(&place(2, 2, "")) && !owner.is_news(&place(1, 1, "")));
        owner.take(&Step::Heard(place(3, 2, "")));
        assert!(!owner.is_news(&place(2, 1, "")) && owner.at().unwrap().turn == 3);
    }

    #[test]
    fn only_whoever_had_it_can_say_where_it_went() {
        // The owner passed turn 1 to Mia (1), who passed it to Tom (2), and he to Lee (3).
        let (tom, lee) = (signed(1, 2, 2), signed(2, 3, 3));
        let said = |turn, to, signed: &[&Signed]| Place {
            signed: signed.iter().copied().cloned().collect(),
            ..place(turn, to, "")
        };
        let ok = |place: &Place| knows(&[had(1, 1)]).check("s", place, id).is_some();
        assert!(ok(&said(3, 3, &[&tom, &lee])) && ok(&said(2, 2, &[&tom])));
        // The owner may know more of it already.
        let later = knows(&[had(2, 2)]);
        assert!(later.check("s", &said(3, 3, &[&tom, &lee]), id).is_some());
        // Sam (4) can't: not on his own word, nor with what the others signed.
        let (sam, after) = (signed(4, 2, 4), signed(4, 4, 4));
        for bad in [
            said(2, 4, &[&sam]),
            said(2, 4, &[&tom]),
            said(2, 4, &[]),
            said(1, 4, &[]),
            said(4, 4, &[&tom, &lee, &after]),
            said(3, 3, &[&lee]),
            said(3, 3, &[&lee, &tom]),
            said(4, 3, &[&tom, &lee]),
            said(3, 4, &[&tom, &lee]),
        ] {
            assert!(!ok(&bad), "{bad:?}");
        }
        let place = said(2, 2, &[&tom]);
        assert!(knows(&[had(1, 1)]).check("other", &place, id).is_none());
    }

    /// Someone who knows these, and the owner (0).
    fn knows(at: &[Had]) -> Known {
        Known {
            owners: vec![key(0).public()],
            at: at.to_vec(),
            chain: Vec::new(),
        }
    }

    fn roster(of: usize, turn: u64, who: &[usize]) -> Roster {
        let voter = |n: &usize| Voter {
            id: key(*n).public(),
            to: key(*n).public().to_string(),
            first: format!("first {n}"),
        };
        let who = who.iter().map(voter).collect();
        Roster::new(&key(of), "s", turn, 1, who, "notes".into())
    }

    /// `to` goes on with `turn`, with votes of these.
    fn voted(to: usize, turn: u64, roster: &Roster, by: &[usize]) -> Signed {
        let votes = by.iter().map(|n| {
            let vote = vote(&key(*n), "s", roster.turn, turn, &key(to).public());
            (key(*n).public(), vote)
        });
        Signed::voted(&key(to), "s", turn, roster.clone(), votes.collect())
    }

    #[test]
    fn turns_go_up_in_three_parts() {
        let others = others_turn(3, u32::MAX).unwrap();
        assert!(others > handed(3).unwrap() && others < owners_turn(3).unwrap());
        assert!(is_others_turn(3, others) && !is_others_turn(others, others));
        assert_eq!(owners_turn(others), owners_turn(0));
        assert_ne!(others_turn(3, 8), others_turn(3, 16));
        assert!(others_turn(others, 0).unwrap() > others);
        let last_of_others = LAST_OF_OTHERS << OTHERS;
        assert_eq!(
            (others_turn(last_of_others, 1), handed(LAST_HANDED)),
            (None, None)
        );
        assert!(owners_turn(last_of_others).is_some());
        assert_eq!(owners_turn(LAST_OF_OWNERS << OWNERS), None);
        assert!(owners_turn((LAST_OF_OWNERS - 1) << OWNERS).unwrap() < 1 << 53);
    }

    /// Mia (1) had turn 1 and is lost. Of her, Tom (2), Lee (3), Kim (4) and Sam (5), three can go on.
    #[test]
    fn others_go_on_only_with_the_votes_of_more_than_half() {
        let mia = knows(&[had(1, 1)]);
        let all = roster(1, 1, &[1, 2, 3, 4, 5]);
        let turn = others_turn(1, 7).unwrap();
        let said = |turn: u64, signed: Signed| Place {
            signed: vec![signed],
            ..place(turn, 2, "")
        };
        let ok = |s: Signed| mia.check("s", &said(turn, s), id).is_some();
        assert!(ok(voted(2, turn, &all, &[3, 4])) && ok(voted(2, turn, &all, &[3, 4, 5])));
        // Two aren't enough, nor is one twice, his own again, the holder's, or someone's who isn't in it.
        for few in [&[3][..], &[3, 3], &[3, 2], &[3, 1], &[3, 6], &[]] {
            assert!(!ok(voted(2, turn, &all, few)), "{few:?}");
        }
        // Votes for someone else, for another turn, or in another session.
        let mut other = voted(3, turn, &all, &[4, 5]);
        other.to = key(2).public();
        assert!(!ok(other));
        let mut later = voted(2, turn, &all, &[3, 4]);
        later.turn += 1;
        assert!(!ok(later));
        let good = said(turn, voted(2, turn, &all, &[3, 4]));
        assert!(mia.check("t", &good, id).is_none());
        // A roster somebody made up, or changed.
        assert!(!ok(voted(2, turn, &roster(2, 1, &[2, 3]), &[3])));
        let mut fewer = all.clone();
        fewer.who.truncate(3);
        assert!(!ok(voted(2, turn, &fewer, &[3])));
        // From another turn than hers, or to one that isn't the next of the others.
        assert!(knows(&[had(2, 1)]).check("s", &good, id).is_none());
        for wrong in [2, owners_turn(1).unwrap(), others_turn(turn, 1).unwrap()] {
            let place = said(wrong, voted(2, wrong, &all, &[3, 4]));
            assert!(mia.check("s", &place, id).is_none(), "{wrong}");
        }
    }

    /// Lee (3) comes with more copies, and says of each that it's somewhere else.
    #[test]
    fn one_person_counts_once() {
        let mut who = roster(1, 1, &[1, 2, 3, 6, 7]).who;
        let first = who[2].first.clone();
        for copy in &mut who[3..] {
            copy.first.clone_from(&first);
        }
        let list = Roster::new(&key(1), "s", 1, 1, who, "notes".into());
        assert!(!list.is_fair() && roster(1, 1, &[1, 2, 3, 6, 7]).is_fair());
        let turn = others_turn(1, 7).unwrap();
        let place = Place {
            signed: vec![voted(3, turn, &list, &[6, 7])],
            ..place(turn, 3, "")
        };
        assert!(knows(&[had(1, 1)]).check("s", &place, id).is_none());
    }

    /// Where these links lead.
    fn after(signed: Vec<Signed>) -> Place {
        let last = signed.last().unwrap();
        Place {
            turn: last.turn,
            to: last.to.to_string(),
            signed: signed.clone(),
            ..Place::default()
        }
    }

    /// The owner (0) passed it to Mia (1), got it back, and removed her. She has the key of an address that had it, and of
    /// others that she made up (6, 7).
    #[test]
    fn what_was_signed_before_someone_was_removed_is_just_old() {
        let (to_mia, back) = (signed(0, 1, 1), signed(1, 2, 0));
        let removed = owners_turn(2).unwrap();
        let own = Signed::owners(&key(0), "s", removed, Vec::new(), None);
        let mine = roster(1, 1, &[1, 6, 7]);
        let turn = others_turn(1, 7).unwrap();
        let before = after(vec![to_mia.clone(), back]);
        let owner = Known {
            at: after(vec![own]).known(id),
            ..knows(&[])
        };
        for lie in [
            after(vec![to_mia.clone(), signed(1, 2, 6), signed(6, 3, 7)]),
            after(vec![to_mia, voted(6, turn, &mine, &[7])]),
        ] {
            assert!(owner.check("s", &lie, id).is_none());
            assert!(!owner.was_in("s", key(6).public(), Some(&lie), None, id));
            // Someone who hasn't heard of that has no way to tell.
            assert!(knows(&before.known(id)).check("s", &lie, id).is_some());
        }
        // Nor does a list from before that show anything, hers or the owner's.
        for list in [&mine, &roster(0, 0, &[0, 1, 2])] {
            assert!(!owner.was_in("s", key(1).public(), None, Some(list), id));
        }
        let new = roster(0, removed, &[0, 2]);
        assert!(owner.was_in("s", key(2).public(), None, Some(&new), id));
    }

    /// Someone puts a link of their own into a place that's true. It leads nowhere, so nothing is made of it.
    #[test]
    fn only_the_links_that_lead_there_are_kept() {
        let (to_mia, to_tom) = (signed(0, 1, 1), signed(1, 2, 2));
        let planted = signed(7, 1, 7);
        let place = Place {
            signed: vec![planted, to_mia.clone(), to_tom.clone()],
            ..place(2, 2, "")
        };
        let good = knows(&[]).check("s", &place, id).unwrap();
        assert_eq!(good.signed, [to_mia, to_tom]);
        assert!(!good.known(id).contains(&had(1, 7)));
        assert!(!knows(&[]).was_in("s", key(7).public(), Some(&place), None, id));
        assert!(knows(&[]).was_in("s", key(1).public(), Some(&place), None, id));
    }

    /// Tom knows where Mia had it from. What he makes of what she says can be followed from the owner on.
    #[test]
    fn what_someone_checked_before_goes_in_front() {
        let to_mia = signed(0, 1, 1);
        let tom = Known {
            chain: vec![to_mia.clone()],
            ..knows(&[had(1, 1)])
        };
        let next = after(vec![signed(1, 2, 3)]);
        assert!(knows(&[]).check("s", &next, id).is_none());
        let good = tom.check("s", &next, id).unwrap();
        assert_eq!(good.signed[0], to_mia);
        assert!(knows(&[]).check("s", &good, id).is_some());
    }

    #[test]
    fn the_owner_goes_on_alone_and_nobody_else_does() {
        let turn = owners_turn(others_turn(1, 7).unwrap()).unwrap();
        let alone = |who: usize| {
            let others = vec!["mia".to_owned()];
            Signed::owners(&key(who), "s", turn, others, None)
        };
        let ok = |place: &Place| knows(&[]).check("s", place, id).is_some();
        assert!(ok(&after(vec![alone(0)])) && !ok(&after(vec![alone(2)])));
        // From there it's handed on as ever, whatever anyone knew before.
        let next = after(vec![alone(0), signed(0, turn + 1, 3)]);
        assert!(ok(&next) && knows(&[had(1, 4)]).check("s", &next, id).is_some());
        // Who the owner passes it to is what they say, for anyone who knows them.
        let passed = after(vec![signed(0, 1, 3)]);
        let other = Place {
            turn: 2,
            ..passed.clone()
        };
        assert!(ok(&passed) && !ok(&other));
    }

    /// Lee joined over the internet and knows the owner by that address (0), but it's signed by the one for the network (5).
    #[test]
    fn the_owner_is_known_by_either_address() {
        let both = Keys::new([key(0), key(5)], id);
        let turn = owners_turn(0).unwrap();
        let by = |pair| after(vec![Signed::owners(&key(5), "s", turn, Vec::new(), pair)]);
        let lee = knows(&[]);
        assert!(lee.check("s", &by(both.pair()), id).is_some());
        assert!(lee.check("s", &by(None), id).is_none());
        // The same for their list. Someone else can't make a pair of the owner's address and their own.
        let list = |pair| roster(5, turn, &[5, 2, 3]).owners(pair);
        let next = others_turn(turn, 7).unwrap();
        let went = |pair| after(vec![voted(2, next, &list(pair), &[3])]);
        assert!(lee.check("s", &went(both.pair()), id).is_some());
        let mut lie = Keys::new([key(5), key(6)], id).pair().unwrap();
        assert!(lee.check("s", &went(Some(lie.clone())), id).is_none());
        lie.ids[1] = key(0).public();
        assert!(lee.check("s", &went(Some(lie)), id).is_none());
    }

    #[test]
    fn an_address_is_only_whose_who_signs_that() {
        let mia = Keys::new([key(1)], id);
        let to = key(1).public().to_string();
        let by = mia.is_at("s", "mia", &to).unwrap();
        assert!(is_at(&key(1).public(), &by, "s", "mia", &to));
        // Not for another copy, session or address.
        assert!(!is_at(&key(1).public(), &by, "s", "tom", &to));
        assert!(!is_at(&key(1).public(), &by, "t", "mia", &to));
        assert!(mia
            .is_at("s", "mia", &key(2).public().to_string())
            .is_none());
    }

    /// Two sides go on without Mia. Each knows her turn, so each follows the other's proof, however far that got.
    #[test]
    fn two_sides_that_went_on_can_prove_it_to_each_other() {
        let all = roster(1, 1, &[1, 2, 3]);
        let (one, two) = (others_turn(1, 80).unwrap(), others_turn(1, 160).unwrap());
        let tom = after(vec![voted(2, one, &all, &[3])]);
        let lee = after(vec![voted(3, two, &all, &[2]), signed(3, two + 1, 4)]);
        assert!(knows(&tom.known(id)).check("s", &lee, id).is_some());
        assert!(knows(&[had(one, 2)]).check("s", &lee, id).is_none());
    }

    #[derive(Clone, Debug)]
    enum Do {
        /// The holder offers the next turn to someone.
        Offer(usize),
        /// They wrote it down, if the holder hasn't asked anyone else since.
        Answer,
        /// The offer is over, whatever became of the answer. They hear it, or don't.
        Void(bool),
        /// Someone hears one of the places that were ever said, however old, from whoever.
        Hear(usize, prop::sample::Index),
        /// Someone's Writan stops, and starts from its file.
        Restart(usize),
    }

    fn doing() -> impl Strategy<Value = Do> {
        prop_oneof![
            2 => (0..4usize).prop_map(Do::Offer),
            2 => Just(Do::Answer),
            1 => any::<bool>().prop_map(Do::Void),
            3 => (0..4usize, any::<prop::sample::Index>()).prop_map(|(who, which)| Do::Hear(who, which)),
            1 => (0..4usize).prop_map(Do::Restart),
        ]
    }

    struct World {
        files: Vec<Vec<Step>>,
        now: Vec<Turns>,
        /// Who held each turn.
        served: Vec<usize>,
        /// What was said aloud: only places whose turn was passed on, on disk.
        said: Vec<Place>,
        /// Who offers it to whom, and where that is.
        offer: Option<(usize, usize, Place)>,
    }

    impl World {
        fn write(&mut self, who: usize, step: Step) {
            self.now[who].take(&step);
            self.files[who].push(step);
        }

        fn hear(&mut self, who: usize, place: &Place) {
            if self.now[who].opens(place.turn, &place.pass) {
                assert_eq!(self.served.len() as u64, place.turn, "in order, and once");
                self.served.push(who);
                self.write(who, Step::Held(place.clone()));
            } else if who == 0 && self.now[who].is_news(place) {
                let at = self.now[who].at().expect("the owner passed it on");
                let from = [(at.turn, id(&at.to).unwrap())];
                let proven = knows(&from).check("s", place, id).is_some();
                assert!(proven, "it's true, so it's proven");
                self.write(who, Step::Heard(place.clone()));
            }
        }

        fn step(&mut self, n: usize, it: Do) {
            match it {
                Do::Offer(to) => {
                    let holder = self.now.iter().position(|t| t.holds().is_some());
                    let Some(from) = holder.filter(|&h| h != to) else {
                        return;
                    };
                    let held = self.now[from].holds().unwrap().clone();
                    let mut place = place(held.turn + 1, to, &format!("pass {n}"));
                    // The owner starts anew: they know where they passed it to.
                    if from != 0 {
                        place.signed = held.signed;
                        let next = signed(from, place.turn, to);
                        place.signed.push(next);
                    }
                    let (turn, lock) = (place.turn, hashed(&place.pass));
                    self.write(to, Step::Offered { turn, lock });
                    self.offer = Some((from, to, place));
                }
                Do::Answer => {
                    if let Some((from, _, place)) = self.offer.take() {
                        self.write(from, Step::Passed(place.clone()));
                        self.said.push(place);
                    }
                }
                Do::Void(heard) => {
                    let offer = self.offer.take().filter(|_| heard);
                    if let Some((_, to, place)) = offer {
                        let lock = hashed(&place.pass);
                        self.write(to, Step::Forgot { lock });
                    }
                }
                Do::Hear(who, which) => {
                    if !self.said.is_empty() {
                        let place = which.get(&self.said).clone();
                        self.hear(who, &place);
                    }
                }
                Do::Restart(who) => {
                    assert_eq!(Turns::of(who == 0, &self.files[who]), self.now[who]);
                    // The holder forgets who it asked, and still holds the turn.
                    self.offer.take_if(|(from, ..)| *from == who);
                }
            }
        }
    }

    proptest! {
        #![proptest_config(ProptestConfig { failure_persistence: None, cases: 2000, ..ProptestConfig::default() })]

        /// Four computers in any order of all that. A turn has one holder ever, no turn begins before the one before it is
        /// over, and in the end the last pass gets to whoever it's for, and the owner knows where that is.
        #[test]
        fn a_turn_has_one_holder_and_nobody_goes_back(all in prop::collection::vec(doing(), 1..60)) {
            let mut world = World {
                files: vec![Vec::new(); 4],
                now: (0..4).map(|i| Turns::new(i == 0)).collect(),
                served: vec![0],
                said: Vec::new(),
                offer: None,
            };
            for (n, it) in all.into_iter().enumerate() {
                world.step(n, it);
                let holders = world.now.iter().filter(|t| t.holds().is_some()).count();
                prop_assert!(holders <= 1);
                // When nobody does, one knows that it has to bring someone the pass.
                let last = world.said.last();
                prop_assert!(holders == 1 || world.now.iter().any(|t| t.brings() == last));
            }
            for place in world.said.clone() {
                (0..4).for_each(|who| world.hear(who, &place));
            }
            let holder = world.now.iter().position(|t| t.holds().is_some());
            let holder = holder.expect("someone has it");
            prop_assert_eq!(world.served.last(), Some(&holder));
            let at = world.now[0].at().map(|at| at.to.clone());
            prop_assert_eq!(at, (holder != 0).then(|| key(holder).public().to_string()));
        }
    }

    #[test]
    fn whoever_went_on_can_lack_what_was_there() {
        let last = |n: u64| (n, format!("h{n}"));
        // 1 had it in turn 1, for the owner 0, and had 5 changes then.
        let roster = roster(1, 1, &[1, 2, 3]);
        let on = others_turn(1, 7).unwrap();
        let went = |links: Vec<Signed>| Place {
            signed: links,
            ..place(on, 2, "")
        };
        let theirs = |n| voted(2, on, &roster, &[3]).after(last(n));
        let first = || signed(0, 1, 1);
        assert!(!went(vec![first(), theirs(5)]).lacks(1, &last(5)));
        assert!(went(vec![first(), theirs(4)]).lacks(1, &last(5)));
        // They can only have more when 1's disk lost some, and then it's not clear what those are.
        assert!(went(vec![first(), theirs(6)]).lacks(1, &last(5)));
        // Whoever has it from them has everything too, but not whoever goes on without them.
        let handed = signed(2, on + 1, 3);
        assert!(!went(vec![first(), theirs(5), handed.clone()]).lacks(1, &last(5)));
        assert!(went(vec![theirs(4), handed]).lacks(1, &last(5)));
        // The owner can have more changes that are others.
        let alone = owners_turn(1).unwrap();
        let owners = |n| Signed::owners(&key(0), "s", alone, Vec::new(), None).after(last(n));
        assert!(!went(vec![owners(5)]).lacks(1, &last(5)));
        assert!(
            went(vec![owners(4)]).lacks(1, &last(5)) && went(vec![owners(6)]).lacks(1, &last(5))
        );
        // Nothing says what they had, or 1 had nothing.
        assert!(
            went(vec![signed(0, alone + 1, 3)]).lacks(1, &last(5))
                && went(Vec::new()).lacks(1, &last(5))
        );
        assert!(!went(vec![owners(0)]).lacks(1, &(0, "epoch".into())));
    }

    /// Or whoever sees the owner's in one could come to another as them.
    #[test]
    fn a_seat_is_only_good_for_one_document_and_turn() {
        let mia = Keys::new([key(0)], id);
        let seat = mia.seat_there("a", 0, "");
        assert_eq!(seat, mia.seat_there("a", 0, ""));
        for other in [mia.seat_there("b", 0, ""), mia.seat_there("a", 1, "")] {
            assert_ne!(seat, other);
        }
        assert_ne!(seat, Keys::new([key(1)], id).seat_there("a", 0, ""));
    }
}
