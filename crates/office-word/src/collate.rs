//! The order things are listed in, as Word has it for English.

use std::cmp::Ordering;

/// Letters with an accent, by the one they're sorted as, in Latin alphabets.
const ACCENTS: [(char, &str); 22] = [
    ('a', "àáâãäåāăąǎæ"),
    ('c', "çćĉċč"),
    ('d', "ďđð"),
    ('e', "èéêëēĕėęě"),
    ('g', "ĝğġģ"),
    ('h', "ĥħ"),
    ('i', "ìíîïĩīĭįı"),
    ('j', "ĵ"),
    ('k', "ķ"),
    ('l', "ĺļľŀł"),
    ('n', "ñńņňŉŋ"),
    ('o', "òóôõöøōŏőœ"),
    ('r', "ŕŗř"),
    ('s', "śŝşšșß"),
    ('t', "ţťŧțþ"),
    ('u', "ùúûüũūŭůűų"),
    ('w', "ŵ"),
    ('y', "ýÿŷ"),
    ('z', "źżž"),
    ('ε', "έ"),
    ('ο', "ό"),
    ('и', "й"),
];

/// A letter without its accent, in lower case.
pub(crate) fn base(c: char) -> char {
    let c = c.to_lowercase().next().unwrap_or(c);
    if c.is_ascii() {
        return c;
    }
    ACCENTS.iter().find(|(_, all)| all.contains(c)).map_or(c, |(base, _)| *base)
}

/// How two of them compare: signs, then numbers, then letters, whatever their accents and case. Those tell apart
/// what's the same otherwise, as hyphens and apostrophes do, and small letters come first.
pub(crate) fn order(a: &str, b: &str) -> Ordering {
    let key = |s: &str| {
        let kept = s.chars().filter(|c| !matches!(c, '-' | '\'' | '\u{2019}' | '\u{2011}' | '\u{ad}'));
        kept.map(|c| (if c.is_alphabetic() { 2 } else { u8::from(c.is_numeric()) }, base(c))).collect::<Vec<_>>()
    };
    let lower = |s: &str| s.to_lowercase();
    let case = |s: &str| s.chars().map(char::is_uppercase).collect::<Vec<_>>();
    key(a).cmp(&key(b)).then_with(|| lower(a).cmp(&lower(b))).then_with(|| case(a).cmp(&case(b)))
}
