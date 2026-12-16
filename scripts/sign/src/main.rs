//! Produce base64-wrapped minisign signatures for the existing release feeds.
use anyhow::{Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use minisign::{PublicKeyBox, SecretKeyBox};
use std::{env, fs, io::BufReader};

fn main() -> Result<()> {
    let key = env::var("WRITAN_SIGNING_PRIVATE_KEY")?;
    let password = env::var("WRITAN_SIGNING_PRIVATE_KEY_PASSWORD").unwrap_or_default();
    let decoded = String::from_utf8(STANDARD.decode(key.trim())?)?;
    let secret = SecretKeyBox::from_string(&decoded)?.into_secret_key(Some(password))?;
    let public = PublicKeyBox::from_string(&String::from_utf8(
        STANDARD.decode(env::var("WRITAN_SIGNING_PUBLIC_KEY")?.trim())?,
    )?)?
    .into_public_key()?;
    let files = env::args().skip(1).collect::<Vec<_>>();
    ensure!(!files.is_empty(), "No release files");
    for path in files {
        let file = fs::File::open(&path)?;
        let signature = minisign::sign(Some(&public), &secret, BufReader::new(file), None, None)?;
        minisign::verify(
            &public,
            &signature,
            BufReader::new(fs::File::open(&path)?),
            true,
            false,
            false,
        )?;
        fs::write(
            format!("{path}.sig"),
            STANDARD.encode(signature.to_string()),
        )?;
    }
    Ok(())
}
