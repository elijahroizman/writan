//! `[Content_Types].xml`: the media type of every part, by extension or by name.

use crate::xml::{ns, Element, XmlDoc};

pub const PART: &str = "[Content_Types].xml";

/// Media types of the parts the compiler reads or writes.
pub mod types {
    pub const RELS: &str = "application/vnd.openxmlformats-package.relationships+xml";
    pub const XML: &str = "application/xml";
    pub const CORE_PROPERTIES: &str = "application/vnd.openxmlformats-package.core-properties+xml";
    pub const EXTENDED_PROPERTIES: &str = "application/vnd.openxmlformats-officedocument.extended-properties+xml";
    pub const THEME: &str = "application/vnd.openxmlformats-officedocument.theme+xml";

    pub const DOCX_MAIN: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.document.main+xml";
    pub const DOCX_STYLES: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.styles+xml";
    pub const DOCX_SETTINGS: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.settings+xml";

    pub const PPTX_MAIN: &str = "application/vnd.openxmlformats-officedocument.presentationml.presentation.main+xml";
    pub const PPTX_SLIDE: &str = "application/vnd.openxmlformats-officedocument.presentationml.slide+xml";
    pub const PPTX_LAYOUT: &str = "application/vnd.openxmlformats-officedocument.presentationml.slideLayout+xml";
    pub const PPTX_MASTER: &str = "application/vnd.openxmlformats-officedocument.presentationml.slideMaster+xml";

    pub const XLSX_MAIN: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml";
    pub const XLSX_SHEET: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.worksheet+xml";
    pub const XLSX_SHARED_STRINGS: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.sharedStrings+xml";
    pub const XLSX_STYLES: &str = "application/vnd.openxmlformats-officedocument.spreadsheetml.styles+xml";

    /// The usual extension for a media type, the other way from [`for_extension`].
    pub fn extension_for(media: &str) -> Option<String> {
        Some(
            match media {
                "image/png" => "png",
                "image/jpeg" => "jpeg",
                "image/gif" => "gif",
                "image/bmp" => "bmp",
                "image/tiff" => "tiff",
                "image/svg+xml" => "svg",
                "image/webp" => "webp",
                "image/x-emf" => "emf",
                "image/x-wmf" => "wmf",
                "video/mp4" => "mp4",
                "video/quicktime" => "mov",
                "audio/mpeg" => "mp3",
                "audio/mp4" => "m4a",
                "audio/wav" | "audio/x-wav" => "wav",
                _ => return None,
            }
            .to_string(),
        )
    }

    /// The media type for a picture or other binary part, by extension.
    pub fn for_extension(ext: &str) -> Option<&'static str> {
        Some(match ext {
            "png" => "image/png",
            "jpg" | "jpeg" | "jpe" => "image/jpeg",
            "gif" => "image/gif",
            "bmp" => "image/bmp",
            "tif" | "tiff" => "image/tiff",
            "svg" => "image/svg+xml",
            "webp" => "image/webp",
            "emf" => "image/x-emf",
            "wmf" => "image/x-wmf",
            "ico" => "image/x-icon",
            "mp4" => "video/mp4",
            "mov" => "video/quicktime",
            "mp3" => "audio/mpeg",
            "m4a" => "audio/mp4",
            "wav" => "audio/wav",
            "rels" => RELS,
            "xml" => XML,
            "vml" => "application/vnd.openxmlformats-officedocument.vmlDrawing",
            _ => return None,
        })
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ContentTypes {
    /// (extension, lowercase; media type)
    pub defaults: Vec<(String, String)>,
    /// (part name without the leading slash; media type)
    pub overrides: Vec<(String, String)>,
}

impl ContentTypes {
    /// What a new package starts with.
    pub fn standard() -> ContentTypes {
        ContentTypes { defaults: vec![("rels".into(), types::RELS.into()), ("xml".into(), types::XML.into())], overrides: Vec::new() }
    }

    pub fn parse(doc: &XmlDoc) -> ContentTypes {
        let mut ct = ContentTypes::default();
        for el in doc.root.elements() {
            let Some(media) = el.attr("ContentType") else { continue };
            if el.is(ns::CT, "Default") {
                if let Some(ext) = el.attr("Extension") {
                    ct.defaults.push((ext.to_ascii_lowercase(), media.to_string()));
                }
            } else if el.is(ns::CT, "Override") {
                if let Some(name) = el.attr("PartName") {
                    ct.overrides.push((name.trim_start_matches('/').to_string(), media.to_string()));
                }
            }
        }
        ct
    }

    pub fn to_xml(&self) -> XmlDoc {
        let mut root = Element::new(ns::CT, "Types");
        root.declare(None, ns::CT);
        let el = |local: &str| Element::new(ns::CT, local);
        for (ext, media) in &self.defaults {
            root.push(el("Default").with_attr("", "Extension", ext).with_attr("", "ContentType", media));
        }
        for (name, media) in &self.overrides {
            root.push(el("Override").with_attr("", "PartName", format!("/{name}")).with_attr("", "ContentType", media));
        }
        XmlDoc::new(root)
    }

    /// The media type of `part`: its override, else its extension's default.
    pub fn get(&self, part: &str) -> Option<&str> {
        if let Some((_, m)) = self.overrides.iter().find(|(n, _)| n.eq_ignore_ascii_case(part)) {
            return Some(m);
        }
        let ext = super::names::extension(part);
        self.defaults.iter().find(|(e, _)| *e == ext).map(|(_, m)| m.as_str())
    }

    /// Records `part`'s media type, as an override unless its extension's default already says so.
    /// For a picture with no default yet, adds one for its extension, the way Office does.
    pub fn set(&mut self, part: &str, media: &str) {
        self.remove(part);
        let ext = super::names::extension(part);
        match self.defaults.iter().find(|(e, _)| *e == ext) {
            Some((_, m)) if m == media => {}
            None if !ext.is_empty() && types::for_extension(&ext) == Some(media) => {
                self.defaults.push((ext, media.to_string()));
            }
            _ => self.overrides.push((part.to_string(), media.to_string())),
        }
    }

    pub fn remove(&mut self, part: &str) {
        self.overrides.retain(|(n, _)| !n.eq_ignore_ascii_case(part));
    }
}
