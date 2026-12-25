use super::content_types::types;
use super::rels::kind;
use super::*;
use crate::xml::{ns, Element};

/// A small Word package, built the way the back ends will build one.
fn sample() -> Package {
    let mut pkg = Package::new();
    let body = Element::new(ns::W, "body").with_child(Element::new(ns::W, "p"));
    pkg.put_xml("word/document.xml", &XmlDoc::new(Element::new(ns::W, "document").with_child(body)), types::DOCX_MAIN);
    pkg.relate("", kind::OFFICE_DOCUMENT, "word/document.xml").unwrap();
    pkg.put("word/media/image1.png", vec![0x89, b'P', b'N', b'G', 1, 2, 3], "image/png");
    pkg.relate("word/document.xml", kind::IMAGE, "word/media/image1.png").unwrap();
    pkg
}

#[test]
fn builds_writes_and_reads_back() {
    let bytes = sample().to_bytes().unwrap();
    let pkg = Package::read(&bytes).unwrap();
    assert_eq!(pkg.main_part().unwrap(), "word/document.xml");
    assert_eq!(pkg.content_type("word/document.xml"), Some(types::DOCX_MAIN));
    assert_eq!(pkg.content_type("word/media/image1.png"), Some("image/png"));
    assert!(pkg.content_types().defaults.iter().any(|(e, _)| e == "png"), "pictures get a default by extension");
    let images = pkg.related("word/document.xml", kind::IMAGE).unwrap();
    assert_eq!(images.len(), 1);
    assert_eq!(images[0].1, "word/media/image1.png");
    assert_eq!(images[0].0.target, "media/image1.png");
    assert_eq!(pkg.part("word/media/image1.png").unwrap(), &[0x89, b'P', b'N', b'G', 1, 2, 3]);
    assert!(pkg.xml("word/document.xml").unwrap().root.descendant(ns::W, "p").is_some());

    // [Content_Types].xml is the first entry.
    let archive = ZipArchive::new(Cursor::new(bytes)).unwrap();
    assert_eq!(archive.name_for_index(0), Some(content_types::PART));
}

#[test]
fn properties_keep_what_the_model_doesnt_cover() {
    let mut pkg = sample();
    let mut root = Element::new(ns::CP, "coreProperties");
    root.declare(Some("cp"), ns::CP);
    root.push(Element::new(ns::DC, "language").with_text("en-GB"));
    root.push(Element::new(ns::DC, "title").with_text("Old"));
    pkg.put_xml("docProps/core.xml", &XmlDoc::new(root), types::CORE_PROPERTIES);
    pkg.relate("", kind::CORE_PROPERTIES, "docProps/core.xml").unwrap();

    let mut props = Properties::read(&pkg).unwrap();
    assert_eq!(props.title.as_deref(), Some("Old"));
    props.title = Some("New".into());
    props.write(&mut pkg).unwrap();
    let doc = pkg.xml("docProps/core.xml").unwrap();
    assert_eq!(doc.root.child(ns::DC, "language").unwrap().text(), "en-GB");
    assert_eq!(doc.root.child(ns::DC, "title").unwrap().text(), "New");

    // Writing the same properties again leaves the part alone.
    let before = pkg.to_bytes().unwrap();
    let mut again = Package::read(&before).unwrap();
    props.write(&mut again).unwrap();
    assert_eq!(again.to_bytes().unwrap(), before);
}

#[test]
fn a_part_bigger_than_it_says_is_refused() {
    let mut pkg = sample();
    pkg.put("word/big.bin", vec![0; 4096], "application/octet-stream");
    let mut bytes = pkg.to_bytes().unwrap();
    // Say the part is 16 bytes, in its local header and in the central directory.
    let name = b"word/big.bin";
    let find = |bytes: &[u8], sig: &[u8], name_at: usize| {
        (0..bytes.len() - name_at - name.len()).find(|&i| bytes[i..].starts_with(sig) && bytes[i + name_at..].starts_with(name)).unwrap()
    };
    let local = find(&bytes, b"PK\x03\x04", 30);
    bytes[local + 22..local + 26].copy_from_slice(&16u32.to_le_bytes());
    let central = find(&bytes, b"PK\x01\x02", 46);
    bytes[central + 24..central + 28].copy_from_slice(&16u32.to_le_bytes());
    let pkg = Package::read(&bytes).unwrap();
    assert!(pkg.part("word/document.xml").is_ok());
    assert!(pkg.part("word/big.bin").is_err());
}

#[test]
fn oversized_xml_is_refused_before_it_is_inflated() {
    for name in [content_types::PART, "word/document.xml"] {
        let mut bytes = sample().to_bytes().unwrap();
        let name_bytes = name.as_bytes();
        let find = |sig: &[u8], name_at: usize| {
            (0..bytes.len() - name_at - name_bytes.len())
                .find(|&i| bytes[i..].starts_with(sig) && bytes[i + name_at..].starts_with(name_bytes))
                .unwrap()
        };
        let local = find(b"PK\x03\x04", 30);
        let central = find(b"PK\x01\x02", 46);
        let size = (MAX_XML_SIZE as u32 + 1).to_le_bytes();
        bytes[local + 22..local + 26].copy_from_slice(&size);
        bytes[central + 24..central + 28].copy_from_slice(&size);
        let error = if name == content_types::PART {
            Package::read(&bytes).unwrap_err().to_string()
        } else {
            let package = Package::read(&bytes).unwrap();
            let error = package.xml_bytes(name).unwrap_err().to_string();
            assert!(package.xml(name).unwrap_err().to_string().contains("too large"));
            assert!(package.xml_shared(name).unwrap_err().to_string().contains("too large"));
            // Unopened large parts can still pass through without being inflated.
            assert!(package.to_bytes().is_ok());
            error
        };
        assert!(error.contains("too large to open") && error.contains("128 MB"), "{error}");
    }
}
