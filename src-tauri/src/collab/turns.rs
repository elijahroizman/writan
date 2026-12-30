//! Whose turn it is to have a session that goes from one computer to another (`handover.rs`).
//!
//! A session starts with its owner, in turn 0. Whoever **holds** a turn serves the session, and nobody else
//! does. To hand it on they offer the next turn to someone, with a **lock**: the hash of a **pass** they keep to
//! themselves. That one writes it down, and is **ready**, but serves nobody. Then the holder writes down that they
//! **passed** the turn on, and only after that does anyone hear the pass. With it, whoever is ready holds the next turn.
//!
//! So nobody works out from what others do whether it's theirs, there's never a moment with two holders, and a
//! computer that stops finds in its own file what it was: [`Turns`] is nothing but what the [`Step`]s in it add up to.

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
    pub name: String,
    /// What opens the lock of the one it was offered to.
    pub pass: String,
    /// The seat there of whoever is told this.
    #[serde(default)]
    pub seat: String,
}

/// What a session's file says about it, in order.
#[derive(Serialize, Deserialize, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub enum Step {
    /// The turn was offered to this computer. It's ready for it.
    Offered { turn: u64, lock: String },
    /// This computer holds it.
    Held { turn: u64, pass: String },
    /// This one passed it on, and never serves an earlier one again.
    Passed(Place),
    /// Someone said that it's in a later turn by now.
    Heard(Place),
}

/// What this computer does with a session.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Turns {
    /// The turn it holds, and the pass it came with.
    holds: Option<(u64, String)>,
    /// The turn it's ready for, and its lock.
    ready: Option<(u64, String)>,
    /// The latest place it knows of, when it's somewhere else.
    at: Option<Place>,
}

/// What to write down of what someone said, before it counts.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Said {
    /// The session is here now.
    Here(Step),
    /// It's further on than this computer knew.
    There(Step),
    /// Nothing that isn't known.
    Nothing,
}

impl Turns {
    /// The owner holds the first turn, and nobody else has had one yet.
    pub fn new(owner: bool) -> Turns {
        Turns {
            holds: owner.then(|| (0, String::new())),
            ready: None,
            at: None,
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
            Step::Held { turn, pass } => {
                *self = Turns {
                    holds: Some((*turn, pass.clone())),
                    ready: None,
                    at: None,
                }
            }
            Step::Passed(place) => {
                *self = Turns {
                    holds: None,
                    ready: None,
                    at: Some(place.clone()),
                }
            }
            Step::Heard(place) => {
                self.ready.take_if(|(turn, _)| *turn <= place.turn);
                self.at = Some(place.clone());
            }
        }
    }

    /// The turn this computer holds: it serves the session, and only then.
    pub fn holds(&self) -> Option<u64> {
        self.holds.as_ref().map(|(turn, _)| *turn)
    }

    /// The pass that turn came with. Whoever comes with it knows that it's here.
    pub fn pass(&self) -> &str {
        self.holds.as_ref().map_or("", |(_, pass)| pass)
    }

    pub fn is_ready(&self) -> bool {
        self.ready.is_some()
    }

    /// Whether an offer is the one this computer is ready for.
    pub fn is_ready_for(&self, lock: &str) -> bool {
        self.ready.as_ref().is_some_and(|(_, l)| l == lock)
    }

    /// Where the session is, as far as this computer knows, when that's somewhere else.
    pub fn at(&self) -> Option<&Place> {
        self.at.as_ref().filter(|_| self.holds.is_none())
    }

    /// The latest turn it knows to have begun.
    pub fn latest(&self) -> Option<u64> {
        self.holds().or(self.at.as_ref().map(|at| at.turn))
    }

    /// Someone says where the session is.
    pub fn hear(&self, place: &Place) -> Said {
        let opens = |(turn, lock): &(u64, String)| {
            *turn == place.turn && !place.pass.is_empty() && hashed(&place.pass) == *lock
        };
        if self.holds.is_some() {
            Said::Nothing
        } else if self.ready.as_ref().is_some_and(opens) {
            Said::Here(Step::Held {
                turn: place.turn,
                pass: place.pass.clone(),
            })
        } else if self.latest().is_none_or(|latest| place.turn > latest) {
            Said::There(Step::Heard(place.clone()))
        } else {
            Said::Nothing
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn place(turn: u64, to: usize, pass: &str) -> Place {
        Place {
            turn,
            to: to.to_string(),
            pass: pass.into(),
            ..Place::default()
        }
    }

    #[test]
    fn a_ready_computer_holds_the_turn_only_with_its_pass() {
        let mut mia = Turns::new(false);
        mia.take(&Step::Offered {
            turn: 1,
            lock: hashed("yes"),
        });
        assert!(mia.holds().is_none() && mia.is_ready_for(&hashed("yes")));
        // It went to someone else, or this one is from an earlier try.
        assert!(matches!(mia.hear(&place(1, 2, "other")), Said::There(_)));
        // Without one it's nobody's word.
        assert!(matches!(mia.hear(&place(1, 1, "")), Said::There(_)));
        let Said::Here(step) = mia.hear(&place(1, 1, "yes")) else {
            panic!("it's hers")
        };
        mia.take(&step);
        assert_eq!((mia.holds(), mia.at()), (Some(1), None));
        assert_eq!(mia.hear(&place(3, 0, "")), Said::Nothing);
    }

    #[test]
    fn a_computer_goes_by_the_latest_it_heard_of() {
        let mut owner = Turns::new(true);
        assert_eq!(owner.holds(), Some(0));
        owner.take(&Step::Passed(place(1, 1, "a")));
        let Said::There(step) = owner.hear(&place(3, 2, "c")) else {
            panic!("it's later")
        };
        owner.take(&step);
        // What someone who was away for long still thinks.
        assert_eq!(owner.hear(&place(2, 1, "b")), Said::Nothing);
        assert_eq!(owner.at().unwrap().to, "2");
        // While it's asked for back it still knows where to ask.
        owner.take(&Step::Offered {
            turn: 4,
            lock: hashed("d"),
        });
        assert_eq!(owner.at().unwrap().turn, 3);
        assert!(owner.is_ready() && owner.holds().is_none());
    }

    #[derive(Clone, Debug)]
    enum Do {
        /// The holder offers the next turn to someone.
        Offer(usize),
        /// They wrote it down, if the holder hasn't asked anyone else since.
        Answer,
        /// The offer is over, whatever became of the answer.
        Void,
        /// Someone hears one of the places that were ever said, however old, from whoever.
        Hear(usize, prop::sample::Index),
        /// Someone's Writan stops, and starts from its file.
        Restart(usize),
    }

    fn doing() -> impl Strategy<Value = Do> {
        prop_oneof![
            (0..4usize).prop_map(Do::Offer),
            Just(Do::Answer),
            Just(Do::Void),
            (0..4usize, any::<prop::sample::Index>()).prop_map(|(who, which)| Do::Hear(who, which)),
            (0..4usize, any::<prop::sample::Index>()).prop_map(|(who, which)| Do::Hear(who, which)),
            (0..4usize).prop_map(Do::Restart),
        ]
    }

    proptest! {
        #![proptest_config(ProptestConfig { failure_persistence: None, cases: 2000, ..ProptestConfig::default() })]

        /// Four computers in any order of all that. A turn has one holder ever, no turn begins before the one before it is
        /// over, and in the end whoever hears everything knows where it is.
        #[test]
        fn a_turn_has_one_holder_and_nobody_goes_back(all in prop::collection::vec(doing(), 1..60)) {
            let mut files: Vec<Vec<Step>> = vec![Vec::new(); 4];
            let mut now: Vec<Turns> = (0..4).map(|i| Turns::new(i == 0)).collect();
            let mut served: Vec<usize> = vec![0];
            // What was said aloud: only places whose turn was passed on, on disk.
            let mut said: Vec<Place> = Vec::new();
            let mut offer: Option<(usize, usize, Place)> = None;
            let write = |files: &mut Vec<Vec<Step>>, now: &mut Vec<Turns>, who: usize, step: Step| {
                now[who].take(&step);
                files[who].push(step);
            };
            for (n, it) in all.into_iter().enumerate() {
                match it {
                    Do::Offer(to) => {
                        let holder = now.iter().position(|t| t.holds().is_some());
                        let Some(from) = holder.filter(|&h| h != to) else { continue };
                        let turn = now[from].holds().unwrap() + 1;
                        let pass = format!("pass {n}");
                        write(&mut files, &mut now, to, Step::Offered { turn, lock: hashed(&pass) });
                        offer = Some((from, to, place(turn, to, &pass)));
                    }
                    Do::Answer => {
                        let Some((from, _, place)) = offer.take() else { continue };
                        write(&mut files, &mut now, from, Step::Passed(place.clone()));
                        said.push(place);
                    }
                    Do::Void => offer = None,
                    Do::Hear(who, which) => {
                        if said.is_empty() {
                            continue;
                        }
                        let place = which.get(&said).clone();
                        match now[who].hear(&place) {
                            Said::Here(step) => {
                                prop_assert_eq!(served.len() as u64, place.turn, "in order, and once");
                                prop_assert_eq!(&place.to, &who.to_string());
                                served.push(who);
                                write(&mut files, &mut now, who, step);
                            }
                            Said::There(step) => write(&mut files, &mut now, who, step),
                            Said::Nothing => {}
                        }
                    }
                    Do::Restart(who) => {
                        prop_assert_eq!(&Turns::of(who == 0, &files[who]), &now[who]);
                        // The holder forgets who it asked, and still holds the turn.
                        if offer.as_ref().is_some_and(|(from, ..)| *from == who) {
                            offer = None;
                        }
                    }
                }
                let holders = now.iter().filter(|t| t.holds().is_some()).count();
                prop_assert!(holders <= 1);
                prop_assert!(now.iter().filter_map(Turns::latest).max().unwrap() as usize >= served.len() - 1);
            }
            // Whoever was passed the last turn takes it as soon as they hear, and everyone finds them.
            for who in 0..4 {
                for place in &said {
                    match now[who].hear(place) {
                        Said::Here(step) | Said::There(step) => write(&mut files, &mut now, who, step),
                        Said::Nothing => {}
                    }
                }
            }
            let holder = now.iter().position(|t| t.holds().is_some());
            let holder = holder.expect("someone has it");
            for (who, turns) in now.iter().enumerate().filter(|(who, _)| *who != holder) {
                let at = turns.at();
                prop_assert!(at.is_none_or(|at| at.to == holder.to_string()), "{who} looks at {at:?}");
            }
        }
    }
}
