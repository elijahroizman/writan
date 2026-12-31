//! What a person's copy keeps to undo an agent's changes without touching anyone else's.
//!
//! Undo takes back only what was made in the copy it's used in, and an agent works in a copy of
//! its own. So a person's copy keeps every change, whoever made it, from an agent's first one
//! on, as it was applied here. To undo the agent's, the layer takes all of them back in
//! a copy of what they touched, then goes through them again: the agent's are left out, and the
//! others' are merged ([`crate::merge`]) onto what's there without them. Where the two can't be
//! told apart, such as a paragraph the agent wrote and a person then changed, the person's
//! version stays whole. What comes out is one ordinary change of this copy's.
//!
//! The changes stay after sharing stops (the agent left), and go on with those made here alone.

use std::collections::{HashSet, VecDeque};
use std::sync::Arc;

use crate::history::Step;

/// The most the kept changes may take, by [`Step::approx_bytes`]. Past it the oldest go, and
/// can't be undone any more.
const MAX_BYTES: usize = 16 * 1024 * 1024;

/// How many steps made here join one entry, so the oldest can still be dropped a few at a time.
const JOINED: usize = 64;

/// Agents' changes that one change took back: every one by `clients` numbered `from` or later.
#[derive(Clone, Debug, PartialEq)]
pub struct Undoes {
    /// Their ids, one a line, oldest first: a list later on has the ones before it at its start.
    pub clients: String,
    pub from: u64,
}

/// What undoing agents' changes did, or would.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Undone {
    /// How many steps it takes; 0 when there's nothing (left) to undo.
    pub changed: usize,
    /// How many places stay as they are, since someone else changed the same thing after.
    pub kept: usize,
}

impl Undoes {
    /// Of a change made in an earlier run, or by someone else, where which ones it took back isn't known any more:
    /// it goes as an undo does, but undoing one of those agents again doesn't take it along.
    pub(crate) fn of_another_run() -> Undoes {
        Undoes { clients: String::new(), from: 0 }
    }

    /// Whether everything it took back is among the changes by `clients` from `from` on, so that
    /// undoing those is undoing this too.
    pub(crate) fn within(&self, clients: &str, from: u64) -> bool {
        !self.clients.is_empty() && self.from >= from && clients.contains(&self.clients)
    }
}

struct Made<S> {
    /// Whose it is: `None` for this copy's own.
    client: Option<String>,
    seq: u64,
    steps: Arc<Vec<S>>,
    undoes: Option<Undoes>,
    bytes: usize,
}

pub struct Trail<S> {
    agents: HashSet<String>,
    entries: VecDeque<Made<S>>,
    bytes: usize,
    max_bytes: usize,
    /// Set while a change is made that takes back agents' changes.
    pub(crate) undoing: Option<Undoes>,
}

impl<S> Default for Trail<S> {
    fn default() -> Self {
        Trail { agents: HashSet::new(), entries: VecDeque::new(), bytes: 0, max_bytes: MAX_BYTES, undoing: None }
    }
}

impl<S: Step> Trail<S> {
    /// Changes by copy `client` can be undone from now on: it's an agent's.
    pub fn watch(&mut self, client: &str) {
        self.agents.insert(client.to_string());
    }

    /// Changes every step kept, as [`crate::history::History::each_step`] does.
    pub fn each_step(&mut self, f: &mut dyn FnMut(&mut S)) {
        for m in &mut self.entries {
            Arc::make_mut(&mut m.steps).iter_mut().for_each(&mut *f);
        }
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    fn is_agents(&self, m: &Made<S>) -> bool {
        m.client.as_ref().is_some_and(|c| self.agents.contains(c))
    }

    /// Notes a change as it was applied here. Nothing is kept until an agent makes one.
    pub(crate) fn push(&mut self, client: Option<&str>, seq: u64, steps: &Arc<Vec<S>>, undoes: Option<Undoes>) {
        if steps.is_empty() || (self.entries.is_empty() && !client.is_some_and(|c| self.agents.contains(c))) {
            return;
        }
        // A run of typing is one step here, as it is in the undo history.
        if client.is_none() && undoes.is_none() {
            if let Some(last) = self.entries.back_mut().filter(|m| m.client.is_none() && m.undoes.is_none() && m.steps.len() < JOINED) {
                let into = Arc::make_mut(&mut last.steps);
                for s in steps.iter() {
                    let was = into.last().map_or(0, Step::approx_bytes);
                    let grew = if into.last_mut().is_some_and(|l| l.absorb(s)) {
                        into.last().map_or(0, Step::approx_bytes) as isize - was as isize
                    } else {
                        into.push(s.clone());
                        s.approx_bytes() as isize
                    };
                    last.bytes = last.bytes.saturating_add_signed(grew);
                    self.bytes = self.bytes.saturating_add_signed(grew);
                }
                self.trim();
                return;
            }
        }
        let bytes = steps.iter().map(Step::approx_bytes).sum();
        self.bytes += bytes;
        self.entries.push_back(Made { client: client.map(str::to_string), seq, steps: steps.clone(), undoes, bytes });
        self.trim();
    }

    fn trim(&mut self) {
        // What's before the first agent's change left is no use either.
        while let Some(first) = self.entries.front() {
            if self.bytes <= self.max_bytes && self.is_agents(first) {
                break;
            }
            self.bytes -= first.bytes;
            self.entries.pop_front();
        }
    }

    /// See [`crate::collab::trail_since`].
    pub(crate) fn since(&self, clients: &str, from: u64) -> Vec<(bool, Arc<Vec<S>>)> {
        let theirs = |m: &Made<S>| m.seq >= from && m.client.as_ref().is_some_and(|c| clients.contains(c.as_str()));
        self.entries
            .iter()
            .skip_while(|m| !theirs(m))
            .map(|m| (theirs(m) || m.undoes.as_ref().is_some_and(|u| u.within(clients, from)), m.steps.clone()))
            .collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[derive(Clone, Debug, PartialEq)]
    struct Heavy(usize);
    impl Step for Heavy {
        fn approx_bytes(&self) -> usize {
            self.0
        }
    }

    fn push(t: &mut Trail<Heavy>, client: Option<&str>, seq: u64, bytes: usize) {
        t.push(client, seq, &Arc::new(vec![Heavy(bytes)]), None);
    }

    #[test]
    fn nothing_is_kept_until_an_agent_changes_something() {
        let mut t = Trail::default();
        t.watch("agent");
        push(&mut t, None, 1, 10);
        push(&mut t, Some("person"), 2, 10);
        assert!(t.is_empty());
        push(&mut t, Some("agent"), 3, 10);
        push(&mut t, Some("person"), 4, 10);
        let kept: Vec<bool> = t.since("agent", 0).iter().map(|(theirs, _)| *theirs).collect();
        assert_eq!(kept, [true, false]);
        assert!(t.since("agent", 4).is_empty());
    }

    #[test]
    fn it_stays_within_its_budget() {
        let mut t = Trail { max_bytes: 100, ..Default::default() };
        t.watch("agent");
        for seq in 0..1000 {
            push(&mut t, if seq % 3 == 0 { Some("agent") } else { None }, seq, 9);
            assert!(t.bytes <= 100);
            assert_eq!(t.bytes, t.entries.iter().map(|m| m.bytes).sum::<usize>());
        }
        assert!(t.entries.front().is_some_and(|m| m.client.is_some()));
        // One change over the budget by itself isn't kept at all.
        push(&mut t, Some("agent"), 1000, 101);
        assert!(t.is_empty() && t.bytes == 0);
    }
}
