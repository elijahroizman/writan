// The shipped shaders are static. Parse and validate all four variants with
// the exact Naga version that the Linux renderer uses to load the modules.
#[path = "src/shader_sources.rs"]
mod shader_sources;
use shader_sources::*;
use std::{env, fs::File, path::PathBuf};

fn main() -> Result<(), Box<dyn std::error::Error>> {
    if !matches!(
        env::var("CARGO_CFG_TARGET_OS")?.as_str(),
        "linux" | "freebsd"
    ) {
        return Ok(());
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    for (file, source) in [
        ("storage.br", STORAGE_BUFFER_SHADERS),
        ("storage-subpixel.br", SUBPIXEL_STORAGE_BUFFER_SHADERS),
        ("webgl.br", WEBGL_SHADERS),
        ("webgl-subpixel.br", SUBPIXEL_WEBGL_SHADERS),
    ] {
        let module = naga::front::wgsl::parse_str(source)?;
        let bytes = postcard::to_allocvec(&module).expect("serialize Naga module");
        let caps = if file.contains("subpixel") {
            naga::valid::Capabilities::DUAL_SOURCE_BLENDING
        } else {
            naga::valid::Capabilities::empty()
        };
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), caps).validate(&module)?;
        brotli::BrotliCompress(
            &mut bytes.as_slice(),
            &mut File::create(out.join(file))?,
            &brotli::enc::BrotliEncoderParams {
                quality: 9,
                ..Default::default()
            },
        )?;
    }
    Ok(())
}
