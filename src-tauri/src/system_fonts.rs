//! The fonts installed on the computer, for PDF export. The page lays out and draws a document in
//! its own font when the computer has it (the CSS family lists from office-engine's style.rs name
//! it before the bundled font with its metrics), so the PDF embeds that same face. PDF export
//! (src/lib/pdf/fonts.ts) asks for each family and style its text uses. A family the computer
//! doesn't have comes back empty, and the bundled font stands in for it, as on the page.
//!
//! The system says which files hold a family: the font list in the registry on Windows, CoreText
//! on macOS and fontconfig (`fc-list`) on Linux. Only those files are read, and only their name
//! and OS/2 tables until one face is chosen: reading every installed font took a second on a
//! Windows computer whose disk cache was cold.

use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};

use tauri::ipc::Response;
use ttf_parser::{name_id, os2, Tag};

/// A font bigger than this isn't sent: the bundled font stands in.
const MAX_FONT_BYTES: usize = 64 * 1024 * 1024;
/// A name or OS/2 table bigger than this is skipped.
const MAX_TABLE_BYTES: u32 = 1024 * 1024;

/// The installed face of `family` closest to the style, as a TrueType file of its own. An empty
/// reply means the computer doesn't have the family, or the face has no TrueType outlines.
#[tauri::command]
pub async fn system_font(family: String, bold: bool, italic: bool) -> Result<Response, String> {
    tauri::async_runtime::spawn_blocking(move || {
        Response::new(find(&family, bold, italic).unwrap_or_default())
    })
    .await
    .map_err(|e| e.to_string())
}

/// A face in a font file, with the names and style it's matched by.
#[derive(Debug)]
struct FaceInfo {
    path: PathBuf,
    index: u32,
    /// The typographic family names (name ID 16), or the family names when there are none.
    families: Vec<String>,
    /// The four-style family names (name ID 1), such as Windows' "Calibri Light".
    legacy: Vec<String>,
    weight: u16,
    bold: bool,
    italic: bool,
    /// Whether it's a variable font (it has an fvar table). Its outlines are the default instance's.
    variable: bool,
}

fn find(family: &str, bold: bool, italic: bool) -> Option<Vec<u8>> {
    let name = family.trim().trim_matches(['"', '\'']).trim();
    if name.is_empty() {
        return None;
    }
    let mut files = candidate_files(name);
    files.sort();
    files.dedup();
    let faces: Vec<FaceInfo> = files.iter().flat_map(|path| faces_in(path)).collect();
    let face = choose(&faces, name, bold, italic)?;
    // The page draws a variable font at the weight asked for, but the PDF holds the default
    // instance's outlines: the bundled font's bold is closer than the default instance.
    if face.variable && face.weight != if bold { 700 } else { 400 } {
        return None;
    }
    let data = std::fs::read(&face.path).ok()?;
    standalone_face(&data, face.index)
}

/// The face CSS would draw `name` in: of the faces whose family is `name`, the closest in slant,
/// then in weight. A four-style family name (Windows' "Calibri Light") counts when no family has
/// the name, its faces' bold flag standing for their weight.
fn choose<'a>(faces: &'a [FaceInfo], name: &str, bold: bool, italic: bool) -> Option<&'a FaceInfo> {
    let name = name.to_lowercase();
    let is = |names: &[String]| names.iter().any(|f| f.to_lowercase() == name);
    let mut candidates: Vec<(&FaceInfo, u16)> = faces
        .iter()
        .filter(|f| is(&f.families))
        .map(|f| (f, f.weight))
        .collect();
    if candidates.is_empty() {
        candidates = faces
            .iter()
            .filter(|f| is(&f.legacy))
            .map(|f| (f, if f.bold { 700 } else { 400 }))
            .collect();
    }
    let want = if bold { 700 } else { 400 };
    candidates
        .into_iter()
        .min_by_key(|(f, weight)| (f.italic != italic, weight_rank(want, *weight)))
        .map(|(f, _)| f)
}

/// How far `weight` is from `want` in CSS's font matching: for regular, 400 then 500, then lighter
/// weights, then heavier ones; for bold, heavier weights first, then lighter ones.
fn weight_rank(want: u16, weight: u16) -> (u8, u16) {
    if weight == want {
        (0, 0)
    } else if want <= 500 {
        if weight > want && weight <= 500 {
            (1, weight - want)
        } else if weight < want {
            (2, want - weight)
        } else {
            (3, weight - want)
        }
    } else if weight > want {
        (1, weight - want)
    } else {
        (2, want - weight)
    }
}

fn read_at(file: &mut File, offset: u64, len: usize) -> Option<Vec<u8>> {
    let mut buf = vec![0; len];
    file.seek(SeekFrom::Start(offset)).ok()?;
    file.read_exact(&mut buf).ok()?;
    Some(buf)
}

fn be_u32(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_be_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

/// The faces in a font file, read from their name and OS/2 tables only.
fn faces_in(path: &Path) -> Vec<FaceInfo> {
    let Ok(mut file) = File::open(path) else {
        return Vec::new();
    };
    let Some(head) = read_at(&mut file, 0, 12) else {
        return Vec::new();
    };
    let offsets: Vec<u32> = if head.starts_with(TTC) {
        let count = be_u32(&head, 8).unwrap_or(0).min(256) as usize;
        read_at(&mut file, 12, 4 * count).map_or(Vec::new(), |b| {
            (0..count).filter_map(|i| be_u32(&b, 4 * i)).collect()
        })
    } else {
        vec![0]
    };
    let mut faces = Vec::new();
    for (index, offset) in offsets.into_iter().enumerate() {
        if let Some(face) = face_at(&mut file, offset) {
            faces.push(FaceInfo {
                path: path.to_path_buf(),
                index: index as u32,
                ..face
            });
        }
    }
    faces
}

fn face_at(file: &mut File, offset: u32) -> Option<FaceInfo> {
    let header = read_at(file, offset.into(), 12)?;
    let tables = u16::from_be_bytes([header[4], header[5]]) as usize;
    let records = read_at(file, u64::from(offset) + 12, 16 * tables)?;
    let mut table = |tag: &[u8; 4]| {
        let rec = records
            .as_chunks::<16>()
            .0
            .iter()
            .find(|r| &r[..4] == tag)?;
        let (at, len) = (be_u32(rec, 8)?, be_u32(rec, 12)?);
        (len <= MAX_TABLE_BYTES).then_some(())?;
        read_at(file, at.into(), len as usize)
    };
    let name_data = table(b"name")?;
    let os2_data = table(b"OS/2")?;
    let names = ttf_parser::name::Table::parse(&name_data)?;
    let os2 = os2::Table::parse(&os2_data)?;
    let collect = |id: u16| -> Vec<String> {
        let mut out: Vec<String> = names
            .names
            .into_iter()
            .filter(|n| n.name_id == id)
            .filter_map(|n| name_text(&n))
            .collect();
        out.dedup();
        out
    };
    let legacy = collect(name_id::FAMILY);
    let typographic = collect(name_id::TYPOGRAPHIC_FAMILY);
    Some(FaceInfo {
        path: PathBuf::new(),
        index: 0,
        families: if typographic.is_empty() {
            legacy.clone()
        } else {
            typographic
        },
        legacy,
        weight: os2.weight().to_number(),
        bold: os2.is_bold(),
        italic: os2.style() != os2::Style::Normal,
        variable: records
            .as_chunks::<16>()
            .0
            .iter()
            .any(|r| &r[..4] == b"fvar"),
    })
}

/// A name record's text. Apple's own fonts, such as Helvetica and Times, give their family names
/// only in Mac Roman, which is ASCII for these names.
fn name_text(name: &ttf_parser::name::Name<'_>) -> Option<String> {
    if name.is_unicode() {
        return name.to_string();
    }
    let mac_roman = name.platform_id == ttf_parser::PlatformId::Macintosh && name.encoding_id == 0;
    (mac_roman && name.name.is_ascii()).then(|| String::from_utf8_lossy(name.name).into_owned())
}

/// The files the system lists for the family name. They can hold other families too, such as the
/// Windows files of every family whose name starts with it.
#[cfg(windows)]
fn candidate_files(name: &str) -> Vec<PathBuf> {
    use windows_registry::{CURRENT_USER, LOCAL_MACHINE};
    let folder = PathBuf::from(std::env::var_os("WINDIR").unwrap_or_else(|| "C:\\Windows".into()))
        .join("Fonts");
    let lower = name.to_lowercase();
    let mut files = Vec::new();
    for root in [LOCAL_MACHINE, CURRENT_USER] {
        let Ok(key) = root.open(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion\Fonts") else {
            continue;
        };
        let Ok(values) = key.values() else {
            continue;
        };
        // Each value is a face's full name with its kind, "Calibri Light Italic (TrueType)" or
        // "Cambria & Cambria Math (TrueType)", and its file, in the Fonts folder or a full path.
        for (label, value) in values {
            let label = label
                .rsplit_once(" (")
                .map_or(label.as_str(), |(n, _)| n)
                .to_lowercase();
            if !label.split(" & ").any(|n| n.starts_with(&lower)) {
                continue;
            }
            let Ok(file) = String::try_from(value) else {
                continue;
            };
            let path = PathBuf::from(file);
            files.push(if path.is_absolute() {
                path
            } else {
                folder.join(path)
            });
        }
    }
    files
}

#[cfg(target_os = "macos")]
fn candidate_files(name: &str) -> Vec<PathBuf> {
    use objc2_core_foundation::{CFArray, CFDictionary, CFRetained, CFString, CFType, CFURL};
    use objc2_core_text::{kCTFontFamilyNameAttribute, kCTFontURLAttribute, CTFontDescriptor};
    let value = CFString::from_str(name);
    // SAFETY: the attribute names are CoreText's constants.
    let (family_key, url_key) = unsafe { (kCTFontFamilyNameAttribute, kCTFontURLAttribute) };
    let attributes =
        CFDictionary::<CFString, CFType>::from_slices(&[family_key], &[value.as_ref()]);
    // SAFETY: the dictionary maps a CFString key to a CFString, as the family name attribute takes.
    let descriptor = unsafe { CTFontDescriptor::with_attributes(attributes.as_ref()) };
    // SAFETY: no mandatory attributes are passed.
    let Some(matches) = (unsafe { descriptor.matching_font_descriptors(None) }) else {
        return Vec::new();
    };
    // SAFETY: CoreText's matching descriptors array holds CTFontDescriptors.
    let matches = unsafe { CFRetained::cast_unchecked::<CFArray<CTFontDescriptor>>(matches) };
    let mut files = Vec::new();
    for found in matches.iter() {
        // SAFETY: the URL attribute is a CFURL when present.
        let url = unsafe { found.attribute(url_key) }.and_then(|u| u.downcast::<CFURL>().ok());
        if let Some(path) = url.and_then(|u| u.to_file_path()) {
            files.push(path);
        }
    }
    files
}

#[cfg(all(unix, not(target_os = "macos")))]
fn candidate_files(name: &str) -> Vec<PathBuf> {
    // fontconfig's pattern syntax: these characters are escaped in a value.
    let escaped: String = name
        .chars()
        .flat_map(|c| {
            if matches!(c, '\\' | '-' | ':' | ',') {
                vec!['\\', c]
            } else {
                vec![c]
            }
        })
        .collect();
    let Ok(out) = std::process::Command::new("fc-list")
        .args(["--format", "%{file}\n", &format!(":family={escaped}")])
        .output()
    else {
        return Vec::new();
    };
    String::from_utf8_lossy(&out.stdout)
        .lines()
        .filter(|l| !l.is_empty())
        .map(PathBuf::from)
        .collect()
}

#[cfg(not(any(windows, unix)))]
fn candidate_files(_: &str) -> Vec<PathBuf> {
    Vec::new()
}

const TTC: &[u8; 4] = b"ttcf";

/// The face as a TrueType file of its own: a collection's face is copied out, as PDF export reads
/// the first face of what it gets. None when it has no TrueType outlines (glyf), which PDF export
/// can't embed.
fn standalone_face(data: &[u8], index: u32) -> Option<Vec<u8>> {
    let raw = ttf_parser::RawFace::parse(data, index).ok()?;
    let records: Vec<_> = raw.table_records.into_iter().collect();
    if !records.iter().any(|r| r.tag == Tag::from_bytes(b"glyf")) {
        return None;
    }
    if !data.starts_with(TTC) {
        return (data.len() <= MAX_FONT_BYTES).then(|| data.to_vec());
    }
    let start = 12 + 16 * records.len();
    let size = start
        + records
            .iter()
            .map(|r| (r.length as usize).next_multiple_of(4))
            .sum::<usize>();
    if size > MAX_FONT_BYTES {
        return None;
    }
    // The face's offset table: its sfnt version and table count, and the search fields after them.
    let header = 12 + 4 * index as usize;
    let face_offset = u32::from_be_bytes(data.get(header..header + 4)?.try_into().ok()?) as usize;
    let mut out = Vec::with_capacity(size);
    out.extend_from_slice(data.get(face_offset..face_offset + 12)?);
    let mut offset = start;
    for r in &records {
        out.extend_from_slice(&r.tag.to_bytes());
        out.extend_from_slice(&r.check_sum.to_be_bytes());
        out.extend_from_slice(&(offset as u32).to_be_bytes());
        out.extend_from_slice(&r.length.to_be_bytes());
        offset += (r.length as usize).next_multiple_of(4);
    }
    for r in &records {
        let table = data.get(r.offset as usize..r.offset as usize + r.length as usize)?;
        out.extend_from_slice(table);
        out.resize(out.len().next_multiple_of(4), 0);
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn face(families: &[&str], legacy: &[&str], weight: u16, bold: bool, italic: bool) -> FaceInfo {
        let owned = |n: &[&str]| n.iter().map(|s| s.to_string()).collect();
        FaceInfo {
            path: PathBuf::from(format!("{}-{weight}-{italic}", legacy[0])),
            index: 0,
            families: owned(families),
            legacy: owned(legacy),
            weight,
            bold,
            italic,
            variable: false,
        }
    }

    /// Windows' Calibri files: "Calibri Light" is a family of its own only in the four-style names.
    #[test]
    fn calibri_light_is_found_by_its_four_style_name() {
        let faces = [
            face(&["Calibri"], &["Calibri"], 400, false, false),
            face(&["Calibri"], &["Calibri"], 700, true, false),
            face(&["Calibri"], &["Calibri"], 400, false, true),
            face(&["Calibri"], &["Calibri Light"], 300, false, false),
            face(&["Calibri"], &["Calibri Light"], 300, false, true),
        ];
        let pick = |name, bold, italic| {
            choose(&faces, name, bold, italic).map(|f| (f.legacy[0].clone(), f.weight, f.italic))
        };
        assert_eq!(
            pick("Calibri", false, false),
            Some(("Calibri".into(), 400, false))
        );
        assert_eq!(
            pick("calibri", true, false),
            Some(("Calibri".into(), 700, false))
        );
        assert_eq!(
            pick("Calibri", true, true),
            Some(("Calibri".into(), 400, true))
        );
        assert_eq!(
            pick("Calibri Light", false, false),
            Some(("Calibri Light".into(), 300, false))
        );
        assert_eq!(
            pick("Calibri Light", true, true),
            Some(("Calibri Light".into(), 300, true))
        );
        assert_eq!(pick("Cambria", false, false), None);
        let accented = [face(&["École Sans"], &["École Sans"], 400, false, false)];
        assert!(choose(&accented, "école sans", false, false).is_some());
    }

    /// fontconfig finds an installed family's files, and the bold italic face comes back whole.
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn fontconfig_finds_an_installed_family() {
        if candidate_files("Liberation Serif").is_empty() {
            eprintln!("skipped: fontconfig doesn't list Liberation Serif");
            return;
        }
        let bytes = find("\"Liberation Serif\"", true, true).unwrap();
        let face = ttf_parser::Face::parse(&bytes, 0).unwrap();
        assert!(face.is_bold() && face.is_italic());
        assert!(find("No Such Family", false, false).is_none());
    }

    #[test]
    fn mac_roman_family_names_are_read() {
        let name = |platform_id, encoding_id, text: &'static [u8]| ttf_parser::name::Name {
            platform_id,
            encoding_id,
            language_id: 0,
            name_id: name_id::FAMILY,
            name: text,
        };
        assert_eq!(
            name_text(&name(ttf_parser::PlatformId::Macintosh, 0, b"Helvetica")).as_deref(),
            Some("Helvetica")
        );
        assert_eq!(
            name_text(&name(ttf_parser::PlatformId::Macintosh, 1, b"Helvetica")),
            None
        );
        assert_eq!(
            name_text(&name(
                ttf_parser::PlatformId::Windows,
                1,
                b"\0T\0i\0m\0e\0s"
            ))
            .as_deref(),
            Some("Times")
        );
    }

    /// The name and OS/2 tables read on their own give a font file's family and style.
    #[test]
    fn faces_are_read_from_their_name_and_os2_tables() {
        let path = Path::new("/usr/share/fonts/truetype/liberation/LiberationSerif-BoldItalic.ttf");
        if !path.exists() {
            eprintln!("skipped: the Liberation fonts aren't installed");
            return;
        }
        let faces = faces_in(path);
        assert_eq!(faces.len(), 1);
        assert_eq!(faces[0].families, ["Liberation Serif"]);
        assert_eq!(
            (faces[0].weight, faces[0].bold, faces[0].italic),
            (700, true, true)
        );
    }

    #[test]
    fn regular_and_bold_take_the_closest_weight_as_css_does() {
        let pick = |want: u16, weights: &[u16]| {
            *weights
                .iter()
                .min_by_key(|&&w| weight_rank(want, w))
                .unwrap()
        };
        assert_eq!(pick(400, &[300, 400, 700]), 400);
        assert_eq!(pick(400, &[300, 500, 700]), 500);
        assert_eq!(pick(400, &[300, 600]), 300);
        assert_eq!(pick(700, &[300, 400, 900]), 900);
        assert_eq!(pick(700, &[300, 600]), 600);
        assert_eq!(pick(700, &[300]), 300);
    }

    /// Two faces packed as a collection come back as the same tables, in a file of their own.
    #[test]
    fn a_collection_face_is_copied_out_whole() {
        let fonts = [
            "/usr/share/fonts/truetype/liberation/LiberationSans-Regular.ttf",
            "/usr/share/fonts/truetype/liberation/LiberationSerif-Bold.ttf",
        ];
        let Some(files) = fonts
            .iter()
            .map(std::fs::read)
            .collect::<Result<Vec<_>, _>>()
            .ok()
        else {
            eprintln!("skipped: the Liberation fonts aren't installed");
            return;
        };
        let collection = collection(&files);
        for (index, file) in files.iter().enumerate() {
            let copied = standalone_face(&collection, index as u32).unwrap();
            let face = ttf_parser::Face::parse(&copied, 0).unwrap();
            let original = ttf_parser::Face::parse(file, 0).unwrap();
            assert_eq!(face.number_of_glyphs(), original.number_of_glyphs());
            assert_eq!(face.is_bold(), original.is_bold());
            assert_eq!(face.glyph_index('W'), original.glyph_index('W'));
            let glyph = original.glyph_index('W').unwrap();
            assert_eq!(
                face.glyph_hor_advance(glyph),
                original.glyph_hor_advance(glyph)
            );
            assert!(face.outline_glyph(glyph, &mut Sink).is_some());
        }
        assert_eq!(
            standalone_face(&files[0], 0).as_deref(),
            Some(&files[0][..])
        );
    }

    struct Sink;
    impl ttf_parser::OutlineBuilder for Sink {
        fn move_to(&mut self, _: f32, _: f32) {}
        fn line_to(&mut self, _: f32, _: f32) {}
        fn quad_to(&mut self, _: f32, _: f32, _: f32, _: f32) {}
        fn curve_to(&mut self, _: f32, _: f32, _: f32, _: f32, _: f32, _: f32) {}
        fn close(&mut self) {}
    }

    /// A TrueType collection of whole font files, each table copied with its offset moved.
    fn collection(files: &[Vec<u8>]) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(TTC);
        out.extend_from_slice(&0x0001_0000u32.to_be_bytes());
        out.extend_from_slice(&(files.len() as u32).to_be_bytes());
        let offsets_at = out.len();
        out.resize(out.len() + 4 * files.len(), 0);
        for (i, file) in files.iter().enumerate() {
            let at = out.len();
            out[offsets_at + 4 * i..offsets_at + 4 * i + 4]
                .copy_from_slice(&(at as u32).to_be_bytes());
            let tables = u16::from_be_bytes([file[4], file[5]]) as usize;
            let dir_end = at + 12 + 16 * tables;
            out.extend_from_slice(&file[..12 + 16 * tables]);
            for t in 0..tables {
                let rec = dir_end - 16 * (tables - t);
                let offset =
                    u32::from_be_bytes(out[rec + 8..rec + 12].try_into().unwrap()) as usize;
                let length =
                    u32::from_be_bytes(out[rec + 12..rec + 16].try_into().unwrap()) as usize;
                let new_offset = out.len() as u32;
                out[rec + 8..rec + 12].copy_from_slice(&new_offset.to_be_bytes());
                out.extend_from_slice(&file[offset..offset + length]);
                out.resize(out.len().next_multiple_of(4), 0);
            }
        }
        out
    }
}
