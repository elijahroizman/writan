use std::collections::HashMap;

pub fn fonts() -> HashMap<String, Vec<u8>> {
    macro_rules! font {
        ($file:literal) => {
            include_bytes!(concat!("../../../../src/engine/fonts/", $file)).to_vec()
        };
    }
    HashMap::from([
        ("carlito:regular".into(), font!("Carlito-Regular.woff2")),
        ("carlito:bold-italic".into(), font!("Carlito-BoldItalic.woff2")),
        ("liberation-sans:regular".into(), font!("LiberationSans-Regular.woff2")),
        ("noto-arabic:regular".into(), font!("pdf/NotoSansArabic-Regular.woff2")),
        ("noto-math:regular".into(), font!("pdf/NotoSansMath-Regular.woff2")),
        ("noto-sans:regular".into(), font!("pdf/NotoSans-Regular.woff2")),
    ])
}
