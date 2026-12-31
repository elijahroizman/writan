//! Going on with a session whose holder is gone without a word: a crash, a dead battery, no network. See
//! `docs/internals/going-on.md`.
//!
//! Everyone in it has a list of who counts (`roster.rs`). Whoever hasn't reached the holder for a minute asks all the others
//! ([`Ask`]). Those who lost it too vote for whoever joined first, and with more than half of who counts someone goes on, in
//! a later turn (`turns.rs`). The document's owner doesn't need any votes.
//!
//! **Nothing is lost if this decides wrong.** The holder can still be there for others, or two groups can go on at once. The
//! later turn stays, and the others bring what they have (`docs/internals/two-histories.md`). So all of this is only about
//! when it's sensible, and none of it has to be on disk.
//!
//! Times are the wall clock's, in milliseconds: it goes on while a computer sleeps, and the votes from before are over then.

use std::collections::{BTreeMap, HashMap};
use std::time::{SystemTime, UNIX_EPOCH};

use iroh::{EndpointId, Signature};
use serde::{Deserialize, Serialize};

use super::relay::{Next, Offer, Ways};
use super::store::Note;
use super::turns::{
    is_others_turn, is_vote, others_turn, owners_turn, vote, Id, Keys, Known, Place, Roster,
    Signed, Voter,
};

/// How long the holder has to be out of reach before anyone goes on. A short break in someone's network isn't worth it.
pub const PATIENCE: u64 = 60_000;
/// How long an owner waits for their own document at most, once they're in it or while they can't get in, before they have it
/// again whatever whoever has it does or says. Normally that takes a second or two.
const AT_MOST: u64 = 3 * 60_000;
/// For how long only whoever joined first goes on. If they can't, it's anyone, at random times.
const IN_ORDER: u64 = 30_000;
/// How long before someone else may.
const LET: u64 = 45_000;
/// How often the others are asked, in the first minutes, and then. By then most of them are gone too, or it can't be.
const EVERY: u64 = 5_000;
const OFTEN: u64 = 5 * 60_000;
const SELDOM: u64 = 30_000;
/// After this long without a look the computer slept. Its network takes a moment too, so everything starts anew.
const SLEPT: u64 = 90_000;
/// How long a vote counts, and how long someone doesn't vote for anyone else.
const COUNTS: u64 = 10_000;

/// The time, as everything here goes by it.
pub fn now() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH);
    since.map_or(0, |t| t.as_millis() as u64)
}

/// Someone lost the holder of the turn `from`, and would go on with another.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
pub struct Ask {
    pub session: String,
    pub from: u64,
    pub turn: u64,
    /// The latest they know of who counts. The document's owner may not have it.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next: Option<Next>,
}

/// That, and whom to ask it.
#[derive(Serialize, Clone, Debug)]
pub struct Asks {
    pub ask: Ask,
    /// This computer's own address.
    pub me: EndpointId,
    /// By their addresses, and the invites to them. Whoever had it is one of them.
    pub others: Vec<(EndpointId, String)>,
}

/// What someone who's asked knows.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Answer {
    /// They have the holder, or lost it only just now. Or they know nothing of it.
    No,
    /// They have it themselves.
    Here,
    /// They lost it too. With their vote, if whoever asks is the one they'd have go on, and what they know of who counts, if
    /// that's later.
    Lost(Option<Signature>, Option<Box<Next>>),
    /// It's there by now.
    There(Place),
}

/// Who goes on, and how.
#[derive(Clone, Debug, PartialEq)]
pub struct Goes {
    pub session: String,
    /// Which copy it goes on from.
    pub copy: String,
    pub place: Place,
    /// What they go on with, besides their copy. None for the owner, who has it.
    pub offer: Option<(Next, Voter)>,
    /// The seats that others got before the last turn, and may still come with.
    pub others: Vec<Note>,
}

impl Goes {
    /// For the session's file, with where their copy is.
    pub fn offer(&self, client: &str, at: (u64, String)) -> Option<Offer> {
        let (next, me) = self.offer.as_ref()?;
        let mut offer = next.offer(&self.session, self.place.turn, me, client, at);
        // Not of someone who was removed since.
        let others = self.others.iter().filter(|n| match n {
            Note::Guest {
                first: Some(first), ..
            } => !next.is_removed(first),
            _ => false,
        });
        offer.notes.extend(others.cloned());
        Some(offer)
    }
}

/// How this computer is a guest in a session.
#[derive(Clone, Debug, Default)]
pub struct Guest {
    /// Its copy, by the id in Shared with me.
    pub copy: String,
    /// The invite to the document's owner, when that's this computer, and the owner's address.
    pub own: Option<String>,
    pub owner: Option<EndpointId>,
    /// How others reach it for that.
    pub ways: Ways,
    /// Where it was as far as this computer's own file knew when it began.
    pub from: Option<Place>,
}

struct Watch {
    guest: Guest,
    /// Since when it hasn't been connected to the holder.
    since: Option<u64>,
    next: Option<Next>,
    /// The links that led to whoever said that, as far as this computer could check them (`Known::check`).
    chain: Vec<Signed>,
    /// The seats it had for whoever would go on, by the turn that would be lost, and everyone's then, as the notes say.
    seats: BTreeMap<u64, String>,
    others: Vec<Note>,
    /// The turn it would go on with, and the votes for that, with when they came.
    turn: Option<u64>,
    votes: HashMap<EndpointId, (Signature, u64)>,
    /// Whom it voted for last, and when.
    gave: Option<(EndpointId, u64)>,
    /// When whoever had it said last that they do.
    there: Option<u64>,
    /// When it asked again last after [`IN_ORDER`], and when it does next.
    next_try: Option<u64>,
    /// Since when its owner has been in it as a guest.
    got_in: Option<u64>,
    /// Where the session is by now, as someone proved, and since when that's been tried.
    at: Option<Place>,
    tried: Option<u64>,
}

/// Those sessions, by their ids.
pub struct Lost {
    keys: Keys,
    id: Id,
    /// When it was last looked whether there's something to do.
    looked: u64,
    all: HashMap<String, Watch>,
}

impl Lost {
    pub fn new(keys: Keys, id: Id) -> Lost {
        Lost {
            keys,
            id,
            looked: 0,
            all: HashMap::new(),
        }
    }

    /// This computer is a guest in a session, or tries to be. `next` is what it knew of who counts when it was in it last.
    pub fn watch(&mut self, session: &str, guest: Guest, next: Option<Next>, now: u64) {
        let from = guest.from.clone();
        let watch = self.all.entry(session.to_owned()).or_insert_with(|| Watch {
            guest,
            since: Some(now),
            next: None,
            chain: Vec::new(),
            seats: BTreeMap::new(),
            others: Vec::new(),
            turn: None,
            votes: HashMap::new(),
            gave: None,
            there: None,
            next_try: None,
            got_in: None,
            at: None,
            tried: None,
        });
        if turn_of(&from) > turn_of(&watch.guest.from) {
            watch.guest.from = from;
        }
        if let Some(next) = next {
            watch.take(session, next, self.id);
        }
    }

    /// Its document closed.
    pub fn forget(&mut self, session: &str) {
        self.all.remove(session);
    }

    /// None of them is open any more.
    pub fn clear(&mut self) {
        self.all.clear();
    }

    /// How others have to be able to reach this computer for them.
    pub fn ways(&self) -> Ways {
        let all = self.all.values().map(|w| w.guest.ways);
        all.fold(Ways::default(), |all, w| Ways {
            internet: all.internet || w.internet,
            nearby: all.nearby || w.nearby,
        })
    }

    pub fn ways_of(&self, session: &str) -> Option<Ways> {
        self.all.get(session).map(|w| w.guest.ways)
    }

    /// The holder says who counts.
    pub fn hears(&mut self, session: &str, next: Next) {
        if let Some(watch) = self.all.get_mut(session) {
            watch.take(session, next, self.id);
        }
    }

    /// The connection to the holder is there, or isn't any more.
    pub fn is_connected(&mut self, session: &str, there: bool, now: u64) {
        if let Some(watch) = self.all.get_mut(session) {
            watch.since = (!there).then(|| watch.since.unwrap_or(now));
            watch.next_try = None;
            if there {
                watch.got_in = watch.got_in.or(Some(now));
                (watch.turn, watch.at, watch.tried) = (None, None, None);
                watch.votes.clear();
            }
        }
    }

    /// The holder itself says that it passed the session on.
    pub fn is_moved(&mut self, session: &str, place: &Place) {
        if place.seat.is_empty() {
            // Others went on without it, and it doesn't know this person's seat there.
            self.is_told(session, place);
            return;
        }
        if let Some(watch) = self.all.get_mut(session) {
            if watch.at.as_ref().is_none_or(|at| at.turn < place.turn) {
                // It's the holder's to say. But nobody else is told more than what's proven.
                let proven = watch.known(self.id).check(session, place, self.id);
                let place = proven.unwrap_or_else(|| Place {
                    signed: Vec::new(),
                    ..place.clone()
                });
                watch.goes_to(place);
            }
        }
    }

    /// Where a session is by now, as far as this computer knows, with its seat there. Not when it has none, as it was away
    /// when whoever has it got it: someone else knows then.
    pub fn at(&self, session: &str) -> Option<&Place> {
        let watch = self.all.get(session)?;
        let owner = watch.guest.owner;
        let is_owners = |at: &Place| owner.is_some() && (self.id)(&at.to) == owner;
        let at = watch.at.as_ref()?;
        Some(at).filter(|at| !at.seat.is_empty() || is_owners(at))
    }

    /// The latest turn of a session that this computer can prove, for whoever it comes to, who may still have an earlier
    /// one.
    pub fn latest(&self, session: &str) -> Option<Place> {
        let watch = self.all.get(session)?;
        let next = watch.next.as_ref();
        let last = next.and_then(|n| {
            n.roster.as_ref()?;
            Some(Place {
                turn: n.turn,
                to: n.to.clone(),
                signed: watch.chain.clone(),
                ..Place::default()
            })
        });
        let at = watch.at.clone().map(|at| Place {
            seat: String::new(),
            pass: String::new(),
            ..at
        });
        last.into_iter().chain(at).max_by_key(|p| p.turn)
    }

    /// What's known here of where a session was.
    pub fn knows(&self, session: &str) -> Known {
        let Some(w) = self.all.get(session) else {
            return Known::default();
        };
        w.known(self.id)
    }

    /// When to look again whether there's something to do, in milliseconds. `None` while every holder is there.
    pub fn next_look(&self, now: u64) -> Option<u64> {
        let owns = |w: &Watch| w.got_in.filter(|_| w.guest.own.is_some());
        let since = self.all.values().filter_map(|w| w.since.or(owns(w)));
        let is_new = now.saturating_sub(since.max()?) < OFTEN;
        Some(if is_new { EVERY } else { SELDOM })
    }

    /// Someone says where a session is. Whether that's news, and proven.
    pub fn is_told(&mut self, session: &str, place: &Place) -> bool {
        let id = self.id;
        self.all
            .get_mut(session)
            .is_some_and(|w| w.is_told(session, place, id))
    }

    /// Whom to ask now, and what: for each session, those who count.
    pub fn asks(&mut self, random: impl Fn() -> u32, now: u64) -> Vec<Asks> {
        let mut all = Vec::new();
        let looked = std::mem::replace(&mut self.looked, now);
        let slept = looked > 0 && now.saturating_sub(looked) > SLEPT;
        for (session, w) in &mut self.all {
            if slept {
                (w.since, w.got_in) = (w.since.and(Some(now)), w.got_in.and(Some(now)));
                (w.tried, w.next_try) = (None, None);
            }
            w.tried = w.at.as_ref().and(w.tried.or(Some(now)));
            if !w.is_lost(PATIENCE, now) {
                continue;
            }
            let holder = |invite: &String| Some(((self.id)(invite)?, invite.clone()));
            if let Some(own) = &w.guest.own {
                // The owner needs nobody, unless it's still there.
                let ask = Ask {
                    session: session.clone(),
                    from: w.last_turn(),
                    turn: w.last_turn(),
                    next: None,
                };
                all.extend((self.id)(own).map(|me| Asks {
                    ask,
                    me,
                    others: w.holder().as_ref().and_then(holder).into_iter().collect(),
                }));
                continue;
            }
            // Whoever voted for someone else leaves it to them for now. Two who ask at once would keep each other's votes from
            // them for ever.
            let gave = w
                .gave
                .is_some_and(|(_, at)| now.saturating_sub(at) < COUNTS);
            if gave || w.at.is_some() {
                continue;
            }
            if !w.is_in_order(now) {
                let next = |least: u64| now + least + u64::from(random()) % 20_000;
                let is_due = *w.next_try.get_or_insert_with(|| next(0)) <= now;
                if !is_due {
                    continue;
                }
                w.next_try = Some(next(COUNTS));
            }
            let there = w.is_there(now);
            let Some((next, me)) = w.me(&self.keys) else {
                continue;
            };
            let turn = w.turn.filter(|t| is_others_turn(next.turn, *t));
            let Some(turn) = turn.or_else(|| others_turn(next.turn, random())) else {
                continue;
            };
            let roster = next.roster.as_ref().expect("it has this computer");
            let others = roster.who.iter().filter(|v| v.id != me.id);
            // While whoever has it says so, there's nothing to vote about.
            let others = others.filter(|v| !there || v.id == roster.of);
            all.push(Asks {
                ask: Ask {
                    session: session.clone(),
                    from: next.turn,
                    turn,
                    next: Some(next.clone()),
                },
                me: me.id,
                others: others.map(|v| (v.id, v.to.clone())).collect(),
            });
            w.turn = Some(turn);
        }
        all
    }

    /// Someone asks (`from` is their address).
    pub fn is_asked(&mut self, ask: &Ask, from: EndpointId, now: u64) -> Answer {
        let asked = self.all.get_mut(&ask.session).zip(ask.next.as_ref());
        // Whoever had it told this computer just now that they still do.
        let asked = asked.filter(|(w, _)| !w.is_there(now));
        let Some((w, theirs)) = asked else {
            return Answer::No;
        };
        if let Some(at) = &w.at {
            // They have a seat of their own there.
            return Answer::There(Place {
                seat: String::new(),
                ..at.clone()
            });
        }
        let Some((mine, _)) = w.me(&self.keys) else {
            return Answer::No;
        };
        if mine.turn != theirs.turn {
            return Answer::No;
        }
        let of = |n: &Next| n.roster.as_ref().map(|r| (r.of, r.n));
        let same = of(mine).zip(of(theirs)).is_some_and(|(a, b)| a.0 == b.0);
        if same && of(theirs) > of(mine) && theirs.is_signed(&ask.session) {
            let newer = mine.newer(theirs);
            w.take(&ask.session, newer, self.id);
        }
        if !same || !w.is_lost(LET, now) {
            return Answer::No;
        }
        let Some((next, me)) = w.me(&self.keys) else {
            return Answer::No;
        };
        let roster = next.roster.as_ref().expect("it has this computer");
        // They left meanwhile, or were removed.
        let Some(theirs_there) = roster.place_of(&from) else {
            return Answer::No;
        };
        let later = (of(next) > of(theirs)).then(|| {
            // Without this person's own seat.
            let seat = String::new();
            Box::new(Next {
                seat,
                ..next.clone()
            })
        });
        // Whoever joined first goes on, of those who are there. That's them, or else they'd hear from someone before them. If
        // that doesn't work out it can be anyone.
        let is_before = roster.place_of(&me.id).is_some_and(|me| theirs_there < me);
        let is_next_up = is_before || !w.is_in_order(now);

        let gave = w
            .gave
            .is_some_and(|(to, at)| to != from && now.saturating_sub(at) < COUNTS);
        let is_next = is_others_turn(next.turn, ask.turn);
        let key = self
            .keys
            .of(&me.id)
            .filter(|_| is_next_up && !gave && is_next && w.guest.own.is_none());
        let vote = key.map(|key| vote(key, &ask.session, next.turn, ask.turn, &from));
        if vote.is_some() {
            w.gave = Some((from, now));
        }
        Answer::Lost(vote, later)
    }

    /// What `from` answered, who was asked at `now`. Whether it's known by now that it's somewhere else.
    pub fn is_answered(&mut self, ask: &Ask, from: EndpointId, answer: Answer, now: u64) -> bool {
        let id = self.id;
        let Some(w) = self.all.get_mut(&ask.session) else {
            return false;
        };
        match answer {
            Answer::No => {}
            Answer::Here => w.there = Some(now),
            Answer::There(place) => return w.is_told(&ask.session, &place, id),
            Answer::Lost(vote, later) => {
                let mine = w.next.as_ref();
                let of = |n: &Next| n.roster.as_ref().map(|r| (r.of, r.n));
                let later = later.filter(|l| {
                    let known = mine.and_then(of).zip(of(l));
                    let is_later =
                        known.is_some_and(|(mine, theirs)| mine.0 == theirs.0 && mine.1 < theirs.1);
                    is_later && l.turn == ask.from && l.is_signed(&ask.session)
                });
                if let Some((mine, later)) = mine.zip(later) {
                    let newer = mine.newer(&later);
                    w.take(&ask.session, newer, id);
                }
                let me = w.me(&self.keys).map(|(_, me)| me.id);
                let good = vote.zip(me).filter(|(vote, me)| {
                    w.turn == Some(ask.turn)
                        && is_vote(vote, &from, &ask.session, ask.from, ask.turn, me)
                });
                if let Some((vote, _)) = good {
                    w.votes.insert(from, (vote, now));
                }
            }
        }
        false
    }

    /// The sessions this computer can go on with, right after everyone was asked.
    pub fn goes(&self, now: u64) -> Vec<Goes> {
        let goes = |(session, w): (&String, &Watch)| {
            let long = |since: u64, long: u64| now.saturating_sub(since) >= long;
            let goes = |place, offer, others| Goes {
                session: session.clone(),
                copy: w.guest.copy.clone(),
                place,
                offer,
                others,
            };
            let is_lost = w.is_lost(PATIENCE, now) && !w.is_there(now);
            if let Some(to) = &w.guest.own {
                let tried = w.at.is_none() || w.tried.is_some_and(|since| long(since, PATIENCE));
                let waited =
                    w.is_lost(AT_MOST, now) || w.got_in.is_some_and(|since| long(since, AT_MOST));
                if is_lost && tried || waited {
                    let place = w.as_owner(session, to, &self.keys, self.id)?;
                    return Some(goes(place, None, Vec::new()));
                }
                return None;
            }
            if w.at.is_some() || !is_lost {
                return None;
            }
            let (next, me) = w.me(&self.keys)?;
            let (roster, turn) = (next.roster.as_ref()?, w.turn?);
            let fresh = |(id, (vote, at)): (&EndpointId, &(Signature, u64))| {
                let counts = roster.place_of(id).is_some();
                (counts && now.saturating_sub(*at) < COUNTS && now >= *at).then_some((*id, *vote))
            };
            let votes: Vec<_> = w.votes.iter().filter_map(fresh).collect();
            if votes.len() + 1 < roster.needs() || !roster.is_fair() {
                return None;
            }
            let key = self.keys.of(&me.id)?;
            let mut signed = w.chain.clone();
            signed.push(Signed::voted(key, session, turn, roster.clone(), votes));
            let place = Place {
                turn,
                to: me.to.clone(),
                signed,
                name: next.name_of(&me.first),
                ..Place::default()
            };
            let offer = Some((next.clone(), me.clone()));
            Some(goes(place, offer, w.others.clone()))
        };
        self.all.iter().filter_map(goes).collect()
    }

    /// It went on with one.
    pub fn has(&mut self, session: &str) {
        self.all.remove(session);
    }
}

fn turn_of(place: &Option<Place>) -> u64 {
    place.as_ref().map_or(0, |at| at.turn)
}

impl Watch {
    fn take(&mut self, session: &str, next: Next, id: Id) {
        if self.next.as_ref().is_some_and(|n| n.turn > next.turn) {
            return;
        }
        if next.roster.is_some() {
            let place = Place {
                turn: next.turn,
                to: next.to.clone(),
                signed: next.signed.clone(),
                ..Place::default()
            };
            let proven = self.known(id).check(session, &place, id);
            self.chain = proven.map(|p| p.signed).unwrap_or_default();
        }
        if !next.seat.is_empty() {
            self.seats.insert(next.turn, next.seat.clone());
        }
        // News of where it is can come after this computer got there.
        if self.at.take_if(|at| at.turn <= next.turn).is_some() {
            self.tried = None;
        }
        if let Some(before) = self.next.take_if(|n| n.turn != next.turn) {
            self.turn = None;
            self.votes.clear();
            let seats = before.notes.into_iter();
            self.others
                .extend(seats.filter(|n| matches!(n, Note::Guest { first: Some(_), .. })));
        }
        self.next = Some(next);
    }

    fn is_lost(&self, long: u64, now: u64) -> bool {
        self.since
            .is_some_and(|since| now.saturating_sub(since) >= long)
    }

    /// Whether whoever had it said just now that they still do.
    fn is_there(&self, now: u64) -> bool {
        self.there.is_some_and(|at| now.saturating_sub(at) < COUNTS)
    }

    /// Whether whoever joined first has the first go still.
    fn is_in_order(&self, now: u64) -> bool {
        !self.is_lost(PATIENCE + IN_ORDER, now)
    }

    /// This computer in the roster, if it counts. Not in one from before a turn that it knows of.
    fn me(&self, keys: &Keys) -> Option<(&Next, &Voter)> {
        let next = self.next.as_ref();
        let next = next.filter(|n| n.turn == self.last_turn())?;
        let roster = next.roster.as_ref()?;
        let me = roster
            .who
            .iter()
            .find(|v| v.id != roster.of && keys.of(&v.id).is_some())?;
        Some((next, me))
    }

    /// Who had it, as far as this computer knows.
    fn known(&self, id: Id) -> Known {
        let own = || self.guest.from.iter().chain(&self.at);
        let mut at: Vec<_> = own().flat_map(|at| at.known(id)).collect();
        let roster = self.next.as_ref().and_then(|n| n.roster.as_ref());
        at.extend(roster.map(Roster::had));
        // The first turn was the owner's.
        at.extend(self.guest.owner.map(|owner| (0, owner)));
        let last = own().max_by_key(|at| at.turn);
        let newer = last.filter(|at| at.turn >= self.next.as_ref().map_or(0, |n| n.turn));
        Known {
            owners: self.guest.owner.into_iter().collect(),
            at,
            chain: newer.map_or(&self.chain, |at| &at.signed).clone(),
        }
    }

    /// The invite of whoever has it, or had it, as far as this computer knows.
    fn holder(&self) -> Option<String> {
        let last = || self.next.as_ref().map(|n| n.to.clone());
        let from = || self.guest.from.as_ref().map(|at| at.to.clone());
        let at = self.at.as_ref().map(|at| at.to.clone());
        at.or_else(last).or_else(from).filter(|to| !to.is_empty())
    }

    /// The last turn this computer knows of.
    fn last_turn(&self) -> u64 {
        let next = self.next.as_ref().map_or(0, |n| n.turn);
        next.max(turn_of(&self.guest.from)).max(turn_of(&self.at))
    }

    /// The owner, at `to`, has it again. It has it on its disk and knows everyone, so it needs nobody for that.
    fn as_owner(&self, session: &str, to: &str, keys: &Keys, id: Id) -> Option<Place> {
        let turn = owners_turn(self.last_turn())?;
        // Whoever has it hears of that, and those who may.
        let counted = self.next.as_ref().and_then(|n| n.roster.as_ref());
        let counted = counted.into_iter().flat_map(|r| &r.who).map(|v| &*v.to);
        let signed = self
            .guest
            .from
            .iter()
            .chain(&self.at)
            .flat_map(|at| &at.signed);
        let others = signed.flat_map(Signed::others).chain(counted);
        let mut others: Vec<String> = others.map(str::to_owned).chain(self.holder()).collect();
        others.sort_unstable();
        others.dedup();
        others.retain(|other| other != to);
        Some(Place {
            turn,
            to: to.to_owned(),
            signed: vec![Signed::owners(
                keys.of(&id(to)?)?,
                session,
                turn,
                others,
                keys.pair(),
            )],
            ..Place::default()
        })
    }

    fn is_told(&mut self, session: &str, place: &Place, id: Id) -> bool {
        let next = self.next.as_ref();
        let now = self.at.as_ref().map(|at| at.turn).or(next.map(|n| n.turn));
        if now.is_some_and(|now| place.turn <= now) {
            return false;
        }
        let Some(place) = self.known(id).check(session, place, id) else {
            return false;
        };
        let (lost, hop) = place.hop(self.guest.owner);
        // Or an earlier one, which whoever has it may know from when they both were there.
        let seat = lost.and_then(|turn| Some(self.seats.range(..=turn).next_back()?.1.clone()));
        let seat = seat.unwrap_or_default();
        self.goes_to(Place { seat, ..hop });
        true
    }

    /// It's there by now, and gets its time. Not a second time when that was known already, as others who look for it come by
    /// and say so.
    fn goes_to(&mut self, place: Place) {
        let is_new = place.turn > self.last_turn();
        self.tried = self.tried.or(self.since).filter(|_| !is_new);
        self.at = Some(place);
    }
}

#[cfg(test)]
mod tests {
    use iroh::SecretKey;

    use super::super::relay::hashed;
    use super::super::turns::Roster;
    use super::*;

    const S: &str = "sess";
    /// The turn of others after the owner's first, without what's random in it.
    const THEIRS: u64 = 1 << 30;

    /// In these tests an address is only the id.
    fn id(to: &str) -> Option<EndpointId> {
        to.parse().ok()
    }

    fn key(who: u8) -> SecretKey {
        SecretKey::from_bytes(&[who + 1; 32])
    }

    fn address(who: u8) -> EndpointId {
        key(who).public()
    }

    /// What someone heard last from the owner, who is 0, of these.
    fn next(who: &[u8], n: u64) -> Next {
        let voter = |who: &u8| Voter {
            id: address(*who),
            to: address(*who).to_string(),
            first: format!("first {who}"),
        };
        let who = who.iter().map(voter).collect();
        Next {
            turn: 0,
            to: address(0).to_string(),
            seat: "mine".into(),
            who: Vec::new(),
            roster: Some(Roster::new(&key(0), S, 0, n, who, hashed("[]"))),
            notes: Vec::new(),
            signed: Vec::new(),
        }
    }

    /// One who's in the owner's session, and lost it at `since`.
    fn lost(who: u8, next: &Next, since: u64) -> Lost {
        let mut lost = Lost::new(Keys::new([key(who)], id), id);
        let guest = Guest {
            owner: Some(address(0)),
            own: (who == 0).then(|| address(0).to_string()),
            ..Guest::default()
        };
        lost.watch(S, guest, Some(next.clone()), since);
        lost
    }

    /// `who` asks the others at `now`. What they say.
    fn ask(all: &mut [(u8, Lost)], who: usize, now: u64) -> Vec<Answer> {
        let random = u32::from(all[who].0) << 3;
        let asks = all[who].1.asks(|| random, now);
        let mut said = Vec::new();
        for Asks { ask, me, others } in asks {
            for (id, _) in others {
                let Some((_, them)) = all.iter_mut().find(|(n, _)| address(*n) == id) else {
                    continue;
                };
                let answer = them.is_asked(&ask, me, now);
                said.push(answer.clone());
                all[who].1.is_answered(&ask, id, answer, now);
            }
        }
        said
    }

    fn votes(said: &[Answer]) -> usize {
        let is_vote = |a: &&Answer| matches!(a, Answer::Lost(Some(_), _));
        said.iter().filter(is_vote).count()
    }

    #[test]
    fn more_than_half_let_the_first_go_on() {
        let next = next(&[0, 1, 2, 3, 4], 1);
        let mut all: Vec<_> = (1..4).map(|n| (n, lost(n, &next, 0))).collect();
        // Not before a minute is over.
        assert!(ask(&mut all, 0, PATIENCE - 1).is_empty());
        assert_eq!(votes(&ask(&mut all, 0, PATIENCE)), 2);
        let goes = all[0].1.goes(PATIENCE);
        let place = &goes[0].place;
        assert_eq!((goes.len(), place.turn), (1, THEIRS + 1));

        // The others believe that, and someone who only knows the owner. Nobody believes it of someone else.
        let mut kim = lost(4, &next, 0);
        let lie = Place {
            to: address(3).to_string(),
            ..place.clone()
        };
        assert!(!kim.is_told(S, &lie) && kim.at(S).is_none());
        assert!(kim.is_told(S, place) && !kim.is_told(S, place));
        assert_eq!(kim.at(S).unwrap().seat, "mine");
        // With one of them less it isn't enough: two of five, or of four.
        all.remove(2);
        all[0].1 = lost(1, &next, 0);
        assert_eq!(votes(&ask(&mut all, 0, PATIENCE + COUNTS)), 1);
        assert!(all[0].1.goes(PATIENCE + COUNTS).is_empty());
    }

    #[test]
    fn whoever_joined_later_or_left_gets_no_vote() {
        let of = next(&[0, 1, 2, 3], 1);
        let mut all: Vec<_> = (1..4).map(|n| (n, lost(n, &of, 0))).collect();
        assert_eq!(votes(&ask(&mut all, 1, PATIENCE)), 1);
        assert_eq!(votes(&ask(&mut all, 2, PATIENCE)), 0);
        // 1 left, which only 3 has heard. Whoever asks them hears it too, but 1 hears nothing.
        all[2].1 = lost(3, &next(&[0, 2, 3], 2), 0);
        let now = PATIENCE + COUNTS;
        assert_eq!(ask(&mut all, 0, now)[1], Answer::No);
        assert!(all[0].1.goes(now).is_empty());
        let said = ask(&mut all, 1, now + COUNTS);
        let Answer::Lost(Some(_), Some(later)) = &said[1] else {
            panic!("{said:?}");
        };
        assert!(later.seat.is_empty() && later.roster.as_ref().unwrap().n == 2);
        // Now two of three are enough, and that's what the proof has.
        let later = now + COUNTS + 5_000;
        ask(&mut all, 1, later);
        assert_eq!(all[1].1.goes(later).len(), 1);
    }

    /// 1 has it for the owner, who can't reach them. The others look for it at the owner's.
    #[test]
    fn hearing_again_where_it_is_gives_no_more_time() {
        let at = |turn, to| Place {
            turn,
            to: address(to).to_string(),
            seat: "mine".into(),
            signed: vec![Signed::new(&key(0), S, turn, address(to), None)],
            ..Place::default()
        };
        let mut owner = Lost::new(Keys::new([key(0)], id), id);
        let guest = Guest {
            own: Some(address(0).to_string()),
            from: Some(at(1, 1)),
            ..Guest::default()
        };
        owner.watch(S, guest, None, 0);
        owner.asks(|| 0, 0);
        owner.is_told(S, &at(1, 1));
        owner.is_moved(S, &at(1, 1));
        owner.asks(|| 0, PATIENCE);
        assert_eq!(owner.goes(PATIENCE).len(), 1);
        // Another place does get some.
        owner.is_moved(S, &at(2, 2));
        owner.asks(|| 0, PATIENCE);
        assert!(owner.goes(PATIENCE).is_empty());
        owner.asks(|| 0, 2 * PATIENCE);
        assert_eq!(owner.goes(2 * PATIENCE).len(), 1);
    }

    #[test]
    fn a_vote_from_before_a_sleep_is_over() {
        let next = next(&[0, 1, 2], 1);
        let mut all: Vec<_> = (1..3).map(|n| (n, lost(n, &next, 0))).collect();
        ask(&mut all, 0, PATIENCE);
        assert_eq!(all[0].1.goes(PATIENCE).len(), 1);
        assert!(all[0].1.goes(PATIENCE + COUNTS).is_empty());
        // Nor does one count once the connection is back.
        all[0].1.is_connected(S, true, PATIENCE);
        all[0].1.is_connected(S, false, PATIENCE);
        assert!(all[0].1.goes(3 * PATIENCE).is_empty());
    }

    #[test]
    fn someone_with_the_connection_says_no_and_votes_for_one_at_a_time() {
        let next = next(&[0, 1, 2, 3], 1);
        let mut all: Vec<_> = (1..4).map(|n| (n, lost(n, &next, 0))).collect();
        all[1].1.is_connected(S, true, 0);
        all[1].1.is_connected(S, false, 20_000);
        assert_eq!(ask(&mut all, 0, PATIENCE)[0], Answer::No);
        assert_eq!(votes(&ask(&mut all, 0, 75_000)), 2);
        // 2 has just voted for 1, so it leaves it to them, and 3's vote isn't free either.
        assert!(ask(&mut all, 1, 80_000).is_empty());
        assert_eq!(votes(&ask(&mut all, 1, 75_000 + COUNTS)), 1);
    }

    /// 2 asks right before 1 each time, so 3 votes for them. That may not go on for ever.
    #[test]
    fn whoever_joined_first_gets_the_votes_in_any_order() {
        let next = next(&[0, 1, 2, 3], 1);
        let mut all: Vec<_> = (1..4).map(|n| (n, lost(n, &next, 0))).collect();
        for round in 0..4 {
            let now = PATIENCE + round * EVERY;
            for who in [2, 1, 0] {
                ask(&mut all, who, now);
                if !all[who].1.goes(now).is_empty() {
                    return assert_eq!(who, 0);
                }
            }
        }
        panic!("nobody goes on");
    }

    /// 1 joined first, but reaches only 2. The others are enough without them.
    #[test]
    fn if_whoever_joined_first_cant_someone_else_does() {
        let next = next(&[0, 1, 2, 3, 4], 1);
        for seed in 0..50 {
            let mut all: Vec<_> = (1..5).map(|n| (n, lost(n, &next, 0))).collect();
            let mut random = seed;
            let went = (0..60).find_map(|round| {
                let now = PATIENCE + round * EVERY;
                (0..4).find(|who| {
                    random = u32::wrapping_mul(random ^ 0x5bd1_e995, 0x9e37_79b9) >> 3;
                    let me = all[*who].0;
                    let reaches = |other: u8| me != 1 && other != 1 || me + other == 3;
                    for Asks { ask, me, others } in all[*who].1.asks(|| random, now) {
                        for (id, _) in others {
                            let them = all.iter_mut().find(|(n, _)| address(*n) == id);
                            if let Some((_, them)) = them.filter(|(n, _)| reaches(*n)) {
                                let answer = them.is_asked(&ask, me, now);
                                all[*who].1.is_answered(&ask, id, answer, now);
                            }
                        }
                    }
                    !all[*who].1.goes(now).is_empty()
                })
            });
            assert!(went.is_some_and(|who| who > 0), "{seed}: {went:?}");
        }
    }

    /// 1 has it now. 2 is there already when someone says so, and 1 is gone after that.
    #[test]
    fn news_of_where_someone_is_doesnt_keep_them_from_asking() {
        let of = next(&[0, 1, 2, 3], 1);
        let mut all: Vec<_> = (1..4).map(|n| (n, lost(n, &of, 0))).collect();
        ask(&mut all, 0, PATIENCE);
        let place = all[0].1.goes(PATIENCE).remove(0).place;
        let tom = &mut all[1].1;
        tom.is_connected(S, true, PATIENCE);
        assert!(tom.is_told(S, &place));
        let voter = |who: &u8| of.roster.as_ref().unwrap().who[usize::from(*who)].clone();
        let who = [1, 2, 3].iter().map(voter).collect();
        let roster = Roster::new(&key(1), S, place.turn, 1, who, hashed("[]"));
        let theirs = Next {
            turn: place.turn,
            to: place.to.clone(),
            roster: Some(roster),
            signed: place.signed.clone(),
            ..of.clone()
        };
        tom.hears(S, theirs);
        tom.is_connected(S, false, PATIENCE);
        assert_eq!(tom.asks(|| 0, 2 * PATIENCE).len(), 1);
    }

    /// Nobody is there yet right after that, and the network isn't either.
    #[test]
    fn a_computer_that_slept_starts_anew() {
        let next = next(&[0, 1, 2], 1);
        for who in [0, 1] {
            let mut lost = lost(who, &next, 0);
            assert!(lost.asks(|| 0, PATIENCE - EVERY).is_empty());
            let wakes = 100 * PATIENCE;
            assert!(lost.asks(|| 0, wakes).is_empty() && lost.goes(wakes).is_empty());
            for looks in 1..12 {
                assert!(lost.asks(|| 0, wakes + looks * EVERY).is_empty());
            }
            assert_eq!(lost.asks(|| 0, wakes + PATIENCE).len(), 1);
        }
    }

    /// The owner is in it as a guest, and whoever has it keeps it.
    #[test]
    fn an_owner_waits_three_minutes_at_most() {
        let next = next(&[1, 0, 2], 1);
        let mut mia = lost(0, &next, 0);
        mia.is_connected(S, true, PATIENCE);
        assert!(mia.next_look(PATIENCE).is_some() && mia.goes(AT_MOST).is_empty());
        // Another connection doesn't start that anew.
        mia.is_connected(S, false, 2 * PATIENCE);
        mia.is_connected(S, true, 2 * PATIENCE);
        assert_eq!(mia.goes(PATIENCE + AT_MOST).len(), 1);
        // Someone else's isn't theirs, however long they're in it.
        let mut tom = lost(2, &next, 0);
        tom.is_connected(S, true, PATIENCE);
        assert!(tom.goes(10 * AT_MOST).is_empty() && tom.next_look(PATIENCE).is_none());
        // Or she can't get in, though whoever has it is there.
        let mut mia = lost(0, &next, 0);
        let mut ask = |now| {
            for Asks { ask, others, .. } in mia.asks(|| 0, now) {
                mia.is_answered(&ask, others[0].0, Answer::Here, now);
            }
            mia.goes(now).len()
        };
        let went = (0..60).map(|n| n * EVERY).find(|now| ask(*now) > 0);
        assert_eq!(went, Some(AT_MOST));
    }

    #[test]
    fn the_owner_needs_nobody_and_is_always_later() {
        let next = next(&[1, 0, 2], 1);
        let mut mia = lost(0, &next, 0);
        assert!(mia.goes(PATIENCE - 1).is_empty());
        let first = mia.goes(PATIENCE).remove(0).place;
        assert!(first.turn >= THEIRS << 9 && first.to == address(0).to_string());
        let mut tom = lost(2, &next, 0);
        assert!(tom.is_told(S, &first) && tom.at(S).is_some());
        // Told that it's somewhere, she tries that for as long.
        let mut all: Vec<_> = [1, 2]
            .map(|n| (n, lost(n, &super::tests::next(&[0, 1, 2], 1), 0)))
            .into();
        ask(&mut all, 0, PATIENCE);
        let theirs = all[0].1.goes(PATIENCE).remove(0).place;
        assert!(mia.is_told(S, &theirs) && mia.goes(PATIENCE).is_empty());
        mia.asks(|| 0, PATIENCE);
        assert!(mia.goes(2 * PATIENCE - 1).is_empty());
        assert!(mia.goes(2 * PATIENCE)[0].place.turn > theirs.turn);
    }
}
