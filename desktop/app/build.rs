// Store exact font bytes and the contents of all bundled PPTX parts. Group
// themes before compression so the shared masters, layouts and relationships
// only cost space once. Do not alter the source presentations.
use std::{
    env,
    fs::{self, File},
    io::{self, Cursor},
    path::{Path, PathBuf},
};
use zip::{CompressionMethod, ZipArchive, ZipWriter, write::SimpleFileOptions};

fn compress(mut input: impl io::Read, out: &Path) -> io::Result<()> {
    brotli::BrotliCompress(
        &mut input,
        &mut File::create(out)?,
        &brotli::enc::BrotliEncoderParams {
            quality: 10,
            ..Default::default()
        },
    )?;
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    const FONT: &str = "../../src/engine/fonts/math/latinmodern-math.otf";
    const THEMES: &str = "../../crates/office-slides/assets/themes";
    println!("cargo:rerun-if-changed={FONT}");
    println!("cargo:rerun-if-changed={THEMES}");
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap());
    compress(File::open(FONT)?, &out.join("math.otf.br"))?;

    let mut files = fs::read_dir(THEMES)?
        .map(|entry| entry.map(|e| e.path()))
        .collect::<io::Result<Vec<_>>>()?;
    files.sort();
    let mut index = String::from("&[\n");
    let mut data = Vec::new();
    for path in files {
        if !path.extension().is_some_and(|ext| ext == "pptx") {
            continue;
        }
        let stem = path
            .file_stem()
            .and_then(|s| s.to_str())
            .ok_or("Invalid theme name")?;
        let mut archive = ZipArchive::new(File::open(&path)?)?;
        let mut stored = ZipWriter::new(Cursor::new(Vec::new()));
        let options = SimpleFileOptions::default().compression_method(CompressionMethod::Stored);
        for i in 0..archive.len() {
            let mut part = archive.by_index(i)?;
            stored.start_file(part.name(), options)?;
            io::copy(&mut part, &mut stored)?;
        }
        let bytes = stored.finish()?.into_inner();
        index.push_str(&format!("({stem:?}, {}, {}),\n", data.len(), bytes.len()));
        data.extend_from_slice(&bytes);
    }
    index.push(']');
    fs::write(out.join("themes.rs"), index)?;
    compress(data.as_slice(), &out.join("themes.br"))?;
    Ok(())
}
