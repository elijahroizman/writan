//! Where a pivot table's data comes from: a range or a table of the workbook, or somewhere Writan
//! can't reach, whose copy in the cache is all there is.

use office_core::model::{CellRef, Document, Range, Value};
use office_core::xml::{ns, Element};

use super::cache::Item;
use crate::view::SheetsView;
use crate::{numfmt, tables};

#[derive(Clone, Debug, PartialEq)]
pub enum Source {
    Cells {
        sheet: usize,
        range: Range,
    },
    /// Several ranges as one list, each with the names someone gave it.
    Several(Vec<(usize, Range, Vec<String>)>),
    /// A connection, another workbook, or a sheet or name that's gone. What it's called.
    Away(String),
}

/// A source's columns: each one's name, number format and values.
pub type Columns = Vec<(String, u32, Vec<Item>)>;

/// What a cache definition's source is called, as someone would type it.
pub fn name_of(root: &Element) -> String {
    let source = root.child(ns::X, "cacheSource");
    let sheet = source.and_then(|s| s.child(ns::X, "worksheetSource"));
    match sheet {
        Some(w) => {
            let on = w.attr("sheet").map(|s| format!("{}!", office_core::model::quote_sheet(s))).unwrap_or_default();
            w.attr("name").map_or_else(|| format!("{on}{}", w.attr("ref").unwrap_or_default()), str::to_string)
        }
        None => match source.and_then(|s| s.attr("type")) {
            Some("consolidation") => "Several ranges".into(),
            _ => "Another data source".into(),
        },
    }
}

impl SheetsView {
    /// The cells `text` names: a table, a name or a range such as `Sheet1!A1:D20`, on `sheet` unless it says.
    pub(super) fn pivot_place(&self, sheet: usize, text: &str) -> Option<(usize, Range)> {
        let text = text.trim().trim_start_matches('=');
        let pkg = self.doc.package.as_ref()?;
        for (i, s) in self.sheets().iter().enumerate() {
            for (_, part) in tables::parts(pkg, s) {
                let Ok(xml) = pkg.xml_shared(&part) else { continue };
                if xml.root.attr("displayName").is_some_and(|n| n.eq_ignore_ascii_case(text)) {
                    let mut range = tables::range(&xml.root)?;
                    let totals = xml.root.attr("totalsRowCount").and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
                    range.end.row = range.end.row.saturating_sub(totals).max(range.start.row);
                    return Some((i, range));
                }
            }
        }
        self.find_place(sheet, text)
    }

    /// The source a cache's definition names.
    pub(super) fn pivot_source(&self, root: &Element) -> Source {
        let away = || Source::Away(name_of(root));
        let Some(source) = root.child(ns::X, "cacheSource") else { return away() };
        let place = |e: &Element| {
            if e.attr_ns(ns::R, "id").is_some() {
                return None;
            }
            let on = match e.attr("sheet") {
                Some(name) => Some(self.sheets().iter().position(|s| s.name.to_lowercase() == name.to_lowercase())?),
                None => None,
            };
            match e.attr("name") {
                Some(name) => self.pivot_place(on.unwrap_or(0), name),
                None => Some((on?, tables::range(e)?)),
            }
        };
        if let Some(cells) = source.child(ns::X, "worksheetSource") {
            return place(cells).map_or_else(away, |(sheet, range)| Source::Cells { sheet, range });
        }
        let Some(several) = source.child(ns::X, "consolidation") else { return away() };
        let pages: Vec<Vec<&str>> = several
            .child(ns::X, "pages")
            .into_iter()
            .flat_map(Element::elements)
            .map(|p| p.elements().map(|i| i.attr("name").unwrap_or_default()).collect())
            .collect();
        let sets = several.child(ns::X, "rangeSets").into_iter().flat_map(Element::elements).map(|r| {
            let (sheet, range) = place(r)?;
            let named = (0..4).filter_map(|i| {
                let page = pages.get(i)?;
                let at = r.attr(&format!("i{}", i + 1)).and_then(|v| v.parse::<usize>().ok());
                Some(at.and_then(|at| page.get(at)).map(|n| n.to_string()).unwrap_or_default())
            });
            Some((sheet, range, named.collect()))
        });
        match sets.collect::<Option<Vec<_>>>() {
            Some(sets) if !sets.is_empty() => Source::Several(sets),
            _ => away(),
        }
    }

    /// Reads a source's columns as they are now.
    pub(super) fn pivot_columns(&self, source: &Source) -> Result<Columns, String> {
        match source {
            Source::Away(name) => Err(format!(
                "Writan can’t read this PivotTable’s data again: {name} isn’t in this workbook. You can still change how it’s laid out."
            )),
            Source::Cells { sheet, range } => columns(&self.doc, *sheet, *range),
            Source::Several(sets) => several(&self.doc, sets),
        }
    }
}

fn item(v: &Value, code: &str) -> Item {
    match v {
        Value::Empty => Item::Blank,
        Value::Number(n) if numfmt::is_date_format(code) && *n >= 0.0 => Item::Date(*n),
        Value::Number(n) => Item::Number(*n),
        Value::Text(t) if t.is_empty() => Item::Blank,
        Value::Text(t) => Item::Text(t.clone()),
        Value::Rich(_) => Item::Text(v.display().into()),
        Value::Bool(b) => Item::Bool(*b),
        Value::Error(e) => Item::Error(e.clone()),
    }
}

fn columns(doc: &Document, sheet: usize, range: Range) -> Result<Columns, String> {
    let office_core::model::Body::Workbook { sheets } = &doc.body else { return Err("That sheet is gone".into()) };
    let s = sheets.get(sheet).ok_or("That sheet is gone")?;
    let styles = crate::excel(doc).map(|x| &x.styles);
    // A table without a header row has its columns' names only in its part.
    let names = doc.package.as_ref().and_then(|pkg| {
        tables::parts(pkg, s).into_iter().find_map(|(_, part)| {
            let table = pkg.xml_shared(&part).ok()?;
            let totals = table.root.attr("totalsRowCount").and_then(|n| n.parse::<u32>().ok()).unwrap_or(0);
            let there = tables::range(&table.root)
                .is_some_and(|r| r.start == range.start && r.end.col == range.end.col && r.end.row.saturating_sub(totals) == range.end.row);
            let columns = table.root.child(ns::X, "tableColumns").filter(|_| there && table.root.attr("headerRowCount") == Some("0"))?;
            Some(
                columns
                    .children_named(ns::X, "tableColumn")
                    .map(|c| office_core::formats::xlsx::unescape(c.attr("name").unwrap_or("")))
                    .collect::<Vec<_>>(),
            )
        })
    });
    let first_row = range.start.row + u32::from(names.is_none());
    // A range can go on past the cells in use, such as whole columns.
    let used = s.rows.iter().rfind(|r| r.cells.iter().any(|c| !c.value.is_empty() && (range.start.col..=range.end.col).contains(&c.col)));
    let last = used.map_or(range.start.row, |r| r.index).min(range.end.row);
    // Of a list someone picked exactly, its empty rows count.
    let last = if range.end.row - last < 1000 { range.end.row } else { last };
    if last < first_row {
        return Err("A PivotTable needs a row of headers and at least one row of data under it".into());
    }
    let count = (last + 1 - first_row) as usize;
    let width = range.cols() as usize;
    let mut out: Columns = Vec::with_capacity(width);
    for col in range.start.col..=range.end.col {
        let own = names.as_ref().and_then(|n| n.get((col - range.start.col) as usize));
        let header = own.map_or_else(|| crate::display(doc, sheet, CellRef::new(range.start.row, col)).trim().to_string(), String::clone);
        if header.is_empty() {
            return Err(format!("Every column needs a header in the first row. {} has none.", CellRef::new(range.start.row, col)));
        }
        let mut name = header.clone();
        let mut n = 2;
        while out.iter().any(|(o, ..)| o.to_lowercase() == name.to_lowercase()) {
            name = format!("{header}{n}");
            n += 1;
        }
        out.push((name, 0, vec![Item::Blank; count]));
    }
    // The format of the first cell with something in it is the column's.
    let mut known = vec![false; width];
    let mut codes: std::collections::HashMap<u32, (u32, String)> = Default::default();
    let from = s.rows.partition_point(|r| r.index < first_row);
    for row in s.rows[from..].iter().take_while(|r| r.index <= last) {
        let first = row.cells.partition_point(|c| c.col < range.start.col);
        for c in row.cells[first..].iter().take_while(|c| c.col <= range.end.col).filter(|c| !c.value.is_empty()) {
            let at = (c.col - range.start.col) as usize;
            let (id, code) = codes.entry(c.style.unwrap_or(0)).or_insert_with(|| {
                let id = styles.map_or(0, |s| s.format_id(c.style.unwrap_or(0)));
                (id, styles.map_or_else(String::new, |s| s.number_format(id).to_string()))
            });
            out[at].2[(row.index - first_row) as usize] = item(&c.value, code);
            if !std::mem::replace(&mut known[at], true) {
                out[at].1 = *id;
            }
        }
    }
    // One with an empty cell has none, as in Excel.
    for c in out.iter_mut().filter(|c| c.2.contains(&Item::Blank)) {
        c.1 = 0;
    }
    Ok(out)
}

/// Several ranges as one list: each cell with its row's and its column's name, and those of its range.
fn several(doc: &Document, sets: &[(usize, Range, Vec<String>)]) -> Result<Columns, String> {
    let office_core::model::Body::Workbook { sheets } = &doc.body else { return Err("That sheet is gone".into()) };
    let pages = sets.iter().map(|s| s.2.len()).max().unwrap_or(0);
    let mut out: Columns = ["Row", "Column", "Value"].iter().map(|n| (n.to_string(), 0, Vec::new())).collect();
    out.extend((1..=pages).map(|i| (format!("Page{i}"), 0, Vec::new())));
    for (sheet, range, names) in sets {
        let s = sheets.get(*sheet).ok_or("That sheet is gone")?;
        let value = |row, col| item(s.value(CellRef::new(row, col)), "General");
        for row in range.start.row + 1..=range.end.row {
            for col in range.start.col + 1..=range.end.col {
                out[0].2.push(value(row, range.start.col));
                out[1].2.push(value(range.start.row, col));
                out[2].2.push(value(row, col));
                for i in 0..pages {
                    out[3 + i].2.push(names.get(i).filter(|n| !n.is_empty()).map_or(Item::Blank, |n| Item::Text(n.as_str().into())));
                }
            }
        }
    }
    Ok(out)
}
