//! What a guest is told when they aren't let in, or can't be. The app's guest compiles this same file
//! (`src-tauri/src/collab/p2p.rs`), so it and a browser's say the same.

/// What a guest is told for the host's `error`. The guest goes by the code and not the message that
/// comes with it, since that could say anything. The host sends these messages too, for guests from
/// before Writan 1.2, which show them as they are.
pub fn refusal(error: &str) -> &'static str {
    match error {
        "no-session" => "This document isn't shared any more.",
        "expired" => "That code has expired. Ask for a new one.",
        "removed" => "The person sharing removed you from this document.",
        "paused" => "The person sharing doesn't have this document open right now.",
        "no-seat" => "The person sharing doesn't know this copy any more. Join with a new code.",
        "version" => "You and the person sharing have different versions of Writan, which can't edit together.",
        "busy" => "Too many people are waiting to join. Try again in a minute.",
        "denied" => "The person sharing didn't let you in.",
        "timeout" => "The person sharing didn't answer. Ask them to look for your name in Writan, then try again.",
        _ => "Couldn't join.",
    }
}

/// The `error` that `refusal` says this for, so the page can word it itself.
#[allow(dead_code)] // Only the app asks.
pub fn error_of(message: &str) -> Option<&'static str> {
    let known = ["no-session", "expired", "removed", "paused", "no-seat", "version", "busy", "denied", "timeout"];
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

pub const UNEXPECTED: &str = "The person sharing sent something unexpected.";
pub const HUNG_UP: &str = "The person sharing closed the connection.";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_refusal_never_repeats_what_was_sent() {
        for error in ["", "Click here", "waiting"] {
            assert_eq!(refusal(error), "Couldn't join.");
        }
        for error in ["no-session", "removed", "paused", "no-seat", "version", "busy", "denied", "timeout"] {
            assert_eq!(error_of(refusal(error)), Some(error));
        }
        assert_eq!(error_of("Couldn't join."), None);
    }
}
