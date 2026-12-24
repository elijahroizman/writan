//! The shared core of the office compiler.
//!
//! Front ends read Word (.docx), PowerPoint (.pptx), Excel (.xlsx) and CSV into one model,
//! layers add what only one format has, and back ends write the model out again. The core works
//! on bytes only: no file system and no platform code, so it also builds for WebAssembly.
//!
//! ```
//! let csv = b"name,qty\r\nApple,3\r\n";
//! let doc = office_core::read(csv, Some("fruit.csv")).unwrap();
//! assert_eq!(doc.kind, office_core::Kind::Csv);
//! assert_eq!(office_core::write(&doc, office_core::Kind::Csv).unwrap(), csv);
//! ```
//!
//! See `docs/internals/office-compiler.md` for the design.

pub mod convert;
pub mod drawing;
mod error;
pub mod formats;
pub(crate) mod fx;
pub mod layer;
pub mod markdown;
pub mod model;
pub mod opc;
pub mod sort;
pub mod symbols;
pub mod units;
pub mod xml;

pub use error::{Error, Result};
pub use formats::{Csv, Docx, Format, Pptx, Xlsx};
pub use layer::Layer;
pub use model::{Document, Kind};

use std::borrow::Cow;
use std::sync::Arc;

use formats::Output;
use opc::Package;

/// Reads and writes documents, running the layers it has been given.
#[derive(Default)]
pub struct Compiler {
    layers: Vec<Box<dyn Layer>>,
}

impl Compiler {
    pub fn new() -> Compiler {
        Compiler::default()
    }

    pub fn with_layer(mut self, layer: impl Layer + 'static) -> Compiler {
        self.layers.push(Box::new(layer));
        self
    }

    /// Reads a document. `name` is the file's name, if known; it helps tell CSV from other text
    /// and names a CSV file's sheet.
    pub fn read(&self, bytes: &[u8], name: Option<&str>) -> Result<Document> {
        // A zip is read once, both to tell its kind and for the front end.
        let doc = if is_zip(bytes) {
            let pkg = Package::read(bytes)?;
            let kind = package_kind(&pkg)?;
            formats::read_package(pkg, kind)?
        } else {
            formats::read(bytes, detect(bytes, name)?, name)?
        };
        self.after_read(doc)
    }

    /// Reads a document whose bytes are already shared, without copying the zip again.
    pub fn read_arc(&self, bytes: Arc<[u8]>, name: Option<&str>) -> Result<Document> {
        let doc = if is_zip(&bytes) {
            let pkg = Package::read_arc(bytes)?;
            let kind = package_kind(&pkg)?;
            formats::read_package(pkg, kind)?
        } else {
            formats::read(&bytes, detect(&bytes, name)?, name)?
        };
        self.after_read(doc)
    }

    /// Reads a document whose bytes are already shared, as [`Compiler::read_arc`] does, when
    /// it can only be format `F`: bytes that are another kind of document fail with an error
    /// that says what they are. Only `F`'s reader is linked.
    pub fn read_arc_as<F: Format>(&self, bytes: Arc<[u8]>, name: Option<&str>) -> Result<Document> {
        let doc = if is_zip(&bytes) {
            let pkg = Package::read_arc(bytes)?;
            expect_kind::<F>(package_kind(&pkg)?)?;
            F::read_package(pkg)?
        } else {
            expect_kind::<F>(detect_unzipped(&bytes, name)?)?;
            F::read_bytes(&bytes, name)?
        };
        self.after_read(doc)
    }

    fn after_read(&self, mut doc: Document) -> Result<Document> {
        for layer in self.layers_for(doc.kind) {
            layer.after_read(&mut doc).map_err(|e| layer_error(layer, e))?;
        }
        Ok(doc)
    }

    /// Writes a document as `kind`: its own kind to save it, another to convert it (see
    /// [`convert::to_kind`]).
    pub fn write(&self, doc: &Document, kind: Kind) -> Result<Vec<u8>> {
        self.write_with(doc, kind, |doc| formats::write(doc, kind))
    }

    /// Writes a document as format `F`, as [`Compiler::write`] does with `F`'s kind (converting
    /// a document of another kind), linking only `F`'s writer.
    pub fn write_as<F: Format>(&self, doc: &Document) -> Result<Vec<u8>> {
        self.write_with(doc, F::KIND, F::write)
    }

    fn write_with(&self, doc: &Document, kind: Kind, write: impl FnOnce(&Document) -> Result<Output>) -> Result<Vec<u8>> {
        let mut doc = Cow::Borrowed(doc);
        // CSV is written from any workbook as it is.
        if !convert::fits(&doc, kind) || (doc.kind != kind && kind != Kind::Csv && doc.package.is_some()) {
            doc = Cow::Owned(convert::to_kind(&doc, kind)?);
        }
        // Layers edit a copy, made only when one does: copying a big document is a good share
        // of saving it.
        for layer in self.layers_for(kind) {
            if layer.needs_before_write(&doc, kind) {
                layer.before_write(doc.to_mut(), kind).map_err(|e| layer_error(layer, e))?;
            }
        }
        let doc = &*doc;
        match write(doc)? {
            Output::Bytes(bytes) => Ok(bytes),
            Output::Package(mut pkg) => {
                for layer in self.layers_for(kind) {
                    layer.write_parts(doc, &mut pkg, kind).map_err(|e| layer_error(layer, e))?;
                }
                pkg.to_bytes()
            }
        }
    }

    fn layers_for(&self, kind: Kind) -> impl Iterator<Item = &dyn Layer> {
        self.layers.iter().map(|l| l.as_ref()).filter(move |l| l.kinds().contains(&kind))
    }
}

/// Fails when a document is `found`, not the kind format `F` holds: "this is an Excel
/// workbook, not a Word document".
fn expect_kind<F: Format>(found: Kind) -> Result<()> {
    if found == F::KIND {
        return Ok(());
    }
    Err(Error::Invalid(format!("this is {}, not {}", found.described(), F::KIND.described())))
}

fn layer_error(layer: &dyn Layer, e: Error) -> Error {
    match e {
        Error::Layer { .. } => e,
        e => Error::Layer { layer: layer.name(), message: e.to_string() },
    }
}

/// Reads a document with no layers.
pub fn read(bytes: &[u8], name: Option<&str>) -> Result<Document> {
    Compiler::new().read(bytes, name)
}

/// Writes a document with no layers.
pub fn write(doc: &Document, kind: Kind) -> Result<Vec<u8>> {
    Compiler::new().write(doc, kind)
}

/// What kind of document `bytes` is. A zip is told apart by its main part's content type; other
/// bytes are CSV if the name says so, or if there's no name and they look like text.
pub fn detect(bytes: &[u8], name: Option<&str>) -> Result<Kind> {
    if is_zip(bytes) {
        return package_kind(&Package::read(bytes)?);
    }
    detect_unzipped(bytes, name)
}

/// What kind of document bytes that aren't a zip are: [`detect`] past its zip check.
fn detect_unzipped(bytes: &[u8], name: Option<&str>) -> Result<Kind> {
    if bytes.starts_with(&[0xD0, 0xCF, 0x11, 0xE0]) {
        // Office saves a password-protected .docx, .pptx or .xlsx as a compound file too, holding
        // the encrypted zip in a stream named EncryptedPackage.
        if is_encrypted_package(bytes) {
            return Err(Error::Invalid(
                "this file is protected with a password, which isn't supported: remove the password in Office and open it again".into(),
            ));
        }
        return Err(Error::Invalid("this is an old binary Office file (.doc, .ppt or .xls), which isn't supported".into()));
    }
    let ext = name.and_then(|n| n.rsplit_once('.')).map(|(_, e)| e);
    match ext.and_then(Kind::from_extension) {
        Some(Kind::Csv) => Ok(Kind::Csv),
        Some(_) => Err(Error::Zip("the file isn't a zip, so it's damaged or not really an Office file".into())),
        None if name.is_none() && looks_like_text(bytes) => Ok(Kind::Csv),
        None => Err(Error::UnknownFormat),
    }
}

/// Whether `bytes` start as a zip does: Word, PowerPoint and Excel files are zips, CSV is text.
pub fn is_zip(bytes: &[u8]) -> bool {
    bytes.starts_with(b"PK\x03\x04")
}

/// What kind of document a package is, by its main part's content type.
fn package_kind(pkg: &Package) -> Result<Kind> {
    let main = pkg.main_part()?;
    pkg.content_type(&main).and_then(Kind::from_main_content_type).ok_or(Error::UnknownFormat)
}

/// Whether a compound file has the stream an encrypted Office package is kept in: its name in
/// the file's directory, which is UTF-16.
fn is_encrypted_package(bytes: &[u8]) -> bool {
    let name: Vec<u8> = "EncryptedPackage".encode_utf16().flat_map(u16::to_le_bytes).collect();
    bytes.windows(name.len()).any(|w| w == name)
}

fn looks_like_text(bytes: &[u8]) -> bool {
    let sample = &bytes[..bytes.len().min(4096)];
    sample.starts_with(&[0xFF, 0xFE]) || sample.starts_with(&[0xFE, 0xFF]) || !sample.contains(&0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::opc::READS;

    fn reads_while(f: impl FnOnce()) -> usize {
        READS.with(|n| n.set(0));
        f();
        READS.with(|n| n.get())
    }

    #[test]
    fn opening_reads_the_zip_once_and_tells_its_kind() {
        for kind in [Kind::Word, Kind::Slides, Kind::Sheets] {
            let bytes = write(&Document::new(kind), kind).unwrap();
            for name in [None, Some("file.bin"), Some(if kind == Kind::Word { "x.xlsx" } else { "x.docx" })] {
                let mut doc = None;
                assert_eq!(reads_while(|| doc = Some(read(&bytes, name).unwrap())), 1, "{kind:?} named {name:?}");
                let doc = doc.unwrap();
                // The zip's content decides, not its name, as before.
                assert_eq!(doc.kind, kind);
                assert_eq!(detect(&bytes, name).unwrap(), kind);
                assert_eq!(doc.body, formats::read(&bytes, kind, name).unwrap().body);
            }
        }
        // Text isn't a zip, and is told by its name or, with none, by looking like text.
        for (bytes, name) in [(&b"a,b\n1,2\n"[..], Some("list.csv")), (b"a\tb\n", Some("x.tsv")), (b"a,b\n", None)] {
            let mut doc = None;
            assert_eq!(reads_while(|| doc = Some(read(bytes, name).unwrap())), 0);
            assert_eq!(doc.unwrap().kind, Kind::Csv);
        }
        assert!(matches!(read(b"plain", Some("report.docx")), Err(Error::Zip(_))));
        assert!(matches!(read(b"\x00\x01binary", None), Err(Error::UnknownFormat)));
        // A zip that isn't an Office file.
        let mut pkg = Package::new();
        pkg.put("hello.txt", b"hi".to_vec(), "text/plain");
        let zip = pkg.to_bytes().unwrap();
        assert!(read(&zip, Some("hello.zip")).is_err());
        assert_eq!(detect(&zip, None).map_err(|e| e.to_string()).err(), read(&zip, None).map_err(|e| e.to_string()).err());
    }

    fn same_err<T: std::fmt::Debug>(a: Result<T>, b: Result<T>) {
        assert_eq!(a.map_err(|e| e.to_string()).err(), b.map_err(|e| e.to_string()).err());
    }

    /// Reading as one format reads what `read_arc` does for that format's bytes, in one read of
    /// the zip, and names both kinds when the bytes are another.
    #[test]
    fn reading_as_a_format_matches_reading_any() {
        fn check<F: Format>(bytes: &[u8], name: Option<&str>) {
            let c = Compiler::new();
            let any = c.read_arc(Arc::from(bytes), name).unwrap();
            assert_eq!(any.kind, F::KIND);
            let mut doc = None;
            let reads = reads_while(|| doc = Some(c.read_arc_as::<F>(Arc::from(bytes), name).unwrap()));
            assert_eq!(reads, usize::from(is_zip(bytes)), "{:?}", F::KIND);
            let doc = doc.unwrap();
            assert_eq!(doc.kind, any.kind);
            assert_eq!(doc.body, any.body);
            assert_eq!(c.write_as::<F>(&doc).unwrap(), c.write(&doc, F::KIND).unwrap());
        }
        let docx = write(&Document::new(Kind::Word), Kind::Word).unwrap();
        let pptx = write(&Document::new(Kind::Slides), Kind::Slides).unwrap();
        let xlsx = write(&Document::new(Kind::Sheets), Kind::Sheets).unwrap();
        check::<Docx>(&docx, Some("a.docx"));
        check::<Pptx>(&pptx, Some("a.pptx"));
        check::<Xlsx>(&xlsx, Some("a.xlsx"));
        // A zip's content decides, not its name.
        check::<Docx>(&docx, Some("a.xlsx"));
        check::<Csv>(b"name,qty\r\nApple,3\r\n", Some("fruit.csv"));
        check::<Csv>(b"a\tb\n1\t2\n", Some("x.tsv"));
        check::<Csv>(b"a,b\n", None);
        // The sheet is named after the file, as before.
        let csv = Compiler::new().read_arc_as::<Csv>(Arc::from(&b"a,b\n"[..]), Some("dir/fruit.csv")).unwrap();
        assert_eq!(csv.body, read(b"a,b\n", Some("dir/fruit.csv")).unwrap().body);

        // Another kind of document says what it is and what was expected.
        let c = Compiler::new();
        let wrong = |r: Result<Document>| r.unwrap_err().to_string();
        assert_eq!(wrong(c.read_arc_as::<Docx>(Arc::from(&xlsx[..]), Some("a.docx"))), "this is an Excel workbook, not a Word document");
        assert_eq!(wrong(c.read_arc_as::<Pptx>(Arc::from(&docx[..]), None)), "this is a Word document, not a PowerPoint presentation");
        assert_eq!(
            wrong(c.read_arc_as::<Xlsx>(Arc::from(&pptx[..]), Some("a.xlsx"))),
            "this is a PowerPoint presentation, not an Excel workbook"
        );
        assert_eq!(wrong(c.read_arc_as::<Csv>(Arc::from(&xlsx[..]), Some("a.csv"))), "this is an Excel workbook, not a CSV file");
        assert_eq!(wrong(c.read_arc_as::<Docx>(Arc::from(&b"a,b\n"[..]), Some("a.csv"))), "this is a CSV file, not a Word document");
        // Bytes no format reads fail as `read_arc` fails on them.
        for (bytes, name) in [(&b"plain"[..], Some("report.docx")), (b"\x00\x01binary", None), (b"\xD0\xCF\x11\xE0rest", Some("old.ppt"))] {
            same_err(c.read_arc_as::<Docx>(Arc::from(bytes), name), c.read_arc(Arc::from(bytes), name));
            same_err(c.read_arc_as::<Csv>(Arc::from(bytes), name), c.read_arc(Arc::from(bytes), name));
        }
        let mut pkg = Package::new();
        pkg.put("hello.txt", b"hi".to_vec(), "text/plain");
        let zip = pkg.to_bytes().unwrap();
        same_err(c.read_arc_as::<Xlsx>(Arc::from(&zip[..]), None), c.read_arc(Arc::from(&zip[..]), None));
    }

    /// Writing as one format writes what `write` does as that format's kind, converting a
    /// document of another kind the same way.
    #[test]
    fn writing_as_a_format_matches_writing_any() {
        fn check<F: Format>(doc: &Document) {
            let c = Compiler::new();
            match (c.write_as::<F>(doc), c.write(doc, F::KIND)) {
                (Ok(a), Ok(b)) => assert_eq!(a, b, "{:?} as {:?}", doc.kind, F::KIND),
                (a, b) => same_err(a, b),
            }
        }
        let mut docs: Vec<Document> = [Kind::Word, Kind::Slides, Kind::Sheets, Kind::Csv].into_iter().map(Document::new).collect();
        // Documents read from a package, which a write as another kind converts.
        for kind in [Kind::Word, Kind::Slides, Kind::Sheets] {
            docs.push(read(&write(&Document::new(kind), kind).unwrap(), None).unwrap());
        }
        docs.push(read(b"a,b\n1,2\n", Some("x.csv")).unwrap());
        for doc in &docs {
            check::<Docx>(doc);
            check::<Pptx>(doc);
            check::<Xlsx>(doc);
            check::<Csv>(doc);
        }
        // A workbook read from a package saves as CSV, as a CSV file opened blank in the editor does.
        let book = &docs[6];
        assert_eq!(book.kind, Kind::Sheets);
        assert!(book.package.is_some());
        assert_eq!(Compiler::new().write_as::<Csv>(book).unwrap(), write(book, Kind::Csv).unwrap());
    }
}
