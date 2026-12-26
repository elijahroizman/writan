//! OpenDocument files (`.odt`, `.ods`, `.odp`): a zip of XML parts, whose styles inherit from each other.
//!
//! [`xml`] reads a part, [`File`] is the package, and [`Styles`] finds a style's properties with those
//! of the styles it's based on.
//!
//! For text and presentations: [`text`] reads formatting and [`list`] numbering, and [`draw`], [`path`],
//! [`media`] and [`svm`] turn what's drawn into DrawingML. [`math`] has formulas.

pub mod draw;
pub mod list;
pub mod math;
pub mod media;
pub mod path;
pub mod svm;
pub mod text;
pub mod xml;

#[cfg(test)]
mod tests;

use std::collections::HashMap;
use std::io::{Cursor, Read, Seek};

use zip::ZipArchive;

pub use xml::{Element, Node};

/// The most the package's parts may come to once unpacked, and one of them.
const LARGEST: u64 = 512 << 20;
const LARGEST_XML: u64 = 100 << 20;

const PASSWORD: &str = "This file is protected with a password, and Writan can't open protected OpenDocument files. \
                        Open it in LibreOffice and save it without the password, and Writan can open that.";

/// An OpenDocument package, or the one XML file of the flat kind.
pub struct File {
    zip: Option<ZipArchive<Cursor<Vec<u8>>>>,
    room: u64,
    pub content: Element,
    pub styles: Element,
    pub meta: Element,
    pub settings: Element,
}

impl File {
    pub fn open(bytes: Vec<u8>) -> Result<File, String> {
        let damaged = |e: String| format!("couldn't read this OpenDocument file: {e}");
        if !bytes.starts_with(b"PK") {
            // Flat: one element with what the parts have.
            let all = xml::parse(&bytes).map_err(damaged)?;
            return Ok(File { zip: None, room: LARGEST, styles: all.clone(), meta: all.clone(), settings: all.clone(), content: all });
        }
        let mut zip = ZipArchive::new(Cursor::new(bytes)).map_err(|e| damaged(e.to_string()))?;
        let mut room = LARGEST;
        let manifest = read(&mut zip, &mut room, "META-INF/manifest.xml", LARGEST_XML).unwrap_or_default();
        let mut part = |name: &str| {
            let bytes = read(&mut zip, &mut room, name, LARGEST_XML)?;
            Some(xml::parse(&bytes))
        };
        // An encrypted part isn't XML, and the manifest says how it was encrypted.
        let encrypted = manifest.windows(15).any(|w| w == b"encryption-data");
        let content = match part("content.xml") {
            Some(Ok(content)) => content,
            _ if encrypted => return Err(PASSWORD.into()),
            Some(Err(e)) => return Err(damaged(e)),
            None => return Err("this isn't an OpenDocument file Writan can read: it has no content".into()),
        };
        let mut other = |name: &str| part(name).and_then(|p| p.ok()).unwrap_or_default();
        let (styles, meta, settings) = (other("styles.xml"), other("meta.xml"), other("settings.xml"));
        Ok(File { zip: Some(zip), room, content, styles, meta, settings })
    }

    /// A document's parts by themselves, for reading them while others are taken from its file.
    pub fn of(content: Element, styles: Element, settings: Element) -> File {
        File { zip: None, room: 0, content, styles, meta: Element::default(), settings }
    }

    /// A part's bytes, such as a picture's (`Pictures/1.png`). The same limits hold for all of them.
    pub fn part(&mut self, name: &str) -> Option<Vec<u8>> {
        let name = name.strip_prefix("./").unwrap_or(name);
        read(self.zip.as_mut()?, &mut self.room, name, LARGEST)
    }

    /// The package's parts on their own, to read while something else holds its XML.
    pub fn split(&mut self) -> File {
        let none = Element::default;
        File { zip: self.zip.take(), room: self.room, content: none(), styles: none(), meta: none(), settings: none() }
    }

    /// The document itself, in `office:body`: `office:text`, `office:spreadsheet` or `office:presentation`.
    pub fn body(&self, kind: &str) -> Option<&Element> {
        self.content.child("office:body")?.child(kind)
    }

    pub fn title(&self) -> Option<String> {
        self.about("dc:title")
    }

    pub fn author(&self) -> Option<String> {
        self.about("meta:initial-creator").or_else(|| self.about("dc:creator"))
    }

    fn about(&self, name: &str) -> Option<String> {
        self.meta.child("office:meta")?.child(name).map(|e| e.text()).filter(|t| !t.trim().is_empty())
    }
}

fn read<R: Read + Seek>(zip: &mut ZipArchive<R>, room: &mut u64, name: &str, most: u64) -> Option<Vec<u8>> {
    let most = most.min(*room);
    let mut out = Vec::new();
    zip.by_name(name).ok()?.take(most).read_to_end(&mut out).ok()?;
    if out.len() as u64 >= most {
        return None;
    }
    *room -= out.len() as u64;
    Some(out)
}

/// The styles of a document by family (`paragraph`, `table-cell`, `graphic`…) and name.
///
/// `content.xml` and `styles.xml` can each have automatic styles of the same name, for the body and for
/// headers, footers and master pages, so there's one of these for each ([`Styles::of_content`],
/// [`Styles::of_styles`]).
#[derive(Default)]
pub struct Styles<'a> {
    by_name: HashMap<(&'a str, &'a str), &'a Element>,
    defaults: HashMap<&'a str, &'a Element>,
    /// `number:…-style`, `text:list-style`, `draw:gradient`, `style:page-layout`… by element and name.
    other: HashMap<(&'a str, &'a str), &'a Element>,
}

impl<'a> Styles<'a> {
    /// For what's in the body.
    pub fn of_content(file: &'a File) -> Styles<'a> {
        let mut out = Styles::default();
        for place in ["office:styles", "office:automatic-styles"] {
            out.add(file.styles.child(place));
        }
        out.add(file.content.child("office:automatic-styles"));
        out
    }

    /// For what's in headers, footers and master pages.
    pub fn of_styles(file: &'a File) -> Styles<'a> {
        let mut out = Styles::default();
        for place in ["office:styles", "office:automatic-styles"] {
            out.add(file.styles.child(place));
        }
        out
    }

    /// For a part with styles of its own, such as a chart's.
    pub fn of_part(part: &'a Element) -> Styles<'a> {
        let mut out = Styles::default();
        out.add(part.child("office:automatic-styles"));
        out
    }

    fn add(&mut self, list: Option<&'a Element>) {
        for e in list.into_iter().flat_map(|l| l.elements()) {
            let name = e.attr("style:name").or_else(|| e.attr("draw:name")).unwrap_or("");
            match e.name.as_str() {
                "style:style" => {
                    self.by_name.insert((e.attr("style:family").unwrap_or(""), name), e);
                }
                "style:default-style" => {
                    self.defaults.insert(e.attr("style:family").unwrap_or(""), e);
                }
                kind => {
                    self.other.insert((kind, name), e);
                }
            }
        }
    }

    pub fn style(&self, family: &str, name: &str) -> Option<&'a Element> {
        self.by_name.get(&(family, name)).copied()
    }

    pub fn by_family<'s>(&'s self, family: &'s str) -> impl Iterator<Item = &'a Element> + 's {
        self.by_name.iter().filter(move |((f, _), _)| *f == family).map(|(_, e)| *e)
    }

    /// The family's default (`style:default-style`).
    pub fn family_default(&self, family: &str) -> Option<&'a Element> {
        self.defaults.get(family).copied()
    }

    /// Something else with a name: `named("text:list-style", "L1")`.
    pub fn named(&self, element: &str, name: &str) -> Option<&'a Element> {
        self.other.get(&(element, name)).copied()
    }

    /// The style, then the one it's based on, and so on. Not the family's default.
    pub fn chain(&self, family: &str, name: &str) -> Vec<&'a Element> {
        let mut out: Vec<&Element> = Vec::new();
        let mut next = self.style(family, name);
        while let Some(style) = next {
            // One that leads back to itself ends here.
            if out.len() >= 64 || out.iter().any(|s| std::ptr::eq(*s, style)) {
                break;
            }
            out.push(style);
            next = style.attr("style:parent-style-name").and_then(|parent| self.style(family, parent));
        }
        out
    }

    /// A property of a style or of those it's based on, then of the family's default:
    /// `property("table-cell", "ce1", "style:table-cell-properties", "fo:background-color")`.
    pub fn property(&self, family: &str, name: &str, group: &str, property: &str) -> Option<&'a str> {
        self.chain(family, name).into_iter().chain(self.family_default(family)).find_map(|s| s.child(group)?.attr(property))
    }
}

/// A length in points: `2.5cm`, `0.1in`, `12pt`, `3px`. A number alone is points.
pub fn points(length: &str) -> Option<f64> {
    let length = length.trim();
    let split = length.find(|c: char| !matches!(c, '0'..='9' | '.' | '-' | '+')).unwrap_or(length.len());
    let (number, unit) = length.split_at(split);
    let number: f64 = number.parse().ok()?;
    let each = match unit.trim() {
        "cm" => 72.0 / 2.54,
        "mm" => 72.0 / 25.4,
        "in" | "inch" => 72.0,
        "pt" | "" => 1.0,
        "pc" => 12.0,
        "px" => 0.75,
        _ => return None,
    };
    // Far more than any page, and little enough to add up.
    Some((number * each).clamp(-1e6, 1e6)).filter(|v| v.is_finite())
}

pub fn twips(length: &str) -> Option<i32> {
    points(length).map(|p| (p * 20.0).round() as i32)
}

pub fn emu(length: &str) -> Option<i64> {
    points(length).map(|p| (p * 12_700.0).round() as i64)
}

/// `45%` as 45.
pub fn percent(v: &str) -> Option<f64> {
    v.trim().strip_suffix('%')?.trim().parse().ok().filter(|v: &f64| v.is_finite())
}

/// `#1a2B3c`.
pub fn color(v: &str) -> Option<[u8; 3]> {
    let hex = v.trim().strip_prefix('#').filter(|h| h.len() == 6 && h.is_ascii())?;
    let n = u32::from_str_radix(hex, 16).ok()?;
    Some([(n >> 16) as u8, (n >> 8) as u8, n as u8])
}

/// An address that XML's rules for them let through.
pub fn address(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for c in v.trim().chars() {
        match c {
            ' ' | '"' | '<' | '>' | '\\' | '^' | '`' | '{' | '|' | '}' | '\0'..='\u{1F}' => out.push_str(&format!("%{:02X}", c as u32)),
            _ => out.push(c),
        }
    }
    out
}

/// `My%20slide` as My slide.
pub fn percent_decoded(v: &str) -> String {
    if !v.contains('%') {
        return v.to_string();
    }
    let bytes = v.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: Option<&u8>| b.and_then(|b| (*b as char).to_digit(16));
        match (bytes[i], hex(bytes.get(i + 1)), hex(bytes.get(i + 2))) {
            (b'%', Some(a), Some(b)) => {
                out.push((a * 16 + b) as u8);
                i += 3;
            }
            (b, ..) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}
