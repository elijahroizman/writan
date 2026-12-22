//! Session ids, tokens and keys for shared documents.

use base64::engine::general_purpose::URL_SAFE_NO_PAD;
use base64::Engine;

/// `bytes` random bytes from the system, as URL-safe text.
pub(crate) fn random_text(bytes: usize) -> Result<String, String> {
    let mut buf = vec![0u8; bytes];
    getrandom::fill(&mut buf).map_err(|e| e.to_string())?;
    Ok(URL_SAFE_NO_PAD.encode(buf))
}

/// A name for a new history of a document (`store::Head::epoch`): 16 hex digits.
pub(crate) fn new_epoch() -> String {
    let mut buf = [0; 8];
    // Without the system's random bytes there's no token either, and so no session.
    let _ = getrandom::fill(&mut buf);
    format!("{:016x}", u64::from_be_bytes(buf))
}
