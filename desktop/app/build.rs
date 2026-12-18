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
    compress(licenses().as_bytes(), &out.join("licenses.json.br"))?;
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        windows_resources(&out)?;
    }
    Ok(())
}

/// The icon and version information the Tauri app's writan.exe carried.
fn windows_resources(out: &Path) -> io::Result<()> {
    let icon = fs::canonicalize("../services/icons/icon.ico")?;
    println!("cargo:rerun-if-changed=../services/icons/icon.ico");
    let version = env::var("CARGO_PKG_VERSION").unwrap_or_default();
    let numbers: Vec<u16> = version
        .split(['-', '+'])
        .next()
        .unwrap_or("0")
        .split('.')
        .map(|n| n.parse().unwrap_or(0))
        .chain(std::iter::repeat(0))
        .take(4)
        .collect();
    let comma = numbers
        .iter()
        .map(u16::to_string)
        .collect::<Vec<_>>()
        .join(",");
    let rc = format!(
        r#"1 ICON "{icon}"
1 VERSIONINFO
FILEVERSION {comma}
PRODUCTVERSION {comma}
BEGIN
  BLOCK "StringFileInfo"
  BEGIN
    BLOCK "040904b0"
    BEGIN
      VALUE "CompanyName", "eliroizman"
      VALUE "FileDescription", "Writan"
      VALUE "FileVersion", "{version}"
      VALUE "InternalName", "writan"
      VALUE "OriginalFilename", "writan.exe"
      VALUE "ProductName", "Writan"
      VALUE "ProductVersion", "{version}"
    END
  END
  BLOCK "VarFileInfo"
  BEGIN
    VALUE "Translation", 0x409, 1200
  END
END
"#,
        icon = icon
            .display()
            .to_string()
            .trim_start_matches(r"\\?\")
            .replace('\\', "\\\\"),
    );
    let path = out.join("writan.rc");
    fs::write(&path, rc)?;
    embed_resource::compile(&path, embed_resource::NONE)
        .manifest_optional()
        .map_err(|e| io::Error::other(e.to_string()))
}

/// Every crate in Cargo.lock with the license files in its source, and the
/// fonts and icons the app bundles, for Settings › About › Open-source
/// licenses. Identical texts are kept once. Read from the sources Cargo has
/// already fetched, so it needs no network and no extra build dependency.
fn licenses() -> String {
    println!("cargo:rerun-if-changed=Cargo.lock");
    let lock = fs::read_to_string("Cargo.lock").unwrap_or_default();
    let home = env::var_os("CARGO_HOME")
        .map(PathBuf::from)
        .or_else(|| {
            env::var_os("HOME")
                .or_else(|| env::var_os("USERPROFILE"))
                .map(|h| PathBuf::from(h).join(".cargo"))
        })
        .unwrap_or_default();
    let registries: Vec<PathBuf> = fs::read_dir(home.join("registry/src"))
        .map(|d| d.flatten().map(|e| e.path()).collect())
        .unwrap_or_default();
    let mut texts: Vec<String> = Vec::new();
    let mut packages = Vec::new();
    let mut text_index = |text: String| -> usize {
        match texts.iter().position(|t| *t == text) {
            Some(i) => i,
            None => {
                texts.push(text);
                texts.len() - 1
            }
        }
    };
    let files_in = |dir: &Path| -> Vec<String> {
        let mut names: Vec<PathBuf> = fs::read_dir(dir)
            .map(|d| d.flatten().map(|e| e.path()).collect())
            .unwrap_or_default();
        names.sort();
        names
            .into_iter()
            .filter(|p| {
                let n = p
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("")
                    .to_ascii_uppercase();
                p.is_file()
                    && ["LICENSE", "LICENCE", "COPYING", "NOTICE", "UNLICENSE"]
                        .iter()
                        .any(|k| n.starts_with(k))
            })
            .filter_map(|p| fs::read_to_string(p).ok())
            .collect()
    };
    for block in lock.split("[[package]]").skip(1) {
        let field = |key: &str| {
            block
                .lines()
                .find_map(|l| {
                    l.strip_prefix(&format!("{key} = \""))
                        .and_then(|r| r.strip_suffix('"'))
                })
                .map(str::to_owned)
        };
        let (Some(name), Some(version)) = (field("name"), field("version")) else {
            continue;
        };
        let Some(source) = field("source") else {
            continue;
        };
        let dir = if source.starts_with("registry") {
            registries
                .iter()
                .map(|r| r.join(format!("{name}-{version}")))
                .find(|p| p.is_dir())
        } else {
            // A git dependency: its checkout holds the crate in a folder named like it.
            fs::read_dir(home.join("git/checkouts"))
                .into_iter()
                .flatten()
                .flatten()
                .flat_map(|repo| fs::read_dir(repo.path()).into_iter().flatten().flatten())
                .map(|rev| rev.path().join(&name))
                .find(|p| p.is_dir())
        };
        let Some(dir) = dir else { continue };
        let manifest = fs::read_to_string(dir.join("Cargo.toml")).unwrap_or_default();
        let license = manifest
            .lines()
            .find_map(|l| {
                l.trim()
                    .strip_prefix("license = \"")
                    .and_then(|r| r.strip_suffix('"'))
            })
            .unwrap_or("")
            .to_owned();
        let mut files = files_in(&dir);
        if files.is_empty() {
            // A crate in a workspace keeps its license at the repository's root.
            files = dir.parent().map(&files_in).unwrap_or_default();
        }
        let ids: Vec<usize> = files.into_iter().map(&mut text_index).collect();
        packages.push((name, version, license, ids));
    }
    for (name, file, license) in [
        ("Inter", "assets/Inter-LICENSE", "OFL-1.1"),
        ("Lucide icons", "assets/Lucide-LICENSE", "ISC"),
        (
            "Carlito",
            "../../src/engine/fonts/OFL-Carlito.txt",
            "OFL-1.1",
        ),
        (
            "Caladea",
            "../../src/engine/fonts/OFL-Caladea.txt",
            "OFL-1.1",
        ),
        (
            "Liberation Sans, Serif and Mono",
            "../../src/engine/fonts/LICENSE-Liberation.txt",
            "OFL-1.1",
        ),
        (
            "Latin Modern Math",
            "../../src/engine/fonts/math/GUST-FONT-LICENSE.txt",
            "LPPL-1.3c",
        ),
    ] {
        println!("cargo:rerun-if-changed={file}");
        let ids = fs::read_to_string(file)
            .ok()
            .map(&mut text_index)
            .into_iter()
            .collect();
        packages.push((name.to_owned(), String::new(), license.to_owned(), ids));
    }
    let quote = |s: &str| {
        let mut out = String::with_capacity(s.len() + 2);
        out.push('"');
        for c in s.chars() {
            match c {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => {}
                '\t' => out.push_str("\\t"),
                c if (c as u32) < 0x20 => {}
                c => out.push(c),
            }
        }
        out.push('"');
        out
    };
    let packages: Vec<String> = packages
        .iter()
        .map(|(n, v, l, ids)| {
            let ids: Vec<String> = ids.iter().map(usize::to_string).collect();
            format!(
                "[{},{},{},[{}]]",
                quote(n),
                quote(v),
                quote(l),
                ids.join(",")
            )
        })
        .collect();
    let texts: Vec<String> = texts.iter().map(|t| quote(t)).collect();
    format!(
        "{{\"packages\":[{}],\"texts\":[{}]}}",
        packages.join(","),
        texts.join(",")
    )
}
