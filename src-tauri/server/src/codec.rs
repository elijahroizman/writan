//! How version history compresses its objects: zstd in the app, and deflate in the helper, which has
//! to be pure Rust. Each only ever reads its own objects.

use std::io::{self, Read, Write};

// The helper's, which the app's build has no use for.
#[cfg(feature = "zstd")]
use flate2 as _;

/// Starts a compressed object.
#[cfg(feature = "zstd")]
pub const MAGIC: &[u8; 8] = b"WRHISTZ1";
#[cfg(not(feature = "zstd"))]
pub const MAGIC: &[u8; 8] = b"WRHISTD1";

#[cfg(feature = "zstd")]
const ZSTD_LEVEL: i32 = 3;

#[cfg(feature = "zstd")]
pub struct Encoder<W: Write>(zstd::stream::write::Encoder<'static, W>);
#[cfg(not(feature = "zstd"))]
pub struct Encoder<W: Write>(flate2::write::DeflateEncoder<W>);

impl<W: Write> Encoder<W> {
    pub fn new(to: W) -> io::Result<Self> {
        #[cfg(feature = "zstd")]
        return zstd::stream::write::Encoder::new(to, ZSTD_LEVEL).map(Encoder);
        #[cfg(not(feature = "zstd"))]
        Ok(Encoder(flate2::write::DeflateEncoder::new(
            to,
            flate2::Compression::fast(),
        )))
    }

    pub fn finish(self) -> io::Result<W> {
        self.0.finish()
    }
}

impl<W: Write> Write for Encoder<W> {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.0.write(buf)
    }

    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

pub fn encode(bytes: &[u8]) -> io::Result<Vec<u8>> {
    let mut encoder = Encoder::new(Vec::new())?;
    encoder.write_all(bytes)?;
    encoder.finish()
}

pub fn decode(bytes: &[u8]) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    #[cfg(feature = "zstd")]
    zstd::stream::read::Decoder::new(bytes)?.read_to_end(&mut out)?;
    #[cfg(not(feature = "zstd"))]
    flate2::read::DeflateDecoder::new(bytes).read_to_end(&mut out)?;
    Ok(out)
}
