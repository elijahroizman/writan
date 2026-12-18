//! Signed downloads: the updater's public key, and checking a file against it, as the Tauri
//! updater does. The Linux nightly packages are signed this way (`desktop signer sign`).

/// The updater's public key from desktop.json: base64 of a minisign public key file.
pub(crate) fn updater_pubkey(app: &crate::Services) -> Result<String, String> {
    let _ = app;
    let manifest: serde_json::Value =
        serde_json::from_str(include_str!("../desktop.json")).map_err(|e| e.to_string())?;
    manifest["plugins"]
        .get("updater")
        .and_then(|updater| updater.get("pubkey"))
        .and_then(|key| key.as_str())
        .map(str::to_owned)
        .ok_or_else(|| "This build can't check signatures.".to_string())
}

fn base64_text(value: &str) -> Option<String> {
    use base64::Engine;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(value.trim())
        .ok()?;
    String::from_utf8(bytes).ok()
}

/// Why a signed download didn't pass [`check_signature`].
pub(crate) enum SignatureError {
    /// The signature file or the key can't be read.
    Damaged,
    /// The signature doesn't match the file.
    Mismatch,
    /// The signature is good, but its trusted comment names another file.
    OtherFile,
}

/// Check a download against the release signing key, as the updater does, and that the
/// signature was made for this file (its trusted comment names it), so an older signed
/// file can't stand in for the one asked for. The Linux nightly packages are signed this way
/// (`desktop signer sign`).
pub(crate) fn check_signature(
    bytes: &[u8],
    signature: &[u8],
    pubkey: &str,
    file_name: &str,
) -> Result<(), SignatureError> {
    let key = base64_text(pubkey).ok_or(SignatureError::Damaged)?;
    let key = minisign_verify::PublicKey::decode(&key).map_err(|_| SignatureError::Damaged)?;
    let signature = std::str::from_utf8(signature)
        .ok()
        .and_then(base64_text)
        .ok_or(SignatureError::Damaged)?;
    let signature =
        minisign_verify::Signature::decode(&signature).map_err(|_| SignatureError::Mismatch)?;
    key.verify(bytes, &signature, true)
        .map_err(|_| SignatureError::Mismatch)?;
    let signed_for = signature
        .trusted_comment()
        .split('\t')
        .find_map(|part| part.strip_prefix("file:"))
        .unwrap_or_default();
    if signed_for != file_name {
        return Err(SignatureError::OtherFile);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    // Made with `desktop signer generate` / `desktop signer sign` on a throwaway key, like the release workflow does.
    const TEST_PUBKEY: &str = "dW50cnVzdGVkIGNvbW1lbnQ6IG1pbmlzaWduIHB1YmxpYyBrZXk6IDA3MDlCRUYwQ0MwQkY1QTYKUldTbTlRdk04TDRKQjFMVWZjMExpSllvU0xQVnpKWHVFNi9WNE1HVm1iSnlNN1VhWURvRGNnQUEK";
    const TEST_SIGNATURE: &[u8] = b"dW50cnVzdGVkIGNvbW1lbnQ6IHNpZ25hdHVyZSBmcm9tIHRhdXJpIHNlY3JldCBrZXkKUlVTbTlRdk04TDRKQnhEaStoYnF1YW5IQmc2Q2xEdnA0Y1BNdUFpVnp6SkpWVVBWaG1FRUt6LzJXam8wT0Rha2E3VitpM2JzckV0UldMamhpbGVoZHBiSDJkN1lvWUwwQVFFPQp0cnVzdGVkIGNvbW1lbnQ6IHRpbWVzdGFtcDoxNzkyMjkyMzk4CWZpbGU6ZGVtby0xLjAuMC56aXAKOFRjL1VDZVF1V0lrd1VCaTE2ck43aFRnd1hRUjZzS1o3VmN1L1Z6dUpGNHlVZjN5QVFjUzh4c0R3T0R4ZkNuVHRFM2dMOUw1VU1YbnpNTVVhUVA4Q0E9PQo=";

    #[test]
    fn accepts_only_a_signature_for_this_file() {
        let ok =
            |bytes: &[u8], name| check_signature(bytes, TEST_SIGNATURE, TEST_PUBKEY, name).is_ok();
        assert!(ok(b"plugin bytes", "demo-1.0.0.zip"));
        assert!(!ok(b"plugin bytes!", "demo-1.0.0.zip"));
        // A genuine signature for another file can't stand in for this one.
        assert!(!ok(b"plugin bytes", "demo-2.0.0.zip"));
    }

    #[test]
    fn the_updater_key_is_in_the_manifest() {
        assert!(updater_pubkey(&crate::Services::new(|_, _| {})).is_ok());
    }
}
