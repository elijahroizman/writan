//! Table styles: the header, stripes, totals and lines a table's style gives its cells, under
//! what each cell says for itself. They're only drawn, never written into the cells.
//!
//! Excel names its built-in styles and doesn't store what they look like, so they're spelled out
//! here. A workbook's own styles are in its style sheet.

use office_core::drawing::Color;
use office_core::formats::xlsx::read_color;
use office_core::model::{CellRef, Document, Range, Sheet};
use office_core::units::parse_bool;
use office_core::xml::{ns, Element};

use crate::styles::{read_dxf, BorderSide, CellFormat, Dxf, Fill, StyleSheet};
use crate::tables;
use office_engine::display::{r, Item};

/// A part of a table, in the order they're laid over each other.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Part {
    Whole,
    Column1,
    Column2,
    Row1,
    Row2,
    LastColumn,
    FirstColumn,
    Header,
    Total,
}

/// What a style gives one part: its format, and the lines between the part's own cells.
#[derive(Clone, Debug, Default)]
pub(super) struct Look {
    pub dxf: Dxf,
    pub vertical: BorderSide,
    pub horizontal: BorderSide,
}

/// How a pivot table, or the filters over one, looks: which kind each of its rows and columns is, and
/// the look where two kinds meet. `pivot::look` works it out.
#[derive(Clone, Debug)]
pub(super) struct PivotLook {
    pub range: Range,
    pub rows: Vec<u16>,
    pub cols: Vec<u16>,
    /// How many kinds of columns there are.
    pub across: usize,
    pub looks: Vec<CellFormat>,
    /// The labels that make room for a button that folds an item, in order. Those beside them do too, so
    /// that they stay lined up.
    pub folds: Vec<CellRef>,
    /// The labels with the button of a field's menu.
    pub menus: Vec<CellRef>,
}

/// The room a button takes: one that folds an item, and one that opens a menu.
const FOLD_ROOM: f64 = 15.0;
const MENU_ROOM: f64 = 17.0;

/// The room that buttons take at the start and the end of a cell.
pub(super) fn button_room(pivots: &[PivotLook], at: CellRef) -> (f64, f64) {
    let has = |of: &dyn Fn(&PivotLook) -> &Vec<CellRef>| {
        pivots.iter().any(|p| of(p).binary_search_by_key(&(at.row, at.col), |c| (c.row, c.col)).is_ok())
    };
    (if has(&|p| &p.folds) { FOLD_ROOM } else { 0.0 }, if has(&|p| &p.menus) { MENU_ROOM } else { 0.0 })
}

impl PivotLook {
    fn index(&self, at: CellRef) -> Option<usize> {
        if !self.range.contains(at) {
            return None;
        }
        let row = *self.rows.get((at.row - self.range.start.row) as usize)?;
        let col = *self.cols.get((at.col - self.range.start.col) as usize)?;
        Some(usize::from(row) * self.across + usize::from(col))
    }

    #[cfg(test)]
    pub fn at(&self, at: CellRef) -> Option<&CellFormat> {
        self.looks.get(self.index(at)?)
    }
}

/// The place of a cell in one of the pivot tables, told from one in a table by having no parts.
pub(super) fn pivot_place(pivots: &[PivotLook], at: CellRef) -> Option<Place> {
    let find = |(table, p): (usize, &PivotLook)| Some(Place { table, parts: 0, edges: p.index(at)? as u64 });
    pivots.iter().enumerate().find_map(find)
}

/// Whether a pivot table's style makes a cell bold.
pub(super) fn pivot_bold(pivots: &[PivotLook], at: CellRef) -> bool {
    pivots.iter().find_map(|p| p.looks.get(p.index(at)?)).is_some_and(|l| l.font.bold)
}

#[derive(Clone, Debug)]
pub(super) struct TableLook {
    pub range: Range,
    headers: u32,
    totals: u32,
    first_column: bool,
    last_column: bool,
    rows: bool,
    columns: bool,
    parts: Vec<(Part, Look)>,
    /// How many rows (or columns) are in each stripe.
    row_sizes: (u32, u32),
    column_sizes: (u32, u32),
}

/// Where a cell is in its table: everything its look depends on, so cells alike share one style.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub(super) struct Place {
    table: usize,
    /// One bit for each [`Part`] it's in.
    parts: u16,
    /// Whether it's at the left, right, top and bottom of each of those parts, four bits each.
    edges: u64,
}

/// The looks of a sheet's tables that have a style.
pub(super) fn read(doc: &Document, s: &Sheet) -> Vec<TableLook> {
    let has = s.origin.get().is_some_and(|o| o.child(ns::X, "tableParts").is_some());
    let Some((pkg, excel)) = doc.package.as_ref().filter(|_| has).zip(crate::excel(doc)) else { return Vec::new() };
    let mut out = Vec::new();
    for (_, part) in tables::parts(pkg, s) {
        let Ok(xml) = pkg.xml_shared(&part) else { continue };
        let root = &xml.root;
        let Some((range, info)) = tables::range(root).zip(root.child(ns::X, "tableStyleInfo")) else { continue };
        let Some((parts, row_sizes, column_sizes)) = info.attr("name").and_then(|n| own(&excel.styles, n).or_else(|| built_in(n))) else {
            continue;
        };
        let count = |k: &str, or: u32| root.attr(k).and_then(|n| n.parse().ok()).unwrap_or(or).min(range.rows());
        let on = |k: &str| info.attr(k).and_then(parse_bool) == Some(true);
        let headers = count("headerRowCount", 1);
        out.push(TableLook {
            range,
            headers,
            totals: count("totalsRowCount", 0).min(range.rows() - headers),
            first_column: on("showFirstColumn"),
            last_column: on("showLastColumn"),
            rows: on("showRowStripes"),
            columns: on("showColumnStripes"),
            parts,
            row_sizes,
            column_sizes,
        });
    }
    out
}

type Style = (Vec<(Part, Look)>, (u32, u32), (u32, u32));

/// A style of the workbook's own.
fn own(styles: &StyleSheet, name: &str) -> Option<Style> {
    let root = styles.root();
    let style = root.child(ns::X, "tableStyles")?.children_named(ns::X, "tableStyle").find(|s| s.attr("name") == Some(name))?;
    let dxfs: Vec<&Element> = root.child(ns::X, "dxfs").into_iter().flat_map(|l| l.children_named(ns::X, "dxf")).collect();
    let (mut parts, mut rows, mut columns) = (Vec::new(), (1, 1), (1, 1));
    for e in style.children_named(ns::X, "tableStyleElement") {
        let size = e.attr("size").and_then(|n| n.parse::<u32>().ok()).unwrap_or(1).clamp(1, 1000);
        let part = match e.attr("type") {
            Some("wholeTable") => Part::Whole,
            Some("headerRow") => Part::Header,
            Some("totalRow") => Part::Total,
            Some("firstColumn") => Part::FirstColumn,
            Some("lastColumn") => Part::LastColumn,
            Some("firstRowStripe") => {
                rows.0 = size;
                Part::Row1
            }
            Some("secondRowStripe") => {
                rows.1 = size;
                Part::Row2
            }
            Some("firstColumnStripe") => {
                columns.0 = size;
                Part::Column1
            }
            Some("secondColumnStripe") => {
                columns.1 = size;
                Part::Column2
            }
            _ => continue,
        };
        let Some(dxf) = e.attr("dxfId").and_then(|i| i.parse::<usize>().ok()).and_then(|i| dxfs.get(i)) else { continue };
        parts.push((part, part_look(dxf)));
    }
    parts.sort_by_key(|(p, _)| *p as u8);
    Some((parts, rows, columns))
}

/// The workbook's own styles that are for tables.
pub(super) fn own_names(styles: &StyleSheet) -> Vec<String> {
    let list = styles.root().child(ns::X, "tableStyles").into_iter().flat_map(|l| l.children_named(ns::X, "tableStyle"));
    list.filter(|s| s.attr("table").and_then(parse_bool) != Some(false)).filter_map(|s| s.attr("name").map(str::to_string)).collect()
}

/// Excel's.
pub(super) fn names() -> impl Iterator<Item = String> {
    [("Light", 21), ("Medium", 28), ("Dark", 11)].into_iter().flat_map(|(f, last)| (1..=last).map(move |n| format!("TableStyle{f}{n}")))
}

/// The colors that say what a style looks like: the fill and text of the header, the body and the total, and the lines.
pub(super) struct Swatch {
    pub header: (Option<Color>, Option<Color>),
    pub body: (Option<Color>, Option<Color>),
    pub total: (Option<Color>, Option<Color>),
    pub line: Option<Color>,
}

pub(super) fn swatch(styles: &StyleSheet, name: &str) -> Option<Swatch> {
    let (parts, ..) = own(styles, name).or_else(|| built_in(name))?;
    let of = |part: Part| parts.iter().find(|(p, _)| *p == part).map(|(_, l)| l);
    let whole = of(Part::Whole);
    let look = |part: Part| {
        let get =
            |f: fn(&Dxf) -> &Option<Color>| of(part).and_then(|l| f(&l.dxf).clone()).or_else(|| whole.and_then(|l| f(&l.dxf).clone()));
        (get(|d| &d.fill), get(|d| &d.color))
    };
    let line = |part: Part| {
        let b = &of(part)?.dxf.border;
        [&b.bottom, &b.top, &b.left].into_iter().find_map(|s| s.color.clone().filter(|_| s.style.is_some()))
    };
    let line = line(Part::Header).or_else(|| line(Part::Total)).or_else(|| line(Part::Whole));
    Some(Swatch { header: look(Part::Header), body: look(Part::Row1), total: look(Part::Total), line })
}

/// What one of the style sheet's differential formats gives a part.
pub(super) fn part_look(dxf: &Element) -> Look {
    let border = dxf.child(ns::X, "border");
    let side = |local: &str| {
        border.and_then(|b| b.child(ns::X, local)).map_or_else(BorderSide::default, |s| BorderSide {
            style: s.attr("style").filter(|s| *s != "none").map(str::to_string),
            color: s.child(ns::X, "color").and_then(read_color),
        })
    };
    Look { dxf: read_dxf(dxf), vertical: side("vertical"), horizontal: side("horizontal") }
}

/// A color made this many percent lighter, or darker for less than 0.
pub(super) fn tinted(c: &Color, tint: i32) -> Color {
    match tint {
        t if t < 0 => c.clone().with("lumMod", 100_000 + t * 1000),
        0 => c.clone(),
        t => c.clone().with("lumMod", 100_000 - t * 1000).with("lumOff", t * 1000),
    }
}

/// One of Excel's: `TableStyleLight1` to `21`, `Medium1` to `28` and `Dark1` to `11`. They go in
/// sevens, one in the text's color and one in each of the theme's accents.
fn built_in(name: &str) -> Option<Style> {
    let rest = name.strip_prefix("TableStyle")?;
    let digits = rest.find(|c: char| c.is_ascii_digit())?;
    let (family, n) = (&rest[..digits], rest[digits..].parse::<usize>().ok()?);
    if n == 0 || n > [("Light", 21), ("Medium", 28), ("Dark", 11)].iter().find(|(f, _)| *f == family)?.1 {
        return None;
    }
    let (text, paper) = (Color::scheme("dk1"), Color::scheme("lt1"));
    let accent = (n - 1) % 7;
    let main = if accent == 0 { text.clone() } else { Color::scheme(&format!("accent{accent}")) };
    // A pale fill of the main color, which in the text's color is a gray made from the paper.
    let pale = |tint: i32| if accent == 0 { tinted(&paper, if tint == 80 { -15 } else { -35 }) } else { tinted(&main, tint) };
    let line = |style: &str, color: &Color| BorderSide { style: Some(style.into()), color: Some(color.clone()) };
    let format = |bold: bool, color: Option<&Color>, fill: Option<Color>| Look {
        dxf: Dxf { bold: bold.then_some(true), color: color.cloned(), fill, ..Default::default() },
        ..Default::default()
    };
    let boxed = |mut l: Look, s: &BorderSide| {
        let b = &mut l.dxf.border;
        (b.left, b.right, b.top, b.bottom) = (s.clone(), s.clone(), s.clone(), s.clone());
        l
    };
    let top = |mut l: Look, s: BorderSide| {
        l.dxf.border.top = s;
        l
    };
    let bottom = |mut l: Look, s: BorderSide| {
        l.dxf.border.bottom = s;
        l
    };
    let ruled = |mut l: Look, s: &BorderSide| {
        l.horizontal = s.clone();
        l
    };
    let grid = |mut l: Look, s: &BorderSide| {
        (l.horizontal, l.vertical) = (s.clone(), s.clone());
        l
    };
    let left = |mut l: Look, s: BorderSide| {
        l.dxf.border.left = s;
        l
    };
    let right = |mut l: Look, s: BorderSide| {
        l.dxf.border.right = s;
        l
    };
    let bold = || format(true, Some(&text), None);
    let white = |fill: &Color| format(true, Some(&paper), Some(fill.clone()));
    let thin = line("thin", &main);
    let mut parts = match (family, (n - 1) / 7) {
        ("Light", 0) => {
            let ink = tinted(&main, if accent == 0 { 0 } else { -25 });
            let strong = || format(true, Some(&ink), None);
            vec![
                (Part::Whole, bottom(top(format(false, Some(&ink), None), thin.clone()), thin.clone())),
                (Part::Header, bottom(strong(), thin.clone())),
                (Part::Total, top(strong(), thin.clone())),
                (Part::FirstColumn, strong()),
                (Part::LastColumn, strong()),
            ]
        }
        ("Light", 1) => vec![
            (Part::Whole, boxed(format(false, Some(&text), None), &thin)),
            (Part::Header, white(&main)),
            (Part::Total, top(bold(), line("double", &main))),
            (Part::FirstColumn, bold()),
            (Part::LastColumn, bold()),
            (Part::Row1, top(Look::default(), thin.clone())),
            (Part::Row2, top(Look::default(), thin.clone())),
            (Part::Column1, left(Look::default(), thin.clone())),
            (Part::Column2, left(Look::default(), thin.clone())),
        ],
        ("Light", _) => vec![
            (Part::Whole, grid(boxed(format(false, Some(&text), None), &thin), &thin)),
            (Part::Header, bottom(bold(), line("medium", &main))),
            (Part::Total, top(bold(), line("double", &main))),
            (Part::FirstColumn, bold()),
            (Part::LastColumn, bold()),
        ],
        ("Medium", 0) => {
            let soft = line("thin", &tinted(&main, if accent == 0 { 0 } else { 40 }));
            vec![
                (Part::Whole, ruled(boxed(format(false, Some(&text), None), &soft), &soft)),
                (Part::Header, white(&main)),
                (Part::Total, top(bold(), line("double", &main))),
                (Part::FirstColumn, bold()),
                (Part::LastColumn, bold()),
            ]
        }
        ("Medium", 1) => {
            let thick = line("thick", &paper);
            vec![
                (Part::Whole, grid(format(false, Some(&text), Some(pale(80))), &line("thin", &paper))),
                (Part::Header, bottom(white(&main), thick.clone())),
                (Part::Total, top(white(&main), thick)),
                (Part::FirstColumn, white(&main)),
                (Part::LastColumn, white(&main)),
            ]
        }
        ("Medium", 2) => {
            let edge = line("medium", &text);
            let whole = bottom(top(format(false, Some(&text), None), edge.clone()), edge.clone());
            let black = line("thin", &text);
            vec![
                (Part::Whole, if accent == 0 { grid(right(left(whole, black.clone()), black.clone()), &black) } else { whole }),
                (Part::Header, bottom(white(&main), edge)),
                (Part::Total, top(Look::default(), line("double", &text))),
                (Part::FirstColumn, white(&main)),
                (Part::LastColumn, white(&main)),
            ]
        }
        ("Medium", _) => {
            let soft = line("thin", &tinted(&main, if accent == 0 { 0 } else { 40 }));
            vec![
                (Part::Whole, grid(boxed(format(false, Some(&text), Some(pale(80))), &soft), &soft)),
                (Part::Header, bold()),
                (Part::Total, top(bold(), line("medium", &main))),
                (Part::FirstColumn, bold()),
                (Part::LastColumn, bold()),
            ]
        }
        (_, 0) => {
            let (whole, side, total) = if accent == 0 {
                (tinted(&main, 45), tinted(&main, 25), tinted(&main, 15))
            } else {
                (main.clone(), tinted(&main, -25), tinted(&main, -50))
            };
            let edge = line("medium", &paper);
            vec![
                (Part::Whole, format(false, Some(&paper), Some(whole))),
                (Part::Header, bottom(white(&text), edge.clone())),
                (Part::Total, top(white(&total), edge.clone())),
                (Part::FirstColumn, right(white(&side), edge.clone())),
                (Part::LastColumn, left(white(&side), edge)),
                (Part::Row1, format(false, None, Some(side.clone()))),
                (Part::Column1, format(false, None, Some(side))),
            ]
        }
        // The last four take the accents in pairs: one for the body and the next for the header.
        _ => {
            let (body, header) = match n {
                8 => (None, text.clone()),
                _ => (Some(Color::scheme(&format!("accent{}", 2 * n - 17))), Color::scheme(&format!("accent{}", 2 * n - 16))),
            };
            let shade = |tint: i32| body.as_ref().map_or_else(|| tinted(&paper, if tint == 80 { -15 } else { -35 }), |b| tinted(b, tint));
            vec![
                (Part::Whole, format(false, None, Some(shade(80)))),
                (Part::Header, format(false, Some(&paper), Some(header))),
                (Part::Total, top(bold(), line("double", &text))),
                (Part::FirstColumn, bold()),
                (Part::LastColumn, bold()),
                (Part::Row1, format(false, None, Some(shade(60)))),
                (Part::Column1, format(false, None, Some(shade(60)))),
            ]
        }
    };
    if !parts.iter().any(|(p, _)| *p == Part::Row1) {
        // The styles with a colored body have darker stripes than the ones on paper.
        let gray = tinted(&paper, -15);
        let stripe = match (family, (n - 1) / 7) {
            ("Medium", 1 | 3) => pale(60),
            ("Medium", 2) => gray,
            _ => pale(80),
        };
        parts.push((Part::Row1, format(false, None, Some(stripe.clone()))));
        parts.push((Part::Column1, format(false, None, Some(stripe))));
    }
    parts.sort_by_key(|(p, _)| *p as u8);
    Some((parts, (1, 1), (1, 1)))
}

/// Which stripe a row or column is in: 0 or 1, and whether it's the stripe's first and last.
fn stripe(at: u32, (a, b): (u32, u32)) -> (u32, bool, bool) {
    let at = at % (a + b);
    if at < a {
        (0, at == 0, at + 1 == a)
    } else {
        (1, at == a, at + 1 == a + b)
    }
}

/// The fill and lines last drawn for a table's cell, so the next one along that looks the same
/// makes them longer instead of adding its own.
pub(super) struct Run {
    pub key: (u32, Option<Place>),
    pub at: CellRef,
    /// The left of the cell it starts at.
    pub x: f64,
    /// Where its fill is, and its lines.
    pub fill: Option<usize>,
    pub lines: std::ops::Range<usize>,
}

impl Run {
    /// Carries the run on over the cell at `at`, `w` wide, if it goes on there.
    pub fn carry(
        &mut self,
        key: (u32, Option<Place>),
        at: CellRef,
        (x, w): (f64, f64),
        items: &mut [Item],
        borders: &mut Vec<Item>,
    ) -> bool {
        if key.1.is_none() || key != self.key || (at.row, at.col) != (self.at.row, self.at.col + 1) {
            return false;
        }
        self.at = at;
        if let Some(Item::Rect { w: long, .. }) = self.fill.and_then(|i| items.get_mut(i)) {
            *long = r(*long + w);
        }
        for i in self.lines.clone() {
            match &mut borders[i] {
                Item::Line { x2, y1, y2, .. } if y1 == y2 => *x2 = r(*x2 + w),
                // A line down the cell's left or right, which each cell has.
                line => {
                    let mut next = line.clone();
                    if let Item::Line { x1, x2, .. } = &mut next {
                        *x1 = r(if (*x1 - self.x).abs() < 0.02 { x } else { x + w });
                        *x2 = *x1;
                    }
                    borders.push(next);
                }
            }
        }
        true
    }
}

/// Where `at` is in one of the tables. `hidden` counts the hidden rows from one row to another,
/// which stripes skip.
pub(super) fn place(tables: &[TableLook], at: CellRef, hidden: impl Fn(u32, u32) -> u32) -> Option<Place> {
    let (table, t) = tables.iter().enumerate().find(|(_, t)| t.range.contains(at))?;
    let (r0, r1, c0, c1) = (t.range.start.row, t.range.end.row, t.range.start.col, t.range.end.col);
    let (row, col) = (at.row - r0, at.col - c0);
    let header = row < t.headers;
    let total = r1 - at.row < t.totals;
    let sides = (at.col == c0, at.col == c1);
    let mut place = Place { table, parts: 0, edges: 0 };
    let mut add = |part: Part, (left, right, top, bottom): (bool, bool, bool, bool)| {
        place.parts |= 1 << part as u8;
        place.edges |= u64::from(u8::from(left) | u8::from(right) << 1 | u8::from(top) << 2 | u8::from(bottom) << 3) << (4 * part as u8);
    };
    add(Part::Whole, (sides.0, sides.1, at.row == r0, at.row == r1));
    if header {
        add(Part::Header, (sides.0, sides.1, row == 0, row + 1 == t.headers));
    } else if total {
        add(Part::Total, (sides.0, sides.1, r1 + 1 - at.row == t.totals, at.row == r1));
    }
    // The data's own first and last rows, for what runs down through it.
    let (first, last) = (row == t.headers, r1 - at.row == t.totals);
    if !header && !total {
        if t.columns {
            let (which, a, b) = stripe(col, t.column_sizes);
            add(if which == 0 { Part::Column1 } else { Part::Column2 }, (a, b || sides.1, first, last));
        }
        if t.rows {
            let from = r0 + t.headers;
            let (which, a, b) = stripe(at.row - from - hidden(from, at.row).min(at.row - from), t.row_sizes);
            add(if which == 0 { Part::Row1 } else { Part::Row2 }, (sides.0, sides.1, a, b || last));
        }
    }
    if t.first_column && sides.0 && !header {
        add(Part::FirstColumn, (true, true, first, last));
    }
    if t.last_column && sides.1 && !header {
        add(Part::LastColumn, (true, true, first, last));
    }
    Some(place)
}

impl Place {
    /// Puts the table's look under what the cell says for itself. `plain` is the workbook's usual
    /// format: a cell that only repeats it hasn't asked for anything.
    pub fn under(self, tables: &[TableLook], pivots: &[PivotLook], f: &mut CellFormat, plain: &CellFormat) {
        if self.parts == 0 {
            if let Some(look) = pivots.get(self.table).and_then(|p| p.looks.get(self.edges as usize)) {
                put_under(look.clone(), f, plain);
            }
            return;
        }
        let Some(t) = tables.get(self.table) else { return };
        let mut look = CellFormat { font: crate::styles::Font::default(), ..CellFormat::default() };
        look.fill = Fill { pattern: "none".into(), ..Default::default() };
        for (part, l) in &t.parts {
            if self.parts & (1 << *part as u8) == 0 {
                continue;
            }
            let edges = self.edges >> (4 * *part as u8);
            let mut dxf = l.dxf.clone();
            let b = &mut dxf.border;
            for (bit, side, inner) in [
                (0, &mut b.left, &l.vertical),
                (1, &mut b.right, &l.vertical),
                (2, &mut b.top, &l.horizontal),
                (3, &mut b.bottom, &l.horizontal),
            ] {
                if edges & (1 << bit) == 0 {
                    *side = inner.clone();
                }
            }
            dxf.apply(&mut look);
        }
        put_under(look, f, plain);
    }
}

/// Fills in what a cell doesn't say for itself.
fn put_under(look: CellFormat, f: &mut CellFormat, plain: &CellFormat) {
    {
        if f.fill.is_none() {
            f.fill = look.fill;
        }
        if f.font.color == plain.font.color || f.font.color.is_none() {
            f.font.color = look.font.color.or(f.font.color.take());
        }
        f.font.bold |= look.font.bold;
        f.font.italic |= look.font.italic;
        f.font.strike |= look.font.strike;
        if f.font.underline.is_none() {
            f.font.underline = look.font.underline;
        }
        let (own, under) = (&mut f.border, look.border);
        for (own, under) in
            [(&mut own.left, under.left), (&mut own.right, under.right), (&mut own.top, under.top), (&mut own.bottom, under.bottom)]
        {
            if own.style.is_none() {
                *own = under;
            }
        }
    }
}
