//! The engine's own hashes.
//!
//! [`Hash64`]: fast and deterministic, a word at a time, for cache keys. Each step can be undone,
//! so someone who wants to can make two inputs collide: never use it where a collision would lose
//! data (a sheet's fingerprint uses SipHash).
//!
//! [`Fnv`]: FNV-1a, a byte at a time, for fingerprints other copies of Writan compare (shared
//! documents): its value doesn't depend on how the bytes are split into writes, and it's what
//! every version so far has sent.

use std::hash::Hasher;

const K: u64 = 0x9e37_79b9_7f4a_7c15;

#[derive(Clone, Copy, Debug)]
pub struct Hash64(pub u64);

impl Default for Hash64 {
    fn default() -> Hash64 {
        Hash64(0xcbf2_9ce4_8422_2325)
    }
}

impl Hash64 {
    #[inline]
    fn mix(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(23) ^ word).wrapping_mul(K);
    }

    /// The hash of some bytes.
    pub fn of(bytes: &[u8]) -> u64 {
        let mut h = Hash64::default();
        h.write(bytes);
        h.finish()
    }
}

impl Hasher for Hash64 {
    #[inline]
    fn finish(&self) -> u64 {
        // Spread every input bit over the result.
        let mut h = self.0;
        h ^= h >> 32;
        h = h.wrapping_mul(0xd6e8_feb8_6659_fd93);
        h ^= h >> 32;
        h
    }

    #[inline]
    fn write(&mut self, bytes: &[u8]) {
        let (words, rest) = bytes.as_chunks::<8>();
        for w in words {
            self.mix(u64::from_le_bytes(*w));
        }
        let mut last = [0u8; 8];
        last[..rest.len()].copy_from_slice(rest);
        // The length keeps "a" and "a\0" apart.
        self.mix(u64::from_le_bytes(last) ^ ((rest.len() as u64) << 59));
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
        self.mix(i as u64);
    }
    #[inline]
    fn write_u16(&mut self, i: u16) {
        self.mix(i as u64);
    }
    #[inline]
    fn write_u32(&mut self, i: u32) {
        self.mix(i as u64);
    }
    #[inline]
    fn write_u64(&mut self, i: u64) {
        self.mix(i);
    }
    /// The same on 32- and 64-bit targets.
    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.mix(i as u64);
    }
}

/// FNV-1a over bytes. Changing it changes what shared documents send each other.
#[derive(Clone, Copy, Debug)]
pub struct Fnv(pub u64);

impl Default for Fnv {
    fn default() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
}

impl Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= *b as u64;
            self.0 = self.0.wrapping_mul(0x100_0000_01b3);
        }
    }
}

impl std::io::Write for Fnv {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        Hasher::write(self, buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

impl std::io::Write for Hash64 {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        Hasher::write(self, buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;
    use std::hash::Hash;

    fn of<T: Hash>(v: T) -> u64 {
        let mut h = Hash64::default();
        v.hash(&mut h);
        h.finish()
    }

    #[test]
    fn near_inputs_differ() {
        let mut seen = HashSet::new();
        for i in 0..20_000u32 {
            assert!(seen.insert(of(i)));
            assert!(seen.insert(of(format!("{i}"))));
            assert!(seen.insert(of((i, "x"))));
        }
        assert_ne!(Hash64::of(b"a"), Hash64::of(b"a\0"));
        assert_ne!(of(("ab", "c")), of(("a", "bc")));
        assert_ne!(of(1.0f64.to_bits()), of(2.0f64.to_bits()));
    }

    #[test]
    fn fnv_is_the_same_however_the_bytes_are_split() {
        let mut a = Fnv::default();
        Hasher::write(&mut a, b"hello");
        let mut b = Fnv::default();
        Hasher::write(&mut b, b"he");
        Hasher::write(&mut b, b"llo");
        assert_eq!(a.finish(), b.finish());
        // FNV-1a's published value for "hello", which earlier versions sent.
        assert_eq!(a.finish(), 0xa430_d846_80aa_bd0b);
    }

    #[test]
    fn it_is_the_same_everywhere() {
        // A change here changes nothing saved, but every build must agree (shared documents compare these).
        assert_eq!(Hash64::of(b"writan"), 0xc110_ba74_c58a_4440);
    }
}
