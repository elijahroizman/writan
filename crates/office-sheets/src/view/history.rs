//! One range of cells' history across saved versions of the file (the app's version history
//! keeps whole files). A range is the same range in every version that has a sheet of the same
//! name: cells are matched by their address, so rows put in above the range since move what's
//! compared.

use std::collections::HashMap;

use office_core::model::{Body, CellRef, Document, Kind, Range, Sheet, Value};
use office_core::{Compiler, Csv, Xlsx};

use super::commands::{drop_formula_markup, existing_cells, move_formula_edits};
use super::SheetsView;
use crate::{excel, format_of, numfmt, set_format, SheetFormulas, Sheets};

/// Why a range couldn't be restored.
#[derive(Debug, PartialEq)]
pub enum RestoreError {
    /// That version has no sheet of that name.
    NotInVersion,
    /// The workbook has no sheet of that name now.
    NotInDocument,
}

fn fnv(h: &mut u64, bytes: &[u8]) {
    for b in bytes {
        *h ^= *b as u64;
        *h = h.wrapping_mul(0x100_0000_01b3);
    }
}

fn sheets(doc: &Document) -> &[Sheet] {
    match &doc.body {
        Body::Workbook { sheets } => sheets,
        _ => &[],
    }
}

/// What the cells in `range` of a sheet say, as a number: what's typed in each (a formula's
/// text, not its result) and its number format.
fn range_hash(doc: &Document, sheet: &Sheet, range: Range) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    let mut formulas = SheetFormulas::new(sheet);
    for row in sheet.rows.iter().filter(|r| (range.start.row..=range.end.row).contains(&r.index)) {
        for cell in row.cells.iter().filter(|c| (range.start.col..=range.end.col).contains(&c.col)) {
            let at = CellRef::new(row.index, cell.col);
            let formula = formulas.read(at, cell);
            if formula.is_none() && cell.value.is_empty() {
                continue;
            }
            let format = excel(doc).map(|x| x.styles.format(cell.style.unwrap_or(0)).number_format).unwrap_or_default();
            let value = if formula.is_some() { String::new() } else { serde_json::to_string(&cell.value).unwrap_or_default() };
            fnv(&mut h, format!("{},{}|{formula:?}|{value}|{format}\u{1}", at.row, at.col).as_bytes());
        }
    }
    h
}

/// A workbook (or CSV file) read without working its formulas out: what the file says.
fn read(bytes: &[u8], name: &str) -> office_core::Result<Document> {
    let compiler = Compiler::new().with_layer(Sheets);
    let bytes: std::sync::Arc<[u8]> = std::sync::Arc::from(bytes);
    if office_core::is_zip(&bytes) {
        compiler.read_arc_as::<Xlsx>(bytes, Some(name))
    } else {
        compiler.read_arc_as::<Csv>(bytes, Some(name))
    }
}

/// The sheet named `sheet`. A CSV file's one sheet goes by any name, since the file's name is
/// its name.
fn sheet_named<'a>(doc: &'a Document, sheet: &str) -> Option<(usize, &'a Sheet)> {
    let list = sheets(doc);
    if doc.kind == Kind::Csv && list.len() == 1 {
        return Some((0, &list[0]));
    }
    list.iter().enumerate().find(|(_, s)| s.name == sheet)
}

/// `range`'s hash on sheet `sheet` of the workbook `bytes` (named `name`), or `None` if it has no
/// such sheet.
pub fn range_state(bytes: &[u8], name: &str, sheet: &str, range: Range) -> office_core::Result<Option<u64>> {
    let doc = read(bytes, name)?;
    Ok(sheet_named(&doc, sheet).map(|(_, s)| range_hash(&doc, s, range)))
}

/// What `range` on sheet `sheet` of the workbook `bytes` shows, row by row, as the file last
/// worked it out, or `None` if it has no such sheet.
pub fn range_text(bytes: &[u8], name: &str, sheet: &str, range: Range) -> office_core::Result<Option<Vec<Vec<String>>>> {
    let doc = read(bytes, name)?;
    let Some((_, s)) = sheet_named(&doc, sheet) else { return Ok(None) };
    Ok(Some(shown(&doc, s, range)))
}

/// `range_state` and the first few values `range` shows, read from the file once: what a list of
/// versions needs. `None` if it has no such sheet.
pub fn range_version(
    bytes: &[u8],
    name: &str,
    sheet: &str,
    range: Range,
    values: usize,
) -> office_core::Result<Option<(u64, Vec<String>)>> {
    let doc = read(bytes, name)?;
    let Some((_, s)) = sheet_named(&doc, sheet) else { return Ok(None) };
    let system = excel(&doc).map(|x| x.date_system).unwrap_or_default();
    let mut first = vec![];
    // Only the cells the file has, in reading order, so a whole column costs what it holds.
    'rows: for row in s.rows.iter().filter(|r| (range.start.row..=range.end.row).contains(&r.index)) {
        for cell in row.cells.iter().filter(|c| (range.start.col..=range.end.col).contains(&c.col)) {
            if first.len() == values {
                break 'rows;
            }
            let code = excel(&doc).map(|x| x.styles.format(cell.style.unwrap_or(0)).number_format).unwrap_or_else(|| "General".into());
            let text = numfmt::format(&cell.value, &code, system).text;
            if !text.is_empty() {
                first.push(text);
            }
        }
    }
    Ok(Some((range_hash(&doc, s, range), first)))
}

fn shown(doc: &Document, sheet: &Sheet, range: Range) -> Vec<Vec<String>> {
    let system = excel(doc).map(|x| x.date_system).unwrap_or_default();
    (range.start.row..=range.end.row)
        .map(|r| {
            (range.start.col..=range.end.col)
                .map(|c| {
                    let Some(cell) = sheet.cell(CellRef::new(r, c)) else { return String::new() };
                    let code =
                        excel(doc).map(|x| x.styles.format(cell.style.unwrap_or(0)).number_format).unwrap_or_else(|| "General".into());
                    numfmt::format(&cell.value, &code, system).text
                })
                .collect()
        })
        .collect()
}

impl SheetsView {
    /// `range_state` for the workbook as it is now.
    pub fn range_hash(&self, sheet: &str, range: Range) -> Option<u64> {
        sheet_named(&self.doc, sheet).map(|(_, s)| range_hash(&self.doc, s, range))
    }

    /// Puts the cells in `range` on sheet `sheet` back as they are in the workbook `version`
    /// (named `name`): what's typed in them and their number formats. The rest of the workbook
    /// stays as it is: a formula outside the range that shared its text with a cell inside keeps
    /// that text. It's one change, which undo takes back. Returns whether anything changed.
    pub fn restore_range(&mut self, version: &[u8], name: &str, sheet: &str, range: Range) -> Result<bool, RestoreError> {
        let old = read(version, name).map_err(|_| RestoreError::NotInVersion)?;
        let (_, old_sheet) = sheet_named(&old, sheet).ok_or(RestoreError::NotInVersion)?;
        let (index, now_sheet) = sheet_named(&self.doc, sheet).ok_or(RestoreError::NotInDocument)?;
        let before = self.range_hash(sheet, range);
        if before == Some(range_hash(&old, old_sheet, range)) {
            return Ok(false);
        }
        // What each cell in the range is to say: its formula or value, and its number format.
        let mut wanted: HashMap<CellRef, (Option<String>, Value, String)> = HashMap::new();
        let mut formulas = SheetFormulas::new(old_sheet);
        for row in old_sheet.rows.iter().filter(|r| (range.start.row..=range.end.row).contains(&r.index)) {
            for cell in row.cells.iter().filter(|c| (range.start.col..=range.end.col).contains(&c.col)) {
                let at = CellRef::new(row.index, cell.col);
                let formula = formulas.read(at, cell);
                let value = if formula.is_some() { Value::Empty } else { cell.value.clone() };
                let format =
                    excel(&old).map(|x| x.styles.format(cell.style.unwrap_or(0)).number_format).unwrap_or_else(|| "General".into());
                wanted.insert(at, (formula, value, format));
            }
        }
        // Formulas outside the range that take their text from a cell inside it get it copied.
        let outside = move_formula_edits(now_sheet, Some(range), None);
        let mut cells = existing_cells(Some(now_sheet), range);
        cells.extend(wanted.keys().copied());
        cells.extend(outside.keys().copied());
        cells.sort_unstable();
        cells.dedup();
        self.change_cells(index, &cells, |v, at| {
            if let Some(formula) = outside.get(&at) {
                let Some(s) = v.sheets_mut().get_mut(index) else { return };
                let cell = s.cell_mut(at);
                cell.formula = Some(Box::new(formula.clone()));
                drop_formula_markup(&mut cell.origin);
                return;
            }
            let (formula, value, format) = wanted.get(&at).cloned().unwrap_or((None, Value::Empty, "General".into()));
            let Some(s) = v.sheets_mut().get_mut(index) else { return };
            let cell = s.cell_mut(at);
            if cell.formula.as_deref() != formula.as_ref() || cell.value != value || crate::shared(&cell.origin).is_some() {
                cell.formula = formula.map(Box::new);
                cell.value = value;
                // The cell's markup said what it held; that no longer holds.
                cell.origin = Default::default();
            }
            let mut f = format_of(&v.doc, index, at);
            if f.number_format != format {
                f.number_format = format;
                set_format(&mut v.doc, index, at, &f);
            }
        });
        Ok(self.range_hash(sheet, range) != before)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn book(rows: &[&[&str]]) -> SheetsView {
        let mut v = SheetsView::blank(Kind::Sheets);
        for (r, row) in rows.iter().enumerate() {
            for (c, input) in row.iter().enumerate() {
                v.set_input(0, CellRef::new(r as u32, c as u32), input);
            }
        }
        v
    }

    fn shown(v: &SheetsView, row: u32, col: u32) -> String {
        match v.sheets()[0].value(CellRef::new(row, col)) {
            office_core::model::Value::Number(n) => n.to_string(),
            office_core::model::Value::Text(t) => t.to_string(),
            other => format!("{other:?}"),
        }
    }

    fn range(a: &str) -> Range {
        Range::parse(a).unwrap()
    }

    #[test]
    fn a_range_is_restored_and_the_rest_stays() {
        let mut v = book(&[&["Food", "120"], &["Rent", "900"], &["Total", "=SUM(B1:B2)"]]);
        let name = v.sheets()[0].name.clone();
        let first = v.save().unwrap();
        let r = range("B1:B2");
        assert_eq!(v.range_hash(&name, r), range_state(&first, "Book.xlsx", &name, r).unwrap(), "reading cells back hashes them the same");
        v.set_input(0, CellRef::new(0, 1), "150");
        v.set_input(0, CellRef::new(1, 0), "Housing");
        let second = v.save().unwrap();
        assert_ne!(range_state(&first, "Book.xlsx", &name, r).unwrap(), range_state(&second, "Book.xlsx", &name, r).unwrap());
        assert_eq!(
            range_state(&first, "Book.xlsx", &name, range("C1:C3")).unwrap(),
            range_state(&second, "Book.xlsx", &name, range("C1:C3")).unwrap()
        );
        assert_eq!(
            range_text(&first, "Book.xlsx", &name, range("A1:B1")).unwrap(),
            Some(vec![vec!["Food".to_string(), "120".to_string()]])
        );
        // One read gives a version's state and its first values.
        assert_eq!(
            range_version(&first, "Book.xlsx", &name, range("A1:B3"), 3).unwrap(),
            Some((
                range_state(&first, "Book.xlsx", &name, range("A1:B3")).unwrap().unwrap(),
                vec!["Food".into(), "120".into(), "Rent".into()]
            ))
        );
        assert_eq!(range_version(&first, "Book.xlsx", "Nope", r, 3).unwrap(), None);

        assert_eq!(v.restore_range(&first, "Book.xlsx", &name, r), Ok(true));
        assert_eq!(shown(&v, 0, 1), "120");
        assert_eq!(shown(&v, 1, 0), "Housing", "a cell outside the range stays");
        assert_eq!(shown(&v, 2, 1), "1020", "formulas work it out again");
        assert!(v.undo());
        assert_eq!(shown(&v, 0, 1), "150");
        assert_eq!(v.restore_range(&second, "Book.xlsx", &name, r), Ok(false));
        assert_eq!(v.restore_range(&first, "Book.xlsx", "Nope", r), Err(RestoreError::NotInVersion));
    }

    #[test]
    fn restoring_brings_back_a_formula_and_clears_cells_that_were_empty() {
        let mut v = book(&[&["1", "2", "=A1+B1"]]);
        let name = v.sheets()[0].name.clone();
        let first = v.save().unwrap();
        v.set_input(0, CellRef::new(0, 2), "7");
        v.set_input(0, CellRef::new(0, 3), "extra");
        assert_eq!(v.restore_range(&first, "Book.xlsx", &name, range("C1:D1")), Ok(true));
        assert_eq!(v.sheets()[0].cell(CellRef::new(0, 2)).and_then(|c| c.formula.as_deref()).map(String::as_str), Some("A1+B1"));
        assert!(v.sheets()[0].value(CellRef::new(0, 3)).is_empty());
    }

    /// A workbook whose B1:B2 share the formula `A1*2` (B1 holds it, B2 only says it shares it),
    /// as Excel writes copied formulas, with `b1` in A1.
    fn shared_book(b1: &str) -> Vec<u8> {
        let mut v = book(&[&["1"]]);
        let part = v.sheets()[0].part.clone().unwrap();
        let bytes = v.save().unwrap();
        let mut pkg = office_core::opc::Package::read(&bytes).unwrap();
        let xml = String::from_utf8(pkg.part(&part).unwrap().to_vec()).unwrap();
        let start = xml.find("<sheetData").unwrap();
        let end = xml.find("</sheetData>").map(|e| e + "</sheetData>".len()).unwrap_or_else(|| xml.find("/>").unwrap() + 2);
        let data = format!(
            r#"<sheetData><row r="1"><c r="A1"><v>{b1}</v></c><c r="B1"><f t="shared" ref="B1:B2" si="0">A1*2</f><v>2</v></c></row><row r="2"><c r="A2"><v>3</v></c><c r="B2"><f t="shared" si="0"/><v>6</v></c></row></sheetData>"#
        );
        pkg.replace(&part, format!("{}{data}{}", &xml[..start], &xml[end..]).into_bytes()).unwrap();
        pkg.to_bytes().unwrap()
    }

    #[test]
    fn restoring_the_cell_a_shared_formula_comes_from_keeps_the_others() {
        let first = book(&[&["1", "7"]]).save().unwrap();
        let mut v = SheetsView::open(&shared_book("1"), "Book.xlsx").unwrap();
        let name = v.sheets()[0].name.clone();
        // B1 goes back to 7; B2 still works out A2*2.
        assert_eq!(v.restore_range(&first, "Book.xlsx", &name, range("B1")), Ok(true));
        assert_eq!(shown(&v, 0, 1), "7");
        assert_eq!(v.sheets()[0].cell(CellRef::new(1, 1)).and_then(|c| c.formula.as_deref()).map(String::as_str), Some("A2*2"));
        assert_eq!(shown(&v, 1, 1), "6");
        let back = SheetsView::open(&v.save().unwrap(), "Book.xlsx").unwrap();
        assert_eq!(crate::formula(&back.doc, 0, CellRef::new(1, 1)).as_deref(), Some("A2*2"));
        assert!(v.undo());
        assert_eq!(crate::formula(&v.doc, 0, CellRef::new(1, 1)).as_deref(), Some("A2*2"));
        assert_eq!(crate::formula(&v.doc, 0, CellRef::new(0, 1)).as_deref(), Some("A1*2"));
    }

    #[test]
    fn restoring_brings_back_a_number_format() {
        let mut v = book(&[&["0.2"]]);
        let name = v.sheets()[0].name.clone();
        let first = v.save().unwrap();
        v.format(0, range("A1"), &crate::view::FormatPatch { number_format: Some("0%".into()), ..Default::default() });
        assert_eq!(v.cell_info(0, CellRef::new(0, 0)).display, "20%");
        assert_eq!(v.restore_range(&first, "Book.xlsx", &name, range("A1")), Ok(true));
        assert_eq!(v.cell_info(0, CellRef::new(0, 0)).display, "0.2");
    }

    #[test]
    fn a_long_range_is_restored_to_its_end() {
        let mut v = book(&[&["top"]]);
        v.set_input(0, CellRef::new(100_001, 0), "bottom");
        let name = v.sheets()[0].name.clone();
        let first = v.save().unwrap();
        v.set_input(0, CellRef::new(0, 0), "new top");
        v.set_input(0, CellRef::new(100_001, 0), "new bottom");
        assert_eq!(v.restore_range(&first, "Book.xlsx", &name, range("A1:A100002")), Ok(true));
        assert_eq!(shown(&v, 0, 0), "top");
        assert_eq!(shown(&v, 100_001, 0), "bottom");
    }
}
