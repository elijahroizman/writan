//! Files that are encrypted but open without asking: Excel protects a workbook against changes with
//! one password for everyone ([MS-XLS] 2.2.10, [MS-OFFCRYPTO] 2.3.5 to 2.3.7).

use office_legacy::records::{u16_at, u32_at};

use super::biff::{id, is_start, Recs};

const PASSWORD: &str = "VelvetSweatshop";

/// The stream with its records readable. `None` when it has a password of its own.
pub fn open(mut stream: Vec<u8>) -> Option<Vec<u8>> {
    let mut recs = Recs::new(&stream, 0);
    recs.next();
    // It comes before anything that's encrypted.
    let Some(pass) = recs.take(8).find(|r| r.id == id::FILE_PASS) else { return Some(stream) };
    let d = pass.data;
    // Excel 95 has only the older kind, and doesn't say so.
    let mut cipher = match (d.len(), u16_at(d, 0)?, u16_at(d, 2), u16_at(d, 4)) {
        (4, key, Some(check), _) | (_, 0, Some(key), Some(check)) => {
            (check == verifier(PASSWORD.as_bytes())).then(|| Cipher::Xor(xor_array(key)))?
        }
        (_, 1, Some(1), _) => Cipher::Blocks(Keys::old(d.get(6..54)?)?, None),
        (_, 1, Some(2..=4), _) => Cipher::Blocks(Keys::crypto_api(d.get(6..)?)?, None),
        _ => return None,
    };
    let places: Vec<(usize, usize, usize)> = Recs::new(&stream, 0)
        .map(|r| {
            let plain = is_start(r.id) || matches!(r.id, id::FILE_PASS | 0xE1 | 0x138 | 0x194 | 0x195 | 0x196);
            let skip = match r.id {
                _ if plain => r.data.len(),
                // Where the sheet starts.
                id::SHEET => 4,
                _ => 0,
            };
            (r.at + 4, r.data.len(), skip)
        })
        .collect();
    for (at, len, skip) in places {
        cipher.apply(&mut stream[at..at + len], at, skip.min(len));
    }
    Some(stream)
}

enum Cipher {
    Xor([u8; 16]),
    /// A key for each 1,024 bytes, and the one in use.
    Blocks(Keys, Option<(usize, Box<Rc4>)>),
}

impl Cipher {
    /// Decrypts a record's data, which is at `at` in the stream, but for the first `skip` bytes.
    fn apply(&mut self, data: &mut [u8], at: usize, skip: usize) {
        match self {
            Cipher::Xor(array) => {
                let start = at + data.len();
                for (n, b) in data.iter_mut().enumerate().skip(skip) {
                    *b = b.rotate_left(3) ^ array[(start + n) & 15];
                }
            }
            Cipher::Blocks(keys, open) => {
                for (n, b) in data.iter_mut().enumerate().skip(skip) {
                    let (block, within) = ((at + n) / 1024, (at + n) % 1024);
                    let same = open.as_ref().is_some_and(|(b, rc4)| *b == block && rc4.used <= within);
                    if !same {
                        *open = Some((block, Box::new(Rc4::new(&keys.block(block as u32)))));
                    }
                    if let Some((_, rc4)) = open {
                        while rc4.used < within {
                            rc4.next();
                        }
                        *b ^= rc4.next();
                    }
                }
            }
        }
    }
}

/// What the keys of a file's blocks are made from.
struct Keys {
    start: Vec<u8>,
    sha: bool,
    len: usize,
}

impl Keys {
    /// A 40-bit key. `d` is the salt, then a text and its hash, both encrypted.
    fn old(d: &[u8]) -> Option<Keys> {
        let mut mix = Vec::with_capacity(336);
        let password = md5(&wide(PASSWORD));
        for _ in 0..16 {
            mix.extend(&password[..5]);
            mix.extend(&d[..16]);
        }
        let keys = Keys { start: md5(&mix)[..5].to_vec(), sha: false, len: 16 };
        let mut rc4 = Rc4::new(&keys.block(0));
        let open: Vec<u8> = d[16..48].iter().map(|b| b ^ rc4.next()).collect();
        (md5(&open[..16]) == open[16..]).then_some(keys)
    }

    fn crypto_api(d: &[u8]) -> Option<Keys> {
        let size = u32_at(d, 4)? as usize;
        let bits = u32_at(d, 8 + 16)?;
        let d = d.get(8usize.checked_add(size)?..)?;
        let (salt, check, hash) = (d.get(4..20)?, d.get(20..36)?, d.get(40..60)?);
        let mut mix = salt.to_vec();
        mix.extend(wide(PASSWORD));
        let keys = Keys { start: sha1(&mix).to_vec(), sha: true, len: if bits == 0 { 5 } else { (bits as usize / 8).clamp(5, 16) } };
        let mut rc4 = Rc4::new(&keys.block(0));
        let open: Vec<u8> = check.iter().chain(hash).map(|b| b ^ rc4.next()).collect();
        (sha1(&open[..16])[..] == open[16..]).then_some(keys)
    }

    fn block(&self, n: u32) -> Vec<u8> {
        let mut mix = self.start.clone();
        mix.extend(n.to_le_bytes());
        let mut key = if self.sha { sha1(&mix)[..self.len].to_vec() } else { md5(&mix).to_vec() };
        // A 40-bit key is filled up with zeros.
        if self.len == 5 {
            key.resize(16, 0);
        }
        key
    }
}

fn wide(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

struct Rc4 {
    state: [u8; 256],
    i: u8,
    j: u8,
    used: usize,
}

impl Rc4 {
    fn new(key: &[u8]) -> Rc4 {
        let mut state: [u8; 256] = std::array::from_fn(|n| n as u8);
        let mut j = 0u8;
        for i in 0..256 {
            j = j.wrapping_add(state[i]).wrapping_add(key[i % key.len()]);
            state.swap(i, j as usize);
        }
        Rc4 { state, i: 0, j: 0, used: 0 }
    }

    fn next(&mut self) -> u8 {
        self.used += 1;
        self.i = self.i.wrapping_add(1);
        self.j = self.j.wrapping_add(self.state[self.i as usize]);
        self.state.swap(self.i as usize, self.j as usize);
        self.state[self.state[self.i as usize].wrapping_add(self.state[self.j as usize]) as usize]
    }
}

/// The older kind's check of a password ([MS-OFFCRYPTO] 2.3.7.1).
fn verifier(password: &[u8]) -> u16 {
    let bytes = std::iter::once(password.len() as u8).chain(password.iter().copied());
    let bytes: Vec<u8> = bytes.collect();
    bytes.iter().rev().fold(0u16, |v, b| (v >> 14 & 1 | v << 1 & 0x7FFF) ^ *b as u16) ^ 0xCE4B
}

/// The bytes it mixes the file with, for our password, which has 15 letters ([MS-OFFCRYPTO] 2.3.7.2).
fn xor_array(key: u16) -> [u8; 16] {
    let key = key.to_le_bytes();
    let password = PASSWORD.as_bytes();
    std::array::from_fn(|n| (password.get(n).copied().unwrap_or(0xBB) ^ key[n & 1]).rotate_right(1))
}

/// A message filled up to whole blocks of 64 bytes, its length last.
fn blocks(data: &[u8], length: [u8; 8]) -> Vec<u8> {
    let mut out = data.to_vec();
    out.push(0x80);
    while out.len() % 64 != 56 {
        out.push(0);
    }
    out.extend(length);
    out
}

fn md5(data: &[u8]) -> [u8; 16] {
    const TURNS: [[u32; 4]; 4] = [[7, 12, 17, 22], [5, 9, 14, 20], [4, 11, 16, 23], [6, 10, 15, 21]];
    let mut sum = [0x6745_2301u32, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476];
    for block in blocks(data, (data.len() as u64 * 8).to_le_bytes()).as_chunks::<64>().0 {
        let words = block.as_chunks::<4>().0;
        let [mut a, mut b, mut c, mut d] = sum;
        for i in 0..64 {
            let (mix, word) = match i / 16 {
                0 => (b & c | !b & d, i),
                1 => (d & b | !d & c, 5 * i + 1),
                2 => (b ^ c ^ d, 3 * i + 5),
                _ => (c ^ (b | !d), 7 * i),
            };
            let constant = (((i + 1) as f64).sin().abs() * 4_294_967_296.0) as u32;
            let next = a.wrapping_add(mix).wrapping_add(constant).wrapping_add(u32::from_le_bytes(words[word % 16]));
            (a, d, c, b) = (d, c, b, b.wrapping_add(next.rotate_left(TURNS[i / 16][i % 4])));
        }
        for (s, v) in sum.iter_mut().zip([a, b, c, d]) {
            *s = s.wrapping_add(v);
        }
    }
    let mut out = [0; 16];
    out.as_chunks_mut::<4>().0.iter_mut().zip(sum).for_each(|(o, s)| *o = s.to_le_bytes());
    out
}

fn sha1(data: &[u8]) -> [u8; 20] {
    let mut sum = [0x6745_2301u32, 0xEFCD_AB89, 0x98BA_DCFE, 0x1032_5476, 0xC3D2_E1F0];
    for block in blocks(data, (data.len() as u64 * 8).to_be_bytes()).as_chunks::<64>().0 {
        let mut words = [0u32; 80];
        for (w, b) in words.iter_mut().zip(block.as_chunks::<4>().0) {
            *w = u32::from_be_bytes(*b);
        }
        for i in 16..80 {
            words[i] = (words[i - 3] ^ words[i - 8] ^ words[i - 14] ^ words[i - 16]).rotate_left(1);
        }
        let [mut a, mut b, mut c, mut d, mut e] = sum;
        for (i, w) in words.iter().enumerate() {
            let (mix, constant) = match i / 20 {
                0 => (b & c | !b & d, 0x5A82_7999),
                1 => (b ^ c ^ d, 0x6ED9_EBA1),
                2 => (b & c | b & d | c & d, 0x8F1B_BCDC),
                _ => (b ^ c ^ d, 0xCA62_C1D6),
            };
            let next = a.rotate_left(5).wrapping_add(mix).wrapping_add(e).wrapping_add(constant).wrapping_add(*w);
            (e, d, c, b, a) = (d, c, b.rotate_left(30), a, next);
        }
        for (s, v) in sum.iter_mut().zip([a, b, c, d, e]) {
            *s = s.wrapping_add(v);
        }
    }
    let mut out = [0; 20];
    out.as_chunks_mut::<4>().0.iter_mut().zip(sum).for_each(|(o, s)| *o = s.to_be_bytes());
    out
}

#[test]
fn hashes_are_the_published_ones() {
    let hex = |b: &[u8]| b.iter().map(|b| format!("{b:02x}")).collect::<String>();
    assert_eq!(hex(&md5(b"abc")), "900150983cd24fb0d6963f7d28e17f72");
    assert_eq!(hex(&sha1(b"abc")), "a9993e364706816aba3e25717850c26c9cd0d89d");
    // The check in a real file whose password this is.
    assert_eq!(verifier(b"abc"), 0xCC1A);
    // Lengths around the end of a block.
    assert_eq!(hex(&md5(&[b'a'; 56])), "3b0c8ac703f828b04c6c197006d17218");
    assert_eq!(hex(&sha1(&[b'a'; 64])), "0098ba824b5c16427bd7a1122a5a442a25ec644d");
}
