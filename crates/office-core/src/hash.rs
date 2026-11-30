//! One fast, deterministic 64-bit hash for the engine's own fingerprints and cache keys: a
//! word at a time, the same on every platform and every run. Not for anything an attacker picks
//! to collide, and never stored in files.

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
    fn it_is_the_same_everywhere() {
        // A change here changes nothing saved, but every build must agree (shared documents compare these).
        assert_eq!(Hash64::of(b"writan"), 0xc110_ba74_c58a_4440);
    }
}
