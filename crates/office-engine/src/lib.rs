//! The shared document engine.
//!
//! The office compiler reads files into one model; this crate lays that model out, draws it and
//! edits it. What Word, PowerPoint and Excel share lives here: measuring and breaking text into
//! lines, tables, shapes and their geometry, positions in text, selections, editing steps with
//! undo, and the display list the app paints. Each layer crate adds what only its format has on
//! top: pages and sections for Word, slides and placeholders for PowerPoint, the grid for Excel.
//!
//! Text is measured by the host (see [`measure::Measurer`]), so what's measured is exactly what
//! the app's text engine draws, system fonts included. Lengths are CSS pixels at 96 per inch.
//!
//! See `docs/internals/office-engine.md` for the design.

pub mod borders;
pub mod collab;
pub mod cuts;
pub mod display;
pub mod edit;
pub mod floats;
pub mod flow;
pub mod geometry;
pub mod history;
pub mod html;
pub mod measure;
pub mod merge;
pub mod on_demand;
pub mod painter;
pub mod para;
pub mod pos;
pub mod reopened;
pub mod rich;
pub mod style;
pub mod testing;
pub mod text;
pub mod trail;

/// FNV-1a 64-bit hasher, shared across layout caching, paragraph fingerprinting, and collab.
pub struct Fnv(pub u64);

impl Default for Fnv {
    fn default() -> Fnv {
        Fnv(0xcbf2_9ce4_8422_2325)
    }
}

impl Fnv {
    #[inline]
    pub fn write_bytes(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 ^= *b as u64;
            self.0 = self.0.wrapping_mul(0x100_0000_01b3);
        }
    }
}

impl std::hash::Hasher for Fnv {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        self.write_bytes(bytes);
    }
}

impl std::io::Write for Fnv {
    fn write(&mut self, buf: &[u8]) -> std::io::Result<usize> {
        self.write_bytes(buf);
        Ok(buf.len())
    }
    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

/// Fast non-cryptographic 64-bit hasher for internal layout and measurement caches.
#[derive(Default)]
pub struct FxHasher(u64);

impl FxHasher {
    const K: u64 = 0x517cc1b727220a95;

    #[inline]
    fn mix(&mut self, word: u64) {
        self.0 = (self.0.rotate_left(5) ^ word).wrapping_mul(Self::K);
    }
}

impl std::hash::Hasher for FxHasher {
    #[inline]
    fn finish(&self) -> u64 {
        self.0
    }

    #[inline]
    fn write(&mut self, mut bytes: &[u8]) {
        while bytes.len() >= 8 {
            self.mix(u64::from_ne_bytes(bytes[..8].try_into().unwrap()));
            bytes = &bytes[8..];
        }
        if bytes.len() >= 4 {
            self.mix(u32::from_ne_bytes(bytes[..4].try_into().unwrap()) as u64);
            bytes = &bytes[4..];
        }
        for &b in bytes {
            self.mix(b as u64);
        }
    }

    #[inline]
    fn write_u8(&mut self, i: u8) {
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

    #[inline]
    fn write_usize(&mut self, i: usize) {
        self.mix(i as u64);
    }
}

/// [`std::hash::BuildHasher`] for [`FxHasher`].
#[derive(Copy, Clone, Default)]
pub struct FxBuildHasher;

impl std::hash::BuildHasher for FxBuildHasher {
    type Hasher = FxHasher;
    #[inline]
    fn build_hasher(&self) -> FxHasher {
        FxHasher(0)
    }
}

/// Hash map using [`FxBuildHasher`] for internal caches with pre-hashed or integer keys.
pub type FxHashMap<K, V> = std::collections::HashMap<K, V, FxBuildHasher>;
