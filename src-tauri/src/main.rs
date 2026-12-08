// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // Writan's MCP server for AI agents, which runs on its own (collab/background.rs).
    if std::env::args().nth(1).as_deref() == Some(writan_lib::collab::background::FLAG) {
        std::process::exit(writan_lib::collab::background::serve());
    }
    writan_lib::run()
}
