//! What the layout check (the app's `src/check/sheets.ts`) asks of a workbook: cells holding
//! text that reads as a number, and formulas that refer to a cell that's gone.

use serde::Serialize;

/// Cells the layout check lists on one sheet, as `(row, col, what it holds)`.
#[derive(Clone, Debug, Default, Serialize)]
pub struct CheckedCells {
    pub numbers: Vec<(u32, u32, String)>,
    pub broken: Vec<(u32, u32, String)>,
}

pub use office_core::formats::typed::parse_number;

/// Whether text a cell holds is a number that typing it would have stored as one
/// ([`parse_number`]), like `1,350` or `12%`. Text that looks like an ID, like a ZIP code or an
/// account number, is meant as text.
pub fn reads_as_number(text: &str) -> bool {
    text.len() <= 40 && parse_number(text).is_some() && !office_core::formats::typed::looks_like_an_id(text)
}

/// Whether a formula has a `#REF!` error in it, outside its quoted text and sheet names: a reference to a cell
/// that was deleted.
pub fn has_ref_error(formula: &str) -> bool {
    // Inside "text" or a 'sheet name', #REF! is just characters.
    let (mut text, mut sheet) = (false, false);
    let bytes = formula.as_bytes();
    for (i, &b) in bytes.iter().enumerate() {
        if b == b'"' && !sheet {
            text = !text;
        } else if b == b'\'' && !text {
            sheet = !sheet;
        } else if !text && !sheet && bytes[i..].starts_with(b"#REF!") {
            return true;
        }
    }
    false
}

#[cfg(test)]
mod tests {
    use super::{has_ref_error, reads_as_number};

    #[test]
    fn numbers_stored_as_text() {
        for t in ["12", " 12 ", "-3.5", "1,234,567.89", "12%", "1e5", ".5", "0", "0.25", "$5", "(4)", "+4", "1 000", "9.99 €"] {
            assert!(reads_as_number(t), "{t}");
        }
        for t in ["", "abc", "12 apples", "1,23", "01234", "007", "0,123", "1.2.3", "e5", "-", "1 00", "1234567890123456"] {
            assert!(!reads_as_number(t), "{t}");
        }
    }

    #[test]
    fn ref_errors_outside_quotes() {
        assert!(has_ref_error("#REF!*2"));
        assert!(has_ref_error("SUM(A1,#REF!)"));
        assert!(!has_ref_error("IF(TRUE,1,\"#REF!\")"));
        assert!(!has_ref_error("A1+B1"));
        assert!(!has_ref_error("'Sales #REF!'!A1*2"));
        assert!(!has_ref_error("'It''s #REF!'!A1"));
        assert!(has_ref_error("'Sales'!#REF!+\"'\""));
    }
}
