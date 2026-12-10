// Prevents an extra console window on Windows in release builds.
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    // `writan mcp`, `writan status`, and the checks before `writan <paths>` (command.rs).
    if let Some(code) = writan_lib::command::run() {
        std::process::exit(code);
    }
    writan_lib::run()
}
