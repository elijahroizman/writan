//! The two words that both computers show when they're paired (`pair.rs`). Here the computer that
//! shows the code is the host, and the one that types it the guest.
//!
//! The guest finds the host through a code directory, which could name an endpoint of its own, then
//! dial the real host as that guest and pass everything on. iroh proves that each side talks to the
//! endpoint it thinks it does, not that it's the right one. So both computers show two words worked
//! out from both endpoints' ids, and they differ when someone is in between.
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
//! and hang up on every pair that doesn't match, without the host seeing anything. The rest is in
//! docs/internals/remote-files.md, "Two words".

use sha2::{Digest, Sha256};

/// The words, one per byte. Short everyday nouns, at least three letters apart, no two starting with
/// the same three letters or ending with the same four, since people read them to each other. Two
/// versions can meet, so a change here needs a new number in `ends`: then they can't be paired,
/// where otherwise the words would differ with nobody in between.
pub const WORDS: [&str; 256] = [
    "acorn", "acrobat", "album", "almond", "anchor", "apple", "apron", "aquarium", "artist",
    "atlas", "attic", "autumn", "avenue", "avocado", "badge", "balcony", "bamboo", "barrel",
    "basket", "battery", "bicycle", "biscuit", "blossom", "bonfire", "border", "bottle",
    "bracelet", "breeze", "broccoli", "bubble", "buffalo", "button", "cabin", "cactus", "calendar",
    "camera", "canal", "carpet", "castle", "cheese", "chimney", "cinema", "circle", "citrus",
    "clock", "coach", "coconut", "coffee", "comet", "copper", "crayon", "cricket", "crystal",
    "cupboard", "curtain", "cushion", "cyclone", "daffodil", "denim", "doctor", "dolphin",
    "domino", "drawer", "drum", "eagle", "echo", "eclipse", "elbow", "elephant", "emerald",
    "engine", "envelope", "evening", "eyebrow", "fabric", "farmer", "feather", "fence", "festival",
    "fiddle", "finger", "firefly", "flag", "flute", "forest", "fossil", "fridge", "furnace",
    "galaxy", "garage", "giant", "giraffe", "glacier", "glove", "granite", "grocery", "guitar",
    "hammock", "harvest", "helmet", "hexagon", "hockey", "horizon", "hotel", "iceberg", "igloo",
    "insect", "island", "ivory", "jaguar", "jelly", "jigsaw", "journal", "juggler", "kangaroo",
    "kayak", "kingdom", "kitchen", "knuckle", "koala", "ladder", "lagoon", "lake", "lantern",
    "laptop", "lavender", "lemon", "leopard", "letter", "library", "lilac", "lobster", "lunch",
    "magnet", "mango", "marathon", "meadow", "mermaid", "milk", "mirror", "mitten", "moon",
    "mosaic", "mouse", "muffin", "museum", "napkin", "necklace", "needle", "nest", "nickel",
    "notebook", "nutmeg", "oasis", "ocean", "octopus", "office", "onion", "opera", "orange",
    "orchid", "ostrich", "painter", "pancake", "parrot", "passport", "pelican", "pencil", "picnic",
    "pigeon", "pillow", "planet", "poem", "polka", "postcard", "potato", "pretzel", "prism",
    "pudding", "puppet", "purple", "pyramid", "quarter", "quilt", "rabbit", "radio", "railway",
    "reindeer", "ribbon", "river", "robot", "runway", "safari", "sailor", "salad", "sandwich",
    "sardine", "satchel", "scarf", "school", "scooter", "season", "shelf", "shoulder", "skate",
    "sketch", "sleeve", "snail", "snow", "soccer", "sofa", "spider", "sponge", "spring", "square",
    "stadium", "street", "sugar", "suitcase", "summer", "sunset", "swan", "sweater", "syrup",
    "taxi", "teapot", "tennis", "thumb", "timber", "toast", "toolbox", "tornado", "tower",
    "treasure", "trumpet", "tugboat", "tulip", "tunnel", "twig", "umbrella", "valley", "vanilla",
    "village", "vinegar", "violin", "vitamin", "volcano", "voyage", "waffle", "walnut", "whisper",
    "window", "wolf", "yacht", "zebra", "zigzag",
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
    ends.clone()
        .chain_update(b"commit")
        .chain_update(host)
        .finalize()
        .into()
}

fn words(ends: &Sha256, guest: &Value, host: &Value) -> String {
    let hash = ends
        .clone()
        .chain_update(b"words")
        .chain_update(guest)
        .chain_update(host)
        .finalize();
    format!(
        "{} {}",
        WORDS[usize::from(hash[0])],
        WORDS[usize::from(hash[1])]
    )
}

/// The host's side.
pub struct HostSide {
    ends: Sha256,
    value: Value,
}

impl HostSide {
    pub fn new(guest: &[u8; 32], host: &[u8; 32], session: &str) -> Result<Self, String> {
        Ok(Self {
            ends: ends(guest, host, session),
            value: random()?,
        })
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

/// The guest's side. It takes the host's commitment to make one, so the guest's value
/// can't go out before that's here.
pub struct GuestSide {
    ends: Sha256,
    commitment: Value,
    value: Value,
}

impl GuestSide {
    pub fn new(
        guest: &[u8; 32],
        host: &[u8; 32],
        session: &str,
        commitment: Value,
    ) -> Result<Self, String> {
        Ok(Self {
            ends: ends(guest, host, session),
            commitment,
            value: random()?,
        })
    }

    pub fn value(&self) -> Value {
        self.value
    }

    /// The words, if the host's value is the one it committed to.
    pub fn open(self, host: &Value) -> Option<String> {
        (commit(&self.ends, host) == self.commitment).then(|| words(&self.ends, &self.value, host))
    }
}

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

    #[test]
    fn join_words_match_on_both_sides() {
        for _ in 0..100 {
            let (host, guest) = exchange(&GUEST, &HOST, "doc");
            assert_eq!(Some(&host), guest.as_ref());
            assert_eq!(host.split(' ').filter(|w| WORDS.contains(w)).count(), 2);
        }
    }

    /// The commitment has to be the host's, for this guest, this session and this value.
    #[test]
    fn join_words_need_the_committed_value() {
        let host = HostSide::new(&GUEST, &HOST, "doc").unwrap();
        let commitment = host.commitment();
        let (_, value) = host.open(&[4; 32]);
        let guest = |guest: &[u8; 32], host: &[u8; 32], session: &str| {
            GuestSide::new(guest, host, session, commitment).unwrap()
        };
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
                    let g = GuestSide::new(
                        &GUEST,
                        &MIDDLE,
                        "doc",
                        commit(&ends(&GUEST, &MIDDLE, "doc"), &mine),
                    )
                    .unwrap();
                    (g.value(), g.open(&mine).unwrap())
                };
                let host_side =
                    |sent: Value| HostSide::new(&MIDDLE, &HOST, "doc").unwrap().open(&sent);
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
}
