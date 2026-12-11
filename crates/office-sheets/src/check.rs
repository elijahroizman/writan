//! What the layout check (the app's `src/check/sheets.ts`) asks of a workbook: cells holding
//! text that reads as a number, and formulas that refer to a cell that's gone.

use serde::Serialize;

/// Cells the layout check lists on one sheet, as `(row, col, what it holds)`.
#[derive(Clone, Debug, Default, Serialize)]
pub struct CheckedCells {
    pub numbers: Vec<(u32, u32, String)>,
    pub broken: Vec<(u32, u32, String)>,
}

/// A number as typed: `1,234.5`, `-3`, `12%`, `$9.99`, `(4)`.
pub fn parse_number(s: &str) -> Option<f64> {
    let mut t = s.trim().to_string();
    let mut sign = 1.0;
    let mut parens = false;
    if t.starts_with('(') && t.ends_with(')') {
        sign = -1.0;
        parens = true;
        t = t[1..t.len() - 1].to_string();
    }
    if let Some(rest) = t.strip_prefix('-') {
        if parens {
            return None;
        }
        sign = -sign;
        t = rest.to_string();
    }
    let t = t.trim_start_matches(['$', '€', '£']).to_string();
    let (t, pct) = match t.strip_suffix('%') {
        Some(x) => (x.to_string(), true),
        None => (t, false),
    };
    if t.is_empty()
        || !t.chars().all(|c| c.is_ascii_digit() || matches!(c, '.' | ',' | 'e' | 'E' | '+' | '-'))
        || !t.chars().next()?.is_ascii_digit() && !t.starts_with('.')
    {
        return None;
    }
    // Thousands separators only between groups of three in the integer part (never after `.`).
    if t.contains(',') {
        let mut parts = t.split('.');
        let int = parts.next()?;
        if parts.any(|p| p.contains(',')) {
            return None;
        }
        let groups: Vec<&str> = int.split(',').collect();
        if groups.iter().skip(1).any(|g| g.len() != 3) || groups[0].is_empty() || groups[0].len() > 3 {
            return None;
        }
    }
    let n: f64 = t.replace(',', "").parse().ok()?;
    let out = sign * if pct { n / 100.0 } else { n };
    out.is_finite().then_some(out)
}

/// Whether text a cell holds is a number that typing it would have stored as one
/// ([`parse_number`]), like `1,350` or `12%`. Text with a leading zero, like a ZIP code or an
/// ID, is meant as text.
pub fn reads_as_number(text: &str) -> bool {
    let digits = text.trim().trim_start_matches(['(', '-', '$', '€', '£']);
    let leading_zero = digits.starts_with('0') && digits.chars().nth(1).is_some_and(|c| c.is_ascii_digit() || c == ',');
    !leading_zero && text.len() <= 40 && parse_number(text).is_some()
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
        for t in ["12", " 12 ", "-3.5", "1,234,567.89", "12%", "1e5", ".5", "0", "0.25", "$5", "(4)"] {
            assert!(reads_as_number(t), "{t}");
        }
        for t in ["", "abc", "12 apples", "1,23", "01234", "007", "0,123", "1.2.3", "e5", "-", "+4", "1 000"] {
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
