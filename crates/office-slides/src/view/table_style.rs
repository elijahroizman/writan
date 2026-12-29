//! PowerPoint table styles (`ppt/tableStyles.xml`, or PowerPoint's built-in ones a deck names
//! without defining): each part of a table (the whole, banded rows, header row…) with its fill,
//! borders and text, laid under the cells' own formatting.

use std::collections::{HashMap, HashSet};
use std::sync::OnceLock;

use office_core::drawing::{Color, Fill, Rgb};
use office_core::formats::pptx::TC_PR;
use office_core::model::{Cell, Document, Table};
use office_core::opc::Package;
use office_core::units::parse_bool;
use office_core::xml::{ns, Element};
use office_engine::flow::{BorderLine, CellLook, TableLook};

use super::blip::Owner;
use super::fills::{self, Rich};
use super::text::{emu_px, Paint};

/// Table styles by id.
#[derive(Default)]
pub struct TableStyles {
    styles: HashMap<String, TableStyle>,
    /// The part they're from, which names the pictures cells are filled with.
    pub part: String,
}

/// The fills of a table's cells that aren't one color, by row and column.
pub type CellFills = HashMap<(u32, u32), Rich>;

impl TableStyles {
    pub fn read(doc: &Document) -> TableStyles {
        let mut out = TableStyles::default();
        let Some(pkg) = &doc.package else { return out };
        let Some(part) = pkg.part_names().find(|p| p.ends_with("tableStyles.xml")).map(str::to_string) else { return out };
        let Ok(xml) = pkg.xml(&part) else { return out };
        for s in xml.root.children_named(ns::A, "tblStyle") {
            if let Some(id) = s.attr("styleId") {
                out.styles.insert(id.to_string(), TableStyle::from_element(s));
            }
        }
        out.part = part;
        out
    }
}

/// The part table styles are in, and its type.
const PART: (&str, &str) = ("ppt/tableStyles.xml", "application/vnd.openxmlformats-officedocument.presentationml.tableStyles+xml");

fn styles_part(pkg: &Package) -> Option<String> {
    pkg.part_names().find(|p| p.ends_with("tableStyles.xml")).map(str::to_string)
}

/// Whether PowerPoint knows a style without a definition.
pub(super) fn is_built_in(id: &str) -> bool {
    let id = id.trim_matches(['{', '}']);
    BUILT_IN.iter().flatten().any(|b| b.eq_ignore_ascii_case(id))
}

/// The markup of every table style a package defines.
pub(super) fn all_markup(pkg: &Package) -> Vec<Element> {
    let xml = styles_part(pkg).and_then(|part| pkg.xml_shared(&part).ok());
    xml.iter().flat_map(|x| x.root.children_named(ns::A, "tblStyle")).cloned().collect()
}

/// The markup of the table styles `ids` that a package defines, in its order.
pub(super) fn style_markup(pkg: &Package, ids: &HashSet<String>) -> Vec<Element> {
    all_markup(pkg).into_iter().filter(|s| s.attr("styleId").is_some_and(|id| ids.contains(id))).collect()
}

/// Defines table styles in a package that it doesn't yet. Returns whether there were any.
pub(super) fn add_styles(pkg: &mut Package, styles: &[Element]) -> bool {
    let there: HashSet<String> = all_markup(pkg).iter().filter_map(|s| s.attr("styleId").map(str::to_string)).collect();
    let new: Vec<&Element> = styles.iter().filter(|s| s.attr("styleId").is_some_and(|id| !there.contains(id))).collect();
    if new.is_empty() {
        return false;
    }
    let part = styles_part(pkg);
    let xml = part.as_ref().and_then(|p| pkg.xml(p).ok());
    let mut xml = xml.unwrap_or_else(|| {
        let root = Element::new(ns::A, "tblStyleLst").with_attr("", "def", format!("{{{}}}", BUILT_IN[6][1]));
        office_core::xml::XmlDoc::new(root)
    });
    xml.root.children.extend(new.into_iter().cloned().map(office_core::xml::Node::Element));
    if part.is_none() {
        let related = pkg.main_part().and_then(|main| pkg.relate(&main, "tableStyles", PART.0));
        if related.is_err() {
            return false;
        }
    }
    pkg.put_xml(part.as_deref().unwrap_or(PART.0), &xml, PART.1);
    true
}

/// A table's style, resolved: its parts by name (`wholeTbl`, `firstRow`, `band1H`…).
#[derive(Clone, Debug, Default)]
pub struct TableStyle {
    parts: HashMap<String, Element>,
}

impl TableStyle {
    fn from_element(el: &Element) -> TableStyle {
        let mut out = TableStyle::default();
        for part in el.elements() {
            out.parts.insert(part.local.to_string(), part.clone());
        }
        out
    }

    fn from_parts(parts: impl IntoIterator<Item = Element>) -> TableStyle {
        TableStyle { parts: parts.into_iter().map(|p| (p.local.to_string(), p)).collect() }
    }
}

/// PowerPoint's built-in table styles, which decks name without defining: a row for each kind, plain
/// and then in each of the theme's six accents (Dark Style 2 has three).
const BUILT_IN: [[&str; 7]; 11] = [
    // Themed Style 1 (No Style, No Grid)
    [
        "2D5ABB26-0587-4C30-8999-92F81FD0307C",
        "3C2FFA5D-87B4-456A-9821-1D502468CF0F",
        "284E427A-3D55-4303-BF80-6455036E1DE7",
        "69C7853C-536D-4A76-A0AE-DD22124D55A5",
        "775DCB02-9BB8-47FD-8907-85C794F793BA",
        "35758FB7-9AC5-4552-8A53-C91805E547FA",
        "08FB837D-C827-4EFA-A057-4D05807E0F7C",
    ],
    // Themed Style 2 (No Style, Table Grid)
    [
        "5940675A-B579-460E-94D1-54222C63F5DA",
        "D113A9D2-9D6B-4929-AA2D-F23B5EE8CBE7",
        "18603FDC-E32A-4AB5-989C-0864C3EAD2B8",
        "306799F8-075E-4A3A-A7F6-7FBC6576F1A4",
        "E269D01E-BC32-4049-B463-5C60D7B0CCD2",
        "327F97BB-C833-4FB7-BDE5-3F7075034690",
        "638B1855-1B75-4FBE-930C-398BA8C253C6",
    ],
    // Light Style 1
    [
        "9D7B26C5-4107-4FEC-AEDC-1716B250A1EF",
        "3B4B98B0-60AC-42C2-AFA5-B58CD77FA1E5",
        "0E3FDE45-AF77-4B5C-9715-49D594BDF05E",
        "C083E6E3-FA7D-4D7B-A595-EF9225AFEA82",
        "D27102A9-8310-4765-A935-A1911B00CA55",
        "5FD0F851-EC5A-4D38-B0AD-8093EC10F338",
        "68D230F3-CF80-4859-8CE7-A43EE81993B5",
    ],
    // Light Style 2
    [
        "7E9639D4-E3E2-4D34-9284-5A2195B3D0D7",
        "69012ECD-51FC-41F1-AA8D-1B2483CD663E",
        "72833802-FEF1-4C79-8D5D-14CF1EAF98D9",
        "F2DE63D5-997A-4646-A377-4702673A728D",
        "17292A2E-F333-43FB-9621-5CBBE7FDCDCB",
        "5A111915-BE36-4E01-A7E5-04B1672EAD32",
        "912C8C85-51F0-491E-9774-3900AFEF0FD7",
    ],
    // Light Style 3
    [
        "616DA210-FB5B-4158-B5E0-FEB733F419BA",
        "BC89EF96-8CEA-46FF-86C4-4CE0E7609802",
        "5DA37D80-6434-44D0-A028-1B22A696006F",
        "8799B23B-EC83-4686-B30A-512413B5E67A",
        "ED083AE6-46FA-4A59-8FB0-9F97EB10719F",
        "BDBED569-4797-4DF1-A0F4-6AAB3CD982D8",
        "E8B1032C-EA38-4F05-BA0D-38AFFFC7BED3",
    ],
    // Medium Style 1
    [
        "793D81CF-94F2-401A-BA57-92F5A7B2D0C5",
        "B301B821-A1FF-4177-AEE7-76D212191A09",
        "9DCAF9ED-07DC-4A11-8D7F-57B35C25682E",
        "1FECB4D8-DB02-4DC6-A0A2-4F2EBAE1DC90",
        "1E171933-4619-4E11-9A3F-F7608DF75F80",
        "FABFCF23-3B69-468F-B69F-88F6DE6A72F2",
        "10A1B5D5-9B99-4C35-A422-299274C87663",
    ],
    // Medium Style 2
    [
        "073A0DAA-6AF3-43AB-8588-CEC1D06C72B9",
        "5C22544A-7EE6-4342-B048-85BDC9FD1C3A",
        "21E4AEA4-8DFA-4A89-87EB-49C32662AFE0",
        "F5AB1C69-6EDB-4FF4-983F-18BD219EF322",
        "00A15C55-8517-42AA-B614-E9B94910E393",
        "7DF18680-E054-41AD-8BC1-D1AEF772440D",
        "93296810-A885-4BE3-A3E7-6D5BEEA58F35",
    ],
    // Medium Style 3
    [
        "8EC20E35-A176-4012-BC5E-935CFFF8708E",
        "6E25E649-3F16-4E02-A733-19D2CDBF48F0",
        "85BE263C-DBD7-4A20-BB59-AAB30ACAA65A",
        "EB344D84-9AFB-497E-A393-DC336BA19D2E",
        "EB9631B5-78F2-41C9-869B-9F39066F8104",
        "74C1A8A3-306A-4EB7-A6B1-4F7E0EB9C5D6",
        "2A488322-F2BA-4B5B-9748-0D474271808F",
    ],
    // Medium Style 4
    [
        "D7AC3CCA-C797-4891-BE02-D94E43425B78",
        "69CF1AB2-1976-4502-BF36-3FF5EA218861",
        "8A107856-5554-42FB-B03E-39F5DBC370BA",
        "0505E3EF-67EA-436B-97B2-0124C06EBD24",
        "C4B1156A-380E-4F78-BDF5-A606A8083BF9",
        "22838BEF-8BB2-4498-84A7-C5851F593DF1",
        "16D9F66E-5EB9-4882-86FB-DCBF35E3C3E4",
    ],
    // Dark Style 1
    [
        "E8034E78-7F5D-4C2E-B375-FC64B27BC917",
        "125E5076-3810-47DD-B79F-674D7AD40C01",
        "37CE84F3-28C3-443E-9E96-99CF82512B78",
        "D03447BB-5D67-496B-8E87-E561075AD55C",
        "E929F9F4-4A8F-4326-A1B4-22849713DDAB",
        "8FD4443E-F989-4FC4-A0C8-D5A2AF1F390B",
        "AF606853-7671-496A-8E4F-DF71F8EC918B",
    ],
    // Dark Style 2
    [
        "5202B0CA-FC54-4496-8BCA-5EF66A818D29",
        "0660B408-B3CF-4A94-85FC-2B1E0A45F4A2",
        "",
        "91EBBBCC-DAD2-459C-BE2E-F6DE35CF9A28",
        "",
        "46F890A9-2807-4EBB-B81D-B2AA78EC7F39",
        "",
    ],
];

/// A built-in style by its id, made the first time a table uses it.
fn builtin(id: &str) -> Option<&'static TableStyle> {
    static MADE: [OnceLock<TableStyle>; 77] = [const { OnceLock::new() }; 77];
    let id = id.trim_matches(['{', '}']);
    let (kind, accent) =
        BUILT_IN.iter().enumerate().find_map(|(k, row)| Some((k, row.iter().position(|i| i.eq_ignore_ascii_case(id))?)))?;
    (!id.is_empty()).then(|| MADE[kind * 7 + accent].get_or_init(|| make_builtin(kind, accent)))
}

const ALL_PARTS: [&str; 7] = ["wholeTbl", "band1H", "band1V", "lastCol", "firstCol", "lastRow", "firstRow"];
const OUTSIDE: [&str; 4] = ["left", "right", "top", "bottom"];
const EVERY_SIDE: [&str; 6] = ["left", "right", "top", "bottom", "insideH", "insideV"];

fn make_builtin(kind: usize, accent: usize) -> TableStyle {
    const ACCENTS: [&str; 6] = ["accent1", "accent2", "accent3", "accent4", "accent5", "accent6"];
    let accented = accent > 0;
    // The style's main color: its accent, or the text's color.
    let main = if accented {
        ACCENTS[accent - 1]
    } else if matches!(kind, 1..=4) {
        "tx1"
    } else {
        "dk1"
    };
    let color = |slot: &str| Some(Color::scheme(slot));
    let faint = |by: &str, amount| Some(Color::scheme(main).with(by, amount));
    let [mut whole, mut band_h, mut band_v, mut last_col, mut first_col, mut last_row, mut first_row] =
        ALL_PARTS.map(|name| style_part(name, None, !matches!(name, "wholeTbl" | "band1H" | "band1V"), None));
    let border = |part: &mut Element, sides: &[&str], color: Option<Color>, pen: Pen| {
        for side in sides {
            style_border(part, side, color.clone(), pen);
        }
    };
    let bands = |h: &mut Element, v: &mut Element, fill: Option<Color>| {
        set_fill(h, fill.clone());
        set_fill(v, fill);
    };
    let pt = |points: i64| Pen::Width(points * 12700);
    let mut background = None;
    // From Microsoft's definitions (MS-OE376, 2.1.1343).
    match kind {
        // Themed: nothing at all, or the accent's grid under a filled header.
        0 if !accented => return TableStyle::default(),
        0 => {
            background = Some(theme_fill(2, main));
            set_text(&mut whole, "dk1");
            border(&mut whole, &EVERY_SIDE, color(main), Pen::Theme(1));
            bands(&mut band_h, &mut band_v, faint("alpha", 40000));
            border(&mut last_col, &["left"], color(main), Pen::Theme(2));
            border(&mut first_col, &["right"], color(main), Pen::Theme(2));
            border(&mut last_row, &["top", "bottom"], color(main), Pen::Theme(2));
            set_fill(&mut first_row, color(main));
            set_text(&mut first_row, "lt1");
            border(&mut first_row, &["bottom"], color("lt1"), Pen::Theme(2));
        }
        1 if !accented => {
            set_text(&mut whole, "tx1");
            border(&mut whole, &EVERY_SIDE, color("tx1"), pt(1));
            return TableStyle::from_parts([whole]);
        }
        1 => {
            background = Some(theme_fill(3, main));
            set_text(&mut whole, "lt1");
            border(&mut whole, &OUTSIDE, faint("tint", 50000), Pen::Theme(1));
            bands(&mut band_h, &mut band_v, Some(Color::scheme("lt1").with("alpha", 20000)));
            for (part, side) in [(&mut last_row, "top"), (&mut first_col, "right"), (&mut last_col, "left")] {
                border(part, &[side], color("lt1"), Pen::Theme(2));
            }
            border(&mut first_row, &["bottom"], color("lt1"), Pen::Theme(3));
        }
        // Light: lines, and at most a filled header.
        2 | 4 => {
            set_text(&mut whole, "tx1");
            border(&mut whole, if kind == 2 { &["top", "bottom"] } else { &EVERY_SIDE }, color(main), pt(1));
            bands(&mut band_h, &mut band_v, faint("alpha", 20000));
            border(&mut first_row, &["bottom"], color(main), pt(if kind == 2 { 1 } else { 2 }));
            border(&mut last_row, &["top"], color(main), pt(if kind == 2 { 1 } else { 4 }));
        }
        3 => {
            set_text(&mut whole, "tx1");
            border(&mut whole, &OUTSIDE, color(main), Pen::Theme(1));
            border(&mut band_h, &["top", "bottom"], color(main), Pen::Theme(1));
            border(&mut band_v, &["left", "right"], color(main), Pen::Theme(1));
            set_fill(&mut first_row, color(main));
            set_text(&mut first_row, "bg1");
            border(&mut last_row, &["top"], color(main), pt(4));
        }
        // Medium.
        5 => {
            set_fill(&mut whole, color("lt1"));
            set_text(&mut whole, "dk1");
            border(&mut whole, &["left", "right", "top", "bottom", "insideH"], color(main), pt(1));
            bands(&mut band_h, &mut band_v, faint("tint", 20000));
            set_fill(&mut first_row, color(main));
            set_text(&mut first_row, "lt1");
            set_fill(&mut last_row, color("lt1"));
            border(&mut last_row, &["top"], color(main), pt(4));
        }
        6 => {
            set_fill(&mut whole, faint("tint", 20000));
            set_text(&mut whole, "dk1");
            border(&mut whole, &EVERY_SIDE, color("lt1"), pt(1));
            bands(&mut band_h, &mut band_v, faint("tint", 40000));
            for part in [&mut last_col, &mut first_col, &mut last_row, &mut first_row] {
                set_fill(part, color(main));
                set_text(part, "lt1");
            }
            border(&mut last_row, &["top"], color("lt1"), pt(3));
            border(&mut first_row, &["bottom"], color("lt1"), pt(3));
        }
        7 => {
            set_fill(&mut whole, color("lt1"));
            set_text(&mut whole, "dk1");
            border(&mut whole, &["top", "bottom"], color("dk1"), pt(2));
            bands(&mut band_h, &mut band_v, Some(Color::scheme("dk1").with("tint", 20000)));
            for part in [&mut last_col, &mut first_col, &mut first_row] {
                set_fill(part, color(main));
                set_text(part, "lt1");
            }
            border(&mut first_row, &["bottom"], color("dk1"), pt(2));
            set_fill(&mut last_row, color("lt1"));
            border(&mut last_row, &["top"], color("dk1"), pt(4));
        }
        8 => {
            // The header's text is the table's: only its fill and weight set it apart.
            set_text(&mut whole, "dk1");
            border(&mut whole, &EVERY_SIDE, color(main), pt(1));
            bands(&mut band_h, &mut band_v, faint("tint", 40000));
            for part in [&mut whole, &mut first_row, &mut last_row] {
                set_fill(part, faint("tint", 20000));
            }
            border(&mut last_row, &["top"], color(main), pt(2));
        }
        // Dark: an accent gets darker, black gets lighter.
        9 => {
            let (rows, columns, total) = if accented {
                (faint("shade", 60000), faint("shade", 60000), faint("shade", 40000))
            } else {
                (faint("tint", 40000), faint("tint", 60000), faint("tint", 60000))
            };
            set_fill(&mut whole, if accented { color(main) } else { faint("tint", 20000) });
            set_text(&mut whole, "lt1");
            bands(&mut band_h, &mut band_v, rows);
            set_fill(&mut first_col, columns.clone());
            set_fill(&mut last_col, columns);
            set_fill(&mut last_row, total);
            set_fill(&mut first_row, color("dk1"));
            for (part, side) in [(&mut first_col, "right"), (&mut last_col, "left"), (&mut last_row, "top"), (&mut first_row, "bottom")] {
                border(part, &[side], color("lt1"), pt(2));
            }
        }
        _ => {
            set_fill(&mut whole, faint("tint", 20000));
            set_text(&mut whole, "dk1");
            bands(&mut band_h, &mut band_v, faint("tint", 40000));
            // The header is in the accent after the style's own.
            set_fill(&mut first_row, color(if accented { ACCENTS[accent] } else { "dk1" }));
            set_text(&mut first_row, "lt1");
            set_fill(&mut last_row, faint("tint", 20000));
            border(&mut last_row, &["top"], color("dk1"), pt(4));
        }
    }
    let mut style = TableStyle::from_parts([whole, band_h, band_v, last_col, first_col, last_row, first_row]);
    style.parts.extend(background.map(|b| (b.local.to_string(), b)));
    style
}

fn fill_xml(fill: Option<Color>) -> Element {
    match fill {
        Some(color) => Element::new(ns::A, "solidFill").with_child(color.to_drawingml()),
        None => Element::new(ns::A, "noFill"),
    }
}

/// A style's part. Without a fill it leaves what's under it.
fn style_part(name: &str, fill: Option<Color>, bold: bool, text: Option<&str>) -> Element {
    let mut part = Element::new(ns::A, name);
    if bold {
        part.push(Element::new(ns::A, "tcTxStyle").with_attr("", "b", "on"));
    }
    if let Some(slot) = text {
        set_text(&mut part, slot);
    }
    if fill.is_some() {
        set_fill(&mut part, fill);
    }
    part
}

fn set_text(part: &mut Element, slot: &str) {
    part.child_or_insert(ns::A, "tcTxStyle").push(Color::scheme(slot).to_drawingml());
}

fn set_fill(part: &mut Element, fill: Option<Color>) {
    let fill = Element::new(ns::A, "fill").with_child(fill_xml(fill));
    part.child_or_insert(ns::A, "tcStyle").push(fill);
}

/// How wide a style's line is: EMUs, or one of the theme's three.
#[derive(Copy, Clone)]
enum Pen {
    Width(i64),
    Theme(u8),
}

fn style_border(part: &mut Element, side: &str, color: Option<Color>, pen: Pen) {
    let line = match pen {
        Pen::Width(w) => Element::new(ns::A, "ln").with_attr("", "w", w.to_string()).with_child(fill_xml(color)),
        Pen::Theme(idx) => {
            let mut line = Element::new(ns::A, "lnRef").with_attr("", "idx", idx.to_string());
            line.children.extend(color.map(|c| office_core::xml::Node::Element(c.to_drawingml())));
            line
        }
    };
    part.child_or_insert(ns::A, "tcStyle").child_or_insert(ns::A, "tcBdr").push(Element::new(ns::A, side).with_child(line));
}

/// A table's background: the theme's fill number `idx`, in `slot`'s color.
fn theme_fill(idx: u8, slot: &str) -> Element {
    let fill = Element::new(ns::A, "fillRef").with_attr("", "idx", idx.to_string()).with_child(Color::scheme(slot).to_drawingml());
    Element::new(ns::A, "tblBg").with_child(fill)
}

/// The style a table uses: the deck's, or one built into PowerPoint. A table that names none has none.
/// (The deck's default is for tables made later.)
pub fn style_for<'a>(styles: &'a TableStyles, t: &Table) -> &'a TableStyle {
    static NONE: OnceLock<TableStyle> = OnceLock::new();
    let named = t.style.as_deref().and_then(|id| styles.styles.get(id).or_else(|| builtin(id)));
    named.unwrap_or_else(|| NONE.get_or_init(TableStyle::default))
}

/// Whether a deck can use a table style, its own or built in.
pub fn known(styles: &TableStyles, id: &str) -> bool {
    styles.styles.contains_key(id) || builtin(id).is_some()
}

/// A cell's own `a:tcPr`, with what the model says in it.
pub fn cell_markup(cell: &Cell) -> Element {
    let mut pr = cell.origin.get().and_then(|o| o.child(ns::A, "tcPr")).cloned().unwrap_or_else(|| Element::new(ns::A, "tcPr"));
    if pr.child(ns::A, "solidFill").and_then(Color::in_drawingml) != cell.fill {
        pr.clear(ns::A, TC_PR[7]);
        if let Some(c) = &cell.fill {
            pr.place(fill_xml(Some(c.clone())), TC_PR);
        }
    }
    pr
}

/// What a cell gets from its table's style, as an `a:tcPr`.
pub fn inherited(paint: &Paint, t: &Table, style: &TableStyle, r: usize, c: usize) -> Element {
    let mut out = Element::new(ns::A, "tcPr");
    let solid = |css: &str| fill_xml(Rgb::parse(css.trim_start_matches('#').get(..6).unwrap_or_default()).map(Color::rgb));
    if let Some(behind) = background(paint, style) {
        out.place(solid(&behind), TC_PR);
    }
    let Some(cell) = t.rows.get(r).and_then(|row| row.cells.get(c)) else { return out };
    for name in parts_for(t, r, c) {
        let Some(tc) = style.parts.get(name).and_then(|p| p.child(ns::A, "tcStyle")) else { continue };
        if let Some(fill) = tc.child(ns::A, "fill").and_then(|f| f.elements().next()) {
            out.place(fill.clone(), TC_PR);
        }
        for (side, local) in sides_of(t, tc, name, cell, r, c).into_iter().zip(["lnT", "lnR", "lnB", "lnL"]) {
            let Some(side) = side else { continue };
            let ln = side.child(ns::A, "ln").cloned().unwrap_or_else(|| match side_line(paint, side) {
                Some(l) => {
                    let ln = Element::new(ns::A, "ln").with_attr("", "w", ((l.width * 9525.0) as i64).to_string());
                    ln.with_child(solid(&l.color))
                }
                None => Element::new(ns::A, "ln").with_child(fill_xml(None)),
            });
            out.place(Element { local: local.into(), ..ln }, TC_PR);
        }
    }
    out
}

/// The paragraphs before one in its cell.
pub fn above<'a>(t: &'a Table, para: &office_engine::pos::Path) -> &'a [office_core::model::Block] {
    let place = para.cell().and_then(|(_, r, c)| t.rows.get(r as usize)?.cells.get(c as usize));
    place.and_then(|cell| cell.blocks.get(..para.block() as usize)).unwrap_or_default()
}

/// The borders a style's part gives a cell: top, right, bottom and left.
fn sides_of<'a>(t: &Table, tc: &'a Element, part: &str, cell: &Cell, r: usize, c: usize) -> [Option<&'a Element>; 4] {
    let ncols = t.columns.len().max(t.rows.iter().map(|r| r.cells.len()).max().unwrap_or(0)).max(1);
    let last_row = r + cell.row_span.max(1) as usize >= t.rows.len();
    let last_col = c + cell.col_span.max(1) as usize >= ncols;
    let bdr = tc.child(ns::A, "tcBdr");
    let side = |outer: &str, inner: &str, edge: bool| bdr.and_then(|b| b.child(ns::A, if edge { outer } else { inner }));
    [
        side("top", "insideH", r == 0 || part == "firstRow" || part == "lastRow"),
        side("right", "insideV", last_col || part == "firstCol" || part == "lastCol"),
        side("bottom", "insideH", last_row || part == "firstRow" || part == "lastRow"),
        side("left", "insideV", c == 0 || part == "firstCol" || part == "lastCol"),
    ]
}

/// Which parts apply to a cell, least to most important, as the table's flags turn them on.
fn parts_for(t: &Table, row: usize, col: usize) -> Vec<&'static str> {
    let pr = t.origin.get().and_then(|o| o.child(ns::A, "tblPr"));
    let flag = |k: &str| pr.and_then(|p| p.attr(k)).and_then(parse_bool).unwrap_or(false);
    let rows = t.rows.len();
    let cols = t.columns.len().max(1);
    let first_row = flag("firstRow");
    let first_col = flag("firstCol");
    let mut out = vec!["wholeTbl"];
    if flag("bandRow") {
        let r = row.saturating_sub(first_row as usize);
        if !(first_row && row == 0) {
            out.push(if r.is_multiple_of(2) { "band1H" } else { "band2H" });
        }
    }
    if flag("bandCol") {
        let c = col.saturating_sub(first_col as usize);
        out.push(if c.is_multiple_of(2) { "band1V" } else { "band2V" });
    }
    if flag("lastCol") && col + 1 == cols {
        out.push("lastCol");
    }
    if first_col && col == 0 {
        out.push("firstCol");
    }
    if flag("lastRow") && row + 1 == rows {
        out.push("lastRow");
    }
    if first_row && row == 0 {
        out.push("firstRow");
    }
    out
}

/// A table style's text formatting for a cell.
#[derive(Clone, Debug, Default)]
pub struct PartText {
    pub bold: Option<bool>,
    pub color: Option<Color>,
}

pub fn text_for(t: &Table, style: &TableStyle, row: usize, col: usize) -> PartText {
    let mut out = PartText::default();
    for name in parts_for(t, row, col) {
        let Some(tx) = style.parts.get(name).and_then(|p| p.child(ns::A, "tcTxStyle")) else { continue };
        if let Some(b) = tx.attr("b") {
            out.bold = Some(b == "on");
        }
        if let Some(c) = tx.elements().find(|e| !e.is(ns::A, "fontRef") && !e.is(ns::A, "font")).and_then(Color::from_drawingml) {
            out.color = Some(c);
        }
    }
    out
}

/// An entry of one of the theme's lists of looks (`lnStyleLst`, `fillStyleLst`), which count from 1.
fn theme_look<'a>(paint: &Paint<'a>, list: &str, reference: &Element) -> Option<&'a Element> {
    fills::theme_look(paint, list, reference.attr("idx")?.parse().ok()?)
}

/// A cell's fill: its color, or what isn't one, whose pictures are `owner`'s.
fn cell_fill(paint: &Paint, fill: &Fill, owner: Owner) -> (Option<String>, Option<Rich>) {
    match fill {
        Fill::Other { xml } => match Rich::parse(paint, xml, None, owner) {
            Some(rich) => (None, Some(rich)),
            None => (super::draw::fill_css(paint, fill), None),
        },
        _ => (super::draw::fill_css(paint, fill), None),
    }
}

/// The color behind a table (`a:tblBg`): a fill, or one of the theme's in a color given here. A
/// gradient is its middle color.
fn background(paint: &Paint, style: &TableStyle) -> Option<String> {
    let bg = style.parts.get("tblBg")?;
    if let Some(fill) = bg.child(ns::A, "fill").and_then(Fill::in_children) {
        return super::draw::fill_css(paint, &fill);
    }
    let reference = bg.child(ns::A, "fillRef")?;
    let mut color = Color::in_drawingml(reference)?;
    if let Some(look) = theme_look(paint, "fillStyleLst", reference) {
        if look.is(ns::A, "noFill") {
            return None;
        }
        let stops: Vec<&Element> = look.child(ns::A, "gsLst").map(|l| l.children_named(ns::A, "gs").collect()).unwrap_or_default();
        let themed = Color::in_drawingml(stops.get(stops.len() / 2).copied().unwrap_or(look));
        match themed {
            Some(t) if t.base == Color::scheme("phClr").base => color.transforms.extend(t.transforms),
            Some(t) => color = t,
            None => {}
        }
    }
    Some(paint.color(&color).css())
}

/// A style's border on one side: its own line, or one of the theme's in a color given here.
fn side_line(paint: &Paint, side: &Element) -> Option<BorderLine> {
    if let Some(ln) = side.child(ns::A, "ln") {
        return line(paint, ln);
    }
    let reference = side.child(ns::A, "lnRef")?;
    let color = Color::in_drawingml(reference).filter(|_| reference.attr("idx") != Some("0"))?;
    let width = theme_look(paint, "lnStyleLst", reference).and_then(|l| l.attr("w")).and_then(|w| w.parse::<f64>().ok());
    Some(BorderLine { width: width.map_or(1.0, |w| w / 9525.0).max(0.5), color: paint.color(&color).css(), style: "solid" })
}

fn line(paint: &Paint, ln: &Element) -> Option<BorderLine> {
    let fill = Fill::in_children(ln);
    let color = match fill {
        Some(Fill::None) => return None,
        Some(f) => super::draw::fill_css(paint, &f)?,
        None => return None,
    };
    let w = ln.attr("w").and_then(|w| w.parse::<f64>().ok()).map(|w| w / 9525.0).unwrap_or(1.0);
    let dash = ln.child(ns::A, "prstDash").and_then(|d| d.attr("val"));
    Some(BorderLine { width: w.max(0.5), color, style: super::draw::dash_name(dash) })
}

/// How a table looks: columns, each cell's fill, borders, margins and anchoring. The fills that aren't
/// one color go in `fills`. `part` is the one table styles are in.
pub fn look(paint: &Paint, t: &Table, style: &TableStyle, width: f64, part: &str, fills: &mut CellFills) -> TableLook {
    let ncols = t.columns.len().max(t.rows.iter().map(|r| r.cells.len()).max().unwrap_or(0)).max(1);
    let mut columns: Vec<f64> = (0..ncols).map(|c| t.columns.get(c).map(|e| emu_px(*e)).unwrap_or(0.0)).collect();
    if columns.iter().sum::<f64>() <= 1.0 {
        columns = vec![width / ncols as f64; ncols];
    }
    let behind = background(paint, style);
    let mut cells: Vec<Vec<CellLook>> = t
        .rows
        .iter()
        .enumerate()
        .map(|(r, row)| {
            row.cells
                .iter()
                .enumerate()
                .map(|(c, cell)| {
                    let mut look = CellLook {
                        fill: behind.clone(),
                        diagonals: [None, None],
                        splits: Vec::new(),
                        borders: [None, None, None, None],
                        margins: [4.8, 9.6, 4.8, 9.6],
                        valign: 0,
                        turn: 0,
                    };
                    let mut rich = None;
                    for name in parts_for(t, r, c) {
                        let Some(tc) = style.parts.get(name).and_then(|p| p.child(ns::A, "tcStyle")) else { continue };
                        if let Some(f) = tc.child(ns::A, "fill").and_then(Fill::in_children) {
                            (look.fill, rich) = cell_fill(paint, &f, Owner::Part(part.to_string()));
                        }
                        for (i, s) in sides_of(t, tc, name, cell, r, c).into_iter().enumerate() {
                            if let Some(side) = s {
                                look.borders[i] = side_line(paint, side);
                            }
                        }
                    }
                    // The cell's own formatting.
                    if let Some(f) = &cell.fill {
                        (look.fill, rich) = (Some(paint.color(f).css()), None);
                    }
                    if let Some(pr) = cell.origin.get().and_then(|o| o.child(ns::A, "tcPr")) {
                        match Fill::in_children(pr) {
                            Some(Fill::None) => (look.fill, rich) = (None, None),
                            Some(f @ Fill::Other { .. }) if cell.fill.is_none() => (look.fill, rich) = cell_fill(paint, &f, Owner::Shape),
                            _ => {}
                        }
                        for (i, k) in ["lnT", "lnR", "lnB", "lnL"].iter().enumerate() {
                            if let Some(ln) = pr.child(ns::A, k) {
                                look.borders[i] = line(paint, ln);
                            }
                        }
                        let m = |k: &str| pr.attr(k).and_then(|v| v.parse::<f64>().ok()).map(|v| v / 9525.0);
                        for (i, k) in ["marT", "marR", "marB", "marL"].iter().enumerate() {
                            if let Some(v) = m(k) {
                                look.margins[i] = v;
                            }
                        }
                        look.valign = match pr.attr("anchor") {
                            Some("ctr") => 1,
                            Some("b") => 2,
                            _ => 0,
                        };
                    }
                    if let Some(rich) = rich {
                        fills.insert((r as u32, c as u32), rich);
                    }
                    look
                })
                .collect()
        })
        .collect();
    // Along a merged cell's side, each of the cells it's made of can say what the line is beside it.
    for (r, row) in t.rows.iter().enumerate() {
        for (c, cell) in row.cells.iter().enumerate().filter(|(_, x)| !x.covered && (x.row_span > 1 || x.col_span > 1)) {
            let last = (r + cell.row_span.max(1) as usize - 1, c + cell.col_span.max(1) as usize - 1);
            let last = (last.0.min(t.rows.len() - 1), last.1.min(row.cells.len() - 1));
            for (side, name) in ["lnT", "lnR", "lnB", "lnL"].into_iter().enumerate() {
                let own = |r: usize, c: usize| {
                    let ln = t.rows[r].cells.get(c)?.origin.get()?.child(ns::A, "tcPr")?.child(ns::A, name)?;
                    Some(line(paint, ln))
                };
                let along: Vec<_> = match side {
                    0 => (c..=last.1).map(|c| own(r, c)).collect(),
                    1 => (r..=last.0).map(|r| own(r, last.1)).collect(),
                    2 => (c..=last.1).map(|c| own(last.0, c)).collect(),
                    _ => (r..=last.0).map(|r| own(r, c)).collect(),
                };
                let look = &mut cells[r][c];
                let lines: Vec<_> = along.into_iter().map(|l| l.unwrap_or_else(|| look.borders[side].clone())).collect();
                if lines.windows(2).all(|w| w[0] == w[1]) {
                    look.borders[side] = lines.into_iter().next().flatten();
                } else {
                    look.splits.push((side, lines));
                }
            }
        }
    }
    let heights = t.rows.iter().map(|row| row.height.map(|h| (emu_px(h), false))).collect();
    TableLook { columns, indent: 0.0, cells, heights, whole: Vec::new(), rtl: false, float: None }
}
