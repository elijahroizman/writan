//! Workbooks: Excel 97 to 2003 (`.xls`), Excel's binary format (`.xlsb`) and OpenDocument (`.ods`).
//!
//! - [`book`] is a workbook whatever it was read from, and [`write`] makes the `.xlsx` of it.
//! - [`formula`] writes out formulas that Excel's own formats keep as tokens.
//! - [`chart`] writes charts, and [`place`] knows how far cells are from the sheet's corner.
//! - [`rule`] has what the binary formats' conditional formats and filters share.
//! - [`xls`] reads the first of the three.

mod book;
mod chart;
mod formula;
mod place;
mod rule;
mod theme;
mod write;
mod xls;

pub fn convert_xls(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    xls::convert(bytes)
}

/// A zipped workbook with an old name: a new one as it is, or the binary kind.
fn zipped(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    let has = |name: &str| zip::ZipArchive::new(std::io::Cursor::new(&bytes[..])).is_ok_and(|z| z.index_for_name(name).is_some());
    if has("xl/workbook.xml") {
        return Ok(bytes);
    }
    if has("content.xml") {
        return convert_ods(bytes);
    }
    convert_xlsb(bytes)
}

pub fn convert_xlsb(_bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    Err("not yet".into())
}

pub fn convert_ods(_bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    Err("not yet".into())
}
