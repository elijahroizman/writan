//! The ciphers and hashes protected files are made with.

use aes::cipher::{Array, BlockCipherDecrypt, BlockCipherEncrypt, KeyInit};
use aes::{Aes128, Aes192, Aes256};
use hmac::{Hmac, Mac};
use sha1::Sha1;
use sha2::{Digest, Sha256, Sha384, Sha512};

pub const BLOCK: usize = 16;

/// A password as it's hashed: UTF-16, low byte first.
pub fn utf16(text: &str) -> Vec<u8> {
    text.encode_utf16().flat_map(u16::to_le_bytes).collect()
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Hash {
    Sha1,
    Sha256,
    Sha384,
    Sha512,
}

impl Hash {
    pub fn named(name: &str) -> Option<Hash> {
        Some(match name {
            "SHA1" | "SHA-1" => Hash::Sha1,
            "SHA256" | "SHA-256" => Hash::Sha256,
            "SHA384" | "SHA-384" => Hash::Sha384,
            "SHA512" | "SHA-512" => Hash::Sha512,
            _ => return None,
        })
    }

    pub fn size(self) -> usize {
        match self {
            Hash::Sha1 => 20,
            Hash::Sha256 => 32,
            Hash::Sha384 => 48,
            Hash::Sha512 => 64,
        }
    }

    /// The hash of `parts` one after the other.
    pub fn of(self, parts: &[&[u8]]) -> Vec<u8> {
        fn hash<D: Digest>(parts: &[&[u8]]) -> Vec<u8> {
            let mut d = D::new();
            parts.iter().for_each(|p| d.update(p));
            d.finalize().to_vec()
        }
        match self {
            Hash::Sha1 => hash::<Sha1>(parts),
            Hash::Sha256 => hash::<Sha256>(parts),
            Hash::Sha384 => hash::<Sha384>(parts),
            Hash::Sha512 => hash::<Sha512>(parts),
        }
    }

    /// A password hashed over and over, so that trying many takes long.
    pub fn stretch(self, salt: &[u8], password: &[u8], times: u32) -> Vec<u8> {
        fn stretch<D: Digest>(first: Vec<u8>, times: u32) -> Vec<u8> {
            let mut last = first;
            for i in 0..times {
                let next = D::new().chain_update(i.to_le_bytes()).chain_update(&last).finalize();
                last.copy_from_slice(&next);
            }
            last
        }
        let first = self.of(&[salt, password]);
        match self {
            Hash::Sha1 => stretch::<Sha1>(first, times),
            Hash::Sha256 => stretch::<Sha256>(first, times),
            Hash::Sha384 => stretch::<Sha384>(first, times),
            Hash::Sha512 => stretch::<Sha512>(first, times),
        }
    }

    pub fn hmac(self, key: &[u8], data: &[u8]) -> Vec<u8> {
        macro_rules! hmac {
            ($hash:ty) => {{
                let mut mac = <Hmac<$hash> as hmac::KeyInit>::new_from_slice(key).expect("a key of any length will do");
                mac.update(data);
                mac.finalize().into_bytes().to_vec()
            }};
        }
        match self {
            Hash::Sha1 => hmac!(Sha1),
            Hash::Sha256 => hmac!(Sha256),
            Hash::Sha384 => hmac!(Sha384),
            Hash::Sha512 => hmac!(Sha512),
        }
    }
}

pub enum Aes {
    Aes128(Aes128),
    Aes192(Aes192),
    Aes256(Aes256),
}

type Block = [u8; BLOCK];

impl Aes {
    /// Null for a key that isn't 16, 24 or 32 bytes.
    pub fn new(key: &[u8]) -> Option<Aes> {
        Some(match key.len() {
            16 => Aes::Aes128(Aes128::new_from_slice(key).ok()?),
            24 => Aes::Aes192(Aes192::new_from_slice(key).ok()?),
            32 => Aes::Aes256(Aes256::new_from_slice(key).ok()?),
            _ => return None,
        })
    }

    fn encrypt(&self, block: &mut Block) {
        let block = <&mut Array<u8, _>>::from(block);
        match self {
            Aes::Aes128(aes) => aes.encrypt_block(block),
            Aes::Aes192(aes) => aes.encrypt_block(block),
            Aes::Aes256(aes) => aes.encrypt_block(block),
        }
    }

    /// Several blocks go through faster together. What's left of `data` past a whole block stays as it is.
    pub fn decrypt_ecb(&self, data: &mut [u8]) {
        let blocks = Array::slice_as_chunks_mut(data).0;
        match self {
            Aes::Aes128(aes) => aes.decrypt_blocks(blocks),
            Aes::Aes192(aes) => aes.decrypt_blocks(blocks),
            Aes::Aes256(aes) => aes.decrypt_blocks(blocks),
        }
    }

    pub fn decrypt_cbc(&self, iv: &Block, data: &mut [u8]) {
        let whole = data.len() - data.len() % BLOCK;
        let before: Vec<u8> = iv.iter().chain(&data[..whole.saturating_sub(BLOCK)]).copied().collect();
        self.decrypt_ecb(data);
        data[..whole].iter_mut().zip(before).for_each(|(d, b)| *d ^= b);
    }

    pub fn encrypt_cbc(&self, iv: &Block, data: &mut [u8]) {
        let mut last = *iv;
        for block in data.as_chunks_mut::<BLOCK>().0 {
            block.iter_mut().zip(last).for_each(|(d, l)| *d ^= l);
            self.encrypt(block);
            last = *block;
        }
    }
}
