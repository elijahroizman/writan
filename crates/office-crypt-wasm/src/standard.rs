//! Standard encryption, Office 2007's: AES with a key made from the password's SHA-1.

use crate::crypto::{Aes, Hash};
use crate::Error;

const AES: u32 = 0x20;
const TIMES: u32 = 50_000;

/// Decrypts `document` in place. `info` is the EncryptionInfo stream after its version.
pub fn open(info: &[u8], document: &mut [u8], password: &[u8]) -> Result<(), Error> {
    let word = |at: usize| info.get(at..at + 4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).ok_or(Error::DAMAGED);
    // The flags, the header's size, the header, and then what the password is checked against.
    if word(0)? & AES == 0 {
        return Err(Error::Unreadable("This file is protected in a way Writan can’t open."));
    }
    let key_size = word(8 + 16)? as usize / 8;
    let verifier = usize::try_from(word(4)?).ok().and_then(|size| info.get(8usize.checked_add(size)?..)).ok_or(Error::DAMAGED)?;
    let (Some(salt), Some(input), Some(hash)) = (verifier.get(4..20), verifier.get(20..36), verifier.get(40..72)) else {
        return Err(Error::DAMAGED);
    };

    let last = Hash::Sha1.stretch(salt, password, TIMES);
    let last = Hash::Sha1.of(&[&last, &0u32.to_le_bytes()]);
    let half = |fill: u8| {
        let mut block = [fill; 64];
        block.iter_mut().zip(&last).for_each(|(b, l)| *b ^= l);
        Hash::Sha1.of(&[&block])
    };
    let key = [half(0x36), half(0x5c)].concat();
    let aes = key.get(..key_size).and_then(Aes::new).ok_or(Error::DAMAGED)?;

    let (mut input, mut hash) = (input.to_vec(), hash.to_vec());
    aes.decrypt_ecb(&mut input);
    aes.decrypt_ecb(&mut hash);
    if Hash::Sha1.of(&[&input]) != hash[..20] {
        return Err(Error::WrongPassword);
    }
    aes.decrypt_ecb(document);
    Ok(())
}
