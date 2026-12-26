//! Fields, by their codes.

use super::model::Inline;

/// What a field turns into.
#[derive(Clone, Copy, PartialEq)]
pub enum Field {
    Kept,
    /// Only what it shows: Word can't work it out again without what's left out.
    Shown,
    Link,
}

pub fn kind(code: &str) -> Field {
    let name = code.trim_start().split([' ', '\\', '"']).next().unwrap_or("").to_uppercase();
    match name.as_str() {
        "HYPERLINK" => Field::Link,
        // Objects show as their pictures, and forms and shapes as they are.
        "EMBED" | "LINK" | "SHAPE" | "CONTROL" | "FORMTEXT" | "FORMCHECKBOX" | "FORMDROPDOWN" | "PRIVATE" | "ADDIN" | "" => Field::Shown,
        _ => Field::Kept,
    }
}

/// A link's address, place in it, and tip, from its field's code.
pub fn link(code: &str) -> Inline {
    let (mut address, mut anchor, mut tip) = (None, None, None);
    let mut next = &mut address;
    let mut rest = code.trim_start().get(9..).unwrap_or("").trim_start();
    while !rest.is_empty() {
        let word;
        if let Some(quoted) = rest.strip_prefix('"') {
            // A backslash is written twice in quotes.
            let end = quoted.find('"').unwrap_or(quoted.len());
            word = quoted[..end].replace("\\\\", "\\");
            rest = quoted.get(end + 1..).unwrap_or("");
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            word = rest[..end].to_string();
            rest = &rest[end..];
            match word.as_str() {
                "\\l" => {
                    next = &mut anchor;
                    rest = rest.trim_start();
                    continue;
                }
                "\\o" => {
                    next = &mut tip;
                    rest = rest.trim_start();
                    continue;
                }
                w if w.starts_with('\\') => {
                    rest = rest.trim_start();
                    continue;
                }
                _ => {}
            }
        }
        if !word.is_empty() {
            next.get_or_insert(word);
        }
        rest = rest.trim_start();
    }
    Inline::Link { address, anchor, tip, content: Vec::new() }
}
