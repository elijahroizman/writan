//! The Office file being written: a zip of parts and how they relate. Each part goes into the zip as
//! it's made, so a document's pictures are never all held at once.

use std::collections::{BTreeSet, HashMap};
use std::fmt::Write as _;
use std::io::{Cursor, Write as _};

use zip::write::SimpleFileOptions;
use zip::{CompressionMethod, ZipWriter};

use crate::xml::escape;

/// The most a document's XML may come to, and one part's: Writan opens none larger. A real one's is
/// far smaller, and a file made to grow stops here.
const LARGEST: usize = 512 << 20;
pub const LARGEST_PART: usize = 100 << 20;

const RELATION: &str = "http://schemas.openxmlformats.org/officeDocument/2006/relationships/";
pub const NAMESPACES: &str = "xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
     xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
     xmlns:p=\"http://schemas.openxmlformats.org/presentationml/2006/main\"";

/// The relationships of one part.
#[derive(Default)]
pub struct Relations {
    xml: String,
    ids: HashMap<(&'static str, String), usize>,
}

impl Relations {
    pub fn is_empty(&self) -> bool {
        self.ids.is_empty()
    }

    /// The id of a relationship to `target`, one for each.
    pub fn to(&mut self, kind: &'static str, target: &str) -> String {
        self.add(kind, target, "")
    }

    pub fn web(&mut self, target: &str) -> String {
        self.add("hyperlink", target, " TargetMode=\"External\"")
    }

    /// Gives each picture that `xml` names by its file (`r:embed="media/image1.png"`) its relationship.
    /// `folder` is the way there from the part: `media/` or `../media/`.
    pub fn embed(&mut self, xml: &str, folder: &str) -> String {
        const MARK: &str = "r:embed=\"media/";
        let mut out = String::with_capacity(xml.len());
        let mut rest = xml;
        while let Some((before, after)) = rest.split_once(MARK) {
            let (file, after) = after.split_once('"').unwrap_or((after, ""));
            let _ = write!(out, "{before}r:embed=\"{}\"", self.to("image", &format!("{folder}{file}")));
            rest = after;
        }
        out.push_str(rest);
        out
    }

    /// Something of any kind outside the package, such as another workbook.
    pub fn outside(&mut self, kind: &'static str, target: &str) -> String {
        self.add(kind, target, " TargetMode=\"External\"")
    }

    fn add(&mut self, kind: &'static str, target: &str, mode: &str) -> String {
        let next = self.ids.len() + 1;
        let id = *self.ids.entry((kind, target.to_string())).or_insert(next);
        if id == next {
            let _ = write!(self.xml, "<Relationship Id=\"rId{id}\" Type=\"{RELATION}{kind}\" Target=\"{}\"{mode}/>", escape(target));
        }
        format!("rId{id}")
    }
}

pub struct Package {
    /// The main part, such as `ppt/presentation.xml`.
    main: &'static str,
    zip: ZipWriter<Cursor<Vec<u8>>>,
    overrides: String,
    extensions: BTreeSet<&'static str>,
    written: usize,
}

type Result<T> = std::result::Result<T, String>;

fn failed(e: impl std::fmt::Display) -> String {
    format!("couldn't convert this file: {e}")
}

impl Package {
    pub fn new(main: &'static str) -> Package {
        Package { main, zip: ZipWriter::new(Cursor::new(Vec::new())), overrides: String::new(), extensions: BTreeSet::new(), written: 0 }
    }

    fn put(&mut self, name: &str, data: &[u8], stored: bool) -> Result<()> {
        let method = if stored { CompressionMethod::Stored } else { CompressionMethod::Deflated };
        let level = (!stored).then_some(4);
        self.zip.start_file(name, SimpleFileOptions::default().compression_method(method).compression_level(level)).map_err(failed)?;
        self.zip.write_all(data).map_err(failed)
    }

    fn put_xml(&mut self, name: &str, xml: &str) -> Result<()> {
        self.written += xml.len();
        if self.written > LARGEST || xml.len() > LARGEST_PART {
            return Err(failed("it's too large"));
        }
        self.put(name, format!("<?xml version=\"1.0\" encoding=\"UTF-8\" standalone=\"yes\"?>\n{xml}").as_bytes(), false)
    }

    /// Adds a part, its media type (after `application/vnd.openxmlformats-`), and what it relates to.
    pub fn part(&mut self, name: &str, media_type: &str, xml: &str, relations: &Relations) -> Result<()> {
        self.part_as(name, &format!("application/vnd.openxmlformats-{media_type}+xml"), xml, relations)
    }

    /// Adds a part with its whole media type.
    pub fn part_as(&mut self, name: &str, media_type: &str, xml: &str, relations: &Relations) -> Result<()> {
        let _ = write!(self.overrides, "<Override PartName=\"/{name}\" ContentType=\"{media_type}\"/>");
        self.put_xml(name, xml)?;
        let (folder, file) = name.rsplit_once('/').unwrap_or(("", name));
        self.relations(&format!("{folder}/_rels/{file}.rels"), relations)
    }

    fn relations(&mut self, name: &str, relations: &Relations) -> Result<()> {
        if relations.is_empty() {
            return Ok(());
        }
        self.put_xml(
            name,
            &format!(
                "<Relationships xmlns=\"http://schemas.openxmlformats.org/package/2006/relationships\">{}</Relationships>",
                relations.xml
            ),
        )
    }

    /// Adds a part as it is, with its whole media type unless its extension says it.
    pub fn raw(&mut self, name: &str, media_type: Option<&str>, data: &[u8]) -> Result<()> {
        self.written += data.len();
        if self.written > LARGEST {
            return Err(failed("it's too large"));
        }
        if let Some(kind) = media_type {
            let _ = write!(self.overrides, "<Override PartName=\"/{}\" ContentType=\"{}\"/>", escape(name), escape(kind));
        }
        self.put(name, data, false)
    }

    pub fn media(&mut self, name: &str, extension: &'static str, data: &[u8]) -> Result<()> {
        self.extensions.insert(extension);
        let folder = self.main.split_once('/').map_or("", |(folder, _)| folder);
        self.put(&format!("{folder}/media/{name}"), data, matches!(extension, "png" | "jpeg" | "gif"))
    }

    /// Finishes the package.
    pub fn finish(mut self) -> Result<Vec<u8>> {
        let mut root = Relations::default();
        root.to("officeDocument", self.main);
        root.xml.push_str("<Relationship Id=\"rId2\" Type=\"http://schemas.openxmlformats.org/package/2006/relationships/metadata/core-properties\" Target=\"docProps/core.xml\"/>");
        self.relations("_rels/.rels", &root)?;
        let mut types = String::from(
            "<Types xmlns=\"http://schemas.openxmlformats.org/package/2006/content-types\">\
             <Default Extension=\"rels\" ContentType=\"application/vnd.openxmlformats-package.relationships+xml\"/>\
             <Default Extension=\"xml\" ContentType=\"application/xml\"/>",
        );
        for extension in &self.extensions {
            let kind = match *extension {
                "emf" => "x-emf",
                "wmf" => "x-wmf",
                "svg" => "svg+xml",
                other => other,
            };
            let _ = write!(types, "<Default Extension=\"{extension}\" ContentType=\"image/{kind}\"/>");
        }
        types.push_str(
            "<Override PartName=\"/docProps/core.xml\" ContentType=\"application/vnd.openxmlformats-package.core-properties+xml\"/>",
        );
        types.push_str(&self.overrides);
        types.push_str("</Types>");
        self.put_xml("[Content_Types].xml", &types)?;
        Ok(self.zip.finish().map_err(failed)?.into_inner())
    }

    /// The document's own title and author.
    pub fn properties(&mut self, title: Option<&str>, author: Option<&str>) -> Result<()> {
        let mut xml = String::from(
            "<cp:coreProperties xmlns:cp=\"http://schemas.openxmlformats.org/package/2006/metadata/core-properties\" \
             xmlns:dc=\"http://purl.org/dc/elements/1.1/\">",
        );
        for (tag, text) in [("title", title), ("creator", author)] {
            if let Some(text) = text {
                let _ = write!(xml, "<dc:{tag}>{}</dc:{tag}>", escape(text));
            }
        }
        xml.push_str("</cp:coreProperties>");
        self.put_xml("docProps/core.xml", &xml)
    }
}
