//! The words in a pivot table that come from Excel's language: found in the table as it is, so that
//! changing one made in another language doesn't put English in it.

use office_core::model::{CellRef, Sheet, Value};
use office_core::xml::{ns, Element};

use super::arrange::{label_text, Words};
use super::cache::{Cache, Item};
use super::def::{Def, Fun, DATA};

impl Words {
    /// The words of the table `def` on `s`, or English ones where it has none.
    pub fn found(cache: &Cache, def: &Def, s: &Sheet) -> Words {
        let mut words = Words::default();
        let Some(location) = def.root.child(ns::X, "location") else { return words };
        let number = |k: &str| location.attr(k).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
        let start = def.range.start;
        let at = |row: u32, col: u32| match s.value(CellRef::new(start.row + row, start.col + col)) {
            Value::Text(t) if !t.trim().is_empty() => Some(t.to_string()),
            _ => None,
        };
        let (data_row, data_col) = (number("firstDataRow"), number("firstDataCol"));
        let compact = |fields: &[i64]| def.on("compact", true) && fields.iter().any(|f| *f != DATA);
        let headers = def.on("showHeaders", true) && data_row > 0;
        if headers && compact(&def.rows) && data_col > 0 && def.root.attr("rowHeaderCaption").is_none() {
            words.rows = at(data_row - 1, 0).unwrap_or(words.rows);
        }
        if headers && compact(&def.cols) && data_row > 1 && def.root.attr("colHeaderCaption").is_none() {
            words.cols = at(0, data_col).unwrap_or(words.cols);
        }
        let items = |name: &str| -> Vec<&Element> { def.root.child(ns::X, name).into_iter().flat_map(Element::elements).collect() };
        let (rows, cols) = (items("rowItems"), items("colItems"));
        let is = |e: &&Element, t: &str| e.attr("t") == Some(t);
        let several = |fields: &[i64]| def.values.len() > 1 && fields.contains(&DATA);
        let grand_row = rows.iter().position(|i| is(i, "grand")).and_then(|i| at(data_row + i as u32, 0));
        let grand_col = cols.iter().position(|i| is(i, "grand")).and_then(|i| at(u32::from(data_row > 1), data_col + i as u32));
        if def.root.attr("grandTotalCaption").is_none() {
            let plain = grand_row.clone().filter(|_| !several(&def.rows)).or(grand_col.clone().filter(|_| !several(&def.cols)));
            words.grand = plain.unwrap_or(words.grand);
        }
        // `Total Sum of Sales`, for the first value.
        let with_value = grand_col.filter(|_| several(&def.cols)).or(grand_row.filter(|_| several(&def.rows)));
        let first = def.values.first().map(|v| v.name.as_str()).unwrap_or_default();
        if let Some(total) = with_value.as_deref().and_then(|t| t.strip_suffix(first)) {
            words.total = total.trim().to_string();
        } else if def.is_classic() && def.cols.is_empty() && data_row > 0 {
            words.total = at(data_row - 1, data_col).unwrap_or(words.total);
        }
        // `Pens Total`, for one of the outermost items, `Pens Sum`, and `(blank)`.
        let real = |fields: &[i64]| fields.first().and_then(|f| usize::try_from(*f).ok());
        for (lines, fields, on_rows) in [(&rows, &def.rows, true), (&cols, &def.cols, false)] {
            let Some(field) = real(fields) else { continue };
            for (i, line) in lines.iter().enumerate().filter(|(_, e)| e.attr("r").is_none() && !is(e, "grand")) {
                let item = line.elements().next().and_then(|x| x.attr("v")).and_then(|v| v.parse().ok()).unwrap_or(0);
                let shown = if on_rows { at(data_row + i as u32, 0) } else { at(u32::from(data_row > 1), data_col + i as u32) };
                let Some(shown) = shown else { continue };
                let place = def.fields[field].value(item);
                let blank =
                    place.is_some_and(|(at, _, _, name)| name.is_none() && cache.listed(field).get(at as usize) == Some(&Item::Blank));
                if line.attr("t").is_none() && blank {
                    words.blank = shown;
                } else if let Some(kind) = line.attr("t").filter(|_| !several(fields) && def.fields[field].total_name.is_none()) {
                    let item = label_text(cache, def, field, item, &words.blank);
                    let Some(total) = shown.strip_prefix(&item).map(str::trim).filter(|t| !t.is_empty()) else { continue };
                    let fun = Fun::ALL.into_iter().find(|f| f.item() == kind);
                    match fun {
                        Some(f) if !words.functions.iter().any(|w| w.0 == f) => words.functions.push((f, total.to_string())),
                        None if kind == "default" => words.total = total.to_string(),
                        _ => {}
                    }
                }
            }
        }
        words.pages(def, s);
        words
    }

    /// What its page fields say when they show everything or several things.
    fn pages(&mut self, def: &Def, s: &Sheet) {
        let Some(location) = def.root.child(ns::X, "location") else { return };
        let count = |k: &str| location.attr(k).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
        let rows = count("rowPageCount");
        if rows == 0 || def.root.attr("pageWrap").is_some() || def.on("pageOverThenDown", false) {
            return;
        }
        let Some(top) = def.range.start.row.checked_sub(rows + 1) else { return };
        for (i, page) in def.pages.iter().enumerate() {
            if page.item.is_some() {
                continue;
            }
            let Value::Text(t) = s.value(CellRef::new(top + i as u32, def.range.start.col + 1)) else { continue };
            // Someone's own item isn't one of these.
            if !t.starts_with('(') {
                continue;
            }
            if def.fields[page.field].hides() {
                let left = def.fields[page.field].entries.len();
                if left > 0 {
                    self.several = t.to_string();
                }
            } else {
                self.all = t.to_string();
            }
        }
    }
}
