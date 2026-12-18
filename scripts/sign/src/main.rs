//! Produce base64-wrapped minisign signatures for the existing release feeds,
//! or with `--verify`, check files against the `.sig` beside each one, as the
//! Tauri updater reads them.
use anyhow::{Context, Result, ensure};
use base64::{Engine, engine::general_purpose::STANDARD};
use minisign::{PublicKey, PublicKeyBox, SecretKeyBox, SignatureBox};
use std::{env, fs, io::BufReader};

fn public_key() -> Result<PublicKey> {
    Ok(PublicKeyBox::from_string(&String::from_utf8(
        STANDARD.decode(env::var("WRITAN_SIGNING_PUBLIC_KEY")?.trim())?,
    )?)?
    .into_public_key()?)
}

fn verify(public: &PublicKey, path: &str) -> Result<()> {
    let sig = fs::read_to_string(format!("{path}.sig")).with_context(|| format!("{path}.sig"))?;
    let signature = SignatureBox::from_string(&String::from_utf8(STANDARD.decode(sig.trim())?)?)?;
    minisign::verify(
        public,
        &signature,
        BufReader::new(fs::File::open(path)?),
        true,
        false,
        false,
    )
    .with_context(|| format!("{path} does not match its signature"))?;
    Ok(())
}

fn main() -> Result<()> {
    let public = public_key()?;
    let mut files = env::args().skip(1).collect::<Vec<_>>();
    if files.first().map(String::as_str) == Some("--verify") {
        files.remove(0);
        ensure!(!files.is_empty(), "No release files");
        for path in files {
            verify(&public, &path)?;
            println!("{path}: signature matches the updater key");
        }
        return Ok(());
    }
    let key = env::var("WRITAN_SIGNING_PRIVATE_KEY")?;
    let password = env::var("WRITAN_SIGNING_PRIVATE_KEY_PASSWORD").unwrap_or_default();
    let decoded = String::from_utf8(STANDARD.decode(key.trim())?)?;
    let secret = SecretKeyBox::from_string(&decoded)?.into_secret_key(Some(password))?;
    ensure!(!files.is_empty(), "No release files");
    for path in files {
        let file = fs::File::open(&path)?;
        let signature = minisign::sign(Some(&public), &secret, BufReader::new(file), None, None)?;
        fs::write(
            format!("{path}.sig"),
            STANDARD.encode(signature.to_string()),
        )?;
        verify(&public, &path)?;
    }
    Ok(())
}
