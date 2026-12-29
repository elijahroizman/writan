//! The office compiler's Excel layer: what only spreadsheets have, on top of `office-core`'s
//! sheets of values.
//!
//! - **Formats**: each cell's [`CellFormat`] (number format, font, fill, border, alignment),
//!   reading and adding them through the style sheet ([`styles`]), and showing a value the
//!   way Excel does ([`display`], [`numfmt`], [`dates`]).
//! - **Formulas**: parsing ([`formula`]), the formulas of cells that share one, and working
//!   them out again ([`recalculate`], [`eval`]).
//! - **The workbook**: defined names, the date system, column widths and row heights.
//!
//! Add [`Sheets`] to a compiler to have it read and write all this:
//!
//! ```
//! use office_core::model::{Body, CellRef, Value};
//! let compiler = office_core::Compiler::new().with_layer(office_sheets::Sheets);
//! let mut doc = office_core::Document::new(office_core::Kind::Sheets);
//! let Body::Workbook { sheets } = &mut doc.body else { unreachable!() };
//! sheets[0].set(CellRef::new(0, 0), Value::Number(0.256));
//! let mut format = office_sheets::format_of(&doc, 0, CellRef::new(0, 0));
//! format.number_format = "0.0%".into();
//! office_sheets::set_format(&mut doc, 0, CellRef::new(0, 0), &format);
//! assert_eq!(office_sheets::display(&doc, 0, CellRef::new(0, 0)), "25.6%");
//! let saved = compiler.write(&doc, office_core::Kind::Sheets).unwrap();
//! let back = compiler.read(&saved, Some("book.xlsx")).unwrap();
//! assert_eq!(office_sheets::display(&back, 0, CellRef::new(0, 0)), "25.6%");
//! ```

pub(crate) mod calc;
pub mod check;
pub mod conditional;
pub use office_core::formats::xlsx::{dates, numfmt};
pub mod eval;
mod finance;
pub mod formula;
mod functions;
mod pivots;
mod ranges;
pub mod rules;
mod spill;
mod stats;
pub mod styles;
mod tables;
pub mod validation;
pub mod view;
mod widths;

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use office_core::model::{Body, CellRef, Document, Kind, Origin, Sheet, SheetCell, Value};
use office_core::opc::Package;
use office_core::units::parse_bool;
use office_core::xml::{ns, Element, Node};
use office_core::{Layer, Result};
use office_engine::{FxBuildHasher, FxHashMap};

pub(crate) type FxHashSet<T> = HashSet<T, FxBuildHasher>;

pub use dates::{DateSystem, DateTime};
pub use styles::{Alignment, Border, BorderSide, CellFormat, Fill, Font, StyleSheet};

use eval::{Book, V};
use formula::{Expr, Reference, TableReference};
use tables::Table;

/// The layer: add it to a [`office_core::Compiler`].
pub struct Sheets;

/// What the layer keeps on a workbook (in its extensions).
#[derive(Clone, Debug)]
pub struct Excel {
    pub styles: StyleSheet,
    pub date_system: DateSystem,
    /// The workbook has Excel work formulas that refer to themselves out by repetition
    /// (`<calcPr iterate="1"/>`), so their stored results mean something. Writan keeps them.
    pub iterate: bool,
    pub names: Vec<DefinedName>,
    /// Some formulas keep the result the file had because Writan can't work them out: saving
    /// tells Excel to work out every formula again when it opens the file (`fullCalcOnLoad`).
    pub recalc_on_open: bool,
    /// The order dates are written in, from the workbook's own date formats (`dd/mm/yy` is day
    /// first), for reading text as a date in formulas.
    pub date_order: Option<eval::DateOrder>,
    /// The computer's order, for a workbook whose formats don't say.
    pub locale_date_order: Option<eval::DateOrder>,
}

impl Excel {
    /// The order text dates are read in: the workbook's, else the computer's, else month first.
    pub fn text_date_order(&self) -> eval::DateOrder {
        self.date_order.or(self.locale_date_order).unwrap_or_default()
    }
}

/// The order a workbook's own date formats give a date's parts in, if they agree: the most
/// common order among its numeric date formats (`dd/mm/yy`, `m/d/yyyy`, `yyyy-mm-dd`).
fn date_order_of(styles: &StyleSheet) -> Option<eval::DateOrder> {
    let mut votes = [0usize; 3];
    for code in styles.custom_number_formats() {
        let section = code.split(';').next().unwrap_or("");
        if !numfmt::is_date_format(section) {
            continue;
        }
        // Letters outside quotes and brackets, in order: `d`, `m` (not minutes after `h`), `y`.
        let mut letters = Vec::new();
        let (mut quoted, mut bracket, mut prev) = (false, false, ' ');
        for c in section.chars() {
            match c {
                '"' => quoted = !quoted,
                '[' if !quoted => bracket = true,
                ']' if !quoted => bracket = false,
                _ if quoted || bracket => {}
                'd' | 'D' | 'm' | 'M' | 'y' | 'Y' | 'h' | 'H' => {
                    let c = c.to_ascii_lowercase();
                    if c != prev {
                        letters.push(c);
                    }
                    prev = c;
                    continue;
                }
                _ => {}
            }
            prev = ' ';
        }
        if letters.contains(&'h') {
            continue;
        }
        let pos = |c| letters.iter().position(|&x| x == c);
        // Only a numeric day and month together say which comes first (`mmm-yyyy` doesn't).
        let (Some(d), Some(m)) = (pos('d'), pos('m')) else { continue };
        let order = match pos('y') {
            Some(y) if y < m && y < d => eval::DateOrder::Ymd,
            _ if d < m => eval::DateOrder::Dmy,
            _ => eval::DateOrder::Mdy,
        };
        votes[order as usize] += 1;
    }
    let best = (0..3).max_by_key(|&i| votes[i])?;
    (votes[best] > 0).then_some([eval::DateOrder::Mdy, eval::DateOrder::Dmy, eval::DateOrder::Ymd][best])
}

/// A defined name: `TaxRate` for `Settings!$B$2`.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DefinedName {
    pub name: String,
    /// The sheet it belongs to, by its position in the file (or see [`NEW_SHEET`]), or `None` for the whole workbook.
    pub sheet: Option<usize>,
    /// What it refers to, as formula text.
    pub formula: String,
    pub hidden: bool,
}

impl Default for Excel {
    fn default() -> Excel {
        Excel {
            styles: StyleSheet::new_default(),
            date_system: DateSystem::default(),
            iterate: false,
            names: Vec::new(),
            recalc_on_open: false,
            date_order: None,
            locale_date_order: None,
        }
    }
}

impl Layer for Sheets {
    fn name(&self) -> &'static str {
        "Excel"
    }

    fn kinds(&self) -> &[Kind] {
        // A CSV file is edited as a workbook, so it gets a style sheet too.
        &[Kind::Sheets, Kind::Csv]
    }

    fn after_read(&self, doc: &mut Document) -> Result<()> {
        let styles = match &doc.package {
            Some(pkg) => StyleSheet::read(pkg)?,
            None => None,
        };
        let workbook = doc.origin.get();
        let date_system = match workbook.and_then(|w| w.child(ns::X, "workbookPr")).and_then(|p| p.attr("date1904")).and_then(parse_bool) {
            Some(true) => DateSystem::From1904,
            _ => DateSystem::From1900,
        };
        let iterate = workbook.and_then(|w| w.child(ns::X, "calcPr")).and_then(|c| c.attr("iterate")).and_then(parse_bool) == Some(true);
        let names = workbook
            .and_then(|w| w.child(ns::X, "definedNames"))
            .into_iter()
            .flat_map(|d| d.children_named(ns::X, "definedName"))
            .filter_map(|d| {
                Some(DefinedName {
                    name: d.attr("name")?.to_string(),
                    sheet: d.attr("localSheetId").and_then(|i| i.parse().ok()),
                    formula: d.text(),
                    hidden: d.attr("hidden").and_then(parse_bool).unwrap_or(false),
                })
            })
            .collect::<Vec<_>>();
        if let Body::Workbook { sheets } = &mut doc.body {
            for n in names.iter().filter(|n| n.name.eq_ignore_ascii_case(SIZE_NAME)) {
                if let (Some(sheet), Some(size)) = (n.sheet.and_then(|i| sheets.get_mut(i)), parse_size(&n.formula)) {
                    sheet.size = Some(size);
                }
            }
        }
        let styles = styles.unwrap_or_else(StyleSheet::new_default);
        let date_order = date_order_of(&styles);
        doc.extensions.insert(Excel { styles, date_system, iterate, names, recalc_on_open: false, date_order, locale_date_order: None });
        if doc.kind == Kind::Csv {
            format_csv_fields(doc);
        }
        Ok(())
    }

    fn needs_before_write(&self, doc: &Document, to: Kind) -> bool {
        if to != Kind::Sheets {
            return false;
        }
        let Body::Workbook { sheets } = &doc.body else { return false };
        for sheet in sheets {
            if sheet.origin.get().and_then(rules::with_marks).is_some() {
                return true;
            }
            for row in &sheet.rows {
                for cell in &row.cells {
                    if let Some(f) = &cell.formula {
                        if formula::leaves_out_table(f) {
                            return true;
                        }
                        if !formula::may_need_file_text(f) {
                            continue;
                        }
                        let original = cell.origin.get().and_then(|c| c.child(ns::X, "f"));
                        if original.is_none_or(|old| old.text() != **f) && formula::file_text(f) != **f {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    fn before_write(&self, doc: &mut Document, to: Kind) -> Result<()> {
        if to == Kind::Sheets {
            if let Body::Workbook { sheets } = &mut doc.body {
                let tables = doc.package.as_ref().map(|pkg| Table::read(pkg, sheets)).unwrap_or_default();
                for (index, sheet) in sheets.iter_mut().enumerate() {
                    if let Some(root) = sheet.origin.get().and_then(rules::with_marks) {
                        sheet.origin = Origin::new(root);
                    }
                    for row in &mut sheet.rows {
                        for cell in &mut row.cells {
                            if let Some(f) = &mut cell.formula {
                                // Also what's as it was in the file, which Writan wrote like that once.
                                // A shared one's other cells go by its markup, which stays as it is.
                                if formula::leaves_out_table(f) && shared(&cell.origin).is_none() {
                                    let here = Some((index, CellRef::new(row.index, cell.col)));
                                    let home = Table::find(&tables, None, here).map(Table::called);
                                    **f = formula::with_tables(&formula::file_text(f), home);
                                    continue;
                                }
                                if !formula::may_need_file_text(f) {
                                    continue;
                                }
                                // Keep imported shared leaders and their markup intact.
                                let original = cell.origin.get().and_then(|c| c.child(ns::X, "f"));
                                if original.is_none_or(|old| old.text() != **f) {
                                    **f = formula::file_text(f);
                                }
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn write_parts(&self, doc: &Document, package: &mut Package, _to: Kind) -> Result<()> {
        if let Some(excel) = doc.extensions.get::<Excel>() {
            excel.styles.write(package)?;
        }
        write_sizes(doc, package)?;
        write_filter_names(doc, package)?;
        write_names(doc, package)?;
        spill::write_mark(doc, package)?;
        // Excel saves errors newer than its file format as #VALUE!, and so does Writan, so it has to
        // work those out to show them.
        if excel(doc).is_some_and(|x| x.recalc_on_open) || has_new_error(doc) {
            write_full_calc(package)?;
        }
        Ok(())
    }
}

/// Whether a formula's result is an error files have no name for, such as #SPILL!.
fn has_new_error(doc: &Document) -> bool {
    let Body::Workbook { sheets } = &doc.body else { return false };
    let new = |c: &SheetCell| matches!(&c.value, Value::Error(e) if !office_core::formats::xlsx::is_saved_error(e));
    sheets.iter().flat_map(|s| &s.rows).any(|r| r.cells.iter().any(new))
}

/// Gives the cells a CSV file's dates, percentages and amounts of money went into the number
/// format typing them would give (`1/31/2026` shows as a date).
fn format_csv_fields(doc: &mut Document) {
    use office_core::formats::csv;
    let Some(excel) = doc.extensions.get_mut::<Excel>() else { return };
    let Body::Workbook { sheets } = &mut doc.body else { return };
    let mut styles: HashMap<String, u32> = HashMap::new();
    for cell in sheets.iter_mut().flat_map(|s| &mut s.rows).flat_map(|r| &mut r.cells) {
        let Some(code) = csv::shown_format(cell) else { continue };
        let style = match styles.get(code) {
            Some(&style) => style,
            None => {
                let style = excel.styles.add(&CellFormat { number_format: code.to_string(), ..Default::default() });
                styles.insert(code.to_string(), style);
                style
            }
        };
        cell.style = (style != 0).then_some(style);
    }
}

/// A workbook as CSV ([`office_core::formats::csv::write`]), with numbers formatted as dates
/// written as the dates they show (`3/16/2026`), as Excel saves them, not as day numbers.
pub fn write_csv(doc: &Document) -> Result<Vec<u8>> {
    let excel = excel(doc);
    let system = excel.map(|x| x.date_system).unwrap_or_default();
    let mut date_formats: HashMap<u32, Option<String>> = HashMap::new();
    office_core::formats::csv::write_with(doc, &mut |cell| {
        // A number no date shows (a negative one) is written as itself, not as `#####`.
        let n = match cell.value {
            Value::Number(n) => n,
            _ => return None,
        };
        if !(0.0..2_958_466.0).contains(&n) {
            return None;
        }
        let (excel, style) = (excel?, cell.style?);
        let code = date_formats
            .entry(style)
            .or_insert_with(|| Some(excel.styles.format(style).number_format).filter(|code| numfmt::is_date_format(code)))
            .as_deref()?;
        Some(numfmt::format(&cell.value, code, system).text)
    })
}

/// The hidden, sheet-scoped name that holds a sheet's size (rows and columns) as `{500,52}`.
/// Excel keeps names it doesn't use, and a constant needs nothing changed when the sheet is renamed.
pub const SIZE_NAME: &str = "Writan.SheetSize";
/// The most rows and columns an Excel sheet has.
pub const MAX_ROWS: u32 = 1_048_576;
pub const MAX_COLS: u32 = 16_384;

fn parse_size(formula: &str) -> Option<(u32, u32)> {
    let inner = formula.trim().trim_start_matches('=').trim().strip_prefix('{')?.strip_suffix('}')?;
    let (r, c) = inner.split_once([',', ';'])?;
    let (r, c) = (r.trim().parse::<u32>().ok()?, c.trim().parse::<u32>().ok()?);
    (r >= 1 && c >= 1).then_some((r.min(MAX_ROWS), c.min(MAX_COLS)))
}

/// Puts the extensions with these `uris` in their order, in the places they have among the others. Whether that changed anything.
pub(crate) fn in_order(exts: &mut Element, uris: &[&str]) -> bool {
    let rank = |n: &Node| match n {
        Node::Element(e) => uris.iter().position(|u| e.attr("uri").is_some_and(|uri| uri.eq_ignore_ascii_case(u))),
        _ => None,
    };
    let places: Vec<usize> = (0..exts.children.len()).filter(|&i| rank(&exts.children[i]).is_some()).collect();
    if places.is_sorted_by_key(|&i| rank(&exts.children[i])) {
        return false;
    }
    let mut own: Vec<Node> = places.iter().map(|&i| exts.children[i].clone()).collect();
    own.sort_by_key(rank);
    for (i, ext) in places.into_iter().zip(own) {
        exts.children[i] = ext;
    }
    true
}

/// Puts each sheet's size in the workbook's names, by the sheet's position when written.
fn write_sizes(doc: &Document, pkg: &mut Package) -> Result<()> {
    let Body::Workbook { sheets } = &doc.body else { return Ok(()) };
    let main = pkg.main_part()?;
    let mut workbook = pkg.xml(&main)?;
    let wanted: Vec<Element> = sheets
        .iter()
        .enumerate()
        .filter_map(|(i, s)| {
            let (rows, cols) = s.size?;
            Some(
                Element::new(ns::X, "definedName")
                    .with_attr("", "name", SIZE_NAME)
                    .with_attr("", "localSheetId", i.to_string())
                    .with_attr("", "hidden", "1")
                    .with_text(format!("{{{rows},{cols}}}")),
            )
        })
        .collect();
    // Files saved with a table's slicers before a PivotTable's lose the table's in Excel.
    let ordered = workbook.root.child_mut(ns::X, "extLst").is_some_and(|exts| in_order(exts, &view::slicers::IN_BOOK_ORDER));
    let named = |e: &Element| e.attr("name").is_some_and(|v| v.eq_ignore_ascii_case(SIZE_NAME));
    let is_size = |n: &Node| matches!(n, Node::Element(e) if named(e));
    let existing: Vec<Element> =
        workbook.root.child(ns::X, "definedNames").map(|d| d.elements().filter(|e| named(e)).cloned().collect()).unwrap_or_default();
    if existing == wanted && !ordered {
        return Ok(());
    }
    let mut names = workbook.root.child(ns::X, "definedNames").cloned().unwrap_or_else(|| Element::new(ns::X, "definedNames"));
    names.children.retain(|n| !is_size(n));
    for e in wanted {
        names.push(e);
    }
    if names.elements().next().is_some() {
        workbook.root.place(names, WORKBOOK_ORDER);
    } else {
        workbook.root.remove_children(ns::X, "definedNames");
    }
    let media = pkg.content_type(&main).unwrap_or("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml").to_string();
    pkg.put_xml(&main, &workbook, &media);
    Ok(())
}

/// Names each sheet's filter range in the workbook, for filters made or moved here.
fn write_filter_names(doc: &Document, pkg: &mut Package) -> Result<()> {
    let Body::Workbook { sheets } = &doc.body else { return Ok(()) };
    if !sheets.iter().any(|s| s.origin.get().is_some_and(|r| r.child(ns::X, "autoFilter").is_some())) {
        return Ok(());
    }
    let main = pkg.main_part()?;
    let mut workbook = pkg.xml(&main)?;
    if view::filter::write_names(doc, &mut workbook.root) {
        let media =
            pkg.content_type(&main).unwrap_or("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml").to_string();
        pkg.put_xml(&main, &workbook, &media);
    }
    Ok(())
}

/// Names what each sheet prints and repeats in the workbook, for what was set here, and what someone named.
fn write_names(doc: &Document, pkg: &mut Package) -> Result<()> {
    if names(doc).iter().all(|n| n.name.eq_ignore_ascii_case(SIZE_NAME)) {
        return Ok(());
    }
    let main = pkg.main_part()?;
    let mut workbook = pkg.xml(&main)?;
    let prints = view::page_setup::write_print_names(doc, &mut workbook.root);
    // A chart sheet has a place among the sheets too.
    let rels = pkg.rels_shared(&main)?;
    let entries = workbook.root.child(ns::X, "sheets").into_iter().flat_map(|l| l.children_named(ns::X, "sheet"));
    let is_sheet =
        |e: &Element| e.attr_ns(ns::R, "id").and_then(|id| rels.get(id)).is_some_and(|r| r.is(office_core::opc::rels::kind::WORKSHEET));
    let places: Vec<usize> = entries.enumerate().filter(|(_, e)| is_sheet(e)).map(|(i, _)| i).collect();
    if view::names::write(doc, &mut workbook.root, &places) || prints {
        let media =
            pkg.content_type(&main).unwrap_or("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml").to_string();
        pkg.put_xml(&main, &workbook, &media);
    }
    Ok(())
}

/// Asks Excel to work out every formula when it opens the file, as some results in it are the
/// ones the file had before Writan changed the cells they depend on.
fn write_full_calc(pkg: &mut Package) -> Result<()> {
    let main = pkg.main_part()?;
    let mut workbook = pkg.xml(&main)?;
    let mut calc = workbook.root.child(ns::X, "calcPr").cloned().unwrap_or_else(|| Element::new(ns::X, "calcPr"));
    if calc.attr("fullCalcOnLoad").and_then(parse_bool) == Some(true) {
        return Ok(());
    }
    calc.set_attr("", "fullCalcOnLoad", "1");
    workbook.root.place(calc, WORKBOOK_ORDER);
    let media = pkg.content_type(&main).unwrap_or("application/vnd.openxmlformats-officedocument.spreadsheetml.sheet.main+xml").to_string();
    pkg.put_xml(&main, &workbook, &media);
    Ok(())
}

/// The children of `workbook`, in schema order.
pub(crate) const WORKBOOK_ORDER: &[&[&str]] = &[
    &["fileVersion"],
    &["fileSharing"],
    &["workbookPr"],
    &["workbookProtection"],
    &["bookViews"],
    &["sheets"],
    &["functionGroups"],
    &["externalReferences"],
    &["definedNames"],
    &["calcPr"],
    &["oleSize"],
    &["customWorkbookViews"],
    &["pivotCaches"],
    &["smartTagPr"],
    &["smartTagTypes"],
    &["webPublishing"],
    &["fileRecoveryPr"],
    &["webPublishObjects"],
    &["extLst"],
];

/// The layer's data on a workbook, if it has been read with the layer or given formats.
pub fn excel(doc: &Document) -> Option<&Excel> {
    doc.extensions.get::<Excel>()
}

/// The layer's data on a workbook, made (with a new workbook's style sheet) if it has none.
pub fn excel_mut(doc: &mut Document) -> &mut Excel {
    if doc.extensions.get::<Excel>().is_none() {
        doc.extensions.insert(Excel::default());
    }
    doc.extensions.get_mut::<Excel>().unwrap()
}

fn sheet(doc: &Document, index: usize) -> Option<&Sheet> {
    match &doc.body {
        Body::Workbook { sheets } => sheets.get(index),
        _ => None,
    }
}

fn sheet_mut(doc: &mut Document, index: usize) -> Option<&mut Sheet> {
    match &mut doc.body {
        Body::Workbook { sheets } => sheets.get_mut(index),
        _ => None,
    }
}

// ---- formats ----

/// A cell's format. A cell that isn't there has its row's or column's.
pub fn format_of(doc: &Document, sheet_index: usize, at: CellRef) -> CellFormat {
    let style = sheet(doc, sheet_index).map_or(0, |s| view::lines::style_at(s, at));
    match excel(doc) {
        Some(x) => x.styles.format(style),
        None => CellFormat::default(),
    }
}

/// Gives a cell a format, adding it to the style sheet if it isn't there. The cell is made if
/// it's empty, as formatting an empty cell in Excel does.
pub fn set_format(doc: &mut Document, sheet_index: usize, at: CellRef, format: &CellFormat) {
    let index = excel_mut(doc).styles.add(format);
    if let Some(s) = sheet_mut(doc, sheet_index) {
        s.cell_mut(at).style = (index != 0).then_some(index);
    }
}

/// A cell's value as Excel shows it, through its number format.
pub fn display(doc: &Document, sheet_index: usize, at: CellRef) -> String {
    let Some(s) = sheet(doc, sheet_index) else { return String::new() };
    let value = s.value(at);
    let code = format_of(doc, sheet_index, at).number_format;
    numfmt::format(value, &code, excel(doc).map(|x| x.date_system).unwrap_or_default()).text
}

// ---- formulas ----

/// A shared formula's `f`: its group, and the range it covers if this is the group's first cell.
fn shared(origin: &Origin) -> Option<(&str, Option<&str>)> {
    let f = origin.get()?.child(ns::X, "f")?;
    (f.attr("t") == Some("shared")).then(|| (f.attr("si").unwrap_or(""), f.attr("ref")))
}

/// A cell's formula (without its `=`), including a formula it shares with the cells around it:
/// Excel stores a copied formula once, and the others say only that they share it.
pub fn formula(doc: &Document, sheet_index: usize, at: CellRef) -> Option<String> {
    let s = sheet(doc, sheet_index)?;
    let i = s.rows.binary_search_by_key(&at.row, |r| r.index).ok()?;
    let cells = &s.rows[i].cells;
    let cell = &cells[cells.binary_search_by_key(&at.col, |c| c.col).ok()?];
    if let Some(f) = &cell.formula {
        return Some((**f).clone());
    }
    let (group, _) = shared(&cell.origin)?;
    // A short group usually starts nearby. A whole column often starts just below
    // the header. Search from both ends so neither needs a walk through the sheet.
    let mut above = s.rows[..=i].iter();
    let nearby = (0..=i).filter_map(|n| if n % 2 == 0 { above.next_back() } else { above.next() });
    for row in nearby.chain(&s.rows[i + 1..]) {
        let leader = |c: &&SheetCell| c.formula.is_some() && matches!(shared(&c.origin), Some((g, Some(_))) if g == group);
        let same_col = row.cells.binary_search_by_key(&at.col, |c| c.col).ok().map(|j| &row.cells[j]);
        if let Some(c) = same_col.filter(leader).or_else(|| row.cells.iter().find(leader)) {
            return formula::shift(c.formula.as_deref()?, i64::from(at.row) - i64::from(row.index), i64::from(at.col) - i64::from(c.col))
                .ok();
        }
    }
    None
}

/// Every formula on a sheet, shared ones included, with its cell: [`formula`] for a whole
/// sheet, reading each shared group once.
pub fn sheet_formulas(doc: &Document, sheet_index: usize) -> Vec<(CellRef, String)> {
    let Some(s) = sheet(doc, sheet_index) else { return Vec::new() };
    let mut reader = SheetFormulas::new(s);
    let mut out = Vec::new();
    for row in &s.rows {
        for c in &row.cells {
            let at = CellRef::new(row.index, c.col);
            if let Some(text) = reader.read(at, c) {
                out.push((at, text));
            }
        }
    }
    out
}

/// A formula as the evaluator takes it. One Writan can't read (Excel wrote it, so the syntax
/// is new to Writan) is a call to a function no one has, so it keeps its stored result.
pub(crate) fn parse_formula(text: &str) -> Expr {
    formula::parse(text).unwrap_or_else(|_| Expr::Call(UNREADABLE.into(), Vec::new()))
}

/// The function an unreadable formula calls: no real function has a name with a space.
pub(crate) const UNREADABLE: &str = "UNREADABLE FORMULA";

pub(crate) struct SheetFormulas<'a> {
    sheet: &'a Sheet,
    leaders: Option<HashMap<&'a str, (CellRef, &'a str)>>,
}

impl<'a> SheetFormulas<'a> {
    pub(crate) fn new(sheet: &'a Sheet) -> Self {
        Self { sheet, leaders: None }
    }

    pub(crate) fn read(&mut self, at: CellRef, cell: &'a SheetCell) -> Option<String> {
        self.read_cow(at, cell).map(Cow::into_owned)
    }

    pub(crate) fn read_cow(&mut self, at: CellRef, cell: &'a SheetCell) -> Option<Cow<'a, str>> {
        if let Some(text) = &cell.formula {
            return Some(Cow::Borrowed(text.as_str()));
        }
        let (leader, text) = self.leader(cell)?;
        formula::shift(text, i64::from(at.row) - i64::from(leader.row), i64::from(at.col) - i64::from(leader.col)).ok().map(Cow::Owned)
    }

    fn leader(&mut self, cell: &SheetCell) -> Option<(CellRef, &'a str)> {
        let (group, _) = shared(&cell.origin)?;
        let leaders = self.leaders.get_or_insert_with(|| {
            self.sheet
                .rows
                .iter()
                .flat_map(|row| {
                    row.cells.iter().filter_map(|c| {
                        let text = c.formula.as_deref().map(String::as_str)?;
                        let (group, _) = shared(&c.origin).filter(|(_, range)| range.is_some())?;
                        Some((group, (CellRef::new(row.index, c.col), text)))
                    })
                })
                .collect()
        });
        leaders.get(group).copied()
    }
}

/// What [`recalculate_with_report`] found.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Recalculation {
    /// How many formulas there were.
    pub formulas: usize,
    /// The formulas found in a circular reference (sheet index and cell), in sheet order.
    pub circular: Vec<(usize, CellRef)>,
    /// The formulas that kept the result stored in the file, because they use something Writan
    /// can't work out or read a formula that does (sheet index and cell), in sheet order.
    pub kept: Vec<(usize, CellRef)>,
}

/// Works out every formula in the workbook again and puts the results in the cells, as Excel
/// does when it recalculates. `now` (a serial number) is what NOW() and TODAY() give; without
/// one they're #N/A. A formula in a circular reference comes to 0, as in Excel, unless the
/// workbook iterates ([`Excel::iterate`]), when it keeps its stored result. A formula Writan can't work out, and every formula that reads one, keeps the result stored in the
/// file, and the workbook is marked for Excel to work it out on open. Returns how many
/// formulas there were.
pub fn recalculate(doc: &mut Document, now: Option<f64>) -> usize {
    recalculate_with_report(doc, now).formulas
}

/// [`recalculate`], also saying which formulas are in a circular reference.
pub fn recalculate_with_report(doc: &mut Document, now: Option<f64>) -> Recalculation {
    let (mut engine, _) = calc::CalcEngine::build(doc);
    engine.adopt(doc);
    let circular = engine.evaluate_all(doc, now, &[], None);
    let mut kept: Vec<_> = engine.kept.iter().map(|&(s, r, c)| (s, CellRef::new(r, c))).collect();
    kept.sort_unstable();
    if !kept.is_empty() {
        excel_mut(doc).recalc_on_open = true;
    }
    Recalculation { formulas: engine.formula_count(), circular, kept }
}

/// [`recalculate_with_report`] for checking the evaluator: every formula's result replaces the
/// stored one, even where Writan can't work the formula out.
#[doc(hidden)]
pub fn recalculate_raw(doc: &mut Document, now: Option<f64>) -> Recalculation {
    calculate_raw(doc, now)
}

/// Whether the file has an empty text as this formula's result: `t="str"` with an empty `v`.
pub(crate) fn stored_blank(cell: &SheetCell) -> bool {
    cell.value.is_empty()
        && cell.origin.get().is_some_and(|c| c.attr("t") == Some("str") && c.child(ns::X, "v").is_some_and(|v| v.text().is_empty()))
}

/// Works out every formula with the arrays where the file has them, for [`recalculate_raw`].
fn calculate_raw(doc: &mut Document, now: Option<f64>) -> Recalculation {
    let (formulas, ev) = evaluate(doc, now, false);
    if let Body::Workbook { sheets } = &mut doc.body {
        for ((s, r, c), value) in ev.results {
            let cell = sheets[s].cell_mut(CellRef::new(r, c));
            if cell.value != value {
                cell.value = value;
            }
        }
    }
    let kept = ev.kept.into_iter().map(|(s, r, c)| (s, CellRef::new(r, c))).collect();
    Recalculation { formulas, circular: ev.circular, kept }
}

/// The formulas in a circular reference (sheet index and cell), in sheet order, found by
/// working the workbook out without changing it.
pub fn circular_references(doc: &Document, now: Option<f64>) -> Vec<(usize, CellRef)> {
    evaluate(doc, now, true).1.circular
}

pub(crate) type CellKey = (usize, u32, u32);

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub(crate) enum LookupKey {
    Num(u64),
    Bool(bool),
    TextLower(String),
    Empty,
}

impl LookupKey {
    pub(crate) fn from_v(v: &V) -> Option<Self> {
        Some(match v {
            V::Num(n) if n.is_finite() => Self::Num(eval::comparison_number(*n).to_bits()),
            V::Num(_) => return None,
            V::Bool(b) => Self::Bool(*b),
            V::Text(t) => Self::TextLower(t.to_lowercase()),
            V::Empty => Self::Empty,
            V::Err(_) | V::Range(_) | V::Lambda(_) => return None,
        })
    }
}

struct LookupIndex {
    map: FxHashMap<LookupKey, usize>,
    deps: Vec<CellKey>,
    first_err: Option<(usize, &'static str)>,
    /// A cell in the range keeps its stored result, so whatever uses the index does too.
    kept: bool,
}

type CritRangeKey = (usize, u32, u32, u32, u32);
pub(crate) type EqAggKey = (usize, u32, u32, u32, u32, Option<(usize, u32, u32, u32, u32)>);
/// Where criterion ranges that share an index start: the sheet, the first row, the columns.
type CritStart = (usize, u32, u32, u32);
/// Where a sum range starts, and its rows and columns past the first when it has fewer than the
/// criterion range.
type SumStart = (usize, u32, u32, Option<(u32, u32)>);

/// A cell equal to a criterion, by its place in the range, and the sum of the numbers so far.
struct Hit {
    dr: u32,
    dc: u32,
    sum: f64,
}

/// What the cells of a sum range come to for the first `hits` matches.
#[derive(Clone, Copy, Default)]
struct SumEnd {
    hits: usize,
    sum: f64,
    num_count: usize,
    kept: bool,
}

/// Index only the criterion cells. Reading unrelated result cells can create false cycles.
///
/// One index serves every range with the same first row and columns: a longer one adds its rows,
/// and a shorter one uses the matches in its own. So `COUNTIF(B$2:B2,B2)` filled down a column
/// indexes it once.
#[derive(Default)]
struct CritIndex {
    /// Matches in row-major order.
    positions: FxHashMap<LookupKey, Vec<Hit>>,
    /// The first row not indexed yet.
    next_row: u32,
    /// The formulas among the cells, in row-major order.
    deps: Vec<CellKey>,
    /// The first row with a cell that keeps its stored result, so whatever uses it does too.
    kept_from: Option<u32>,
    /// Separate-sum_range totals, by how many matches they cover.
    sums: FxHashMap<(SumStart, LookupKey), Vec<SumEnd>>,
}

impl CritIndex {
    fn push(&mut self, dr: u32, dc: u32, value: &V) {
        let Some(key) = LookupKey::from_v(value).filter(|k| *k != LookupKey::Empty) else { return };
        let hits = self.positions.entry(key).or_default();
        let sum = hits.last().map_or(0.0, |h| h.sum) + if let V::Num(n) = value { *n } else { 0.0 };
        hits.push(Hit { dr, dc, sum });
    }

    /// The cells equal to `key` as far as `last` rows below the first.
    fn hits(&self, key: &LookupKey, last: u32) -> &[Hit] {
        let hits = self.positions.get(key).map_or(&[][..], Vec::as_slice);
        &hits[..hits.partition_point(|h| h.dr <= last)]
    }

    fn offsets(&self, key: &LookupKey, last: u32) -> Vec<(u32, u32)> {
        self.hits(key, last).iter().map(|h| (h.dr, h.dc)).collect()
    }

    fn deps_to(&self, last_row: u32) -> &[CellKey] {
        &self.deps[..self.deps.partition_point(|d| d.1 <= last_row)]
    }
}

/// Whether a single cell holds a formula (either in `formula` or as a shared-formula `<f/>` origin).
pub(crate) fn cell_has_formula(c: &SheetCell) -> bool {
    c.formula.is_some() || c.origin.get().is_some_and(|o| o.child(ns::X, "f").is_some())
}

/// Whether any cell in the workbook holds a formula.
pub fn has_any_formula(doc: &Document) -> bool {
    let Body::Workbook { sheets } = &doc.body else { return false };
    sheets.iter().any(|s| s.rows.iter().any(|r| r.cells.iter().any(cell_has_formula)))
}

/// Open-time evaluation: short-circuits formula-free workbooks without scanning again, detects
/// circular references via a sound static cycle pre-check (falling back to dynamic evaluation
/// only when static cycles or dynamic references exist), and (when `now` is known) fills only
/// uncached formula values while keeping Excel's stored results for cached dependencies.
/// Returns `(has_formulas, circular, cached_calc_engine)`.
pub(crate) fn open_evaluate_with_engine(doc: &mut Document, now: Option<f64>) -> (bool, Vec<(usize, CellRef)>, Option<calc::CalcEngine>) {
    if !has_any_formula(doc) {
        return (false, Vec::new(), None);
    }
    let (mut engine, mut uncached) = calc::CalcEngine::build(doc);
    if engine.formula_count() == 0 {
        return (false, Vec::new(), None);
    }
    engine.adopt(doc);
    let circular = engine.find_circular(doc, now, &[]);
    if now.is_some() {
        if !circular.is_empty() {
            let circ_set: FxHashSet<CellKey> = circular.iter().map(|&(s, c)| (s, c.row, c.col)).collect();
            if let Body::Workbook { sheets } = &mut doc.body {
                for &(s, c) in &circular {
                    let cell = sheets[s].cell_mut(c);
                    if cell.value != Value::Number(0.0) {
                        cell.value = Value::Number(0.0);
                    }
                }
            }
            uncached.retain(|k| !circ_set.contains(k));
        }
        if !uncached.is_empty() {
            uncached.sort_unstable();
            engine.evaluate_only(doc, now, &uncached);
        }
    }
    (true, circular, Some(engine))
}

/// Works out every formula. Returns how many there were, and what came of them.
fn evaluate(doc: &Document, now: Option<f64>, keep_stored: bool) -> (usize, SubsetEval) {
    let Body::Workbook { sheets } = &doc.body else { return (0, SubsetEval::default()) };
    let mut formulas: FxHashMap<CellKey, Rc<Expr>> = FxHashMap::default();
    let mut arrays = Arrays::default();
    for (si, s) in sheets.iter().enumerate() {
        let mut reader = SheetFormulas::new(s);
        for row in &s.rows {
            for c in &row.cells {
                if let Some(text) = reader.read_cow(CellRef::new(row.index, c.col), c) {
                    formulas.insert((si, row.index, c.col), Rc::new(parse_formula(&text)));
                    arrays.note((si, row.index, c.col), c);
                }
            }
        }
    }
    if formulas.is_empty() {
        return (0, SubsetEval::default());
    }
    let mut keys: Vec<CellKey> = formulas.keys().copied().collect();
    keys.sort_unstable();
    let known = Known { keep_stored, arrays: Some(&arrays), ..Known::default() };
    (keys.len(), evaluate_subset(doc, now, &formulas, &keys, known))
}

#[derive(Default)]
pub(crate) struct SubsetEval {
    /// Each formula's result, for the cell. A formula that keeps its stored result has none.
    pub(crate) results: Vec<(CellKey, Value)>,
    pub(crate) circular: Vec<(usize, CellRef)>,
    /// The formulas worked out that use something Writan can't work out, or read a formula
    /// that does, in key order. Their cells keep the result stored in the file.
    pub(crate) kept: Vec<CellKey>,
    /// The kept ones in a circular reference of a workbook that iterates.
    pub(crate) held: Vec<CellKey>,
    /// The whole result of each dynamic array that comes to more than one value, for
    /// [`Known::places`].
    pub(crate) spilled: FxHashMap<CellKey, Rc<Vec<Vec<V>>>>,
    /// Formula cells that called an obscure on-demand function before the second WASM loaded.
    pub(crate) deferred: Vec<CellKey>,
}

/// Bound both the computed array and the cells a workbook asks it to fill.
const MAX_ARRAY_CELLS: usize = 1_000_000;

fn array_fits(rows: usize, cols: usize) -> bool {
    rows.checked_mul(cols).is_some_and(|cells| cells <= MAX_ARRAY_CELLS)
}

/// The workbook's array formulas: each one's range (a dynamic array's spill, or the cells a
/// Ctrl+Shift+Enter formula fills), and the other cells of those ranges, by the formula that
/// fills them.
#[derive(Clone, Default)]
pub(crate) struct Arrays {
    /// Array formula -> (first row, last row, first column, last column), and whether it's a
    /// dynamic array (Excel 365's `cm` attribute), which leaves cells it no longer reaches blank
    /// where a Ctrl+Shift+Enter one shows #N/A.
    pub(crate) anchors: FxHashMap<CellKey, (calc::Rect, bool)>,
    /// A cell an array formula fills, other than the formula's own -> the formula.
    pub(crate) children: FxHashMap<CellKey, CellKey>,
}

impl Arrays {
    /// Notes the formula at `key` if it's an array formula.
    pub(crate) fn note(&mut self, key: CellKey, cell: &SheetCell) {
        let Some(f) = cell.origin.get().and_then(|c| c.child(ns::X, "f")) else { return };
        if f.attr("t") != Some("array") {
            return;
        }
        let (s, row, col) = key;
        // Keep only the anchor for malformed or oversized spills.
        let range = f
            .attr("ref")
            .and_then(office_core::model::Range::parse)
            .filter(|r| r.start == CellRef::new(row, col) && array_fits(r.rows() as usize, r.cols() as usize))
            .map_or((row, row, col, col), |r| (row, r.end.row, col, r.end.col));
        let dynamic = cell.origin.get().is_some_and(|c| c.attr("cm").is_some());
        self.anchors.insert(key, (range, dynamic));
        for r in range.0..=range.1 {
            for c in range.2..=range.3 {
                if (r, c) != (row, col) {
                    self.children.insert((s, r, c), key);
                }
            }
        }
    }
}

/// What a pass knows of the formulas it doesn't work out, and how it treats their results.
#[derive(Clone, Copy, Default)]
pub(crate) struct Known<'a> {
    /// When set, only these formulas are worked out; every other formula reads its stored result.
    pub(crate) active_subset: Option<&'a FxHashSet<CellKey>>,
    /// Formulas outside the pass that kept a stored result: reading one keeps the reader's too.
    pub(crate) kept: Option<&'a FxHashSet<CellKey>>,
    pub(crate) tables: Option<&'a [Table]>,
    pub(crate) arrays: Option<&'a Arrays>,
    /// Whether a formula Writan can't work out keeps its stored result rather than the guess.
    pub(crate) keep_stored: bool,
    /// The formulas that were circular before the pass, and so show 0 rather than a result.
    pub(crate) circular: &'a [(usize, CellRef)],
    /// Whether the caller puts dynamic arrays' results in their cells ([`SubsetEval::spilled`]),
    /// however many those are, rather than have the ones they filled before filled again.
    pub(crate) places: bool,
    /// Formulas whose cells show what they came to even if they keep it: what reads one is worked
    /// out from that.
    pub(crate) exact: Option<&'a FxHashSet<CellKey>>,
    /// The arrays something is in the way of, which show #SPILL! until it isn't.
    pub(crate) blocked: Option<&'a FxHashMap<CellKey, calc::Rect>>,
    /// The sheets whose whole columns or rows each formula reads, for those that read several's.
    pub(crate) across: Option<&'a FxHashMap<CellKey, Vec<usize>>>,
}

/// Evaluates `keys` using `formulas`, as `known` says.
pub(crate) fn evaluate_subset(
    doc: &Document,
    now: Option<f64>,
    formulas: &FxHashMap<CellKey, Rc<Expr>>,
    keys: &[CellKey],
    known: Known<'_>,
) -> SubsetEval {
    let Known {
        active_subset,
        kept: kept_before,
        tables: tables_cached,
        arrays,
        keep_stored,
        circular: circular_before,
        places,
        exact,
        blocked,
        across,
    } = known;
    let no_arrays = Arrays::default();
    let arrays = arrays.unwrap_or(&no_arrays);
    let Body::Workbook { sheets } = &doc.body else { return SubsetEval::default() };
    if keys.is_empty() {
        return SubsetEval::default();
    }
    let owned_tables;
    let tables: &[Table] = match tables_cached {
        Some(t) => t,
        None => {
            owned_tables = doc.package.as_ref().map(|pkg| Table::read(pkg, sheets)).unwrap_or_default();
            &owned_tables
        }
    };
    let x = excel(doc);
    let names = x.map(|x| x.names.as_slice()).unwrap_or(&[]);
    let parsed_names: Vec<std::cell::OnceCell<Option<Expr>>> = vec![std::cell::OnceCell::new(); names.len()];
    let mut sheet_names: FxHashMap<String, usize> = FxHashMap::with_capacity_and_hasher(sheets.len(), FxBuildHasher);
    for (i, s) in sheets.iter().enumerate() {
        sheet_names.entry(s.name.to_ascii_lowercase()).or_insert(i);
    }
    let mut book = Workbook {
        doc,
        exact,
        blocked,
        across,
        whole: std::cell::OnceCell::new(),
        hidden: FxHashMap::default(),
        sheets,
        sheet_names: &sheet_names,
        tables,
        names,
        parsed_names: &parsed_names,
        places: std::cell::OnceCell::new(),
        date_system: x.map(|x| x.date_system).unwrap_or_default(),
        now,
        formulas,
        active_subset,
        kept_before,
        kept: FxHashSet::default(),
        deferred: FxHashSet::default(),
        keep_stored,
        arrays,
        spilled: FxHashMap::default(),
        date_order: x.map(Excel::text_date_order).unwrap_or_default(),
        done: FxHashMap::with_capacity_and_hasher(keys.len(), FxBuildHasher),
        working: FxHashSet::default(),
        path: Vec::new(),
        reads: FxHashMap::default(),
        record_reads: false,
        saw_cycle: false,
        current: vec![0],
        deep: None,
        extents: vec![Default::default(); sheets.len()],
        lookup_caches: FxHashMap::default(),
        lookup_seen: FxHashSet::default(),
        eq_agg_caches: FxHashMap::default(),
        eq_agg_seen: FxHashSet::default(),
        ranges: ranges::RangeCaches::default(),
        lookup_entries: 0,
    };
    book.work_out_keys(keys);
    let saw_cycle = book.saw_cycle;
    // A formula is in a circular reference when, through the formulas it reads, it comes back
    // to itself. If the fast acyclic pass encountered no back-edge or depth cutoff, there are
    // guaranteed to be no cycles and Tarjan's SCC pass can be skipped completely.
    let mut circular: FxHashSet<CellKey> = FxHashSet::default();
    // In a workbook that iterates, a circular formula keeps the result Excel got to, and so does
    // whatever reads it: where Excel would get to next depends on its order and when it stops.
    // One with no result (it was just typed) shows 0 and is reported, as without iterating.
    let iterate = keep_stored && x.is_some_and(|x| x.iterate);
    // Rows, sheets and sorting move cells, so an address counts only while it still shows 0.
    let is_zero = |s: usize, at: CellRef| sheets.get(s).is_some_and(|s| *s.value(at) == Value::Number(0.0));
    let was_zero: FxHashSet<CellKey> =
        circular_before.iter().filter(|&&(s, at)| iterate && is_zero(s, at)).map(|&(s, at)| (s, at.row, at.col)).collect();
    let holds = |book: &Workbook, k: &CellKey| iterate && !was_zero.contains(k) && book.keeps_stored(k);
    if saw_cycle {
        book.done.clear();
        book.spilled.clear();
        book.kept.clear();
        book.deferred.clear();
        book.reads.clear();
        book.lookup_caches.clear();
        book.lookup_seen.clear();
        book.eq_agg_caches.clear();
        book.eq_agg_seen.clear();
        book.ranges = ranges::RangeCaches::default();
        book.lookup_entries = 0;
        book.record_reads = true;
        book.work_out_keys(keys);
        loop {
            let found = loops(&book.reads);
            if found.is_subset(&circular) {
                break;
            }
            circular.extend(found);
            book.done = circular.iter().map(|&k| (k, if holds(&book, &k) { book.stored_v(k.0, k.1, k.2) } else { V::Num(0.0) })).collect();
            book.spilled.clear();
            book.kept.clear();
            if iterate {
                book.kept.extend(&circular);
            }
            book.reads.clear();
            book.lookup_caches.clear();
            book.lookup_seen.clear();
            book.eq_agg_caches.clear();
            book.eq_agg_seen.clear();
            book.ranges = ranges::RangeCaches::default();
            book.lookup_entries = 0;
            book.work_out_keys(keys);
        }
    }
    let mut kept = Vec::new();
    let results = keys
        .iter()
        // A formula in a cell that one entered with Ctrl+Shift+Enter fills shows that one's result there.
        .filter(|k| arrays.children.is_empty() || arrays.children.get(k).is_none_or(|a| arrays.anchors[a].1))
        .filter_map(|k| {
            if circular.contains(k) && holds(&book, k) {
                kept.push(*k);
                return None;
            }
            // A circular formula is 0 whatever it reads.
            if book.kept.contains(k) && !circular.contains(k) {
                kept.push(*k);
                if let Some(v) = book.kept_result(k) {
                    // Said outright from now on, so an empty text reads as one.
                    return book.sheets[k.0].value(CellRef::new(k.1, k.2)).is_empty().then(|| (*k, v.to_value()));
                }
            }
            Some((*k, book.done.get(k).map_or(Value::Number(0.0), V::to_value)))
        })
        .collect::<Vec<_>>();
    // An array formula's other cells get the rest of its result.
    let mut results = results;
    if !arrays.children.is_empty() {
        for k in keys {
            let Some(&((r0, r1, c0, c1), dynamic)) = arrays.anchors.get(k) else { continue };
            if dynamic && places || (r0, c0) == (r1, c1) || (book.kept.contains(k) && book.keeps_stored(k)) || circular.contains(k) {
                continue;
            }
            for r in r0..=r1 {
                for c in c0..=c1 {
                    if (r, c) != (k.1, k.2) {
                        let v = book.spilled_value(*k, (r - r0) as usize, (c - c0) as usize, dynamic);
                        results.push(((k.0, r, c), if matches!(v, V::Empty) { Value::Empty } else { v.to_value() }));
                    }
                }
            }
        }
    }
    let (held, mut circular): (Vec<CellKey>, Vec<CellKey>) = circular.into_iter().partition(|k| holds(&book, k));
    circular.sort_unstable();
    let spilled = if places { std::mem::take(&mut book.spilled) } else { FxHashMap::default() };
    let mut deferred: Vec<CellKey> = book.deferred.into_iter().collect();
    deferred.sort_unstable();
    SubsetEval { results, circular: circular.into_iter().map(|(s, r, c)| (s, CellRef::new(r, c))).collect(), kept, held, spilled, deferred }
}

/// The formulas that, through the formulas they read, come back to themselves: every
/// strongly connected component of more than one formula, and each formula that reads itself.
fn loops(reads: &FxHashMap<CellKey, FxHashSet<CellKey>>) -> FxHashSet<CellKey> {
    // Tarjan's algorithm, without recursion: a chain of formulas can be thousands long.
    #[derive(Default)]
    struct Search {
        /// Each formula's (index, lowlink).
        index: FxHashMap<CellKey, (usize, usize)>,
        stack: Vec<CellKey>,
        on_stack: FxHashSet<CellKey>,
        /// The formulas being searched, each with the reads it has left to follow.
        work: Vec<(CellKey, Vec<CellKey>)>,
    }
    impl Search {
        fn visit(&mut self, k: CellKey, reads: &FxHashMap<CellKey, FxHashSet<CellKey>>) {
            let n = self.index.len();
            self.index.insert(k, (n, n));
            self.stack.push(k);
            self.on_stack.insert(k);
            self.work.push((k, reads.get(&k).map(|r| r.iter().copied().collect()).unwrap_or_default()));
        }
    }
    let mut search = Search::default();
    let mut found = FxHashSet::default();
    let mut roots: Vec<CellKey> = reads.keys().copied().collect();
    roots.sort_unstable();
    for root in roots {
        if search.index.contains_key(&root) {
            continue;
        }
        search.visit(root, reads);
        while let Some((k, next)) = search.work.last_mut() {
            let k = *k;
            if let Some(d) = next.pop() {
                match search.index.get(&d) {
                    None => search.visit(d, reads),
                    Some(&(di, _)) if search.on_stack.contains(&d) => {
                        let e = search.index.get_mut(&k).unwrap();
                        e.1 = e.1.min(di);
                    }
                    Some(_) => {}
                }
                continue;
            }
            search.work.pop();
            let (ki, kl) = search.index[&k];
            if let Some(&(parent, _)) = search.work.last() {
                let e = search.index.get_mut(&parent).unwrap();
                e.1 = e.1.min(kl);
            }
            if kl == ki {
                let mut component = Vec::new();
                while let Some(m) = search.stack.pop() {
                    search.on_stack.remove(&m);
                    component.push(m);
                    if m == k {
                        break;
                    }
                }
                if component.len() > 1 || reads.get(&k).is_some_and(|r| r.contains(&k)) {
                    found.extend(component);
                }
            }
        }
    }
    found
}

impl Workbook<'_> {
    /// Works out the given formula keys in order.
    fn work_out_keys(&mut self, keys: &[CellKey]) {
        for &key in keys {
            // One circular reference is enough: every formula is worked out again to list them all.
            if self.saw_cycle && !self.record_reads {
                return;
            }
            // A chain deeper than MAX_DEPTH stops where it gets too deep; that cell is worked out
            // first, then the chain again, which now finds it done.
            let mut stack = vec![key];
            while let Some(&(s, r, c)) = stack.last() {
                self.current = vec![s];
                self.value(s, r, c);
                match self.deep.take() {
                    // A loop that long: it's found in `reads` all the same.
                    Some(d) if stack.contains(&d) => {
                        self.saw_cycle = true;
                        self.done.insert(d, V::Num(0.0));
                    }
                    Some(d) => stack.push(d),
                    None => {
                        stack.pop();
                    }
                }
            }
        }
        debug_assert!(self.lookup_entries <= ranges::limit(), "{} entries", self.lookup_entries);
    }
}

/// The workbook as formulas see it while they're worked out.
struct Workbook<'a> {
    doc: &'a Document,
    /// [`Known::exact`]
    exact: Option<&'a FxHashSet<CellKey>>,
    /// [`Known::blocked`]
    blocked: Option<&'a FxHashMap<CellKey, calc::Rect>>,
    /// [`Known::across`]
    across: Option<&'a FxHashMap<CellKey, Vec<usize>>>,
    whole: std::cell::OnceCell<WholeLines>,
    /// Each sheet's hidden rows, and whether a filter hid them, once asked for.
    hidden: FxHashMap<usize, Vec<(u32, bool)>>,
    sheets: &'a [Sheet],
    sheet_names: &'a FxHashMap<String, usize>,
    tables: &'a [Table],
    names: &'a [DefinedName],
    parsed_names: &'a [std::cell::OnceCell<Option<Expr>>],
    /// Which sheet of the file as it was opened each is, once a name needs it.
    places: std::cell::OnceCell<Vec<Option<usize>>>,
    date_system: DateSystem,
    now: Option<f64>,
    /// Shared, so working one out doesn't copy its tree: a copy recurses, and a sum of a
    /// hundred thousand terms overflowed the stack.
    formulas: &'a FxHashMap<CellKey, Rc<Expr>>,
    /// When set, only formulas in this subset are evaluated; all other cells read their cached value.
    active_subset: Option<&'a FxHashSet<CellKey>>,
    /// Formulas outside this pass that kept their stored result.
    kept_before: Option<&'a FxHashSet<CellKey>>,
    /// Formulas in this pass that use something Writan can't work out, or read a formula that
    /// does or that is in `kept_before`.
    kept: FxHashSet<CellKey>,
    /// Formulas in this pass that called an obscure on-demand function before it loaded.
    deferred: FxHashSet<CellKey>,
    /// Whether a formula in `kept` gives its stored result (when it has one) rather than the guess.
    keep_stored: bool,
    arrays: &'a Arrays,
    /// The whole result of each array formula worked out that fills more than its own cell.
    spilled: FxHashMap<CellKey, Rc<Vec<Vec<V>>>>,
    date_order: eval::DateOrder,
    done: FxHashMap<CellKey, V>,
    working: FxHashSet<CellKey>,
    /// The formulas being worked out, outermost first.
    path: Vec<CellKey>,
    /// The formulas each formula reads, as found while working them out (only filled when `record_reads`).
    reads: FxHashMap<CellKey, FxHashSet<CellKey>>,
    record_reads: bool,
    saw_cycle: bool,
    /// The sheet of the formula being worked out, innermost last.
    current: Vec<usize>,
    /// The cell where a chain of formulas got too deep to follow; nothing worked out on the
    /// way to it is kept.
    deep: Option<CellKey>,
    /// Each sheet's last used row and column, once asked for.
    extents: Vec<std::cell::OnceCell<Option<(u32, u32)>>>,
    lookup_caches: FxHashMap<(usize, u32, u32, u32, bool), LookupIndex>,
    /// Exact ranges already scanned once. A large range is indexed when asked about again, so a
    /// moving range filled down a sheet does not leave thousands of overlapping indexes behind.
    lookup_seen: FxHashSet<(usize, u32, u32, u32, bool)>,
    /// Cached criterion-range position indexes for repeated COUNTIF/SUMIF/AVERAGEIF.
    eq_agg_caches: FxHashMap<CritStart, CritIndex>,
    eq_agg_seen: FxHashSet<CritStart>,
    ranges: ranges::RangeCaches,
    /// What `lookup_caches`, `eq_agg_caches` and `ranges` hold together, under [`MAX_LOOKUP_ENTRIES`].
    lookup_entries: usize,
}

/// How many formulas deep one is worked out before [`Workbook::deep`] takes over. Each level
/// is a few stack frames, and a test thread or a browser has a small stack.
const MAX_DEPTH: usize = 200;

/// How many cells the indexes and totals of one pass may hold together.
const MAX_LOOKUP_ENTRIES: usize = 1_000_000;
const MAX_SEEN_RANGES: usize = 16_384;

fn repeated_range<K: Copy + Eq + std::hash::Hash>(seen: &mut FxHashSet<K>, key: K) -> bool {
    if seen.len() < MAX_SEEN_RANGES {
        !seen.insert(key)
    } else {
        seen.contains(&key)
    }
}

impl Workbook<'_> {
    fn sheet_index(&self, name: Option<&str>) -> Option<usize> {
        match name {
            None => self.current.last().copied(),
            Some(n) => {
                if n.is_ascii() {
                    if let Some(&i) = self.sheet_names.get(&n.to_ascii_lowercase()) {
                        return Some(i);
                    }
                }
                self.sheets.iter().position(|s| s.name.eq_ignore_ascii_case(n))
            }
        }
    }

    #[inline]
    fn is_active_formula(&self, key: &CellKey) -> bool {
        let key = match self.spill_anchor(key) {
            Some(anchor) => anchor,
            None => key,
        };
        self.formulas.contains_key(key) && self.active_subset.is_none_or(|sub| sub.contains(key))
    }

    /// The array formula that fills the cell at `key`, if one does (and it isn't the formula's own).
    #[inline]
    fn spill_anchor(&self, key: &CellKey) -> Option<&CellKey> {
        if self.arrays.children.is_empty() {
            None
        } else {
            self.arrays.children.get(key)
        }
    }

    /// The value at (dr, dc) of the array formula at `anchor`, already worked out: the element of
    /// its result, its one value repeated for a Ctrl+Shift+Enter formula that comes to one, or
    /// past the result's end blank (a dynamic array) or #N/A.
    fn spilled_value(&self, anchor: CellKey, dr: usize, dc: usize, dynamic: bool) -> V {
        match self.spilled.get(&anchor) {
            Some(rows) => {
                // A single row or column is repeated along the other way, as Excel spreads it.
                let (r, c) = (if rows.len() == 1 { 0 } else { dr }, if rows.first().map_or(0, Vec::len) == 1 { 0 } else { dc });
                match rows.get(r).and_then(|row| row.get(c)) {
                    Some(v) => v.clone(),
                    None if dynamic => V::Empty,
                    None => V::Err("#N/A"),
                }
            }
            None if dynamic => V::Empty,
            None => self.done.get(&anchor).cloned().unwrap_or(V::Empty),
        }
    }

    /// A cell an array formula fills: the formula's result there, worked out if it's in the pass.
    fn spill_cell(&mut self, key: CellKey, anchor: CellKey) -> V {
        let (s, r, c) = key;
        if !self.is_active_formula(&anchor) {
            if self.kept_before.is_some_and(|k| !k.is_empty() && k.contains(&anchor)) {
                self.keep_reader_of(&anchor);
            }
            return self.stored_v(s, r, c);
        }
        self.value(anchor.0, anchor.1, anchor.2);
        if self.deep.is_some() {
            return V::Empty;
        }
        if self.kept.contains(&anchor) && self.keeps_stored(&anchor) {
            return self.stored_v(s, r, c);
        }
        let Some(&((r0, _, c0, _), dynamic)) = self.arrays.anchors.get(&anchor) else { return self.stored_v(s, r, c) };
        match self.spilled_value(anchor, (r - r0) as usize, (c - c0) as usize, dynamic) {
            // A cell an array leaves blank reads as blank, like any empty cell.
            V::Empty => V::Empty,
            v => v,
        }
    }

    /// [`Self::keep_reader`], for reading a formula that keeps its own, unless that's [`Known::exact`].
    fn keep_reader_of(&mut self, key: &CellKey) {
        if !self.exact.is_some_and(|exact| exact.contains(key)) {
            self.keep_reader();
        }
    }

    /// Marks the formula being worked out as keeping its stored result. Not while a chain that
    /// went too deep is cut short: what's read then isn't what the formula reads.
    fn keep_reader(&mut self) {
        if self.deep.is_some() {
            return;
        }
        if let Some(&from) = self.path.last() {
            self.kept.insert(from);
        }
    }

    /// Whether a kept formula's cell shows its stored result: it has one, and the pass keeps them.
    fn keeps_stored(&self, key: &CellKey) -> bool {
        self.kept_result(key).is_some()
    }

    /// The stored result of a kept formula's cell, if [`Self::keeps_stored`].
    fn kept_result(&self, key: &CellKey) -> Option<V> {
        let cell = self.sheets[key.0].cell(CellRef::new(key.1, key.2)).filter(|_| self.keep_stored)?;
        if stored_blank(cell) {
            return Some(V::Text("".into()));
        }
        (!cell.value.is_empty()).then(|| V::from_value(&cell.value))
    }

    #[inline]
    fn stored_v(&self, s: usize, r: u32, c: u32) -> V {
        V::from_value(self.sheets[s].value(CellRef::new(r, c)))
    }

    fn value(&mut self, s: usize, r: u32, c: u32) -> V {
        let key = (s, r, c);
        if let Some(&anchor) = self.spill_anchor(&key) {
            return self.spill_cell(key, anchor);
        }
        if self.active_subset.is_some_and(|sub| !sub.contains(&key)) {
            if self.kept_before.is_some_and(|k| !k.is_empty() && k.contains(&key)) {
                self.keep_reader_of(&key);
            }
            return self.stored_v(s, r, c);
        }
        let Some(expr) = self.formulas.get(&key) else {
            return self.stored_v(s, r, c);
        };
        // A read made after a chain went too deep isn't a read: every cell answers Empty until
        // the formula is worked out again, which can take a branch it never really takes.
        if self.record_reads && self.deep.is_none() {
            if let Some(&from) = self.path.last() {
                self.reads.entry(from).or_default().insert(key);
            }
        }
        if let Some(v) = self.done.get(&key) {
            let v = v.clone();
            if !self.kept.is_empty() && self.kept.contains(&key) {
                self.keep_reader_of(&key);
            }
            return v;
        }
        if self.deep.is_some() {
            return V::Empty;
        }
        if !self.working.insert(key) {
            // A circular reference, found in `reads` afterwards.
            self.saw_cycle = true;
            return V::Num(0.0);
        }
        if self.working.len() > MAX_DEPTH || eval::depth() >= 64 {
            // Not a loop by itself: `work_out_keys` notes one if the chain comes back here.
            self.working.remove(&key);
            self.deep = Some(key);
            return V::Empty;
        }
        let expr = Rc::clone(expr);
        self.path.push(key);
        self.current.push(s);
        let prev_deferred = crate::view::on_demand::take_deferred_call();
        let v = eval::eval_cell(&expr, self);
        let hit_deferred = crate::view::on_demand::take_deferred_call();
        if hit_deferred {
            self.deferred.insert(key);
        }
        if prev_deferred || hit_deferred {
            crate::view::on_demand::mark_deferred_call();
        }
        self.current.pop();
        self.path.pop();
        self.working.remove(&key);
        if self.deep.is_some() {
            return V::Empty;
        }
        // A formula's result is a single value; an array formula shows its first, and keeps the
        // rest for the other cells it fills. A formula is never blank: one that comes to a blank
        // cell is 0, as in Excel.
        let v = match v {
            V::Range(rows) if self.past_the_edge(&key, &rows) => V::Err("#SPILL!"),
            V::Range(mut rows) => {
                self.trim_whole(&key, &mut rows);
                let first = rows.first().and_then(|r| r.first()).cloned().unwrap_or(V::Empty);
                let many = rows.len() > 1 || rows.first().is_some_and(|r| r.len() > 1);
                let fills = |&((r0, r1, c0, c1), dynamic): &(calc::Rect, bool)| (r0, c0) != (r1, c1) || dynamic && many;
                if self.arrays.anchors.get(&key).is_some_and(fills) {
                    rows.iter_mut().flatten().filter(|v| matches!(v, V::Empty)).for_each(|v| *v = V::Num(0.0));
                    self.spilled.insert(key, Rc::new(rows));
                }
                if many && self.blocked.is_some_and(|b| b.contains_key(&key)) {
                    V::Err("#SPILL!")
                } else {
                    first
                }
            }
            v => v,
        };
        let v = if matches!(v, V::Empty) { V::Num(0.0) } else { v };
        // A formula Writan can't work out gives what the file says it came to, and so does
        // every formula that reads it: a guess would spread.
        let v = if !self.kept.is_empty() && self.kept.contains(&key) {
            self.keep_reader_of(&key);
            self.kept_result(&key).unwrap_or(v)
        } else {
            v
        };
        self.done.insert(key, v.clone());
        v
    }
}

impl Book for Workbook<'_> {
    fn cell(&mut self, sheet: Option<&str>, row: u32, col: u32) -> V {
        match self.sheet_index(sheet) {
            Some(s) => self.value(s, row, col),
            None => V::Err("#REF!"),
        }
    }

    fn extent(&self, sheet: Option<&str>, whole: (bool, u32, u32)) -> Option<(u32, u32)> {
        let s = self.sheet_index(sheet)?;
        if let Some(key) = self.path.last() {
            if let Some((row, col)) = self.whole_extent(key, Some((s, whole.0, whole.1, whole.2))) {
                return Some(((row + REST).min(MAX_ROWS - 1), (col + REST).min(MAX_COLS - 1)));
            }
            if let Some(sheets) = self.across.and_then(|across| across.get(key)) {
                let used = sheets.iter().filter_map(|&s| self.used(s));
                return used.reduce(|a, b| (a.0.max(b.0), a.1.max(b.1)));
            }
        }
        self.used(s)
    }

    fn name(&self, sheet: Option<&str>, name: &str) -> Option<Expr> {
        let home = self.sheet_index(sheet);
        if sheet.is_some() && home.is_none() {
            return Some(Expr::Error("#REF!".into()));
        }
        let place = |home: usize| self.places.get_or_init(|| view::names::places(self.doc)).get(home).copied().flatten();
        let idx = find_name(self.names, home, name, place)?;
        self.parsed_names.get(idx)?.get_or_init(|| Some(parse_formula(&self.names[idx].formula))).clone()
    }

    fn table(&self, reference: &TableReference) -> Option<Result<Vec<Reference>, &'static str>> {
        let here = self.path.last().map(|&(sheet, row, col)| (sheet, CellRef::new(row, col)));
        Some(Table::find(self.tables, reference.table.as_deref(), here)?.resolve(reference, here))
    }

    fn date_system(&self) -> DateSystem {
        self.date_system
    }

    fn now(&self) -> Option<f64> {
        self.now
    }

    fn unsupported(&mut self) {
        self.keep_reader();
    }

    fn here(&self) -> Option<(u32, u32)> {
        self.path.last().map(|&(_, r, c)| (r, c))
    }

    fn array_formula(&self) -> bool {
        self.path.last().is_some_and(|k| self.arrays.anchors.contains_key(k))
    }

    fn spill(&self, sheet: Option<&str>, row: u32, col: u32) -> Option<(u32, u32, u32, u32)> {
        let s = self.sheet_index(sheet)?;
        self.arrays.anchors.get(&(s, row, col)).map(|&(range, _)| range)
    }

    fn date_order(&self) -> eval::DateOrder {
        self.date_order
    }

    fn formula(&mut self, sheet: Option<&str>, row: u32, col: u32) -> Option<String> {
        formula(self.doc, self.sheet_index(sheet)?, CellRef::new(row, col))
    }

    fn hides_formula(&self, sheet: Option<&str>, row: u32, col: u32) -> bool {
        self.sheet_index(sheet).is_some_and(|s| view::protect::hides_formula(self.doc, s, CellRef::new(row, col)))
    }

    fn hidden_rows(&mut self, sheet: Option<&str>, r0: u32, r1: u32, by_hand: bool) -> std::collections::HashSet<u32> {
        let Some(s) = self.sheet_index(sheet) else { return Default::default() };
        let doc = self.doc;
        let rows = self.hidden.entry(s).or_insert_with(|| view::filter::hidden(doc, &self.sheets[s]));
        rows.iter().filter(|(row, filtered)| (r0..=r1).contains(row) && (by_hand || *filtered)).map(|(row, _)| *row).collect()
    }

    fn is_total(&mut self, sheet: Option<&str>, row: u32, col: u32) -> bool {
        let Some(s) = self.sheet_index(sheet) else { return false };
        let has = |e: &Expr| {
            let mut stack = vec![e];
            while let Some(e) = stack.pop() {
                match e {
                    Expr::Call(name, _) if name == "SUBTOTAL" || name == "AGGREGATE" => return true,
                    Expr::Call(_, args) => stack.extend(args),
                    Expr::Neg(e) | Expr::Percent(e) => stack.push(e),
                    Expr::Binary(_, a, b) => stack.extend([&**a, &**b]),
                    _ => {}
                }
            }
            false
        };
        self.formulas.get(&(s, row, col)).is_some_and(|e| has(e))
    }

    fn sheet_place(&self, sheet: Option<&str>) -> Option<(usize, usize)> {
        Some((self.sheet_index(sheet)?, self.sheets.len()))
    }

    fn cell_look(&mut self, sheet: Option<&str>, row: u32, col: u32) -> Option<eval::CellLook> {
        let s = self.sheet_index(sheet)?;
        let f = format_of(self.doc, s, CellRef::new(row, col));
        let width = column_width(self.doc, s, col);
        let (width, usual_width) = (width.unwrap_or(8.43), width.is_none());
        Some(eval::CellLook { format: f.number_format, align: f.alignment.horizontal, locked: f.locked, width, usual_width })
    }

    fn pivot(
        &mut self,
        sheet: Option<&str>,
        at: (u32, u32),
        field: &str,
        items: &[(String, V)],
    ) -> std::result::Result<Vec<(u32, u32)>, &'static str> {
        let s = self.sheet_index(sheet).ok_or("#REF!")?;
        pivots::find(self.doc, s, at, field, items).ok_or("#REF!")
    }

    fn block(&mut self, sheet: Option<&str>, r0: u32, r1: u32, c0: u32, c1: u32) -> Option<Vec<Vec<V>>> {
        // A range inside one array formula's result reads from the result.
        if self.arrays.children.is_empty() || self.deep.is_some() {
            return None;
        }
        let s = self.sheet_index(sheet)?;
        let first = (s, r0, c0);
        let anchor = match self.spill_anchor(&first) {
            Some(&a) => a,
            None if self.arrays.anchors.contains_key(&first) => first,
            None => return None,
        };
        let &((ar0, ar1, ac0, ac1), dynamic) = self.arrays.anchors.get(&anchor)?;
        if r1 > ar1 || c1 > ac1 || !self.is_active_formula(&anchor) {
            return None;
        }
        let own = self.value(anchor.0, anchor.1, anchor.2);
        if self.deep.is_some() || (self.kept.contains(&anchor) && self.keeps_stored(&anchor)) {
            return None;
        }
        Some(
            (r0..=r1)
                .map(|r| {
                    (c0..=c1)
                        .map(|c| {
                            if (r, c) == (anchor.1, anchor.2) {
                                own.clone()
                            } else {
                                self.spilled_value(anchor, (r - ar0) as usize, (c - ac0) as usize, dynamic)
                            }
                        })
                        .collect()
                })
                .collect(),
        )
    }

    fn visit_range(
        &mut self,
        sheet: Option<&str>,
        r0: u32,
        r1: u32,
        c0: u32,
        c1: u32,
        visit: &mut dyn FnMut(u32, u32, V) -> Result<(), &'static str>,
    ) -> Option<Result<u64, &'static str>> {
        let si = match self.sheet_index(sheet) {
            Some(s) => s,
            None => return Some(Err("#REF!")),
        };
        Some(self.visit_cells(si, r0, r1, c0, c1, visit))
    }

    fn tally(&mut self, range: eval::Bounds<'_>, kind: eval::TallyKind) -> Option<Result<eval::Tally, &'static str>> {
        self.tally_range(range, kind)
    }

    fn sorted_numbers(&mut self, range: eval::Bounds<'_>) -> Option<Result<Rc<[f64]>, &'static str>> {
        self.sorted_range(range)
    }

    fn approximate(&mut self, range: eval::Bounds<'_>, across: bool, key: &V, up: bool) -> Option<Option<usize>> {
        self.step_match(range, across, key, up)
    }

    fn exact_lookup(
        &mut self,
        sheet: Option<&str>,
        r0: u32,
        r1: u32,
        c0: u32,
        c1: u32,
        horizontal: bool,
        key: &V,
        allow_wildcards: bool,
        propagate_err: bool,
    ) -> Option<Result<Option<usize>, &'static str>> {
        if allow_wildcards {
            if let V::Text(k) = key {
                if k.contains(['*', '?', '~']) {
                    return None;
                }
            }
        }
        let Some(lk) = LookupKey::from_v(key) else {
            return Some(Ok(None));
        };
        let si = match self.sheet_index(sheet) {
            Some(s) => s,
            None => return Some(Err("#REF!")),
        };
        let (cache_key, len) =
            if horizontal { ((si, c0, c1, r0, true), (c1 - c0 + 1) as usize) } else { ((si, r0, r1, c0, false), (r1 - r0 + 1) as usize) };
        if !self.lookup_caches.contains_key(&cache_key) {
            let mut map = FxHashMap::default();
            let mut deps = Vec::new();
            let mut hit_working = false;
            let mut first_err: Option<(usize, &'static str)> = None;
            let mut kept = false;
            // Sheets are sparse, so even a full column is scanned through its stored cells. Blank
            // slots all have the same lookup key; only the first can ever be found, as `or_insert`
            // keeps the earliest match.
            let mut first_empty = None;
            let mut next_position = 0usize;
            let mut note_position = |position: usize, filled: bool| {
                if first_empty.is_none() && position > next_position {
                    first_empty = Some(next_position);
                }
                if filled {
                    next_position = position + 1;
                } else if first_empty.is_none() && position == next_position {
                    first_empty = Some(position);
                }
            };
            if horizontal {
                let row_index = self.sheets[si].rows.binary_search_by_key(&r0, |row| row.index);
                if let Ok(ri) = row_index {
                    let cell_len = self.sheets[si].rows[ri].cells.len();
                    let mut ci = self.sheets[si].rows[ri].cells.partition_point(|cell| cell.col < c0);
                    while ci < cell_len {
                        let cc = self.sheets[si].rows[ri].cells[ci].col;
                        if cc > c1 {
                            break;
                        }
                        let i = (cc - c0) as usize;
                        note_position(i, true);
                        if self.working.contains(&(si, r0, cc)) {
                            hit_working = true;
                        }
                        if self.is_active_formula(&(si, r0, cc)) {
                            deps.push((si, r0, cc));
                        }
                        let (v, keeps) = self.noting_kept(|book| book.value(si, r0, cc));
                        kept |= keeps;
                        if let V::Err(e) = v {
                            if first_err.is_none() {
                                first_err = Some((i, e));
                            }
                        } else if let Some(item_key) = LookupKey::from_v(&v) {
                            map.entry(item_key).or_insert(i);
                        }
                        ci += 1;
                    }
                }
            } else {
                let row_len = self.sheets[si].rows.len();
                let mut ri = self.sheets[si].rows.partition_point(|row| row.index < r0);
                while ri < row_len {
                    let rr = self.sheets[si].rows[ri].index;
                    if rr > r1 {
                        break;
                    }
                    let i = (rr - r0) as usize;
                    let filled = self.sheets[si].rows[ri].cells.binary_search_by_key(&c0, |cell| cell.col).is_ok();
                    note_position(i, filled);
                    if filled {
                        if self.working.contains(&(si, rr, c0)) {
                            hit_working = true;
                        }
                        if self.is_active_formula(&(si, rr, c0)) {
                            deps.push((si, rr, c0));
                        }
                        let (v, keeps) = self.noting_kept(|book| book.value(si, rr, c0));
                        kept |= keeps;
                        if let V::Err(e) = v {
                            if first_err.is_none() {
                                first_err = Some((i, e));
                            }
                        } else if let Some(item_key) = LookupKey::from_v(&v) {
                            map.entry(item_key).or_insert(i);
                        }
                    }
                    ri += 1;
                }
            }
            if first_empty.is_none() && next_position < len {
                first_empty = Some(next_position);
            }
            // A stored blank (a formatted cell with no value) may already be in the map from the
            // scan; an untouched blank before it is the first match.
            if let Some(i) = first_empty {
                map.entry(LookupKey::Empty).and_modify(|at| *at = (*at).min(i)).or_insert(i);
            }
            let answer = |map: &FxHashMap<LookupKey, usize>, first_err: Option<(usize, &'static str)>| {
                let found = map.get(&lk).copied();
                if propagate_err {
                    if let Some((ei, err)) = first_err {
                        if found.is_none_or(|fi| ei < fi) {
                            return Err(err);
                        }
                    }
                }
                Ok(found)
            };
            if kept {
                self.keep_reader();
            }
            // A cell still being worked out, or one past the depth limit (answered Empty for now,
            // worked out properly on the retry), would leave a wrong index behind: use it once.
            if hit_working || self.deep.is_some() {
                self.saw_cycle |= hit_working;
                return Some(answer(&map, first_err));
            }
            let entries = 1 + map.len() + deps.len();
            let repeated = repeated_range(&mut self.lookup_seen, cache_key);
            let fits = self.room_for(entries);
            // Small indexes are cheap enough to keep at once. A large one is kept when its exact
            // range comes back: repeated full-column lookups still hit, while moving ranges filled
            // down a sheet scan sparsely instead of accumulating overlapping copies.
            if (entries <= 4096 || repeated) && fits {
                self.lookup_entries += entries;
                self.lookup_caches.insert(cache_key, LookupIndex { map, deps, first_err, kept });
            } else {
                return Some(answer(&map, first_err));
            }
        }
        if self.lookup_caches[&cache_key].kept {
            self.keep_reader();
        }
        let index = &self.lookup_caches[&cache_key];
        if self.record_reads && self.deep.is_none() && !index.deps.is_empty() {
            if let Some(&from) = self.path.last() {
                self.reads.entry(from).or_default().extend(index.deps.iter().copied());
            }
        }
        let found = index.map.get(&lk).copied();
        if propagate_err {
            if let Some((ei, err)) = index.first_err {
                if found.is_none_or(|fi| ei < fi) {
                    return Some(Err(err));
                }
            }
        }
        Some(Ok(found))
    }

    fn eq_offsets(&mut self, (sheet, r0, r1, c0, c1): eval::Bounds<'_>, key: &V, earlier: &[eval::Bounds<'_>]) -> Option<Vec<(u32, u32)>> {
        let key = LookupKey::from_v(key)?;
        let range = (self.sheet_index(sheet)?, r0, r1, c0, c1);
        // Reordering must neither skip a dependency on a kept cell nor introduce
        // one on an excluded row. Check the same bounded indexes on later calls.
        for &(s, a, b, c, d) in earlier {
            let prior = (self.sheet_index(s)?, a, b, c, d);
            self.criterion_index(prior, false)?;
        }
        Some(self.criterion_index(range, earlier.is_empty())?.offsets(&key, r1 - r0))
    }

    fn eq_aggregate(
        &mut self,
        crit_sheet: Option<&str>,
        cr0: u32,
        cr1: u32,
        cc0: u32,
        cc1: u32,
        sum_range: Option<(Option<&str>, u32, u32, u32, u32)>,
        key: &V,
    ) -> Option<Result<(u64, f64, usize), &'static str>> {
        let Some(lk) = LookupKey::from_v(key) else {
            return Some(Ok((0, 0.0, 0)));
        };
        let csi = self.sheet_index(crit_sheet)?;
        let resolved_sum = match sum_range {
            None => None,
            Some((ss, vr0, vr1, vc0, vc1)) => Some((self.sheet_index(ss)?, vr0, vr1, vc0, vc1)),
        };
        let hits = self.criterion_index((csi, cr0, cr1, cc0, cc1), true)?.hits(&lk, cr1 - cr0);
        let count = hits.len();
        let Some((vsi, vr0, vr1, vc0, vc1)) = resolved_sum else {
            let numbers = if matches!(lk, LookupKey::Num(_)) { count } else { 0 };
            return Some(Ok((count as u64, hits.last().map_or(0.0, |h| h.sum), numbers)));
        };
        // Only evaluate sum_range cells for the rows matching `lk` so unrelated rows
        // (e.g. B1=SUMIF(A1:A2,"x",B1:B2) where A1="y") never trigger false circularity.
        let start = (csi, cr0, cc0, cc1);
        let clipped = vr1 - vr0 < cr1 - cr0 || vc1 - vc0 < cc1 - cc0;
        let sum_key = ((vsi, vr0, vc0, clipped.then_some((vr1 - vr0, vc1 - vc0))), lk);
        let index = &self.eq_agg_caches[&start];
        // Carry on from the most matches already added up.
        let ends = index.sums.get(&sum_key).map_or(&[][..], Vec::as_slice);
        let mut end = ends[..ends.partition_point(|e| e.hits <= count)].last().copied().unwrap_or_default();
        let added = end.hits;
        let first = if self.record_reads { 0 } else { added };
        let cells: Vec<CellKey> = index.hits(&sum_key.1, cr1 - cr0)[first..].iter().map(|h| (vsi, vr0 + h.dr, vc0 + h.dc)).collect();
        let mut hit_working = false;
        let ((), kept) = self.noting_kept(|book| {
            for (i, cell) in cells.into_iter().enumerate().filter(|&(_, (_, r, c))| r <= vr1 && c <= vc1) {
                if first + i < added {
                    book.note_read(cell);
                    continue;
                }
                hit_working |= book.working.contains(&cell);
                if let V::Num(n) = book.value(cell.0, cell.1, cell.2) {
                    end.sum += n;
                    end.num_count += 1;
                }
            }
        });
        end.kept |= kept;
        end.hits = count;
        if count > added && !hit_working && self.deep.is_none() && self.room_for(1) {
            self.lookup_entries += 1;
            if let Some(index) = self.eq_agg_caches.get_mut(&start) {
                let ends = index.sums.entry(sum_key).or_default();
                let at = ends.partition_point(|e| e.hits < count);
                ends.insert(at, end);
            }
        }
        if end.kept {
            self.keep_reader();
        }
        Some(Ok((count as u64, end.sum, end.num_count)))
    }
}

/// How many blank lines stand for the rest of the sheet when a dynamic array reads whole columns or
/// rows: `=UNIQUE(A:A)` has a 0 for them.
const REST: u32 = 1;

/// What names stand for, for [`Workbook::follows`].
#[derive(Default)]
struct Follows {
    lets: Vec<(String, (bool, bool))>,
    known: HashMap<String, (bool, bool)>,
}

/// Which whole columns (`true`) or rows of which sheets each dynamic array reads. They go as far as
/// those are used, not as far as the sheet is: what the array fills would make the sheet longer, and
/// the array with it, and nothing else on the sheet is read.
struct WholeLines {
    reads: FxHashMap<CellKey, Vec<Lines>>,
    /// How far each is used.
    ends: std::cell::RefCell<FxHashMap<Lines, u32>>,
}

/// A sheet, whether it's columns, and the first and last.
type Lines = (usize, bool, u32, u32);

impl WholeLines {
    fn new(book: &Workbook<'_>) -> WholeLines {
        let mut reads = FxHashMap::default();
        for (&key, _) in book.arrays.anchors.iter().filter(|(_, (_, dynamic))| *dynamic) {
            let mut lines = Vec::new();
            let mut followed = Vec::new();
            let mut stack: Vec<Expr> = book.formulas.get(&key).map(|e| (**e).clone()).into_iter().collect();
            while let Some(e) = stack.pop() {
                match &e {
                    Expr::Ref(formula::Reference { sheet, start, end: Some(end) }) => {
                        let Some(s) = sheet.as_ref().map_or(Some(key.0), |s| book.sheet_names.get(&s.to_ascii_lowercase()).copied()) else {
                            continue;
                        };
                        if let ((None, Some(a)), (None, Some(b))) = ((start.row, start.col), (end.row, end.col)) {
                            lines.push((s, true, a.min(b), a.max(b)));
                        } else if let ((Some(a), None), (Some(b), None)) = ((start.row, start.col), (end.row, end.col)) {
                            lines.push((s, false, a.min(b), a.max(b)));
                        }
                    }
                    Expr::Name(on, name) if !followed.contains(name) => {
                        stack.extend(book.name(on.as_deref(), name));
                        followed.push(name.clone());
                    }
                    Expr::Neg(e) | Expr::Percent(e) => stack.push((**e).clone()),
                    Expr::Binary(_, a, b) => stack.extend([(**a).clone(), (**b).clone()]),
                    Expr::Call(_, args) => stack.extend(args.iter().cloned()),
                    _ => {}
                }
            }
            if !lines.is_empty() {
                reads.insert(key, lines);
            }
        }
        WholeLines { reads, ends: Default::default() }
    }

    /// The last row (or column) with something in it.
    fn end(&self, lines: Lines, sheets: &[Sheet]) -> u32 {
        *self.ends.borrow_mut().entry(lines).or_insert_with(|| {
            let (sheet, columns, a, b) = lines;
            let rows = sheets.get(sheet).map_or(&[][..], |s| &s.rows);
            let holds = |c: &SheetCell| !c.value.is_empty() || cell_has_formula(c);
            if columns {
                let used = |r: &&office_core::model::SheetRow| {
                    let cells = &r.cells[r.cells.partition_point(|c| c.col < a)..];
                    cells.iter().take_while(|c| c.col <= b).any(holds)
                };
                rows.iter().rev().find(used).map_or(0, |r| r.index)
            } else {
                let read = rows.iter().filter(|r| (a..=b).contains(&r.index));
                read.filter_map(|r| r.cells.iter().rev().find(|c| holds(c)).map(|c| c.col)).max().unwrap_or(0)
            }
        })
    }
}

impl Workbook<'_> {
    /// The last row and column a sheet uses.
    fn used(&self, s: usize) -> Option<(u32, u32)> {
        // The sheets don't change while formulas are worked out, so each is measured once.
        *self.extents.get(s)?.get_or_init(|| self.sheets[s].used_range().map(|u| (u.end.row, u.end.col)))
    }

    /// The last row and column of the whole ones the dynamic array at `key` reads, if it's one that
    /// does, `also` among them.
    fn whole_extent(&self, key: &CellKey, also: Option<Lines>) -> Option<(u32, u32)> {
        if !self.arrays.anchors.get(key).is_some_and(|(_, dynamic)| *dynamic) {
            return None;
        }
        let whole = self.whole.get_or_init(|| WholeLines::new(self));
        let reads = whole.reads.get(key).map_or(&[][..], |reads| reads);
        if reads.is_empty() && also.is_none() {
            return None;
        }
        let end = |columns: bool| {
            let read = reads.iter().copied().chain(also).filter(|lines| lines.1 == columns);
            read.map(|lines| whole.end(lines, self.sheets)).max().unwrap_or(0)
        };
        Some((end(true), end(false)))
    }

    /// Whether a formula comes to as many rows as a whole column has, and as many columns as a whole
    /// row: `=A:A*2` does, and `=SUM(A:A)` or `=FILTER(A:A,B:B>1)` don't. `names` are LET's and the workbook's.
    fn follows(&self, e: &Expr, names: &mut Follows, depth: usize) -> (bool, bool) {
        let any = |a: (bool, bool), b: (bool, bool)| (a.0 || b.0, a.1 || b.1);
        if depth > 64 {
            return (false, false);
        }
        let of = |e: &Expr, names: &mut Follows| self.follows(e, names, depth + 1);
        match e {
            Expr::Ref(r) if r.end.is_some() => (r.start.row.is_none(), r.start.col.is_none()),
            Expr::Neg(e) | Expr::Percent(e) => of(e, names),
            Expr::Binary(formula::Op::Range | formula::Op::Intersect | formula::Op::Union, ..) => (false, false),
            Expr::Binary(_, a, b) => any(of(a, names), of(b, names)),
            Expr::Name(on, name) => match names.lets.iter().rev().find(|(n, _)| on.is_none() && n.eq_ignore_ascii_case(name)) {
                Some((_, known)) => *known,
                None => {
                    if let Some(known) = names.known.get(name) {
                        return *known;
                    }
                    // Until it's known, for one that's in itself.
                    names.known.insert(name.clone(), (false, false));
                    let lets = std::mem::take(&mut names.lets);
                    let known = Book::name(self, on.as_deref(), name).map_or((false, false), |e| of(&e, names));
                    names.lets = lets;
                    names.known.insert(name.clone(), known);
                    known
                }
            },
            Expr::Call(name, args) => {
                let first = |names: &mut Follows| args.first().map_or((false, false), |a| self.follows(a, names, depth + 1));
                let given = |i: usize| args.get(i).is_some_and(|a| !matches!(a, Expr::Missing | Expr::Number(0.0)));
                match name.as_str() {
                    "LET" => {
                        let before = names.lets.len();
                        for pair in args.as_chunks::<2>().0.iter().filter(|_| args.len() % 2 == 1) {
                            if let Expr::Name(None, name) = &pair[0] {
                                let known = of(&pair[1], names);
                                names.lets.push((name.clone(), known));
                            }
                        }
                        let last = args.last().map_or((false, false), |e| of(e, names));
                        names.lets.truncate(before);
                        last
                    }
                    "TRANSPOSE" => {
                        let (long, wide) = first(names);
                        (wide, long)
                    }
                    // Only a part, by rows or by columns.
                    "TAKE" | "DROP" | "INDEX" => {
                        let (long, wide) = first(names);
                        (long && !given(1), wide && !given(2))
                    }
                    "CHOOSECOLS" => (first(names).0, false),
                    "CHOOSEROWS" => (false, first(names).1),
                    "SORT" | "SORTBY" | "SCAN" | "N" | "T" => first(names),
                    // `COLUMN(B:B)` is one number.
                    "BYROW" | "ROW" => (first(names).0, false),
                    "BYCOL" | "COLUMN" => (false, first(names).1),
                    // As long and as wide as told, if it is.
                    "OFFSET" => {
                        let (long, wide) = first(names);
                        (long && !given(3), wide && !given(4))
                    }
                    "HSTACK" | "VSTACK" | "MAP" | "IF" | "IFS" | "SWITCH" | "CHOOSE" | "IFERROR" | "IFNA" => {
                        args.iter().fold((false, false), |known, a| any(known, of(a, names)))
                    }
                    "SINGLE" => (false, false),
                    // One for each of what's in an argument that's a single value.
                    name => match functions::find(name) {
                        Some(f) if !f.gives_array() => {
                            let lifted = args.iter().enumerate().filter(|(i, _)| f.param(*i) == b's');
                            lifted.fold((false, false), |known, (_, a)| any(known, of(a, names)))
                        }
                        _ => (false, false),
                    },
                }
            }
            _ => (false, false),
        }
    }

    /// Whether an array's result is as long as whole columns are, or as wide as whole rows.
    fn as_long(&self, key: &CellKey, rows: &[Vec<V>]) -> (bool, bool) {
        let wide = rows.first().map_or(0, Vec::len);
        if rows.len() < 2 && wide < 2 {
            return (false, false);
        }
        let Some((row, col)) = self.whole_extent(key, None) else { return (false, false) };
        let (long, across) = (rows.len() as u32 == row + 1 + REST, wide as u32 == col + 1 + REST);
        if !long && !across {
            return (false, false);
        }
        let follows = self.formulas.get(key).map_or((false, false), |e| self.follows(e, &mut Follows::default(), 0));
        (long && follows.0, across && follows.1)
    }

    /// Whether an array as long as the sheet starts further down, as `=A:A` in E2 does.
    fn past_the_edge(&self, key: &CellKey, rows: &[Vec<V>]) -> bool {
        let (long, wide) = self.as_long(key, rows);
        long && key.1 > 0 || wide && key.2 > 0
    }

    /// Takes what stands for the rest of the sheet off an array as long as it.
    fn trim_whole(&self, key: &CellKey, rows: &mut Vec<Vec<V>>) {
        let (long, wide) = self.as_long(key, rows);
        if long {
            rows.truncate(rows.len() - REST as usize);
        }
        if wide {
            rows.iter_mut().for_each(|r| r.truncate(r.len() - REST as usize));
        }
    }

    /// A stored cell as a formula reads it in a range.
    fn read_cell(&mut self, key: CellKey, cell: &SheetCell) -> V {
        if self.is_active_formula(&key) {
            return self.value(key.0, key.1, key.2);
        }
        if self.kept_before.is_some_and(|k| !k.is_empty() && k.contains(&key)) {
            self.keep_reader_of(&key);
        }
        V::from_value(&cell.value)
    }

    /// Visits the stored cells of a range in reading order, until `visit` gives an error.
    fn visit_cells(
        &mut self,
        si: usize,
        r0: u32,
        r1: u32,
        c0: u32,
        c1: u32,
        visit: &mut dyn FnMut(u32, u32, V) -> Result<(), &'static str>,
    ) -> Result<u64, &'static str> {
        let rows = &self.sheets[si].rows;
        let mut visited = 0u64;
        for row in rows[rows.partition_point(|row| row.index < r0)..].iter().take_while(|row| row.index <= r1) {
            for cell in row.cells[row.cells.partition_point(|c| c.col < c0)..].iter().take_while(|c| c.col <= c1) {
                let v = self.read_cell((si, row.index, cell.col), cell);
                visited += 1;
                visit(row.index, cell.col, v)?;
            }
        }
        Ok(visited)
    }

    /// Notes that the formula being worked out reads the cell at `key`, whose value is known.
    fn note_read(&mut self, key: CellKey) {
        let key = self.spill_anchor(&key).copied().unwrap_or(key);
        if self.record_reads && self.deep.is_none() && self.is_active_formula(&key) {
            if let Some(&from) = self.path.last() {
                self.reads.entry(from).or_default().insert(key);
            }
        }
    }

    /// The index of the criterion ranges that start as this one does, covering at least this one.
    fn criterion_index(&mut self, (csi, cr0, cr1, cc0, cc1): CritRangeKey, allow_formula_reads: bool) -> Option<&CritIndex> {
        if ranges::plain() {
            return None;
        }
        let start = (csi, cr0, cc0, cc1);
        if self.eq_agg_caches.get(&start).is_none_or(|index| index.next_row <= cr1) {
            if !self.eq_agg_caches.contains_key(&start) {
                if !self.room_for(1) || (cr1 - cr0 > 4096 && !repeated_range(&mut self.eq_agg_seen, start)) {
                    return None;
                }
                self.lookup_entries += 1;
            }
            let mut index = self.eq_agg_caches.remove(&start).unwrap_or_else(|| CritIndex { next_row: cr0, ..CritIndex::default() });
            let covered = self.index_rows(&mut index, start, cr1, allow_formula_reads);
            self.eq_agg_caches.insert(start, index);
            covered?;
        }
        let index = &self.eq_agg_caches[&start];
        let kept = index.kept_from.is_some_and(|row| row <= cr1);
        if !allow_formula_reads && (kept || !index.deps_to(cr1).is_empty()) {
            return None;
        }
        let deps = if self.record_reads { index.deps_to(cr1).to_vec() } else { Vec::new() };
        for dep in deps {
            self.note_read(dep);
        }
        if kept {
            self.keep_reader();
        }
        Some(&self.eq_agg_caches[&start])
    }

    /// Adds the rows up to `last_row` to `index`, or stops at one that can't be indexed now.
    fn index_rows(&mut self, index: &mut CritIndex, start: CritStart, last_row: u32, allow_formula_reads: bool) -> Option<()> {
        let (si, r0, c0, c1) = start;
        let rows = &self.sheets[si].rows;
        let mut deps = Vec::new();
        for row in rows[rows.partition_point(|row| row.index < index.next_row)..].iter().take_while(|row| row.index <= last_row) {
            let cells = &row.cells[row.cells.partition_point(|c| c.col < c0)..];
            let cells = &cells[..cells.partition_point(|c| c.col <= c1)];
            deps.clear();
            for cell in cells {
                let key = (si, row.index, cell.col);
                if self.working.contains(&key) || (!allow_formula_reads && self.is_active_formula(&key)) {
                    return None;
                }
                if self.is_active_formula(&key) {
                    deps.push(key);
                }
            }
            // A value and its key, and the formulas.
            let entries = 2 * cells.len() + deps.len();
            let mut kept = false;
            if !deps.is_empty() {
                // Working out the row's formulas can use the index of the rows above, so it goes back meanwhile.
                self.eq_agg_caches.insert(start, std::mem::take(index));
                ((), kept) = self.noting_kept(|book| deps.iter().for_each(|&(s, r, c)| drop(book.value(s, r, c))));
                *index = self.eq_agg_caches.remove(&start)?;
            }
            if self.deep.is_some() || !self.room_for(entries) {
                return None;
            }
            // Only a circular reference has the row indexed already.
            if index.next_row > row.index {
                continue;
            }
            let ((), keeps) = self.noting_kept(|book| {
                for cell in cells {
                    let value = book.read_cell((si, row.index, cell.col), cell);
                    index.push(row.index - r0, cell.col - c0, &value);
                }
            });
            kept |= keeps;
            index.deps.extend_from_slice(&deps);
            if kept && index.kept_from.is_none() {
                index.kept_from = Some(row.index);
            }
            index.next_row = row.index + 1;
            self.lookup_entries += entries;
        }
        index.next_row = index.next_row.max(last_row + 1);
        Some(())
    }
}

// ---- the workbook ----

/// The workbook's defined names.
pub fn names(doc: &Document) -> &[DefinedName] {
    excel(doc).map(|x| x.names.as_slice()).unwrap_or(&[])
}

/// What [`DefinedName::sheet`] counts from for a name made here: where its sheet is now, after this.
pub(crate) const NEW_SHEET: usize = 1 << 20;

/// Which of `names` a formula means by `name` on the sheet `home`: the sheet's own before the workbook's. `place` says
/// which sheet of the file as it was opened a sheet is, and is only asked for a name that's one sheet's own.
pub(crate) fn find_name(
    names: &[DefinedName],
    home: Option<usize>,
    name: &str,
    place: impl FnOnce(usize) -> Option<usize>,
) -> Option<usize> {
    let on = |sheet: Option<usize>| names.iter().position(|n| n.sheet == sheet && n.name.eq_ignore_ascii_case(name));
    let home = home.filter(|_| names.iter().any(|n| n.sheet.is_some() && n.name.eq_ignore_ascii_case(name)));
    home.and_then(|home| on(Some(NEW_SHEET + home)).or_else(|| on(Some(place(home)?)))).or_else(|| on(None))
}

/// [`find_name`] for one name of the workbook's.
pub(crate) fn name_on(doc: &Document, home: usize, name: &str) -> Option<usize> {
    find_name(names(doc), Some(home), name, |home| view::names::places(doc).get(home).copied().flatten())
}

/// A column's width in characters of the default font, if the sheet sets one.
pub fn column_width(doc: &Document, sheet_index: usize, col: u32) -> Option<f64> {
    let target = col.checked_add(1)?;
    let cols = sheet(doc, sheet_index)?.origin.get()?.child(ns::X, "cols")?;
    cols.children_named(ns::X, "col")
        .find(|c| {
            let n = |k: &str| c.attr(k).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
            (n("min")..=n("max")).contains(&target)
        })
        .and_then(|c| c.attr("width"))
        .and_then(|w| w.parse::<f64>().ok())
        .filter(|w| w.is_finite() && *w >= 0.0)
}

/// The children of `worksheet` before `cols`, for putting a new `cols` in its place.
const BEFORE_COLS: &[&[&str]] = &[&["sheetPr"], &["dimension"], &["sheetViews"], &["sheetFormatPr"], &["cols"], &["sheetData"]];

/// Sets a column's width (in characters), or clears it for `None`.
pub fn set_column_width(doc: &mut Document, sheet_index: usize, col: u32, width: Option<f64>) {
    let Some(n) = col.checked_add(1) else { return };
    let Some(s) = sheet_mut(doc, sheet_index) else { return };
    let mut root = s.origin.get().cloned().unwrap_or_else(|| {
        let mut ws = Element::new(ns::X, "worksheet");
        ws.declare(None, ns::X);
        ws.push(Element::new(ns::X, "sheetData"));
        ws
    });
    let mut cols: Vec<Element> = root.child(ns::X, "cols").map(|c| c.children_named(ns::X, "col").cloned().collect()).unwrap_or_default();
    // Split whatever range covers the column, so it can have its own entry.
    let mut kept = Vec::new();
    let mut covering = None;
    for c in cols.drain(..) {
        let get = |k: &str| c.attr(k).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
        let (min, max) = (get("min"), get("max"));
        if !(min..=max).contains(&n) {
            kept.push(c);
            continue;
        }
        covering = Some(c.clone());
        if min < n {
            kept.push(c.clone().with_attr("", "max", (n - 1).to_string()));
        }
        if max > n {
            if let Some(after) = n.checked_add(1) {
                kept.push(c.clone().with_attr("", "min", after.to_string()));
            }
        }
    }
    let mut entry = covering.unwrap_or_else(|| Element::new(ns::X, "col"));
    entry.set_attr("", "min", n.to_string());
    entry.set_attr("", "max", n.to_string());
    if let Some(w) = width {
        entry.set_attr("", "width", office_core::model::format_number(w));
        entry.set_attr("", "customWidth", "1");
    } else {
        entry.remove_attr("", "width");
        entry.remove_attr("", "customWidth");
    }
    if width.is_some() || entry.attrs.iter().any(|a| !matches!(a.local.as_str(), "min" | "max")) {
        kept.push(entry);
    }
    kept.sort_by_key(|c| c.attr("min").and_then(|v| v.parse::<u32>().ok()).unwrap_or(0));
    root.remove_children(ns::X, "cols");
    if !kept.is_empty() {
        let mut el = Element::new(ns::X, "cols");
        el.children = kept.into_iter().map(Node::Element).collect();
        root.place(el, BEFORE_COLS);
    }
    s.origin = Origin::new(root);
}

/// A row's height in points, if it has one of its own.
pub fn row_height(doc: &Document, sheet_index: usize, row: u32) -> Option<f64> {
    let s = sheet(doc, sheet_index)?;
    let r = s.rows.iter().find(|r| r.index == row)?;
    r.origin.get()?.attr("ht")?.parse::<f64>().ok().filter(|h| h.is_finite() && *h >= 0.0)
}

/// Sets a row's height in points, or clears it for `None`. The row is made if it's empty.
pub fn set_row_height(doc: &mut Document, sheet_index: usize, row: u32, height: Option<f64>) {
    let Some(s) = sheet_mut(doc, sheet_index) else { return };
    let i = match s.rows.binary_search_by_key(&row, |r| r.index) {
        Ok(i) => i,
        Err(i) => {
            s.rows.insert(i, office_core::model::SheetRow { index: row, ..Default::default() });
            i
        }
    };
    let r = &mut s.rows[i];
    let mut el = r.origin.get().cloned().unwrap_or_else(|| Element::new(ns::X, "row"));
    match height {
        Some(h) => {
            el.set_attr("", "ht", office_core::model::format_number(h));
            el.set_attr("", "customHeight", "1");
        }
        None => {
            el.remove_attr("", "ht");
            el.remove_attr("", "customHeight");
        }
    }
    r.origin = Origin::new(el);
}

#[cfg(test)]
mod tests;
