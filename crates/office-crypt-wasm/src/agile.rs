//! Agile encryption, Office 2010's and later. The document is encrypted with a random key, and that
//! key with one made from the password.

use base64::prelude::{Engine, BASE64_STANDARD};
use quick_xml::events::BytesStart;
use quick_xml::events::Event;

use crate::crypto::{Aes, Hash, BLOCK};
use crate::Error;

/// The document is encrypted this much at a time.
const SEGMENT: usize = 4096;
/// What Office uses.
const TIMES: u32 = 100_000;
/// The most [MS-OFFCRYPTO] allows.
const MAX_TIMES: u32 = 10_000_000;

// What each thing is encrypted with is made from the same password or salt and one of these.
const CHECK_INPUT: [u8; 8] = [0xfe, 0xa7, 0xd2, 0x76, 0x3b, 0x4b, 0x9e, 0x79];
const CHECK_HASH: [u8; 8] = [0xd7, 0xaa, 0x0f, 0x6d, 0x30, 0x61, 0x34, 0x4e];
const KEY: [u8; 8] = [0x14, 0x6e, 0x0b, 0xe7, 0xab, 0xac, 0xd0, 0xd6];
const HMAC_KEY: [u8; 8] = [0x5f, 0xb2, 0xad, 0x01, 0x0c, 0xb9, 0xe1, 0xf6];
const HMAC: [u8; 8] = [0xa0, 0x67, 0x7f, 0x02, 0xb2, 0x2c, 0x84, 0x33];

/// A hash cut or filled up to the size of a key or an IV.
fn fit(mut hash: Vec<u8>, size: usize) -> Vec<u8> {
    hash.resize(size, 0x36);
    hash
}

fn iv(hash: Hash, salt: &[u8], what: &[u8]) -> [u8; BLOCK] {
    fit(hash.of(&[salt, what]), BLOCK).try_into().expect("it was made this long")
}

/// How the document, or its key, is encrypted: `keyData` or `encryptedKey`.
struct Cipher {
    hash: Hash,
    /// In bytes.
    key_size: usize,
    salt: Vec<u8>,
}

struct PasswordKey {
    cipher: Cipher,
    times: u32,
    input: Vec<u8>,
    check: Vec<u8>,
    key: Vec<u8>,
}

#[derive(Default)]
struct Info {
    data: Option<Cipher>,
    /// The HMAC's key and the HMAC.
    integrity: Option<(Vec<u8>, Vec<u8>)>,
    password: Option<PasswordKey>,
}

fn attribute(tag: &BytesStart, name: &str) -> Result<String, Error> {
    let found = tag.try_get_attribute(name).ok().flatten().ok_or(Error::DAMAGED)?;
    Ok(found.value.into_owned())
}

fn number(tag: &BytesStart, name: &str) -> Result<u32, Error> {
    attribute(tag, name)?.parse().map_err(|_| Error::DAMAGED)
}

fn bytes(tag: &BytesStart, name: &str) -> Result<Vec<u8>, Error> {
    BASE64_STANDARD.decode(attribute(tag, name)?).map_err(|_| Error::DAMAGED)
}

fn cipher(tag: &BytesStart) -> Result<Cipher, Error> {
    let hash = Hash::named(&attribute(tag, "hashAlgorithm")?);
    let bits = number(tag, "keyBits")?;
    let known = attribute(tag, "cipherAlgorithm")? == "AES"
        && attribute(tag, "cipherChaining")? == "ChainingModeCBC"
        && number(tag, "blockSize")? == BLOCK as u32;
    match hash {
        Some(hash) if known && matches!(bits, 128 | 192 | 256) => {
            Ok(Cipher { hash, key_size: bits as usize / 8, salt: bytes(tag, "saltValue")? })
        }
        _ => Err(Error::Unreadable("This file is protected in a way Writan can’t open.")),
    }
}

fn parse(xml: &[u8]) -> Result<Info, Error> {
    let mut info = Info::default();
    let mut reader = quick_xml::Reader::from_reader(xml);
    loop {
        let tag = match reader.read_event().map_err(|_| Error::DAMAGED)? {
            Event::Start(tag) | Event::Empty(tag) => tag,
            Event::Eof => return Ok(info),
            _ => continue,
        };
        match tag.local_name().as_ref() {
            "keyData" => info.data = Some(cipher(&tag)?),
            "dataIntegrity" => info.integrity = Some((bytes(&tag, "encryptedHmacKey")?, bytes(&tag, "encryptedHmacValue")?)),
            // A certificate can unlock a file too. Its key has no spin count.
            "encryptedKey" if matches!(tag.try_get_attribute("spinCount"), Ok(Some(_))) => {
                info.password = Some(PasswordKey {
                    cipher: cipher(&tag)?,
                    times: number(&tag, "spinCount")?,
                    input: bytes(&tag, "encryptedVerifierHashInput")?,
                    check: bytes(&tag, "encryptedVerifierHashValue")?,
                    key: bytes(&tag, "encryptedKeyValue")?,
                });
            }
            _ => {}
        }
    }
}

/// Decrypts the EncryptedPackage stream in place, all but the size it starts with. `xml` is the
/// EncryptionInfo stream after its version.
pub fn open(xml: &[u8], package: &mut [u8], password: &[u8]) -> Result<(), Error> {
    // Four bytes that are always 0x40 come first.
    let info = parse(xml.get(4..).ok_or(Error::DAMAGED)?)?;
    let data = info.data.ok_or(Error::DAMAGED)?;
    let lock = info.password.ok_or(Error::Unreadable("This file opens with a certificate, not a password, so Writan can’t open it."))?;
    if lock.times > MAX_TIMES {
        return Err(Error::DAMAGED);
    }

    let Cipher { hash, key_size, salt } = lock.cipher;
    let last = hash.stretch(&salt, password, lock.times);
    let salt = fit(salt, BLOCK).try_into().expect("it was made this long");
    let unlock = |what: &[u8], mut bytes: Vec<u8>| {
        Aes::new(&fit(hash.of(&[&last, what]), key_size)).ok_or(Error::DAMAGED)?.decrypt_cbc(&salt, &mut bytes);
        Ok(bytes)
    };
    let (input, check) = (unlock(&CHECK_INPUT, lock.input)?, unlock(&CHECK_HASH, lock.check)?);
    if check.get(..hash.size()) != Some(&hash.of(&[&input])[..]) {
        return Err(Error::WrongPassword);
    }
    let key = unlock(&KEY, lock.key)?;
    let aes = key.get(..data.key_size).and_then(Aes::new).ok_or(Error::DAMAGED)?;

    if let Some((mut key, mut hmac)) = info.integrity {
        aes.decrypt_cbc(&iv(data.hash, &data.salt, &HMAC_KEY), &mut key);
        aes.decrypt_cbc(&iv(data.hash, &data.salt, &HMAC), &mut hmac);
        let key = key.get(..data.hash.size()).ok_or(Error::DAMAGED)?;
        if hmac.get(..data.hash.size()) != Some(&data.hash.hmac(key, package)[..]) {
            return Err(Error::DAMAGED);
        }
    }
    for (i, segment) in package[8..].chunks_mut(SEGMENT).enumerate() {
        aes.decrypt_cbc(&iv(data.hash, &data.salt, &(i as u32).to_le_bytes()), segment);
    }
    Ok(())
}

/// Two salts, what the password is checked with, the document's key and the HMAC's.
pub const RANDOM: usize = 16 + 16 + 16 + 32 + 64;

/// The EncryptionInfo and EncryptedPackage streams of a document, protected as Office does it now:
/// with AES-256 and SHA-512.
pub fn protect(document: &[u8], password: &[u8], random: &[u8; RANDOM]) -> (Vec<u8>, Vec<u8>) {
    let hash = Hash::Sha512;
    let (salt, random) = random.split_at(16);
    let (lock_salt, random) = random.split_at(16);
    let (input, random) = random.split_at(16);
    let (key, hmac_key) = random.split_at(32);

    let aes = Aes::new(key).expect("a 32-byte key");
    let mut package = Vec::with_capacity(8 + document.len().next_multiple_of(BLOCK));
    package.extend((document.len() as u64).to_le_bytes());
    package.extend(document);
    package.resize(8 + document.len().next_multiple_of(BLOCK), 0);
    for (i, segment) in package[8..].chunks_mut(SEGMENT).enumerate() {
        aes.encrypt_cbc(&iv(hash, salt, &(i as u32).to_le_bytes()), segment);
    }
    let seal = |what: &[u8], bytes: &[u8]| {
        let mut bytes = bytes.to_vec();
        aes.encrypt_cbc(&iv(hash, salt, what), &mut bytes);
        BASE64_STANDARD.encode(bytes)
    };
    let hmac = seal(&HMAC, &hash.hmac(hmac_key, &package));
    let hmac_key = seal(&HMAC_KEY, hmac_key);

    let last = hash.stretch(lock_salt, password, TIMES);
    let lock = |what: &[u8], bytes: &[u8]| {
        let mut bytes = bytes.to_vec();
        Aes::new(&fit(hash.of(&[&last, what]), 32))
            .expect("a 32-byte key")
            .encrypt_cbc(lock_salt.try_into().expect("16 bytes"), &mut bytes);
        BASE64_STANDARD.encode(bytes)
    };
    let (check, input, key) = (lock(&CHECK_HASH, &hash.of(&[input])), lock(&CHECK_INPUT, input), lock(&KEY, key));

    let (salt, lock_salt) = (BASE64_STANDARD.encode(salt), BASE64_STANDARD.encode(lock_salt));
    let cipher = r#"saltSize="16" blockSize="16" keyBits="256" hashSize="64" cipherAlgorithm="AES" cipherChaining="ChainingModeCBC" hashAlgorithm="SHA512""#;
    let ns = "http://schemas.microsoft.com/office/2006";
    let xml = format!(
        concat!(
            r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>"#,
            "\r\n",
            r#"<encryption xmlns="{ns}/encryption" xmlns:p="{ns}/keyEncryptor/password" xmlns:c="{ns}/keyEncryptor/certificate">"#,
            r#"<keyData {cipher} saltValue="{salt}"/>"#,
            r#"<dataIntegrity encryptedHmacKey="{hmac_key}" encryptedHmacValue="{hmac}"/>"#,
            r#"<keyEncryptors><keyEncryptor uri="{ns}/keyEncryptor/password"><p:encryptedKey spinCount="{TIMES}" {cipher} saltValue="{lock_salt}""#,
            r#" encryptedVerifierHashInput="{input}" encryptedVerifierHashValue="{check}" encryptedKeyValue="{key}"/></keyEncryptor></keyEncryptors></encryption>"#
        ),
        ns = ns,
        cipher = cipher,
        salt = salt,
        hmac_key = hmac_key,
        hmac = hmac,
        TIMES = TIMES,
        lock_salt = lock_salt,
        input = input,
        check = check,
        key = key,
    );
    let mut info = vec![4, 0, 4, 0, 0x40, 0, 0, 0];
    info.extend(xml.as_bytes());
    (info, package)
}
