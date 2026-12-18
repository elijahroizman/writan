// The open-source licenses of everything in the app, as main's Settings ›
// About › Open-source licenses: each crate in Cargo.lock and each bundled
// font and icon set, with its license files. build.rs collects them.
use serde::Deserialize;

#[derive(Deserialize)]
pub struct Licenses {
    /// Name, version, SPDX license and the indexes of its texts.
    pub packages: Vec<(String, String, String, Vec<usize>)>,
    pub texts: Vec<String>,
}

/// Reads the list. Settings keeps it while the page is open, and drops it
/// when Settings closes.
pub fn load() -> Licenses {
    let packed: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/licenses.json.br"));
    let mut json = Vec::new();
    let read = brotli_decompressor::BrotliDecompress(&mut std::io::Cursor::new(packed), &mut json);
    read.ok()
        .and_then(|_| serde_json::from_slice(&json).ok())
        .unwrap_or(Licenses {
            packages: vec![],
            texts: vec![],
        })
}

#[cfg(test)]
mod tests {
    #[test]
    fn every_bundled_font_has_its_license() {
        let l = super::load();
        for name in ["Inter", "Carlito", "Caladea", "Latin Modern Math"] {
            let p = l.packages.iter().find(|p| p.0 == name).expect(name);
            assert!(!p.3.is_empty() && !l.texts[p.3[0]].is_empty(), "{name}");
        }
        assert!(l.packages.iter().any(|p| p.0 == "gpui"));
    }
}
