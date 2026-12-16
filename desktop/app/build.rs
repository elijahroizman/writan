// The math font is loaded only when the first equation needs layout. Keep
// the original OpenType bytes intact, including its MATH table and hints.
use std::{env, fs::File, path::PathBuf};
fn main() -> std::io::Result<()> {
    const FONT: &str = "../../src/engine/fonts/math/latinmodern-math.otf";
    println!("cargo:rerun-if-changed={FONT}");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("math.otf.br");
    brotli::BrotliCompress(
        &mut File::open(FONT)?,
        &mut File::create(out)?,
        &brotli::enc::BrotliEncoderParams {
            quality: 10,
            ..Default::default()
        },
    )?;
    Ok(())
}
