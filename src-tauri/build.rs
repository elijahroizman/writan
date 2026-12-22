fn main() {
    tauri_build::build();
    embed_helpers();

    // A `tauri build` copy under target/ is a real Writan.app, so Spotlight
    // will offer it in Open With next to the installed app. The empty marker
    // keeps that directory out of the index. Launching the installed app also
    // writes this if it finds an older build that was already indexed.
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("macos") {
        let manifest = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap());
        ignore_in_spotlight(&manifest.join("target"));
        if let Ok(dir) = std::env::var("CARGO_TARGET_DIR") {
            ignore_in_spotlight(std::path::Path::new(&dir));
        }
    }
}

/// Puts the server helpers scripts/helper.mjs built inside the app: `HELPERS`, each one's
/// architecture, digest and gzipped bytes. A build without them can't add a server, and says so.
/// A release fails without them (`WRITAN_REQUIRE_HELPER`).
fn embed_helpers() {
    use std::fmt::Write as _;
    let dir = std::path::PathBuf::from(std::env::var("CARGO_MANIFEST_DIR").unwrap()).join("helper");
    println!("cargo:rerun-if-changed={}", dir.display());
    println!("cargo:rerun-if-env-changed=WRITAN_REQUIRE_HELPER");
    let mut list = String::new();
    for arch in ["x86_64", "aarch64"] {
        let packed = dir.join(format!("{arch}.gz"));
        println!("cargo:rerun-if-changed={}", packed.display());
        match std::fs::read_to_string(dir.join(format!("{arch}.sha256"))) {
            Ok(sha256) if packed.is_file() && sha256.len() == 64 => {
                let _ = writeln!(list, "({arch:?}, {sha256:?}, include_bytes!({packed:?})),");
            }
            _ if std::env::var("WRITAN_REQUIRE_HELPER").as_deref() == Ok("1") => {
                panic!("no {arch} server helper: run `npm run helper` first");
            }
            _ => {}
        }
    }
    let out = std::path::PathBuf::from(std::env::var("OUT_DIR").unwrap()).join("helpers.rs");
    std::fs::write(
        out,
        format!("pub static HELPERS: &[(&str, &str, &[u8])] = &[{list}];\n"),
    )
    .unwrap();
}

fn ignore_in_spotlight(dir: &std::path::Path) {
    if std::fs::create_dir_all(dir).is_ok() {
        let _ = std::fs::write(dir.join(".metadata_never_index"), b"");
    }
}
