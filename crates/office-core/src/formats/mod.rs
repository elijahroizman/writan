//! A front end and a back end for each format.

/// Helpers the back ends share, for layers that write parts of their own.
pub mod common;
pub mod csv;
pub mod diagram;
pub mod dml;
pub mod docx;
pub mod pptx;
mod shift_jis;
pub mod typed;
pub mod xlsx;

use crate::model::{Document, Kind};
use crate::opc::Package;
use crate::Result;

/// What a back end produces: a package (which layers may still add parts to), or finished bytes.
pub enum Output {
    Package(Package),
    Bytes(Vec<u8>),
}

/// One format, chosen at compile time. [`crate::Compiler::read_arc_as`] and
/// [`crate::Compiler::write_as`] take one, so a program that only ever opens one format (an
/// editor's WebAssembly module) links only that format's reader and writer, where
/// [`crate::Compiler::read_arc`] and [`crate::Compiler::write`] link them all.
pub trait Format {
    /// The kind of document this format holds.
    const KIND: Kind;

    /// Reads a package already known to be this format. Only the zip formats have one: CSV
    /// answers [`crate::Error::UnknownFormat`].
    fn read_package(_pkg: Package) -> Result<Document> {
        Err(crate::Error::UnknownFormat)
    }

    /// Reads bytes that aren't a zip, already known to be this format. Only CSV is read so: the
    /// zip formats answer [`crate::Error::UnknownFormat`].
    fn read_bytes(_bytes: &[u8], _name: Option<&str>) -> Result<Document> {
        Err(crate::Error::UnknownFormat)
    }

    /// Writes `doc`, which already fits this format (see [`crate::convert::fits`]).
    fn write(doc: &Document) -> Result<Output>;
}

/// Word (.docx).
pub struct Docx;
/// PowerPoint (.pptx).
pub struct Pptx;
/// Excel (.xlsx).
pub struct Xlsx;
/// Comma- or tab-separated text (.csv, .tsv).
pub struct Csv;

impl Format for Docx {
    const KIND: Kind = Kind::Word;
    fn read_package(pkg: Package) -> Result<Document> {
        docx::read(pkg)
    }
    fn write(doc: &Document) -> Result<Output> {
        docx::write(doc).map(Output::Package)
    }
}

impl Format for Pptx {
    const KIND: Kind = Kind::Slides;
    fn read_package(pkg: Package) -> Result<Document> {
        pptx::read(pkg)
    }
    fn write(doc: &Document) -> Result<Output> {
        pptx::write(doc).map(Output::Package)
    }
}

impl Format for Xlsx {
    const KIND: Kind = Kind::Sheets;
    fn read_package(pkg: Package) -> Result<Document> {
        xlsx::read(pkg)
    }
    fn write(doc: &Document) -> Result<Output> {
        xlsx::write(doc).map(Output::Package)
    }
}

impl Format for Csv {
    const KIND: Kind = Kind::Csv;
    /// The sheet is named after the file (`Sheet1` without one); a `.tsv` name means tabs.
    fn read_bytes(bytes: &[u8], name: Option<&str>) -> Result<Document> {
        let stem = name.and_then(|n| n.rsplit(['/', '\\']).next()).map(|n| n.rsplit_once('.').map_or(n, |(s, _)| s));
        let tsv = name.is_some_and(|n| n.to_ascii_lowercase().ends_with(".tsv"));
        csv::read(bytes, stem.filter(|s| !s.is_empty()).unwrap_or("Sheet1"), tsv)
    }
    fn write(doc: &Document) -> Result<Output> {
        csv::write(doc).map(Output::Bytes)
    }
}

/// Reads `bytes`, already known to be `kind`. `name` is the file's name, if known.
pub fn read(bytes: &[u8], kind: Kind, name: Option<&str>) -> Result<Document> {
    match kind {
        Kind::Csv => Csv::read_bytes(bytes, name),
        Kind::Word | Kind::Slides | Kind::Sheets => read_package(Package::read(bytes)?, kind),
    }
}

/// Reads a package already read from a file, known to be `kind` (Word, PowerPoint or Excel).
pub(crate) fn read_package(pkg: Package, kind: Kind) -> Result<Document> {
    match kind {
        Kind::Word => Docx::read_package(pkg),
        Kind::Slides => Pptx::read_package(pkg),
        Kind::Sheets => Xlsx::read_package(pkg),
        Kind::Csv => Csv::read_package(pkg),
    }
}

/// Writes `doc` as `kind`.
pub fn write(doc: &Document, kind: Kind) -> Result<Output> {
    match kind {
        Kind::Csv => Csv::write(doc),
        Kind::Slides => Pptx::write(doc),
        Kind::Word => Docx::write(doc),
        Kind::Sheets => Xlsx::write(doc),
    }
}

#[cfg(test)]
mod review_tests;
