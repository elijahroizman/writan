//! What the changes in a session are called, so that none is ever in it twice.
//!
//! A change is called after the copy that made it, and which of that copy's changes are in it: `own` in its steps, the
//! first and the last (`Name` in `crates/office-engine/src/collab.rs`). It keeps that after a restart, which its id doesn't,
//! and also when someone else brings it from a history that isn't followed any more: then it's in `was`. This is all the
//! relay reads of a change.

use std::collections::HashMap;

use serde::Deserialize;
use serde_json::value::RawValue;

#[derive(Debug, Clone, PartialEq, Eq, Hash, Deserialize)]
pub struct Name {
    client: String,
    own: (u64, u64),
}

impl Name {
    /// Of a change as the relay's log has it.
    pub fn of(entry: &str) -> Option<Name> {
        #[derive(Deserialize)]
        struct Entry<'a> {
            client: String,
            #[serde(borrow)]
            steps: &'a RawValue,
            #[serde(borrow, default)]
            was: Option<&'a RawValue>,
        }
        let e: Entry = serde_json::from_str(entry).ok()?;
        Name::new(&e.client, e.was, e.steps)
    }

    /// Of a change by `client`. `None` for one that doesn't say, which can't be told from others.
    pub fn new(client: &str, was: Option<&RawValue>, steps: &RawValue) -> Option<Name> {
        #[derive(Deserialize)]
        struct Steps {
            own: (u64, u64),
        }
        if let Some(was) = was {
            return serde_json::from_str(was.get()).ok();
        }
        let Steps { own } = serde_json::from_str(steps.get()).ok()?;
        Some(Name {
            client: client.to_owned(),
            own,
        })
    }
}

/// Those a session has: for each copy, its numbers from the first to the last of each stretch, in order.
#[derive(Debug, Default)]
pub struct Names(HashMap<String, Vec<(u64, u64)>>);

impl Names {
    /// Whether any of it is there.
    pub fn have(&self, name: &Name) -> bool {
        let Some(there) = self.0.get(&name.client) else {
            return false;
        };
        let after = there.partition_point(|s| s.1 < name.own.0);
        there.get(after).is_some_and(|s| s.0 <= name.own.1)
    }

    pub fn add(&mut self, name: Name) {
        let (from, to) = name.own;
        let there = self.0.entry(name.client).or_default();
        // Those it touches become one with it. Nearly always that's the last one.
        let first = there.partition_point(|s| s.1.saturating_add(1) < from);
        let past = there.partition_point(|s| s.0 <= to.saturating_add(1));
        let all = there[first..past.max(first)]
            .iter()
            .fold((from, to), |a, s| (a.0.min(s.0), a.1.max(s.1)));
        there.splice(first..past.max(first), [all]);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn name(client: &str, from: u64, to: u64) -> Name {
        Name {
            client: client.into(),
            own: (from, to),
        }
    }

    #[test]
    fn a_change_is_called_the_same_whoever_brings_it() {
        let raw = |s: &str| RawValue::from_string(s.to_owned()).unwrap();
        let steps = raw(r#"{"extra":null,"own":[3,5],"steps":[]}"#);
        assert_eq!(Name::new("a", None, &steps), Some(name("a", 3, 5)));
        let was = raw(r#"{"client":"b","own":[1,2]}"#);
        assert_eq!(Name::new("a", Some(&was), &steps), Some(name("b", 1, 2)));
        assert_eq!(Name::new("a", None, &raw("[1]")), None);
        assert_eq!(Name::new("a", Some(&raw("1")), &steps), None);
    }

    proptest! {
        /// It knows exactly the numbers it was given.
        #[test]
        fn names_are_exact(all in prop::collection::vec((0u64..40, 0u64..5), 0..20), at in 0u64..45, len in 0u64..5) {
            let mut names = Names::default();
            for (from, more) in &all {
                names.add(name("a", *from, from + more));
            }
            let has = |n: u64| all.iter().any(|(from, more)| (*from..=from + more).contains(&n));
            prop_assert_eq!(names.have(&name("a", at, at + len)), (at..=at + len).any(has));
            prop_assert!(!names.have(&name("b", at, at + len)));
            let stretches = names.0.get("a").cloned().unwrap_or_default();
            prop_assert!(stretches.windows(2).all(|w| w[0].1 + 1 < w[1].0), "{:?}", stretches);
        }
    }
}
