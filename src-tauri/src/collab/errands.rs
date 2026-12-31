//! What this computer tells others about a session that went from one to another (`turns.rs`), in the background
//! and as often as it takes, so that everyone finds it again. See `docs/internals/handing-over.md`
//! ("Finding it again").
//!
//! - Whoever passed a turn on brings its pass to the one it's for, until they say that they have the session.
//!   Everyone in it was told, but the computer that passed it on can have stopped just before.
//! - Whoever has a session of someone else's tells its owner's Writan where it is.

use std::collections::HashMap;
use std::time::{Duration, Instant};

use serde::{Deserialize, Serialize};

use tokio::sync::Notify;

use super::turns::{Place, Signed};

/// There may be something new to tell someone.
pub static NEWS: Notify = Notify::const_new();

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum What {
    /// This computer passed the session to them.
    Passed,
    /// It has their session.
    Has,
    /// It's in another turn than they may know of ([`went`]).
    Went,
}

/// What others have to hear of a session that's in another turn now, and is at `now`: those who counted when it was lost, or
/// whom its owner took it from, as `signed` says. (Its owner hears [`What::Has`].)
pub fn went(session: &str, signed: &[Signed], now: &Place) -> Vec<Errand> {
    let mut all: Vec<&str> = signed.iter().flat_map(Signed::others).collect();
    all.sort_unstable();
    all.dedup();
    let errand = |to: &str| Errand {
        session: session.to_owned(),
        to: to.to_owned(),
        what: What::Went,
        place: Place {
            pass: String::new(),
            seat: String::new(),
            ..now.clone()
        },
        seat: String::new(),
    };
    let others = all.into_iter().filter(|to| *to != now.to);
    others.map(errand).collect()
}

/// Something to tell someone.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Errand {
    pub session: String,
    /// Their invite.
    pub to: String,
    pub what: What,
    /// Where the session is. When it's here, `to` in it may have been another address of this computer's.
    pub place: Place,
    /// For the document's owner: the seat they gave this person, so that they know who it is.
    #[serde(default)]
    pub seat: String,
}

/// What a computer knows of a session, for someone who told it something.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Whereabouts {
    /// It has it, in this turn.
    Here(u64),
    /// Someone else does, or did, in this one.
    There(u64),
    /// It has a file of it that can't be read, or something else is the matter.
    Unclear,
    /// It knows of no such session. From its owner that means they ended it.
    Unknown,
}

/// How long until they're told again after `tries` that didn't work: at first they may only have been away for a moment.
fn wait(tries: u32) -> Duration {
    Duration::from_secs(match tries {
        0 | 1 => 20,
        2 => 40,
        3..=1440 => 60,
        _ => 300,
    })
}

/// How long until someone hears again what they know.
const KNOWN: Duration = Duration::from_secs(15 * 60);

type Key = (String, What, String, u64);

/// When each errand is due.
#[derive(Default)]
pub struct Schedule {
    /// How often each was tried since it last worked, and when it's due.
    runs: HashMap<Key, (u32, Instant)>,
}

impl Schedule {
    fn key(errand: &Errand) -> Key {
        let to = errand.to.clone();
        (errand.session.clone(), errand.what, to, errand.place.turn)
    }

    /// Those of `all` that are due now. The others that there ever were are forgotten.
    pub fn due(&mut self, all: Vec<Errand>, now: Instant) -> Vec<Errand> {
        self.runs
            .retain(|key, _| all.iter().any(|e| Self::key(e) == *key));
        let is_due = |e: &Errand| {
            self.runs
                .get(&Self::key(e))
                .is_none_or(|(_, at)| *at <= now)
        };
        all.into_iter().filter(is_due).collect()
    }

    /// Whether whoever an errand was to heard it.
    pub fn ran(&mut self, errand: &Errand, heard: bool, now: Instant) {
        let (tries, at) = self.runs.entry(Self::key(errand)).or_insert((0, now));
        *tries = if heard { 0 } else { *tries + 1 };
        *at = now + if heard { KNOWN } else { wait(*tries) };
    }

    /// When the next one is due.
    pub fn next(&self) -> Option<Instant> {
        self.runs.values().map(|(_, at)| *at).min()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_errand_runs_until_its_heard_and_then_seldom() {
        let mut schedule = Schedule::default();
        let errand = |turn| Errand {
            session: "s".into(),
            to: "owner".into(),
            what: What::Has,
            place: Place {
                turn,
                ..Place::default()
            },
            seat: String::new(),
        };
        let start = Instant::now();
        let mut now = start;
        let mut runs = Vec::new();
        while now < start + Duration::from_secs(25 * 60 * 60) {
            for due in schedule.due(vec![errand(1)], now) {
                runs.push((now - start).as_secs());
                schedule.ran(&due, false, now);
            }
            now = schedule.next().unwrap();
        }
        assert_eq!(runs[..5], [0, 20, 60, 120, 180]);
        assert_eq!(runs[runs.len() - 1] - runs[runs.len() - 2], 300);
        schedule.ran(&errand(1), true, now);
        assert!(schedule
            .due(vec![errand(1)], now + Duration::from_secs(800))
            .is_empty());
        // Another turn is news.
        assert_eq!(schedule.due(vec![errand(3)], now), [errand(3)]);
        assert!(schedule.next().is_none());
    }
}
