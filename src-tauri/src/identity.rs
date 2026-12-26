//! What this copy of Writan is called, and the names it keeps its things under.
//!
//! Writan Dev (`.github/workflows/dev-app.yml`) is a branch built as an app to try beside the
//! installed Writan. Everything the two would otherwise share on a computer goes by these names,
//! so trying a branch never changes the real one's files, settings, login item, agents or
//! `writan` command. Its bundle's names are in `tauri.dev-app.conf.json`.

/// Whether this is Writan Dev. The frontend has the same switch (`isDevCopy` in lib/platform.ts).
pub const DEV_COPY: bool =
    matches!(option_env!("VITE_DEV_COPY"), Some(v) if matches!(v.as_bytes(), b"1"));

/// Why Writan Dev won't do what would reach the installed Writan. The page doesn't offer these,
/// but a changed interface could still ask.
pub const NOT_IN_DEV: &str = "Writan Dev doesn't do this.";

const fn name(writan: &'static str, dev: &'static str) -> &'static str {
    if DEV_COPY {
        dev
    } else {
        writan
    }
}

/// The app's name: `productName` in the Tauri config.
pub const APP: &str = name("Writan", "Writan Dev");

/// The executable and the command in a terminal (`mainBinaryName`), and what agents call its MCP
/// server.
pub const COMMAND: &str = name("writan", "writan-dev");

/// The app's `identifier` in the Tauri config, which names its data folder and login item.
pub const IDENTIFIER: &str = name("com.eliroizman.workspace", "com.eliroizman.workspace.dev");

/// The MCP server's port when it's free. Agents remember the address, so Writan Dev never takes
/// the installed Writan's.
pub const MCP_PORT: u16 = if DEV_COPY { 47816 } else { 47815 };
