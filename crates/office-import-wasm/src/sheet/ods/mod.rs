//! OpenDocument spreadsheets (`.ods`).
//!
//! - [`formula`] and [`style`] turn formulas, styles and number formats into Excel's.
//! - [`rules`] has what may be typed in cells, conditional formats and filters, and [`page`] how sheets
//!   are printed and shown.
//! - [`drawing`] reads pictures, shapes and charts.

mod chart;
mod drawing;
mod formula;
mod page;
mod rules;
mod style;

use super::book::*;
use super::formula::{new_name, prefix};
use super::write::address;
use crate::odf::{points, Element, File, Node, Styles};
use formula::{Names, Translator};
use style::Looks;

/// The most cells to write, once repeated ones are written out.
const MOST_CELLS: usize = 3_000_000;
/// Cells with only a look, which can go on to the sheet's end.
const MOST_BLANKS: u32 = 1_000;
const MOST_SHEETS: usize = 4096;

pub fn convert(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    // An encrypted Office file, or one with the wrong name.
    if bytes.starts_with(&office_oxide::cfb::CFB_SIGNATURE) {
        return super::convert_xls(bytes);
    }
    let mut file = File::open(bytes)?;
    let mut book = Book { title: file.title(), author: file.author(), ..Book::new() };
    let mut parts = Parts::default();
    // The drawings need other parts of the file, so what's read from it first is kept apart.
    let content = std::mem::take(&mut file.content);
    let holder = File::of(content, std::mem::take(&mut file.styles), std::mem::take(&mut file.settings));
    let sheet = holder.body("office:spreadsheet").ok_or("this isn't an OpenDocument spreadsheet")?;
    let styles = Styles::of_content(&holder);
    let mut looks = Looks::new(&styles, &[&holder.content, &holder.styles]);
    looks.named(holder.styles.child("office:styles"), &mut book);

    let settings = sheet.child("table:calculation-settings");
    let date = settings.and_then(|s| s.child("table:null-date")).and_then(|d| d.attr("table:date-value")).unwrap_or("1899-12-30");
    book.from_1904 = date.starts_with("1904");
    // Dates count from another day than Excel's in some old files.
    let start = if book.from_1904 { days("1904-01-01") } else { days("1899-12-30") }.unwrap_or(0.0);
    if let Some(s) = settings {
        book.as_shown = s.attr("table:precision-as-shown") == Some("true");
        if let Some(i) = s.child("table:iteration").filter(|i| i.attr("table:status") == Some("enable")) {
            let steps = i.attr("table:steps").and_then(|v| v.parse().ok()).unwrap_or(100);
            let change = i.attr("table:maximum-difference").and_then(|v| v.parse().ok()).unwrap_or(0.001);
            book.iterate = Some((steps, change));
        }
    }
    book.locked = sheet.attr("table:structure-protected") == Some("true");

    // The tables that are sheets, not another file's cells.
    let mut names = Names::default();
    let mut used = SheetNames::default();
    let outside = |t: &Element| {
        t.child("table:table-source").is_some() || t.attr("table:name").is_some_and(|n| n.starts_with('\'') && n.contains("'#"))
    };
    let tables: Vec<&Element> = sheet.all("table:table").filter(|t| !outside(t)).take(MOST_SHEETS).collect();
    let mut titles = Vec::new();
    for t in &tables {
        let old = t.attr("table:name").unwrap_or("");
        let new = used.add(old);
        names.sheets.entry(old.to_string()).or_insert_with(|| new.clone());
        titles.push(new);
    }
    let digit = super::place::digit(&book);
    let expressions = expressions(sheet, &tables, &mut names);
    named(expressions, &names, &mut book);

    let mut reader = Reader {
        looks,
        names: &names,
        book: &mut book,
        start,
        room: MOST_CELLS,
        checks: rules::Checks::new(sheet),
        formulas: super::formula::ALL,
        digit,
    };
    let mut sheets = Vec::new();
    for (n, (table, title)) in tables.iter().zip(&titles).enumerate() {
        let mut s = reader.sheet(table, n)?;
        s.name = title.clone();
        sheets.push(s);
    }
    let Reader { mut looks, .. } = reader;
    let mut filters = rules::filters(sheet, &names);
    for (n, (s, table)) in sheets.iter_mut().zip(&tables).enumerate() {
        page::read(s, table, &holder, &styles, n, &names, &mut book);
        s.filter = filters.iter().position(|f| f.0 == s.name).map(|at| filters.swap_remove(at).1);
        rules::formats(s, table, &names, &mut looks, &mut book);
    }
    page::view(&holder.settings, &mut sheets, &tables, &mut book);
    for (s, table) in sheets.iter_mut().zip(&tables) {
        drawing::read(s, table, &styles, &names, &mut file, digit, &mut parts);
    }
    book.sheets = sheets;
    others(sheet, &names, &mut book);
    super::write::write(book, parts)
}

/// The days from the year 0 to a date and time, `2024-02-29T13:30:00`.
fn days(text: &str) -> Option<f64> {
    let (date, time) = text.split_once(['T', ' ']).map_or((text, None), |(d, t)| (d, Some(t)));
    let (sign, date) = date.strip_prefix('-').map_or((1, date), |d| (-1, d));
    let mut numbers = date.split('-').map(|n| n.parse::<i64>().ok());
    let (year, month, day) = (numbers.next()?? * sign, numbers.next()??, numbers.next()??);
    if !(-9999..=99_999).contains(&year) || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    // March starts the year, so a leap day is its last.
    let (y, m) = if month > 2 { (year, month - 3) } else { (year - 1, month + 9) };
    let whole = 365 * y + y.div_euclid(4) - y.div_euclid(100) + y.div_euclid(400) + (153 * m + 2) / 5 + day;
    let mut part = 0.0;
    if let Some(time) = time {
        for (n, size) in time.trim_end_matches('Z').split(':').zip([3600.0, 60.0, 1.0]) {
            part += n.replace(',', ".").parse::<f64>().ok()? * size;
        }
    }
    Some(whole as f64 + part / 86_400.0)
}

/// A length of time, `PT13H30M05.5S`, in days.
fn time(text: &str) -> Option<f64> {
    let (sign, rest) = text.strip_prefix('-').map_or((1.0, text), |r| (-1.0, r));
    let mut rest = rest.strip_prefix('P')?;
    let (mut total, mut clock) = (0.0, false);
    while !rest.is_empty() {
        if let Some(after) = rest.strip_prefix('T') {
            clock = true;
            rest = after;
            continue;
        }
        let end = rest.find(|c: char| c.is_ascii_alphabetic())?;
        let n: f64 = rest[..end].replace(',', ".").parse().ok()?;
        total += n * match (rest.as_bytes()[end], clock) {
            (b'D', false) => 86_400.0,
            (b'H', true) => 3_600.0,
            (b'M', true) => 60.0,
            (b'S', true) => 1.0,
            _ => return None,
        };
        rest = &rest[end + 1..];
    }
    Some(sign * total / 86_400.0).filter(|v| v.is_finite())
}

/// A sheet and an area of it, by its name in the new file: `$Sheet1.$A$1:.$B$2`.
fn area_of(text: &str, names: &Names) -> Option<(String, Area)> {
    let translator = Translator { names, shift: (0, 0) };
    let formula = translator.reference(text.trim())?;
    super::formula::place_of(&formula)
}

/// The places in a list, which are apart by spaces that aren't in names.
fn split_list(text: &str) -> Vec<&str> {
    let (mut out, mut from, mut inside) = (Vec::new(), 0, false);
    for (at, c) in text.char_indices() {
        match c {
            '\'' => inside = !inside,
            ' ' if !inside => {
                out.push(&text[from..at]);
                from = at + 1;
            }
            _ => {}
        }
    }
    out.push(&text[from..]);
    out.retain(|p| !p.is_empty());
    out
}

struct Expression<'a> {
    name: String,
    sheet: Option<usize>,
    text: &'a str,
    base: &'a str,
    is_range: bool,
}

/// The names of the workbook and of each sheet. Those whose names Excel can't have get others.
fn expressions<'a>(sheet: &'a Element, tables: &[&'a Element], names: &mut Names) -> Vec<Expression<'a>> {
    let mut out = Vec::new();
    let lists = std::iter::once((None, sheet)).chain(tables.iter().enumerate().map(|(n, t)| (Some(n), *t)));
    for (at, holder) in lists {
        for e in holder.child("table:named-expressions").into_iter().flat_map(|l| l.elements()) {
            let is_range = e.name == "table:named-range";
            let text = e.attr(if is_range { "table:cell-range-address" } else { "table:expression" });
            let (Some(old), Some(text)) = (e.attr("table:name"), text) else { continue };
            let Some(name) = new_name(old) else { continue };
            names.defined.insert(old.to_lowercase(), name.clone());
            out.push(Expression { name, sheet: at, text, base: e.attr("table:base-cell-address").unwrap_or(""), is_range });
        }
    }
    for range in sheet.child("table:database-ranges").into_iter().flat_map(|l| l.all("table:database-range")) {
        let (Some(old), Some(text)) = (range.attr("table:name"), range.attr("table:target-range-address")) else { continue };
        let taken = names.defined.contains_key(&old.to_lowercase()) || old.starts_with("__Anonymous");
        if let Some(name) = new_name(old).filter(|_| !taken) {
            names.defined.insert(old.to_lowercase(), name.clone());
            out.push(Expression { name, sheet: None, text, base: "", is_range: true });
        }
    }
    out
}

fn named(list: Vec<Expression>, names: &Names, book: &mut Book) {
    for e in list {
        // Excel counts what's relative from the first cell.
        let base = area_of(e.base, names).map_or((0, 0), |(_, a)| (-(a.top as i64), -(a.left as i64)));
        let translator = Translator { names, shift: base };
        let formula = if e.is_range {
            let list: Option<Vec<String>> = split_list(e.text).into_iter().map(|p| translator.reference(p)).collect();
            list.map(|l| l.join(","))
        } else {
            translator.formula(e.text)
        };
        if let Some(formula) = formula.filter(|f| !f.is_empty() && super::write::fits(f, LONGEST_FORMULA)) {
            book.names.push(Name { name: e.name, sheet: e.sheet, formula, hidden: false, note: String::new() });
        }
    }
}

/// Other workbooks that formulas name, and what their cells were.
fn others(sheet: &Element, names: &Names, book: &mut Book) {
    for (file, sheets) in names.others.borrow().iter() {
        let mut out = External { target: address(file), sheets: sheets.clone(), ..External::default() };
        for (n, name) in sheets.iter().enumerate() {
            let is_it = |t: &&Element| {
                t.attr("table:name")
                    .is_some_and(|t| t.starts_with(&format!("'{file}'#")) && t.trim_end_matches('\'').ends_with(name.as_str()))
            };
            let Some(table) = sheet.all("table:table").find(is_it) else { continue };
            let mut row = 0u32;
            for r in table.all("table:table-row") {
                let mut col = 0u32;
                for c in r.all("table:table-cell") {
                    let value = match c.attr("office:value-type") {
                        Some("string") => {
                            Some(Value::Text(c.attr("office:string-value").map_or_else(|| plain_text(c), str::to_string).into()))
                        }
                        Some(_) => c.attr("office:value").and_then(|v| v.parse().ok()).map(Value::Number),
                        None => None,
                    };
                    if let Some(value) = value {
                        out.cells.entry((n, row)).or_default().push((col, value));
                    }
                    col = col.saturating_add(repeat(c, "table:number-columns-repeated"));
                }
                row = row.saturating_add(repeat(r, "table:number-rows-repeated"));
            }
        }
        book.externals.push(out);
    }
}

fn repeat(e: &Element, name: &str) -> u32 {
    e.attr(name).and_then(|n| n.parse::<u32>().ok()).unwrap_or(1).max(1)
}

fn plain_text(cell: &Element) -> String {
    let mut words = Words::default();
    for (n, p) in cell.all("text:p").enumerate() {
        if n > 0 {
            words.push("\n", None);
        }
        words.paragraph(p, None);
    }
    words.pieces.into_iter().map(|p| p.0).collect()
}

/// A cell's text as it's put together: spaces in a row are one, unless they say how many.
#[derive(Default)]
struct Words<'a> {
    pieces: Vec<(String, Option<&'a str>)>,
    link: Option<&'a str>,
}

impl<'a> Words<'a> {
    fn push(&mut self, text: &str, style: Option<&'a str>) {
        match self.pieces.last_mut() {
            Some((last, s)) if *s == style => last.push_str(text),
            _ => self.pieces.push((text.to_string(), style)),
        }
    }

    fn paragraph(&mut self, p: &'a Element, style: Option<&'a str>) {
        let mut spaced = true;
        self.inside(p, style, &mut spaced, 0);
    }

    /// `spaced` when what's before ends with a space already, or it's a line's start.
    fn inside(&mut self, e: &'a Element, style: Option<&'a str>, spaced: &mut bool, depth: usize) {
        if depth > 32 {
            return;
        }
        for n in &e.children {
            match n {
                Node::Text(t) => {
                    let mut out = String::with_capacity(t.len());
                    for c in t.chars() {
                        let space = matches!(c, ' ' | '\t' | '\n' | '\r');
                        if !space {
                            out.push(c);
                        } else if !*spaced {
                            out.push(' ');
                        }
                        *spaced = space;
                    }
                    if !out.is_empty() {
                        self.push(&out, style);
                    }
                }
                Node::Element(c) => match c.name.as_str() {
                    "text:s" => {
                        self.push(&" ".repeat(c.attr("text:c").and_then(|n| n.parse().ok()).unwrap_or(1).min(32_767)), style);
                        *spaced = false;
                    }
                    "text:tab" => self.push("\t", style),
                    "text:line-break" => {
                        self.push("\n", style);
                        *spaced = true;
                    }
                    "text:span" => self.inside(c, c.attr("text:style-name").or(style), spaced, depth + 1),
                    "text:a" => {
                        self.link = self.link.or(c.attr("xlink:href"));
                        self.inside(c, style, spaced, depth + 1);
                    }
                    "office:annotation" | "text:note" | "text:ruby-text" | "office:annotation-end" => {}
                    _ => self.inside(c, style, spaced, depth + 1),
                },
            }
        }
    }
}

struct Reader<'a, 'b> {
    looks: Looks<'a>,
    names: &'b Names,
    book: &'b mut Book,
    /// The day dates count from.
    start: f64,
    /// How many more cells may be written, and how much more formulas may come to.
    room: usize,
    checks: rules::Checks<'a>,
    formulas: usize,
    /// How wide a digit is, which Excel measures columns in.
    digit: f64,
}

/// A row's or column's place in the groups it's in.
#[derive(Clone, Copy, Default)]
struct Group {
    level: u8,
    hidden: bool,
    header: bool,
}

/// The rows or columns of a table, whatever they're grouped in.
fn lines(table: &Element, row: bool) -> Vec<(&Element, Group)> {
    fn visit<'a>(e: &'a Element, own: &str, kinds: &[&str; 4], group: Group, depth: usize, out: &mut Vec<(&'a Element, Group)>) {
        for c in e.elements() {
            if c.name == own {
                out.push((c, group));
            } else if depth < 40 && c.name == kinds[0] {
                let hidden = group.hidden || c.attr("table:display") == Some("false");
                visit(c, own, kinds, Group { level: (group.level + 1).min(7), hidden, ..group }, depth + 1, out);
            } else if depth < 40 && c.name == kinds[1] {
                visit(c, own, kinds, Group { header: true, ..group }, depth + 1, out);
            } else if depth < 40 && kinds[2..].contains(&c.name.as_str()) {
                visit(c, own, kinds, group, depth + 1, out);
            }
        }
    }
    let mut out = Vec::new();
    let (own, kinds) = if row {
        ("table:table-row", ["table:table-row-group", "table:table-header-rows", "table:table-rows", "text:soft-page-break"])
    } else {
        ("table:table-column", ["table:table-column-group", "table:table-header-columns", "table:table-columns", ""])
    };
    visit(table, own, &kinds, Group::default(), 0, &mut out);
    out
}

/// Whether a row or column isn't shown.
fn is_hidden(e: &Element, group: Group) -> bool {
    group.hidden || matches!(e.attr("table:visibility"), Some("collapse" | "filter"))
}

/// Errors as programs show them.
fn error_named(text: &str) -> Option<&'static str> {
    Some(match text.trim() {
        "#N/A" | "#NV" => "#N/A",
        "#DIV/0!" | "Err:532" => "#DIV/0!",
        "#VALUE!" | "#WERT!" | "Err:502" | "Err:504" | "Err:519" => "#VALUE!",
        "#REF!" | "#BEZUG!" | "Err:524" => "#REF!",
        "#NAME?" | "Err:508" | "Err:509" | "Err:510" | "Err:525" => "#NAME?",
        "#NUM!" | "#ZAHL!" | "Err:503" | "Err:523" => "#NUM!",
        "#NULL!" => "#NULL!",
        t if t.starts_with("Err:") && t.len() == 7 => "#VALUE!",
        // In a language that isn't here.
        t if t.starts_with('#') && t.ends_with(['!', '?']) && t.len() < 16 && !t.contains(' ') => "#VALUE!",
        _ => return None,
    })
}

impl<'a> Reader<'a, '_> {
    fn sheet(&mut self, table: &'a Element, n: usize) -> Result<Sheet, String> {
        let mut s = Sheet::default();
        let style = |family: &str, e: &'a Element, group: &str, p: &str| {
            e.attr("table:style-name").and_then(|n| self.looks.styles.property(family, n, group, p))
        };
        // The usual row is as tall as the most common style says.
        s.default_height = Some(256);
        let mut at = 0u32;
        // Each run of columns: its last, and the look of its cells that say nothing.
        let mut columns: Vec<(u32, &'a str)> = Vec::new();
        let mut header: Option<(u32, u32)> = None;
        let mut list = Vec::new();
        for (c, group) in lines(table, false) {
            if at >= COLS {
                break;
            }
            let last = at.saturating_add(repeat(c, "table:number-columns-repeated") - 1).min(COLS - 1);
            let width = style("table-column", c, "style:table-column-properties", "style:column-width").and_then(points);
            let look = c.attr("table:default-cell-style-name").unwrap_or("Default");
            if group.header {
                header = Some((header.map_or(at, |h| h.0), last));
            }
            if style("table-column", c, "style:table-column-properties", "fo:break-before") == Some("page") && at > 0 {
                s.col_breaks.push((at, 0, ROWS - 1));
            }
            columns.push((last, look));
            list.push((at, last, width, look, is_hidden(c, group), group.level));
            at = last + 1;
        }
        for (first, last, width, look, hidden, level) in list {
            let style = self.looks.cell(look, self.book);
            let width = width.map(|w| ((w / 0.75).round() / self.digit * 256.0).round() / 256.0).map(|w| w.min(255.0));
            s.cols.push(Col { first, last, width, style, hidden, level, collapsed: false });
        }
        let mut rows_header: Option<(u32, u32)> = None;
        let mut merged = Vec::new();
        let mut row = 0u32;
        let rows = lines(table, true);
        // Rows after the last with anything in them only say how tall and what color nothing is.
        let filled = |r: &Element| r.elements().any(|c| !is_blank(c));
        let end = rows.iter().rposition(|(r, _)| filled(r)).map_or(0, |n| n + 1);
        for (i, (r, group)) in rows.iter().enumerate() {
            if row >= ROWS {
                break;
            }
            let count = repeat(r, "table:number-rows-repeated").min(ROWS - row);
            let property = |p: &str| {
                r.attr("table:style-name").and_then(|n| self.looks.styles.property("table-row", n, "style:table-row-properties", p))
            };
            let height = property("style:row-height").and_then(points).map(|h| (h * 20.0).round().clamp(0.0, 8191.0) as u32);
            let set = property("style:use-optimal-row-height") != Some("true");
            let hidden = is_hidden(r, *group);
            if property("fo:break-before") == Some("page") && row > 0 {
                s.row_breaks.push((row, 0, COLS - 1));
            }
            if group.header {
                rows_header = Some((rows_header.map_or(row, |h| h.0), row + count - 1));
            }
            let look = Row { height, set: set && height.is_some(), hidden, level: group.level, ..Row::default() };
            // To the sheet's end: it's how all the rest are.
            let rest = i >= end && row + count >= ROWS - 1;
            if rest && hidden && row <= 100_000 {
                (0..row).for_each(|n| _ = s.row(n));
                s.default_hidden = true;
            }
            let plain = !hidden && group.level == 0 && height.is_none();
            let written = if rest || (i >= end && count > 10_000) { 0 } else { count };
            if !plain {
                self.spend(if i >= end { 0 } else { written as usize / 16 })?;
                for at in row..row + written {
                    s.rows.insert(at, look.clone());
                }
            }
            self.row(r, row, if i < end { count } else { written.min(1000) }, &columns, &mut s, &mut merged)?;
            row += count;
        }
        for m in merged {
            s.merge(m);
        }
        let titles =
            [header.map(|(a, b)| format!("${}:${}", Column(a), Column(b))), rows_header.map(|(a, b)| format!("${}:${}", a + 1, b + 1))];
        let name = self.names.sheets.get(table.attr("table:name").unwrap_or("")).cloned().unwrap_or_default();
        let titles: Vec<String> = titles.into_iter().flatten().map(|t| prefix(None, &name, None) + &t).collect();
        if !titles.is_empty() {
            let formula = titles.join(",");
            self.book.names.push(Name { name: "_xlnm.Print_Titles".into(), sheet: Some(n), formula, hidden: false, note: String::new() });
        }
        s.validations = self.checks.take(self.names);
        Ok(s)
    }

    fn spend(&mut self, cells: usize) -> Result<(), String> {
        self.room = self.room.checked_sub(cells).ok_or("this spreadsheet has too many cells to open")?;
        Ok(())
    }

    /// A row's cells, in each of the `count` rows it stands for.
    fn row(
        &mut self,
        r: &'a Element,
        row: u32,
        count: u32,
        columns: &[(u32, &'a str)],
        s: &mut Sheet,
        merged: &mut Vec<Area>,
    ) -> Result<(), String> {
        let own = r.attr("table:default-cell-style-name");
        let mut col = 0u32;
        let mut run = 0;
        for c in r.elements().filter(|c| matches!(c.name.as_str(), "table:table-cell" | "table:covered-table-cell")) {
            if col >= COLS {
                break;
            }
            let across = repeat(c, "table:number-columns-repeated").min(COLS - col);
            if let Some(check) = c.attr("table:content-validation-name") {
                self.checks.add(check, Area { top: row, left: col, bottom: row + count.max(1) - 1, right: col + across - 1 });
            }
            let (wide, tall) = (repeat(c, "table:number-columns-spanned"), repeat(c, "table:number-rows-spanned"));
            if (wide > 1 || tall > 1) && count > 0 {
                merged.extend(Area::new(row, col, row.saturating_add(tall - 1), col.saturating_add(wide - 1)));
            }
            let blank = is_blank(c);
            let style = c.attr("table:style-name").or(own);
            if blank && style.is_none() {
                col += across;
                continue;
            }
            // Columns' own looks, where the cell has none.
            while columns.get(run).is_some_and(|(last, _)| *last < col) {
                run += 1;
            }
            let of_column = columns.get(run).map_or("Default", |c| c.1);
            let look = self.looks.cell(style.unwrap_or(of_column), self.book);
            if blank {
                let same =
                    columns.get(run).is_some_and(|(last, name)| *last >= col + across - 1 && self.looks.cell(name, self.book) == look);
                let most = if col + across >= COLS { 0 } else { across.min(MOST_BLANKS) };
                if !same {
                    if most == 0 && count < 1000 {
                        // The rest of the row.
                        (row..row + count).for_each(|n| s.row(n).style = Some(look));
                        self.fill(row, count, col, columns, s);
                    }
                    self.spend(most as usize * count as usize)?;
                    for at in row..row + count {
                        (col..col + most).for_each(|col| s.put(at, Cell { col, style: look, ..Cell::default() }));
                    }
                }
                col += across;
                continue;
            }
            let (value, words, link) = self.value(c, style.unwrap_or(of_column));
            self.spend(across as usize * count as usize)?;
            let matrix = c
                .attr("table:number-matrix-columns-spanned")
                .or(c.attr("table:number-matrix-rows-spanned"))
                .map(|_| (repeat(c, "table:number-matrix-rows-spanned"), repeat(c, "table:number-matrix-columns-spanned")));
            for at in row..row + count {
                for col in col..col + across {
                    let formula = c.attr("table:formula").and_then(|f| self.formula(f, matrix, at, col));
                    let value = match (&value, &words) {
                        // A formula's text is kept with it.
                        (Value::Shared(_), Some(text)) if formula.is_some() => Value::Text(text.string().into()),
                        _ => value.clone(),
                    };
                    s.put(at, Cell { col, style: look, value, formula: formula.map(Box::new) });
                }
            }
            if let Some(link) = link.filter(|l| !l.is_empty()) {
                let (address, place) = self.link(link);
                s.links.push(Link {
                    area: Area { top: row, left: col, bottom: row + count - 1, right: col + across - 1 },
                    address,
                    place,
                    tip: None,
                });
            }
            for note in c.all("office:annotation").take(1) {
                self.note(note, row, col, s);
            }
            col += across;
        }
        Ok(())
    }

    /// Cells before `col` in a row that has a look of its own keep theirs.
    fn fill(&mut self, row: u32, count: u32, col: u32, columns: &[(u32, &'a str)], s: &mut Sheet) {
        let mut first = 0;
        let mut looks = Vec::new();
        for (last, name) in columns {
            if first >= col || first > 256 {
                break;
            }
            let look = self.looks.cell(name, self.book);
            looks.extend((first..=(*last).min(col - 1).min(256)).map(|c| (c, look)));
            first = last + 1;
        }
        for at in row..row + count {
            let cells = &mut s.row(at).cells;
            let have: Vec<u32> = cells.iter().map(|c| c.col).collect();
            cells.extend(looks.iter().filter(|(c, _)| have.binary_search(c).is_err()).map(|(c, look)| Cell {
                col: *c,
                style: *look,
                ..Cell::default()
            }));
            cells.sort_by_key(|c| c.col);
        }
    }

    fn formula(&mut self, text: &str, matrix: Option<(u32, u32)>, row: u32, col: u32) -> Option<Formula> {
        // One text for a million cells is a million texts.
        self.formulas = self.formulas.checked_sub(text.len() + 16)?;
        let formula = Translator { names: self.names, shift: (0, 0) }.formula(text)?;
        self.formulas = self.formulas.saturating_sub(formula.len());
        Some(match matrix {
            Some((down, across)) => {
                Formula::Array(formula, Area::new(row, col, row.saturating_add(down - 1), col.saturating_add(across - 1))?)
            }
            None => Formula::Cell(formula),
        })
    }

    /// An address on the web, or a place in this workbook: `#Sheet1.A1`.
    fn link(&self, link: &str) -> (Option<String>, Option<String>) {
        let Some(place) = link.strip_prefix('#') else {
            return (Some(link.to_string()), None);
        };
        let place = place.strip_suffix(".table").unwrap_or(place);
        if let Some(sheet) = self.names.sheets.get(place.trim_matches('\'')) {
            return (None, Some(prefix(None, sheet, None) + "A1"));
        }
        let found = Translator { names: self.names, shift: (0, 0) }.reference(place);
        (None, Some(found.unwrap_or_else(|| place.to_string())))
    }

    /// A cell's value, its text if that's what it is, and where it leads.
    fn value(&mut self, c: &'a Element, look: &'a str) -> (Value, Option<Text>, Option<&'a str>) {
        let mut words = Words::default();
        let number = |name: &str| c.attr(name).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite());
        let shown = || error_named(&plain_text(c));
        let kind = c.attr("office:value-type").unwrap_or("");
        if c.attr("calcext:value-type") == Some("error") || (c.attr("table:formula").is_some() && matches!(kind, "" | "string" | "float")) {
            if let Some(error) = shown() {
                return (Value::Error(error), None, None);
            }
        }
        let value = match kind {
            "float" | "percentage" | "currency" => number("office:value").map(Value::Number),
            "date" => c.attr("office:date-value").and_then(days).map(|d| Value::Number(fine(d - self.start))),
            "time" => c.attr("office:time-value").and_then(time).map(|t| Value::Number(fine(t))),
            "boolean" => c.attr("office:boolean-value").map(|b| Value::Bool(b == "true")),
            _ => None,
        };
        for (n, p) in c.all("text:p").enumerate() {
            if n > 0 {
                words.push("\n", None);
            }
            words.paragraph(p, None);
        }
        if let Some(value) = value {
            return (value, None, words.link);
        }
        // What's shown can be less than what there is.
        let text = match c.attr("office:string-value") {
            Some(own) if words.pieces.iter().all(|p| p.1.is_none()) => Text::plain(own),
            _ if words.pieces.iter().all(|p| p.1.is_none()) => Text::plain(words.pieces.iter().map(|p| p.0.as_str()).collect::<String>()),
            _ => {
                let pieces = std::mem::take(&mut words.pieces);
                Text(pieces.into_iter().map(|(text, style)| (text, style.map(|s| self.looks.piece(s, look, self.book)))).collect())
            }
        };
        if text.is_empty() && c.attr("table:formula").is_none() {
            return (Value::Empty, None, words.link);
        }
        let at = self.book.texts.add(text.clone());
        (Value::Shared(at), Some(text), words.link)
    }

    fn note(&mut self, note: &'a Element, row: u32, col: u32, s: &mut Sheet) {
        let mut words = Words::default();
        for (n, p) in note.all("text:p").enumerate() {
            if n > 0 {
                words.push("\n", None);
            }
            words.paragraph(p, None);
        }
        let author = note.child("dc:creator").map(|c| c.text()).unwrap_or_default();
        let text = words.pieces.iter().map(|p| p.0.as_str()).collect::<String>();
        let visible = note.attr("office:display") == Some("true");
        s.notes.push(Note { row, col, author, text: Text::plain(text), visible, anchor: None, color: None });
    }
}

/// Dates and times are written to the second, which isn't a whole share of a day.
fn fine(v: f64) -> f64 {
    let rounded = (v * 1e10).round() / 1e10;
    if (rounded - v).abs() < 1e-11 {
        rounded
    } else {
        v
    }
}

/// Whether a cell has nothing but a look.
fn is_blank(c: &Element) -> bool {
    c.attr("office:value-type").is_none()
        && c.attr("table:formula").is_none()
        && c.attr("table:number-columns-spanned").is_none()
        && c.elements().next().is_none()
}
