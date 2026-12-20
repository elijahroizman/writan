//! Markdown text shared by the conversion worker and the live editors, byte for byte.

use crate::model::{Sheet, Value};

/// Write each visible sheet as a rectangular table without materializing a second grid of strings.
pub fn sheets_to_markdown(sheets: &[Sheet]) -> crate::Result<String> {
    let visible = sheets.iter().filter(|s| !s.hidden);
    let multi = visible.clone().nth(1).is_some();
    let mut out = String::new();
    for sheet in visible {
        if !out.is_empty() {
            out.push('\n');
        }
        if multi {
            // Only headings can contain unescaped line breaks or trailing spaces.
            out.push_str(&normalize_markdown(&format!("## {}", sheet.name)));
        }
        let Some(used) = sheet.used_range() else { continue };
        sheet.check_laid_out(used.end)?;
        if multi {
            out.push('\n');
        }
        let mut rows = sheet.rows.iter().peekable();
        for r in 0..=used.end.row {
            let row = rows.next_if(|row| row.index == r);
            let mut cells = row.into_iter().flat_map(|row| &row.cells).peekable();
            out.push('|');
            for c in 0..=used.end.col {
                out.push(' ');
                if let Some(cell) = cells.next_if(|cell| cell.col == c) {
                    match &cell.value {
                        Value::Number(n) => match crate::formats::csv::field_text(cell) {
                            // A CSV field as the file wrote it: `$5`, `1/31/2026`.
                            Some(text) => out.push_str(&escape_pipe_cell(&text)),
                            None => crate::model::write_number(*n, &mut out),
                        },
                        Value::Empty => {}
                        Value::Text(s) => out.push_str(&escape_pipe_cell(s)),
                        v => out.push_str(&escape_pipe_cell(&v.display())),
                    }
                }
                out.push_str(" |");
            }
            out.push('\n');
            if r == 0 {
                out.push('|');
                for _ in 0..=used.end.col {
                    out.push_str(" --- |");
                }
                out.push('\n');
            }
        }
    }
    Ok(out)
}

/// A table cell's text with the pipe escaped and line breaks as `<br>`.
pub fn escape_pipe_cell(s: &str) -> String {
    s.trim().replace('|', "\\|").replace('\r', "").replace('\n', "<br>")
}

/// Clean Markdown: single newlines, no trailing spaces, at most one blank line in a row.
pub fn normalize_markdown(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut blank_run = 0usize;
    for raw_line in s.replace("\r\n", "\n").replace('\r', "\n").lines() {
        let line = raw_line.trim_end();
        if line.is_empty() {
            blank_run += 1;
            if blank_run <= 1 && !out.is_empty() {
                out.push('\n');
            }
        } else {
            blank_run = 0;
            out.push_str(line);
            out.push('\n');
        }
    }
    let trimmed = out.trim_end_matches('\n');
    if trimmed.is_empty() {
        String::new()
    } else {
        format!("{trimmed}\n")
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::CellRef;

    #[test]
    fn sheets_to_markdown_streams_visible_rectangles() {
        let first = Sheet::new("First");
        let mut data = Sheet::new("Data ");
        data.set(CellRef::new(0, 1), Value::Bool(true));
        data.set(CellRef::new(1, 0), Value::Number(-1.25));
        let mut hidden = Sheet::new("Hidden");
        hidden.hidden = true;
        hidden.set(CellRef::new(0, 0), Value::Number(9.));
        let last = Sheet::new("Last");
        let sheets = vec![first, data, hidden, last];
        assert_eq!(sheets_to_markdown(&sheets).unwrap(), "## First\n\n## Data\n\n|  | TRUE |\n| --- | --- |\n| -1.25 |  |\n\n## Last\n");
    }
}
