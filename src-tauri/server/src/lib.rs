//! What Writan's app and its helper on a server share: file access, version history, and the
//! protocol the app opens another computer's files with (docs/internals/remote-files.md).
//!
//! The helper is `writan-server`. The app copies it to a server over SSH and talks to it over that
//! same connection's standard input and output. It opens no port, runs as the account that signed
//! in and ends with the connection.
//!
//! What a request may reach is decided by an `Access`. `Account` is everything the signed-in account
//! can open, and only the helper's `main` makes one. Paired computers get the folders someone chose
//! (`remote/host.rs` in the app). People a document is shared with have neither: they never speak
//! this protocol.

pub mod codec;
pub mod files;
pub mod history;
pub mod mcp;
pub mod mux;
pub mod proto;
pub mod save;
pub mod serve;
