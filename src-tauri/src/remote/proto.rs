//! What computers say to each other about files is in `writan_server::proto`, which the helper on a
//! server speaks too. This adds the name iroh knows it by.

pub use writan_server::proto::*;

/// Names the file protocol to iroh. A paired computer that also speaks `PROTO` 2 says so in `Hello`.
pub const ALPN: &[u8] = b"writan/files/1";
