use super::*;

/// Written by LibreOffice, which protects a file as Office 2007 does.
const STANDARD: &[u8] = include_bytes!("../../../tests/stress/samples/protected-2007.docx");
/// Written by msoffcrypto-tool, which protects a file as Office does now.
const AGILE: &[u8] = include_bytes!("../../../tests/stress/samples/S2-password.docx");

fn random() -> [u8; RANDOM] {
    std::array::from_fn(|i| (i * 7) as u8)
}

#[test]
fn opens_what_other_apps_wrote() {
    // The SHA-256 of what msoffcrypto-tool finds in them.
    for (file, password, inside) in [(AGILE, "user", "dc1ea26543029197"), (STANDARD, "writan", "be46959000898346")] {
        let hash = crypto::Hash::Sha256.of(&[&open(file, password).unwrap()]);
        assert_eq!(hash[..8].iter().map(|b| format!("{b:02x}")).collect::<String>(), inside);
    }
}

#[test]
fn says_when_the_password_is_wrong() {
    for file in [STANDARD, AGILE, &protect(b"PK", "right", &random())] {
        assert_eq!(open(file, "").unwrap_err(), Error::WrongPassword);
        assert_eq!(open(file, "User").unwrap_err(), Error::WrongPassword);
    }
}

#[test]
fn opens_what_it_wrote() {
    // Around a cipher block, a segment, and a compound file's smallest ordinary stream.
    for size in [0, 1, 15, 16, 17, 4079, 4096, 4097, 100_000] {
        let document: Vec<u8> = (0..size).map(|i| (i % 251) as u8).collect();
        let file = protect(&document, "pässwörd 🔑", &random());
        assert!(open(&file, "pässwörd 🔑").unwrap() == document, "{size} bytes");
    }
}

#[test]
fn refuses_a_damaged_file() {
    let mut file = protect(&[1; 20_000], "p", &random());
    let at = file.windows(17).position(|w| w == [&20_000u64.to_le_bytes()[..], &w[8..]].concat()).unwrap();
    file[at + 9000] ^= 1;
    assert_eq!(open(&file, "p").unwrap_err(), Error::DAMAGED);
    for cut in [0, 7, 512, 3000, file.len() / 2] {
        assert!(open(&file[..cut], "p").is_err());
    }
    // A key half a gigabyte long.
    let info = protect(b"PK", "p", &random());
    let at = info.windows(13).position(|w| w == b"keyBits=\"256\"").unwrap();
    let mut long = info.clone();
    long[at + 9..at + 12].copy_from_slice(b"999");
    assert!(matches!(open(&long, "p"), Err(Error::Unreadable(_))));
}
