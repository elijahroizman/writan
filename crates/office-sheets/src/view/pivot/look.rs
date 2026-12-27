//! How a pivot table's style draws its cells. Like a table's, it's under what each cell says for
//! itself and never written into the cells.
//!
//! Excel names its built-in styles and doesn't store what they look like. `styles.dat` has them from
//! ECMA-376's `presetTableStyles.xml`: a line for each run of seven, in the text's color (`t`) and in
//! an accent (`a`), then each part's letter with its bold, colors, fill and lines. `A` is the accent.

use std::collections::HashMap;

use office_core::drawing::Color;
use office_core::formats::xlsx::THEME_INDEX;
use office_core::model::Document;
use office_core::xml::{ns, Element};

use super::arrange::{Kind, Level, Line, Side};
use super::def::{on, Def};
use super::write::read_side;
use crate::styles::{BorderSide, CellFormat, Dxf, Fill, StyleSheet};
use crate::view::table_look::{part_look, tinted, Look, PivotLook};

const STYLES: &str = include_str!("styles.dat");

/// The parts of a pivot table a style has a look for, in the order they're laid over each other.
/// `styles.dat` has a letter for each, from `a`.
const PARTS: [&str; 25] = [
    "wholeTable",
    "pageFieldLabels",
    "pageFieldValues",
    "firstColumnStripe",
    "secondColumnStripe",
    "firstRowStripe",
    "secondRowStripe",
    "firstColumn",
    "headerRow",
    "firstHeaderCell",
    "firstSubtotalColumn",
    "secondSubtotalColumn",
    "thirdSubtotalColumn",
    "blankRow",
    "firstSubtotalRow",
    "secondSubtotalRow",
    "thirdSubtotalRow",
    "firstColumnSubheading",
    "secondColumnSubheading",
    "thirdColumnSubheading",
    "firstRowSubheading",
    "secondRowSubheading",
    "thirdRowSubheading",
    "lastColumn",
    "totalRow",
];
const WHOLE: usize = 0;
const PAGE_LABEL: usize = 1;
const PAGE_VALUE: usize = 2;
const COL_STRIPE: usize = 3;
const ROW_STRIPE: usize = 5;
const FIRST_COLUMN: usize = 7;
const HEADER: usize = 8;
const CORNER: usize = 9;
const SUBTOTAL_COL: usize = 10;
const BLANK: usize = 13;
const SUBTOTAL_ROW: usize = 14;
const COL_HEADING: usize = 17;
const ROW_HEADING: usize = 20;
const LAST_COLUMN: usize = 23;
const TOTAL: usize = 24;

type Style = Vec<(usize, Look)>;

/// The names of Excel's own styles.
pub fn names() -> impl Iterator<Item = String> {
    ["Light", "Medium", "Dark"].into_iter().flat_map(|f| (1..=28).map(move |n| format!("PivotStyle{f}{n}")))
}

fn built_in(name: &str) -> Option<Style> {
    let rest = name.strip_prefix("PivotStyle")?;
    let digits = rest.find(|c: char| c.is_ascii_digit())?;
    let n: usize = rest[digits..].parse().ok().filter(|n| (1..=28).contains(n))?;
    let accent = (n - 1) % 7;
    let line = format!("{}{}{}|", rest[..digits].chars().next()?, (n - 1) / 7, if accent == 0 { 't' } else { 'a' });
    let line = STYLES.lines().find(|l| l.starts_with(&line) && ["Light", "Medium", "Dark"].contains(&&rest[..digits]))?;
    let color = |s: &str| {
        let (of, tint) = s.find(['+', '-']).map_or((s, 0), |i| (&s[..i], s[i..].trim_start_matches('+').parse().unwrap_or(0)));
        let name = match of {
            "A" => format!("accent{accent}"),
            of => THEME_INDEX.get(of.parse::<usize>().unwrap_or(1)).copied().unwrap_or("dk1").to_string(),
        };
        tinted(&Color::scheme(&name), tint)
    };
    let part = |p: &str| {
        let (letter, says) = p.split_once('=')?;
        let mut l = Look::default();
        for w in says.split(' ') {
            let mut side = w.splitn(3, ':');
            match (side.next()?, side.next(), side.next()) {
                (k, Some(style), Some(of)) => {
                    let line = BorderSide { style: Some(style.into()), color: Some(color(of)) };
                    let b = &mut l.dxf.border;
                    *match k {
                        "l" => &mut b.left,
                        "r" => &mut b.right,
                        "t" => &mut b.top,
                        "m" => &mut b.bottom,
                        "v" => &mut l.vertical,
                        _ => &mut l.horizontal,
                    } = line;
                }
                ("b", ..) => l.dxf.bold = Some(true),
                ("b0", ..) => l.dxf.bold = Some(false),
                ("i", ..) => l.dxf.italic = Some(true),
                (w, ..) if w.starts_with('c') => l.dxf.color = Some(color(&w[1..])),
                (w, ..) if w.starts_with('f') => l.dxf.fill = Some(color(&w[1..])),
                _ => {}
            }
        }
        Some(((letter.bytes().next()? - b'a') as usize, l))
    };
    Some(line.split('|').skip(1).filter_map(part).collect())
}

/// A style of the workbook's own.
fn own(styles: &StyleSheet, name: &str) -> Option<Style> {
    let root = styles.root();
    let style = root.child(ns::X, "tableStyles")?.children_named(ns::X, "tableStyle").find(|s| s.attr("name") == Some(name))?;
    let dxfs: Vec<&Element> = root.child(ns::X, "dxfs").into_iter().flat_map(|l| l.children_named(ns::X, "dxf")).collect();
    let part = |e: &Element| {
        let part = PARTS.iter().position(|p| e.attr("type") == Some(p))?;
        Some((part, part_look(dxfs.get(e.attr("dxfId")?.parse::<usize>().ok()?)?)))
    };
    let mut parts: Style = style.elements().filter_map(part).collect();
    parts.sort_by_key(|p| p.0);
    Some(parts)
}

pub(in crate::view) fn style(styles: Option<&StyleSheet>, name: &str) -> Option<Style> {
    styles.and_then(|s| own(s, name)).or_else(|| built_in(name))
}

/// The names of the workbook's own pivot table styles.
pub fn own_names(styles: &StyleSheet) -> Vec<String> {
    let list = styles.root().child(ns::X, "tableStyles").into_iter().flat_map(Element::elements);
    list.filter(|s| on(s, "pivot", true)).filter_map(|s| s.attr("name").map(str::to_string)).collect()
}

/// Which parts a row or a column is in, each with whether it's the part's first and last there.
type Parts = Vec<(usize, bool, bool)>;

/// What a row and a column have to share for both to be in a part.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
struct Class {
    parts: Parts,
    /// In the rows and columns of headings, and in those of values.
    heading: bool,
    /// For a row of column labels, its level. For a column, the first and last of the item it's under, a level each.
    level: Option<usize>,
    under: Vec<(bool, bool)>,
}

/// The look of the table whose definition is `root`, or `None` when its style has none.
pub(in crate::view) fn read(doc: &Document, root: &Element) -> Option<Vec<PivotLook>> {
    let none = Element::new(ns::X, "pivotTableStyleInfo");
    let info = root.child(ns::X, "pivotTableStyleInfo").unwrap_or(&none);
    // One without a style still has buttons.
    let style = info.attr("name").and_then(|name| style(crate::excel(doc).map(|x| &x.styles), name)).unwrap_or_default();
    let def = Def::read(root.clone())?;
    let location = root.child(ns::X, "location")?;
    let number = |k: &str| location.attr(k).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
    let (height, width) = (def.range.rows(), def.range.cols());
    let (data_row, data_col) = (number("firstDataRow").min(height), number("firstDataCol").min(width));
    let (rows, cols) = (read_side(&def, "rowItems", &def.rows), read_side(&def, "colItems", &def.cols));
    let shows = |k: &str| on(info, k, false);
    let (row_headers, col_headers) = (shows("showRowHeaders"), shows("showColHeaders"));

    let mut row_classes = Vec::with_capacity(height as usize);
    let top = data_row.saturating_sub(cols.levels.len() as u32);
    let mut stripe = 0;
    for r in 0..height {
        let mut c = Class { heading: r < data_row, ..Default::default() };
        c.parts.push((WHOLE, r == 0, r + 1 == height));
        if r < data_row {
            if col_headers {
                c.parts.push((HEADER, r == 0, r + 1 == data_row));
            }
            c.level = r.checked_sub(top).map(|l| l as usize);
            row_classes.push(c);
            continue;
        }
        c.parts.push((FIRST_COLUMN, r == data_row, r + 1 == height));
        c.parts.push((COL_STRIPE, r == data_row, r + 1 == height));
        let line = rows.lines.get((r - data_row) as usize);
        let level = line.map_or(0, |l| depth(&rows, l));
        match line.map(|l| l.kind) {
            Some(Kind::Grand) => c.parts.push((TOTAL, true, true)),
            Some(Kind::Blank) => c.parts.push((BLANK, true, true)),
            Some(Kind::Total(_)) => c.parts.push((SUBTOTAL_ROW + level.min(2), true, true)),
            // One with others under it.
            Some(Kind::Item) if line.is_some_and(|l| is_heading(&def, &rows, l)) => {
                stripe = 0;
                if row_headers {
                    c.parts.push((ROW_HEADING + level.min(2), true, true));
                }
            }
            _ => {
                if shows("showRowStripes") {
                    c.parts.push((ROW_STRIPE + stripe % 2, true, true));
                }
                stripe += 1;
            }
        }
        row_classes.push(c);
    }

    let mut col_classes = Vec::with_capacity(width as usize);
    for i in 0..width {
        let mut c = Class { heading: i < data_col, ..Default::default() };
        let ends = (i == 0, i + 1 == width);
        c.parts.push((WHOLE, ends.0, ends.1));
        if i < data_col {
            if row_headers {
                c.parts.push((FIRST_COLUMN, i == 0, i + 1 == data_col));
            }
            col_classes.push(c);
            continue;
        }
        let at = (i - data_col) as usize;
        if shows("showColStripes") {
            c.parts.push((COL_STRIPE + at % 2, true, true));
        }
        if let Some(line) = cols.lines.get(at) {
            match line.kind {
                Kind::Grand if shows("showLastColumn") => c.parts.push((LAST_COLUMN, true, true)),
                Kind::Total(_) => c.parts.push((SUBTOTAL_COL + depth(&cols, line).min(2), true, true)),
                _ => {}
            }
            // Whether the columns beside it are for the same item, at each level but the last.
            let same = |other: Option<&Line>, level: usize| {
                other.is_some_and(|o| {
                    o.kind != Kind::Grand
                        && line.kind != Kind::Grand
                        && o.path.get(..=level) == line.path.get(..=level)
                        && line.path.len() > level
                })
            };
            let beside = |to: Option<usize>| to.and_then(|i| cols.lines.get(i));
            let levels = cols.levels.len().saturating_sub(1);
            c.under = (0..levels).map(|l| (!same(beside(at.checked_sub(1)), l), !same(beside(Some(at + 1)), l))).collect();
        }
        col_classes.push(c);
    }

    // Many rows and columns are alike, so each two kinds that meet are worked out once.
    let (row_kinds, row_at) = kinds(row_classes);
    let (col_kinds, col_at) = kinds(col_classes);
    let mut looks = Vec::with_capacity(row_kinds.len() * col_kinds.len());
    for row in &row_kinds {
        looks.extend(col_kinds.iter().map(|col| look_of(&style, row, col, col_headers)));
    }
    let (folds, menus) = super::show::buttons(&def);
    let mut out = vec![PivotLook { range: def.range, rows: row_at, cols: col_at, across: col_kinds.len(), looks, folds, menus }];

    let pages = crate::pivots::areas(root).into_iter().nth(1);
    if let Some(range) = pages {
        let (rows, cols) = (vec![0; range.rows() as usize], (0..range.cols()).map(|c| (c % 3) as u16).collect());
        let one = |part: usize| {
            let mut f = blank();
            if let Some((_, l)) = style.iter().find(|(p, _)| *p == part) {
                put(&mut f, l, [true; 4]);
            }
            f
        };
        out.push(PivotLook {
            range,
            rows,
            cols,
            across: 3,
            looks: vec![one(PAGE_LABEL), one(PAGE_VALUE), blank()],
            folds: Vec::new(),
            menus: Vec::new(),
        });
    }
    Some(out)
}

/// How many levels in a line is, leaving out the values'.
fn depth(side: &Side, line: &Line) -> usize {
    let of = side.levels.iter().take(line.path.len()).filter(|l| **l != Level::Values).count();
    of.saturating_sub(1)
}

/// Whether a row is an item's own, over those of the items in it.
fn is_heading(def: &Def, rows: &Side, line: &Line) -> bool {
    let last = line.path.len().saturating_sub(1);
    let folded = match rows.levels.get(last) {
        Some(Level::Field(f)) => def.fields[*f].value(line.path[last]).is_some_and(|v| v.2),
        _ => false,
    };
    // One that's folded looks as it does open.
    line.path.len() < rows.levels.len() && (folded || !line.path.is_empty())
}

fn kinds(classes: Vec<Class>) -> (Vec<Class>, Vec<u16>) {
    let mut known: HashMap<Class, u16> = HashMap::new();
    let mut list = Vec::new();
    let at = classes.into_iter().map(|c| {
        *known.entry(c).or_insert_with_key(|c| {
            list.push(c.clone());
            list.len() as u16 - 1
        })
    });
    let at = at.collect();
    (list, at)
}

fn blank() -> CellFormat {
    let mut f = CellFormat { font: crate::styles::Font::default(), ..CellFormat::default() };
    f.fill = Fill { pattern: "none".into(), ..Default::default() };
    f
}

/// Lays a part's look over what's there. `edges` says whether the cell is at the part's left, right,
/// top and bottom.
fn put(f: &mut CellFormat, l: &Look, edges: [bool; 4]) {
    let mut dxf: Dxf = l.dxf.clone();
    let b = &mut dxf.border;
    for (edge, side, inner) in [
        (edges[0], &mut b.left, &l.vertical),
        (edges[1], &mut b.right, &l.vertical),
        (edges[2], &mut b.top, &l.horizontal),
        (edges[3], &mut b.bottom, &l.horizontal),
    ] {
        if !edge {
            *side = inner.clone();
        }
    }
    dxf.apply(f);
}

fn look_of(style: &Style, row: &Class, col: &Class, col_headers: bool) -> CellFormat {
    let mut f = blank();
    let own = |c: &Class, part: usize| c.parts.iter().find(|p| p.0 == part).map(|p| (p.1, p.2));
    for (part, l) in style {
        let part = *part;
        let whole = |c: &Class| own(c, WHOLE);
        // Where the cell is across the part, then down it.
        let place = match part {
            WHOLE => whole(col).zip(whole(row)),
            FIRST_COLUMN => own(col, FIRST_COLUMN).zip(own(row, FIRST_COLUMN)),
            HEADER => whole(col).zip(own(row, HEADER)),
            CORNER => (col.heading && row.heading && col_headers && whole(col).is_some_and(|w| w.0) && whole(row).is_some_and(|w| w.0))
                .then_some(((true, true), (true, true))),
            p if (COL_STRIPE..ROW_STRIPE).contains(&p) => own(col, p).zip(own(row, COL_STRIPE)),
            p if (SUBTOTAL_COL..BLANK).contains(&p) || p == LAST_COLUMN => own(col, p).zip(own(row, COL_STRIPE)),
            p if (COL_HEADING..ROW_HEADING).contains(&p) => {
                let at = row.level.filter(|l| col_headers && *l == p - COL_HEADING);
                at.and_then(|l| col.under.get(l)).map(|u| (*u, (true, true)))
            }
            p => whole(col).zip(own(row, p)),
        };
        if let Some(((left, right), (first, last))) = place {
            put(&mut f, l, [left, right, first, last]);
        }
    }
    f
}

/// What a style looks like, for a picture of it: its header's fill and text, the body's fill, text and
/// lines, and the total's fill, as colors to resolve.
pub(in crate::view) struct Swatch {
    pub header: (Option<Color>, Option<Color>),
    pub body: (Option<Color>, Option<Color>),
    pub total: (Option<Color>, Option<Color>),
    pub line: Option<Color>,
}

pub(in crate::view) fn swatch(style: &Style) -> Swatch {
    let of = |parts: &[usize]| {
        let mut f = blank();
        for (_, l) in style.iter().filter(|(p, _)| parts.contains(p)) {
            put(&mut f, l, [true; 4]);
        }
        f
    };
    let (header, body, total) = (of(&[WHOLE, HEADER]), of(&[WHOLE]), of(&[WHOLE, TOTAL]));
    let fill = |f: &CellFormat| if f.fill.is_none() { None } else { f.fill.fg.clone().or_else(|| f.fill.bg.clone()) };
    let line = |f: &CellFormat| {
        [&f.border.bottom, &f.border.top, &f.border.left].into_iter().find_map(|s| s.color.clone().filter(|_| s.style.is_some()))
    };
    Swatch {
        line: line(&header).or_else(|| line(&total)).or_else(|| line(&body)),
        header: (fill(&header), header.font.color.clone()),
        body: (fill(&body), body.font.color.clone()),
        total: (fill(&total), total.font.color),
    }
}
