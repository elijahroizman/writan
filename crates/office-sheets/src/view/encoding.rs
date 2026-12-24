//! The encoding a CSV file is read in, for people to choose when it was read in the wrong one.

use office_core::formats::csv::{self, Dialect, Encoding};
use office_core::model::{Document, Kind};
use office_core::Layer;
use office_engine::measure::Measure;

use super::SheetsView;
use crate::Sheets;

impl SheetsView {
    /// The CSV file's encoding, and those it can be read in instead. A new one has none yet.
    pub fn encodings(&self) -> Option<(Encoding, &'static [Encoding])> {
        let dialect = self.doc.extensions.get::<Dialect>().filter(|_| self.kind == Kind::Csv)?;
        Some((dialect.encoding, dialect.encodings()))
    }

    /// Reads the CSV file again in `encoding`, as it would be saved now, so what was typed since it
    /// opened stays, though formulas become their results and there's nothing left to undo. It
    /// saves in `encoding` from then on. Fails when the file's encoding can't hold what was typed.
    pub fn set_encoding(&mut self, encoding: Encoding) -> Result<(), String> {
        let Some((now, choices)) = self.encodings() else { return Ok(()) };
        if encoding == now || !choices.contains(&encoding) {
            return Ok(());
        }
        let tabs = self.doc.extensions.get::<Dialect>().is_some_and(|d| d.delimiter == '\t');
        let name = self.sheets().first().map(|s| s.name.clone()).unwrap_or_default();
        let bytes = crate::write_csv(&self.doc).map_err(|e| e.to_string())?;
        // Text that the encoding can't hold makes it UTF-8 with a byte order mark.
        if now != Encoding::Utf8 && bytes.starts_with(&[0xEF, 0xBB, 0xBF]) {
            return Err("The file’s current encoding can’t hold some of what you typed. Undo that first, then choose the encoding.".into());
        }
        let mut doc = csv::read_in(&bytes, encoding, &name, tabs).map_err(|e| e.to_string())?;
        Sheets.after_read(&mut doc).map_err(|e| e.to_string())?;
        crate::excel_mut(&mut doc).locale_date_order = crate::excel(&self.doc).and_then(|x| x.locale_date_order);
        let dirty = self.is_dirty();
        let fresh = Self::from_document_with_now(doc, Kind::Csv, self.now);
        *self = SheetsView {
            sel: self.sel,
            // The app has these styles and revisions already, and the styles are numbered by the
            // fonts measured so far.
            measure: std::mem::replace(&mut self.measure, Measure::new()),
            styles: std::mem::take(&mut self.styles),
            styles_sent: self.styles_sent,
            revision: self.revision + 1,
            grid_revision: self.grid_revision + 1,
            others_changed: dirty,
            encoding_chosen: csv::encoding_of(&bytes) != Some(encoding),
            ..fresh
        };
        Ok(())
    }

    /// The CSV file in UTF-8.
    pub(super) fn unicode_csv(&mut self) -> office_core::Result<Vec<u8>> {
        let set = |doc: &mut Document, to| doc.extensions.get_mut::<Dialect>().map(|d| std::mem::replace(&mut d.encoding, to));
        let own = set(&mut self.doc, Encoding::Utf8Bom);
        let bytes = crate::write_csv(&self.doc);
        own.and_then(|own| set(&mut self.doc, own));
        bytes
    }
}
