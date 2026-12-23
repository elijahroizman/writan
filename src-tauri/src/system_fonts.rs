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

use std::collections::{BTreeMap, VecDeque};
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, SystemTime};

use tauri::ipc::Response;
use ttf_parser::{name_id, os2, Tag};

/// A font bigger than this isn't sent: the bundled font stands in.
const MAX_FONT_BYTES: usize = 64 * 1024 * 1024;
/// A name or OS/2 table bigger than this is skipped.
const MAX_TABLE_BYTES: u32 = 1024 * 1024;

/// The installed face of `family` closest to the style, as a TrueType file of its own. An empty
/// reply means the computer doesn't have the family, or the face has no TrueType outlines. With
/// `cff`, one with CFF outlines comes too: PDFium draws those, though PDF export can't embed them.
#[tauri::command]
pub async fn system_font(
    family: String,
    bold: bool,
    italic: bool,
    cff: Option<bool>,
) -> Result<Response, String> {
    tauri::async_runtime::spawn_blocking(move || {
        Response::new(find(&family, bold, italic, cff == Some(true)).unwrap_or_default())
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

// Variants of a family arrive concurrently. Share the lookup without holding a global lock
// while calling the OS, parsing tables or reading the font bytes.
const MAX_FAMILIES: usize = 64;
const MAX_FILES: usize = 128;
const REFRESH: Duration = Duration::from_secs(60);

type Slot<T> = Arc<Mutex<Option<T>>>;

struct Cache<K, V, const LIMIT: usize>(Mutex<VecDeque<(K, Slot<V>)>>);

impl<K: Eq, V, const LIMIT: usize> Cache<K, V, LIMIT> {
    const fn new() -> Self {
        Self(Mutex::new(VecDeque::new()))
    }

    fn slot(&self, key: K) -> Slot<V> {
        let mut entries = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let slot = if let Some(i) = entries.iter().position(|(k, _)| *k == key) {
            entries.remove(i).unwrap().1
        } else {
            if entries.len() == LIMIT {
                entries.pop_front();
            }
            Slot::default()
        };
        entries.push_back((key, slot.clone()));
        slot
    }
}

type Stamp = (SystemTime, u64);

fn stamp(path: &Path) -> Option<Stamp> {
    let meta = path.metadata().ok()?;
    Some((meta.modified().ok()?, meta.len()))
}

struct ParsedFile {
    stamp: Option<Stamp>,
    faces: Vec<FaceInfo>,
}

struct Family {
    checked: Instant,
    // Indexed by the bold and italic bits. None includes a missing family or style.
    styles: [Option<(PathBuf, u32, Option<Stamp>)>; 4],
}

struct Fonts {
    files: Cache<PathBuf, Arc<ParsedFile>, MAX_FILES>,
    families: Cache<String, Family, MAX_FAMILIES>,
}

impl Fonts {
    const fn new() -> Self {
        Self {
            files: Cache::new(),
            families: Cache::new(),
        }
    }

    fn parsed(&self, path: &Path) -> Arc<ParsedFile> {
        let slot = self.files.slot(path.to_owned());
        let mut cached = slot.lock().unwrap_or_else(|e| e.into_inner());
        let stamp = stamp(path);
        if let Some(file) = cached.as_ref() {
            if stamp.is_some() && file.stamp == stamp {
                return file.clone();
            }
        }
        let file = Arc::new(ParsedFile {
            stamp,
            faces: faces_in(path),
        });
        *cached = Some(file.clone());
        file
    }

    fn resolve(
        &self,
        name: &str,
        bold: bool,
        italic: bool,
        candidates: impl FnOnce(&str) -> Vec<PathBuf>,
    ) -> Option<(PathBuf, u32)> {
        let slot = self.families.slot(name.to_lowercase());
        let mut cached = slot.lock().unwrap_or_else(|e| e.into_inner());
        let style = usize::from(bold) + 2 * usize::from(italic);
        if let Some(family) = cached.as_ref() {
            if family.checked.elapsed() < REFRESH {
                let (path, index, old) = family.styles[style].as_ref()?;
                if old.is_some() && stamp(path) == *old {
                    return Some((path.clone(), *index));
                }
            }
        }

        // Match the original sorted path order for ties, including faces in collections.
        let mut files = BTreeMap::new();
        for path in candidates(name) {
            files.entry(path).or_insert_with_key(|p| self.parsed(p));
        }
        let styles = std::array::from_fn(|i| {
            let bold = i & 1 != 0;
            let faces = files.values().flat_map(|file| &file.faces);
            let face = choose(faces, name, bold, i & 2 != 0)?;
            // PDF embeds a variable font's default instance. Use the bundled font for other weights.
            if face.variable && face.weight != if bold { 700 } else { 400 } {
                return None;
            }
            Some((face.path.clone(), face.index, files[&face.path].stamp))
        });
        let family = cached.insert(Family {
            checked: Instant::now(),
            styles,
        });
        let (path, index, _) = family.styles[style].as_ref()?;
        Some((path.clone(), *index))
    }
}

fn find(family: &str, bold: bool, italic: bool, cff: bool) -> Option<Vec<u8>> {
    static FONTS: Fonts = Fonts::new();
    let name = family.trim().trim_matches(['"', '\'']).trim();
    if name.is_empty() {
        return None;
    }
    let (path, index) = FONTS.resolve(name, bold, italic, candidate_files)?;
    let data = std::fs::read(path).ok()?;
    standalone_face(data, index, cff)
}

/// The face CSS would draw `name` in: of the faces whose family is `name`, the closest in slant,
/// then in weight. A four-style family name (Windows' "Calibri Light") counts when no family has
/// the name, its faces' bold flag standing for their weight.
fn choose<'a>(
    faces: impl IntoIterator<Item = &'a FaceInfo>,
    name: &str,
    bold: bool,
    italic: bool,
) -> Option<&'a FaceInfo> {
    let name = name.to_lowercase();
    let is = |names: &[String]| names.iter().any(|f| f.to_lowercase() == name);
    let want = if bold { 700 } else { 400 };
    faces
        .into_iter()
        .filter_map(|face| {
            let legacy = !is(&face.families);
            if legacy && !is(&face.legacy) {
                return None;
            }
            let weight = if !legacy {
                face.weight
            } else if face.bold {
                700
            } else {
                400
            };
            Some((
                (legacy, face.italic != italic, weight_rank(want, weight)),
                face,
            ))
        })
        .min_by_key(|(rank, _)| *rank)
        .map(|(_, face)| face)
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
/// can't embed, unless `cff` allows CFF ones.
fn standalone_face(data: Vec<u8>, index: u32, cff: bool) -> Option<Vec<u8>> {
    let raw = ttf_parser::RawFace::parse(&data, index).ok()?;
    let records: Vec<_> = raw.table_records.into_iter().collect();
    let has = |tag| records.iter().any(|r| r.tag == Tag::from_bytes(tag));
    if !has(b"glyf") && !(cff && has(b"CFF ")) {
        return None;
    }
    if !data.starts_with(TTC) {
        return (data.len() <= MAX_FONT_BYTES).then_some(data);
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

    #[test]
    fn caches_missing_families_across_styles_until_expiry_or_eviction() {
        let fonts = Fonts::new();
        assert!(fonts.resolve("Absent", false, false, |_| vec![]).is_none());
        assert!(fonts
            .resolve("ABSENT", true, true, |_| panic!("cached miss"))
            .is_none());
        fonts
            .families
            .slot("absent".into())
            .lock()
            .unwrap()
            .as_mut()
            .unwrap()
            .checked -= REFRESH;
        let mut scans = 0;
        let mut scan = |_: &str| {
            scans += 1;
            vec![]
        };
        fonts.resolve("Absent", true, false, &mut scan);
        for n in 0..MAX_FAMILIES {
            fonts.resolve(&n.to_string(), false, false, &mut scan);
        }
        fonts.resolve("Absent", false, false, scan);
        assert_eq!(scans, MAX_FAMILIES + 2);
    }

    #[test]
    fn file_cache_reuses_tables_and_invalidates_changed_files() {
        let fonts = Fonts::new();
        let file = tempfile::NamedTempFile::new().unwrap();
        let path = file.path();
        let first = fonts.parsed(path);
        assert!(Arc::ptr_eq(&first, &fonts.parsed(path)));
        file.as_file().set_modified(SystemTime::UNIX_EPOCH).unwrap();
        let touched = fonts.parsed(path);
        assert!(!Arc::ptr_eq(&first, &touched));
        file.as_file().set_len(12).unwrap();
        file.as_file().set_modified(SystemTime::UNIX_EPOCH).unwrap();
        let changed = fonts.parsed(path);
        assert!(!Arc::ptr_eq(&touched, &changed));
        for i in 0..MAX_FILES {
            fonts.files.slot(i.to_string().into());
        }
        assert!(!Arc::ptr_eq(&changed, &fonts.parsed(path)));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn all_styles_share_one_scan_and_match_uncached_fontconfig_faces() {
        let name = "Liberation Serif";
        let mut paths = candidate_files(name);
        if paths.is_empty() {
            return;
        }
        paths.sort();
        paths.dedup();
        let faces: Vec<_> = paths.iter().flat_map(|p| faces_in(p)).collect();
        let fonts = Fonts::new();
        let mut scans = 0;
        for style in 0..4 {
            let (bold, italic) = (style & 1 != 0, style & 2 != 0);
            let expected = choose(&faces, name, bold, italic).unwrap();
            let actual = fonts.resolve(name, bold, italic, |family| {
                scans += 1;
                candidate_files(family)
            });
            assert_eq!(actual, Some((expected.path.clone(), expected.index)));
        }
        assert_eq!(scans, 1);
        let parsed = fonts.parsed(&paths[0]);
        assert!(!parsed.faces.is_empty());
        assert!(Arc::ptr_eq(&parsed, &fonts.parsed(&paths[0])));
    }

    /// fontconfig finds an installed family's files, and the bold italic face comes back whole.
    #[cfg(all(unix, not(target_os = "macos")))]
    #[test]
    fn fontconfig_finds_an_installed_family() {
        if candidate_files("Liberation Serif").is_empty() {
            eprintln!("skipped: fontconfig doesn't list Liberation Serif");
            return;
        }
        let bytes = find("\"Liberation Serif\"", true, true, false).unwrap();
        let face = ttf_parser::Face::parse(&bytes, 0).unwrap();
        assert!(face.is_bold() && face.is_italic());
        assert!(find("No Such Family", false, false, false).is_none());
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
            let copied = standalone_face(collection.clone(), index as u32, false).unwrap();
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
            standalone_face(files[0].clone(), 0, false).as_deref(),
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
