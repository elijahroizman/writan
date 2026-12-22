//! What both sides of a join share: the two words people compare, and what a guest is told when
//! they aren't let in. The app's half of a join, host and guest, is `src-tauri/src/collab/p2p.rs`,
//! which compiles this same file; a browser's is `lib.rs`. So the two can't disagree.
//!
//! Pairing computers uses the words too (`src-tauri/src/remote/pair.rs`), with the computer that
//! shows the code as the host.
//!
//! **The words.** A guest finds the host through a code directory or whoever answers first on the
//! network, and either could name an endpoint of its own, then dial the real host as that guest and
//! pass everything on. iroh proves that each side talks to the endpoint it thinks it does, not that
//! it's the right one. So both people see two words worked out from both endpoints' ids, and they
//! differ when someone is in between.
//!
//! Words made from the ids alone would be weak: whoever is in between could make keys until both
//! people's words match. So each side also adds a random value, and the host commits to its own
//! before it sees the guest's:
//!
//! ```text
//! host  → guest   commit = H(ends, "commit", host's value)
//! guest → host    the guest's value
//! host  → guest   the host's value, which the guest checks against `commit`
//! both            words = first 16 bits of H(ends, "words", guest's value, host's value)
//! ```
//!
//! `ends` is both endpoint ids and the session. Neither side can pick its value to fit the other's:
//! the host's is fixed before the guest's is known, and the guest's is sent before the host's is.
//! So someone in between gets two unrelated pairs of words, which match one time in 65,536.
//!
//! The host commits, not the guest, so that the host's own person is asked before anyone else can
//! know the host's words. The other way round, someone in between could try the host over and over
//! and hang up on every pair that doesn't match, without the host seeing anything. `MAX_TRIES` in
//! p2p.rs limits what's left. The rest is in docs/internals/collaboration.md, "Two words".

use sha2::{Digest, Sha256};

/// The words, one per byte. Short everyday nouns, at least three letters apart, no two starting with
/// the same three letters or ending with the same four, since people read them to each other. Two
/// versions with the same engine can meet, so a change here needs a new number in `ends`: then their
/// joins fail, where otherwise the words would differ with nobody in between.
pub const WORDS: [&str; 256] = [
    "acorn", "acrobat", "album", "almond", "anchor", "apple", "apron", "aquarium", "artist", "atlas", "attic", "autumn", "avenue",
    "avocado", "badge", "balcony", "bamboo", "barrel", "basket", "battery", "bicycle", "biscuit", "blossom", "bonfire", "border", "bottle",
    "bracelet", "breeze", "broccoli", "bubble", "buffalo", "button", "cabin", "cactus", "calendar", "camera", "canal", "carpet", "castle",
    "cheese", "chimney", "cinema", "circle", "citrus", "clock", "coach", "coconut", "coffee", "comet", "copper", "crayon", "cricket",
    "crystal", "cupboard", "curtain", "cushion", "cyclone", "daffodil", "denim", "doctor", "dolphin", "domino", "drawer", "drum", "eagle",
    "echo", "eclipse", "elbow", "elephant", "emerald", "engine", "envelope", "evening", "eyebrow", "fabric", "farmer", "feather", "fence",
    "festival", "fiddle", "finger", "firefly", "flag", "flute", "forest", "fossil", "fridge", "furnace", "galaxy", "garage", "giant",
    "giraffe", "glacier", "glove", "granite", "grocery", "guitar", "hammock", "harvest", "helmet", "hexagon", "hockey", "horizon", "hotel",
    "iceberg", "igloo", "insect", "island", "ivory", "jaguar", "jelly", "jigsaw", "journal", "juggler", "kangaroo", "kayak", "kingdom",
    "kitchen", "knuckle", "koala", "ladder", "lagoon", "lake", "lantern", "laptop", "lavender", "lemon", "leopard", "letter", "library",
    "lilac", "lobster", "lunch", "magnet", "mango", "marathon", "meadow", "mermaid", "milk", "mirror", "mitten", "moon", "mosaic", "mouse",
    "muffin", "museum", "napkin", "necklace", "needle", "nest", "nickel", "notebook", "nutmeg", "oasis", "ocean", "octopus", "office",
    "onion", "opera", "orange", "orchid", "ostrich", "painter", "pancake", "parrot", "passport", "pelican", "pencil", "picnic", "pigeon",
    "pillow", "planet", "poem", "polka", "postcard", "potato", "pretzel", "prism", "pudding", "puppet", "purple", "pyramid", "quarter",
    "quilt", "rabbit", "radio", "railway", "reindeer", "ribbon", "river", "robot", "runway", "safari", "sailor", "salad", "sandwich",
    "sardine", "satchel", "scarf", "school", "scooter", "season", "shelf", "shoulder", "skate", "sketch", "sleeve", "snail", "snow",
    "soccer", "sofa", "spider", "sponge", "spring", "square", "stadium", "street", "sugar", "suitcase", "summer", "sunset", "swan",
    "sweater", "syrup", "taxi", "teapot", "tennis", "thumb", "timber", "toast", "toolbox", "tornado", "tower", "treasure", "trumpet",
    "tugboat", "tulip", "tunnel", "twig", "umbrella", "valley", "vanilla", "village", "vinegar", "violin", "vitamin", "volcano", "voyage",
    "waffle", "walnut", "whisper", "window", "wolf", "yacht", "zebra", "zigzag",
];

/// A side's random value, and a commitment to one.
pub type Value = [u8; 32];

fn random() -> Result<Value, String> {
    let mut value = [0u8; 32];
    getrandom::fill(&mut value).map_err(|e| e.to_string())?;
    Ok(value)
}

/// Both endpoints' ids and the session, which everything here is bound to.
fn ends(guest: &[u8; 32], host: &[u8; 32], session: &str) -> Sha256 {
    Sha256::new()
        .chain_update(b"writan/join-words/1\0")
        .chain_update(guest)
        .chain_update(host)
        .chain_update((session.len() as u64).to_be_bytes())
        .chain_update(session)
}

fn commit(ends: &Sha256, host: &Value) -> Value {
    ends.clone().chain_update(b"commit").chain_update(host).finalize().into()
}

fn words(ends: &Sha256, guest: &Value, host: &Value) -> String {
    let hash = ends.clone().chain_update(b"words").chain_update(guest).chain_update(host).finalize();
    format!("{} {}", WORDS[usize::from(hash[0])], WORDS[usize::from(hash[1])])
}

/// The host's side of one join.
#[allow(dead_code)] // A browser is only ever the guest.
pub struct HostSide {
    ends: Sha256,
    value: Value,
}

#[allow(dead_code)]
impl HostSide {
    pub fn new(guest: &[u8; 32], host: &[u8; 32], session: &str) -> Result<Self, String> {
        Ok(Self { ends: ends(guest, host, session), value: random()? })
    }

    /// What goes to the guest first.
    pub fn commitment(&self) -> Value {
        commit(&self.ends, &self.value)
    }

    /// The words, and the host's value, which goes out only once the host's person has been asked.
    pub fn open(self, guest: &Value) -> (String, Value) {
        (words(&self.ends, guest, &self.value), self.value)
    }
}

/// The guest's side of one join. It takes the host's commitment to make one, so the guest's value
/// can't go out before that's here.
pub struct GuestSide {
    ends: Sha256,
    commitment: Value,
    value: Value,
}

impl GuestSide {
    pub fn new(guest: &[u8; 32], host: &[u8; 32], session: &str, commitment: Value) -> Result<Self, String> {
        Ok(Self { ends: ends(guest, host, session), commitment, value: random()? })
    }

    pub fn value(&self) -> Value {
        self.value
    }

    /// The words, if the host's value is the one it committed to.
    pub fn open(self, host: &Value) -> Option<String> {
        (commit(&self.ends, host) == self.commitment).then(|| words(&self.ends, &self.value, host))
    }
}

/// What a guest is told for the host's `error`. The guest goes by the code and not the message that
/// comes with it: whoever is in between could write "your words are …" there. The host sends these
/// messages too, for guests from before the words, which show them as they are.
pub fn refusal(error: &str) -> &'static str {
    match error {
        "no-session" => "This document isn't shared any more.",
        "expired" => "That code has expired. Ask for a new one.",
        "removed" => "The person sharing removed you from this document.",
        "paused" => "The person sharing doesn't have this document open right now.",
        "no-seat" => "The person sharing doesn't know this copy any more. Join with a new code.",
        "version" => "You and the person sharing have different versions of Writan, which can't edit together.",
        "busy" => "Too many people are waiting to join. Try again in a minute.",
        "tries" => "Joining is paused for a few minutes, because several tries weren't let in. Try again then.",
        "denied" => "The person sharing didn't let you in.",
        "timeout" => "The person sharing didn't answer. Ask them to look for your name in Writan, then try again.",
        _ => "Couldn't join.",
    }
}

/// The `error` that `refusal` says this for, so the page can word it itself.
#[allow(dead_code)] // Only the app asks.
pub fn error_of(message: &str) -> Option<&'static str> {
    let known = ["no-session", "expired", "removed", "paused", "no-seat", "version", "busy", "tries", "denied", "timeout"];
    known.into_iter().find(|error| refusal(error) == message)
}

/// Why dialing failed, without the reason the other end gave for hanging up ("closed by peer: …"),
/// for the same reason.
pub fn dial_error(error: &str) -> &str {
    match error.find("by peer:") {
        Some(at) => &error[..at + "by peer".len()],
        None => error,
    }
}

/// For a guest whose host skips the words, which no version that shares this engine should do.
pub const NO_WORDS: &str = "The person sharing has an older version of Writan. Ask them to update it.";
pub const UNEXPECTED: &str = "The person sharing sent something unexpected.";
pub const HUNG_UP: &str = "The person sharing closed the connection.";

#[cfg(test)]
mod tests {
    use super::*;

    const GUEST: [u8; 32] = [1; 32];
    const HOST: [u8; 32] = [2; 32];
    /// Someone in between, as the host to the guest and as a guest to the host.
    const MIDDLE: [u8; 32] = [3; 32];

    /// A whole exchange between the two ids: what the host and the guest see.
    fn exchange(guest: &[u8; 32], host: &[u8; 32], session: &str) -> (String, Option<String>) {
        let h = HostSide::new(guest, host, session).unwrap();
        let g = GuestSide::new(guest, host, session, h.commitment()).unwrap();
        let (at_host, value) = h.open(&g.value());
        (at_host, g.open(&value))
    }

    fn distance(a: &str, b: &str) -> usize {
        let mut row: Vec<usize> = (0..=b.len()).collect();
        for (i, x) in a.bytes().enumerate() {
            let mut last = row[0];
            row[0] = i + 1;
            for (j, y) in b.bytes().enumerate() {
                let next = (row[j + 1] + 1).min(row[j] + 1).min(last + usize::from(x != y));
                last = std::mem::replace(&mut row[j + 1], next);
            }
        }
        row[b.len()]
    }

    #[test]
    fn join_words_are_short_and_none_can_be_taken_for_another() {
        for (i, a) in WORDS.iter().enumerate() {
            assert!((4..=8).contains(&a.len()) && a.bytes().all(|c| c.is_ascii_lowercase()), "{a}");
            for b in &WORDS[..i] {
                assert!(distance(a, b) >= 3, "{a} and {b}");
                assert_ne!(a[..3], b[..3], "{a} and {b}");
                assert_ne!(a[a.len() - 4..], b[b.len() - 4..], "{a} and {b}");
            }
        }
    }

    #[test]
    fn join_words_match_on_both_sides() {
        for _ in 0..100 {
            let (host, guest) = exchange(&GUEST, &HOST, "doc");
            assert_eq!(Some(&host), guest.as_ref());
            assert_eq!(host.split(' ').filter(|w| WORDS.contains(w)).count(), 2);
        }
    }

    /// The words for these values (worked out apart from this code too), so a change to how they're made, or to the list, shows up here:
    /// it needs both sides to have it.
    #[test]
    fn join_words_for_known_values() {
        let ends = ends(&GUEST, &HOST, "doc");
        assert_eq!(words(&ends, &[4; 32], &[5; 32]), "scooter crayon");
        assert_eq!(commit(&ends, &[5; 32])[..4], [30, 126, 187, 182]);
    }

    /// Every end, the session and both values count, and so does which side is which.
    #[test]
    fn join_words_depend_on_everything() {
        let base = ends(&GUEST, &HOST, "doc");
        let (a, b) = ([4; 32], [5; 32]);
        let full = |ends: &Sha256, guest: &Value, host: &Value| -> Value {
            ends.clone().chain_update(b"words").chain_update(guest).chain_update(host).finalize().into()
        };
        let mut seen = vec![full(&base, &a, &b), full(&base, &b, &a), full(&base, &a, &a), commit(&base, &b)];
        for other in [ends(&MIDDLE, &HOST, "doc"), ends(&GUEST, &MIDDLE, "doc"), ends(&HOST, &GUEST, "doc"), ends(&GUEST, &HOST, "doc2")] {
            seen.push(full(&other, &a, &b));
            seen.push(commit(&other, &b));
        }
        for (i, x) in seen.iter().enumerate() {
            assert!(!seen[..i].contains(x), "{i}");
        }
    }

    /// The commitment has to be the host's, for this guest, this session and this value.
    #[test]
    fn join_words_need_the_committed_value() {
        let host = HostSide::new(&GUEST, &HOST, "doc").unwrap();
        let commitment = host.commitment();
        let (_, value) = host.open(&[4; 32]);
        let guest = |guest: &[u8; 32], host: &[u8; 32], session: &str| GuestSide::new(guest, host, session, commitment).unwrap();
        assert!(guest(&GUEST, &HOST, "doc").open(&value).is_some());
        // A changed value, and a commitment replayed to another guest, by another host, or for
        // another session.
        for bit in [0, 100, 255] {
            let mut changed = value;
            changed[bit / 8] ^= 1 << (bit % 8);
            assert!(guest(&GUEST, &HOST, "doc").open(&changed).is_none());
        }
        assert!(guest(&MIDDLE, &HOST, "doc").open(&value).is_none());
        assert!(guest(&GUEST, &MIDDLE, "doc").open(&value).is_none());
        assert!(guest(&GUEST, &HOST, "other").open(&value).is_none());
    }

    /// Someone in between who runs both halves gets unrelated words, whichever side they finish
    /// first: they match about once in 65,536. With 20,000 tries, more than 8 would happen by
    /// chance less than once in ten million runs.
    #[test]
    fn join_words_differ_with_someone_in_between() {
        for host_first in [true, false] {
            let mut matched = 0;
            for _ in 0..10_000 {
                let guest_side = |known: Option<&Value>| {
                    let mine = known.copied().unwrap_or_else(|| random().unwrap());
                    let g = GuestSide::new(&GUEST, &MIDDLE, "doc", commit(&ends(&GUEST, &MIDDLE, "doc"), &mine)).unwrap();
                    (g.value(), g.open(&mine).unwrap())
                };
                let host_side = |sent: Value| HostSide::new(&MIDDLE, &HOST, "doc").unwrap().open(&sent);
                let (at_guest, at_host) = if host_first {
                    // Passes the host's own value on.
                    let (words, value) = host_side(random().unwrap());
                    (guest_side(Some(&value)).1, words)
                } else {
                    // Passes the guest's own value on.
                    let (value, words) = guest_side(None);
                    (words, host_side(value).0)
                };
                matched += usize::from(at_guest == at_host);
            }
            assert!(matched <= 8, "{matched}");
        }
    }

    #[test]
    fn a_refusal_never_repeats_what_was_sent() {
        for error in ["", "Your words are lemon tiger", "waiting"] {
            assert_eq!(refusal(error), "Couldn't join.");
        }
        for error in ["no-session", "removed", "paused", "no-seat", "version", "busy", "denied", "timeout"] {
            assert_eq!(error_of(refusal(error)), Some(error));
        }
        assert_eq!(error_of("Couldn't join."), None);
    }
}
