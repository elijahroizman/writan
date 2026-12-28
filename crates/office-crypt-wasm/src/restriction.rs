//! The password that takes a restriction off a Word document (`w:documentProtection`) or a sheet's protection off
//! (`sheetProtection`, whose password is hashed `plain`). It's only a hash to compare with:
//! the document isn't encrypted.
//!
//! Word first makes the password the 32-bit key older versions had, by [MS-OFFCRYPTO] 2.3.7.4 (`Password Verifier Derivation
//! Method 2`), and hashes that key written in hexadecimal, as [MS-OE376] 2.1.410 says. There the salt is said to come after
//! it, but in what Word writes it comes first.

use crate::crypto::{utf16, Hash};

const INITIAL: [u16; 15] =
    [0xE1F0, 0x1D0F, 0xCC9C, 0x84C0, 0x110C, 0x0E10, 0xF1CE, 0x313E, 0x1872, 0xE139, 0xD40F, 0x84F9, 0x280C, 0xA96A, 0x4EC3];
/// What each bit of a character changes, for the last character to have in the last row.
const BITS: [[u16; 7]; 15] = [
    [0xAEFC, 0x4DD9, 0x9BB2, 0x2745, 0x4E8A, 0x9D14, 0x2A09],
    [0x7B61, 0xF6C2, 0xFDA5, 0xEB6B, 0xC6F7, 0x9DCF, 0x2BBF],
    [0x4563, 0x8AC6, 0x05AD, 0x0B5A, 0x16B4, 0x2D68, 0x5AD0],
    [0x0375, 0x06EA, 0x0DD4, 0x1BA8, 0x3750, 0x6EA0, 0xDD40],
    [0xD849, 0xA0B3, 0x5147, 0xA28E, 0x553D, 0xAA7A, 0x44D5],
    [0x6F45, 0xDE8A, 0xAD35, 0x4A4B, 0x9496, 0x390D, 0x721A],
    [0xEB23, 0xC667, 0x9CEF, 0x29FF, 0x53FE, 0xA7FC, 0x5FD9],
    [0x47D3, 0x8FA6, 0x0F6D, 0x1EDA, 0x3DB4, 0x7B68, 0xF6D0],
    [0xB861, 0x60E3, 0xC1C6, 0x93AD, 0x377B, 0x6EF6, 0xDDEC],
    [0x45A0, 0x8B40, 0x06A1, 0x0D42, 0x1A84, 0x3508, 0x6A10],
    [0xAA51, 0x4483, 0x8906, 0x022D, 0x045A, 0x08B4, 0x1168],
    [0x76B4, 0xED68, 0xCAF1, 0x85C3, 0x1BA7, 0x374E, 0x6E9C],
    [0x3730, 0x6E60, 0xDCC0, 0xA9A1, 0x4363, 0x86C6, 0x1DAD],
    [0x3331, 0x6662, 0xCCC4, 0x89A9, 0x0373, 0x06E6, 0x0DCC],
    [0x1021, 0x2042, 0x4084, 0x8108, 0x1231, 0x2462, 0x48C4],
];

/// The older key, as its bytes in hexadecimal, low byte first.
fn older_key(password: &str) -> String {
    let chars: Vec<u8> = password.encode_utf16().take(15).map(|c| if c as u8 != 0 { c as u8 } else { (c >> 8) as u8 }).collect();
    if chars.is_empty() {
        return "00000000".into();
    }
    let mut high = INITIAL[chars.len() - 1];
    for (c, bits) in chars.iter().zip(&BITS[15 - chars.len()..]) {
        (0..7).filter(|b| c >> b & 1 == 1).for_each(|b| high ^= bits[b]);
    }
    let turn = |v: u16| v << 1 & 0x7FFF | v >> 14 & 1;
    let low = turn(chars.iter().rev().fold(0, |v, &c| turn(v) ^ u16::from(c))) ^ chars.len() as u16 ^ 0xCE4B;
    [low.to_le_bytes(), high.to_le_bytes()].concat().iter().map(|b| format!("{b:02X}")).collect()
}

/// The most times Word hashes one ([MS-OE376]).
const MOST: u32 = 5_000_000;

/// The hash of a password as Word has it, or with `plain` of the password itself, as other apps write it for the newer
/// attributes. Without an algorithm it's what Excel had for a sheet before 2013 ([MS-OFFCRYPTO] 2.3.7.1): the older key's
/// low half, as the file reads it. `None` for a hash that isn't known here.
pub fn hash(password: &str, algorithm: &str, salt: &[u8], times: u32, plain: bool) -> Option<Vec<u8>> {
    if algorithm.is_empty() {
        let key = u16::from_str_radix(&older_key(password)[..4], 16).ok()?;
        return Some(key.to_le_bytes().to_vec());
    }
    let hash = Hash::named(algorithm).filter(|_| times <= MOST)?;
    let key = if plain { utf16(password) } else { utf16(&older_key(password)) };
    Some((0..times).fold(hash.of(&[salt, &key]), |last, i| hash.of(&[&last, &i.to_le_bytes()])))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hashes_a_password_as_word_does() {
        // The key is [MS-OE376]'s example. The salt and the hash are from a document Word 2010 protected with this password.
        assert_eq!(older_key("Example"), "7EEDCE64");
        let salt = [0xd9, 0x9f, 0xa2, 0xee, 0x8f, 0xf4, 0x11, 0x9c, 0x94, 0x35, 0xa9, 0x15, 0x79, 0x6c, 0xd4, 0xff];
        let is = [0x31, 0x41, 0xdb, 0x72, 0x6a, 0x42, 0xf4, 0x09, 0xe5, 0x2e, 0xc7, 0x7d, 0xbf, 0x79, 0x56, 0xd2, 0x3d, 0xf4, 0xcb, 0xa1];
        assert_eq!(hash("Example", "SHA-1", &salt, 100_000, false).unwrap(), is);
        assert_ne!(hash("example", "SHA-1", &salt, 100_000, false).unwrap(), is);
        assert!(hash("Example", "1", &salt, 1, false).is_none() && hash("Example", "SHA-1", &salt, u32::MAX, false).is_none());
        assert_eq!(older_key(""), "00000000");
        // As openpyxl has it for the same password.
        assert_eq!(hash("test", "", &[], 0, true).unwrap(), [0xCB, 0xEB]);
    }
}
