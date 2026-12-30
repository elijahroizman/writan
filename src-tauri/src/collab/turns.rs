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
}

fn text(session: &str, turn: u64, to: &EndpointId) -> Vec<u8> {
    // The session comes last: it's the only one that could have a space in it.
    format!("writan turn {turn} {to} {session}").into_bytes()
}

impl Signed {
    pub fn new(key: &SecretKey, session: &str, turn: u64, to: EndpointId) -> Signed {
        let by = key.sign(&text(session, turn, &to));
        Signed { turn, to, by }
    }
}

/// The address an invite is to.
pub type Id = fn(&str) -> Option<EndpointId>;

/// Whether `signed` leads from the address `at`, which had a `session` in turn `from`, to where `place` says it is.
/// `id` is that of an invite.
pub fn leads(session: &str, (from, at): (u64, EndpointId), place: &Place, id: Id) -> bool {
    let mut now = (from, at);
    for s in place.signed.iter().filter(|s| s.turn > from) {
        let next = s.turn == now.0 + 1;
        if !next || now.1.verify(&text(session, s.turn, &s.to), &s.by).is_err() {
            return false;
        }
        now = (s.turn, s.to);
    }
    now.0 == place.turn && Some(now.1) == id(&place.to)
}

/// What a session's file says about it, in order.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Step {
    /// The turn was offered to this computer. It's ready for it.
    Offered { turn: u64, lock: String },
    /// This computer holds it: this is where it is, as whoever passed it on said it.
    Held(Place),
    /// This one passed it on, and never serves an earlier one again.
    Passed(Place),
    /// Whoever it was passed to holds it, so they needn't be brought the pass any more.
    Known,
    /// It's in a later turn by now. Only the owner needs to know, and it was proven ([`leads`]).
    Heard(Place),
    /// The offer with this lock never counted.
    Forgot { lock: String },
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

    /// Whether a place is further on than what this computer knows of a session it doesn't hold.
    pub fn is_news(&self, place: &Place) -> bool {
        self.holds.is_none() && self.at.as_ref().is_none_or(|at| place.turn > at.turn)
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
        assert!(!mia.is_news(&place(3, 0, "")));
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
        let at = (1, key(1).public());
        let tom = Signed::new(&key(1), "s", 2, key(2).public());
        let lee = Signed::new(&key(2), "s", 3, key(3).public());
        let said = |turn, to, signed: &[&Signed]| Place {
            signed: signed.iter().copied().cloned().collect(),
            ..place(turn, to, "")
        };
        let ok = |place: &Place| leads("s", at, place, id);
        assert!(ok(&said(3, 3, &[&tom, &lee])) && ok(&said(2, 2, &[&tom])));
        // The owner may know more of it already.
        assert!(leads(
            "s",
            (2, key(2).public()),
            &said(3, 3, &[&tom, &lee]),
            id
        ));
        // Sam (4) can't: not on his own word, nor with what the others signed.
        let sam = Signed::new(&key(4), "s", 2, key(4).public());
        let after = Signed::new(&key(4), "s", 4, key(4).public());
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
        assert!(!leads("other", at, &said(2, 2, &[&tom]), id));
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
                let from = (at.turn, id(&at.to).unwrap());
                assert!(leads("s", from, place, id), "it's true, so it's proven");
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
                        let next = Signed::new(&key(from), "s", place.turn, key(to).public());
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
}
