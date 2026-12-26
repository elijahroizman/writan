//! The `.xlsx` file: a [`Book`] as SpreadsheetML. Elements are in the order the schema gives them.

use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};
use std::fmt::Write;

use office_legacy::package::{Relations, LARGEST_PART};
use office_legacy::xml::escape;

use super::book::*;

const MAIN: &str = "xmlns=\"http://schemas.openxmlformats.org/spreadsheetml/2006/main\" \
     xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\"";
const SHEET: &str = "officedocument.spreadsheetml.";
/// Links in one sheet, and areas with rules for what's typed. Excel opens no more.
const MOST_LINKS: usize = 65_530;

pub fn fits(text: &str, units: usize) -> bool {
    text.len() <= units || text.encode_utf16().take(units + 1).count() <= units
}

/// The start of a text, `units` UTF-16 units long at most.
pub fn cut(text: &str, units: usize) -> &str {
    if fits(text, units) {
        return text;
    }
    let mut left = units;
    let end = text.char_indices().find(|(_, c)| match left.checked_sub(c.len_utf16()) {
        Some(rest) => {
            left = rest;
            false
        }
        None => true,
    });
    &text[..end.map_or(text.len(), |(at, _)| at)]
}

/// A cell's text. What XML can't hold is written `_x000D_`, and so is text that looks like that.
fn string(text: &str) -> Cow<'_, str> {
    let plain = |c: char| !matches!(c, '&' | '<' | '>' | '\0'..='\u{8}' | '\u{B}'..='\u{1F}' | '\u{FFFE}' | '\u{FFFF}');
    if text.chars().all(plain) && !text.contains("_x") {
        return text.into();
    }
    let mut out = String::with_capacity(text.len() + 16);
    for (at, c) in text.char_indices() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '_' if text.as_bytes()[at..].get(1) == Some(&b'x') && text.as_bytes().get(at + 6) == Some(&b'_') => out.push_str("_x005F_"),
            _ if plain(c) => out.push(c),
            _ => _ = write!(out, "_x{:04X}_", c as u32),
        }
    }
    out.into()
}

/// A formula, whose texts may have more than one line.
pub fn formula(text: &str) -> Cow<'_, str> {
    if text.contains(['\n', '\r']) {
        // Line by line, since the rest of what's escaped has no lines in it.
        let lines: Vec<_> = text.replace("\r\n", "\n").split(['\n', '\r']).map(|l| escape(l).into_owned()).collect();
        return lines.join("\n").replace("&#9;", "\t").into();
    }
    escape(text)
}

/// An attribute that may have more than one line.
fn lines(text: &str) -> String {
    text.split('\n').map(|l| escape(l).into_owned()).collect::<Vec<_>>().join("&#10;")
}

pub fn number(out: &mut String, v: f64) {
    let size = v.abs();
    let _ = match size {
        0.0 => write!(out, "0"),
        1e-5..1e17 => write!(out, "{v}"),
        _ => write!(out, "{v:E}"),
    };
}

fn flag(out: &mut String, name: &str, on: bool) {
    if on {
        let _ = write!(out, " {name}=\"1\"");
    }
}

pub fn color(out: &mut String, tag: &str, color: Color) {
    let _ = match color {
        Color::Auto => write!(out, "<{tag} auto=\"1\"/>"),
        Color::Rgb([r, g, b]) => write!(out, "<{tag} rgb=\"FF{r:02X}{g:02X}{b:02X}\"/>"),
        Color::Indexed(n) => write!(out, "<{tag} indexed=\"{n}\"/>"),
        Color::Theme(n, 0) => write!(out, "<{tag} theme=\"{n}\"/>"),
        Color::Theme(n, tint) => write!(out, "<{tag} theme=\"{n}\" tint=\"{}\"/>", tint as f64 / 32767.0),
    };
}

const UNDERLINES: [(u8, &str); 4] = [(1, "single"), (2, "double"), (0x21, "singleAccounting"), (0x22, "doubleAccounting")];

pub fn underline(out: &mut String, kind: u8) {
    match UNDERLINES.iter().find(|u| u.0 == kind) {
        Some((1, _)) => out.push_str("<u/>"),
        Some((_, name)) => _ = write!(out, "<u val=\"{name}\"/>"),
        None => {}
    }
}

/// A font's inside. `name` is `name`, or `rFont` in a text.
fn font(out: &mut String, f: &Font, name: &str) {
    for (tag, on) in [("b", f.bold), ("i", f.italic), ("strike", f.strike), ("outline", f.outline), ("shadow", f.shadow)] {
        if on {
            let _ = write!(out, "<{tag}/>");
        }
    }
    underline(out, f.underline);
    if let Some(place) = [None, Some("superscript"), Some("subscript")].get(f.raised as usize).copied().flatten() {
        let _ = write!(out, "<vertAlign val=\"{place}\"/>");
    }
    let _ = write!(out, "<sz val=\"{}\"/>", f.size.clamp(20, 8191) as f64 / 20.0);
    if let Some(c) = f.color {
        color(out, "color", c);
    }
    let _ = write!(out, "<{name} val=\"{}\"/>", escape(cut(&f.name, 31)));
    if (1..=14).contains(&f.family) {
        let _ = write!(out, "<family val=\"{}\"/>", f.family);
    }
    // 1 is whatever suits the font.
    if f.charset > 1 {
        let _ = write!(out, "<charset val=\"{}\"/>", f.charset);
    }
    if let Some(scheme) = [None, Some("major"), Some("minor")].get(f.scheme as usize).copied().flatten() {
        let _ = write!(out, "<scheme val=\"{scheme}\"/>");
    }
}

const PATTERNS: [&str; 19] = [
    "none",
    "solid",
    "mediumGray",
    "darkGray",
    "lightGray",
    "darkHorizontal",
    "darkVertical",
    "darkDown",
    "darkUp",
    "darkGrid",
    "darkTrellis",
    "lightHorizontal",
    "lightVertical",
    "lightDown",
    "lightUp",
    "lightGrid",
    "lightTrellis",
    "gray125",
    "gray0625",
];

pub fn fill(out: &mut String, f: &Fill) {
    out.push_str("<fill>");
    match f {
        Fill::Gradient(xml) => out.push_str(xml),
        Fill::Pattern(kind, front, back) => {
            let _ = write!(out, "<patternFill patternType=\"{}\"", PATTERNS.get(*kind as usize).unwrap_or(&"none"));
            if front.is_none() && back.is_none() {
                out.push_str("/>");
            } else {
                out.push('>');
                for (tag, c) in [("fgColor", front), ("bgColor", back)] {
                    if let Some(c) = c {
                        color(out, tag, *c);
                    }
                }
                out.push_str("</patternFill>");
            }
        }
    }
    out.push_str("</fill>");
}

const EDGES: [&str; 14] = [
    "none",
    "thin",
    "medium",
    "dashed",
    "dotted",
    "thick",
    "double",
    "hair",
    "mediumDashed",
    "dashDot",
    "mediumDashDot",
    "dashDotDot",
    "mediumDashDotDot",
    "slantDashDot",
];

/// A side of a border.
pub fn edge(out: &mut String, tag: &str, Edge(style, c): Edge) {
    let Some(name) = EDGES.get(style as usize).filter(|_| style > 0) else {
        let _ = write!(out, "<{tag}/>");
        return;
    };
    let _ = write!(out, "<{tag} style=\"{name}\">");
    color(out, "color", c.unwrap_or(Color::Auto));
    let _ = write!(out, "</{tag}>");
}

fn border(out: &mut String, b: &Border) {
    out.push_str("<border");
    flag(out, "diagonalUp", b.up);
    flag(out, "diagonalDown", b.down);
    out.push('>');
    for (tag, e) in [("left", b.left), ("right", b.right), ("top", b.top), ("bottom", b.bottom), ("diagonal", b.diagonal)] {
        edge(out, tag, e);
    }
    out.push_str("</border>");
}

/// `None` for the place a cell's text has anyway.
pub fn alignment(a: &Align) -> Option<String> {
    if *a == Align::default() {
        return None;
    }
    let mut out = String::from("<alignment");
    const ACROSS: [&str; 8] = ["general", "left", "center", "right", "fill", "justify", "centerContinuous", "distributed"];
    const DOWN: [&str; 5] = ["top", "center", "bottom", "justify", "distributed"];
    if let Some(name) = ACROSS.get(a.horizontal as usize).filter(|_| a.horizontal > 0) {
        let _ = write!(out, " horizontal=\"{name}\"");
    }
    if let Some(name) = DOWN.get(a.vertical as usize).filter(|_| a.vertical != 2) {
        let _ = write!(out, " vertical=\"{name}\"");
    }
    if matches!(a.rotation, 1..=180 | 255) {
        let _ = write!(out, " textRotation=\"{}\"", a.rotation);
    }
    flag(&mut out, "wrapText", a.wrap);
    if a.indent > 0 {
        let _ = write!(out, " indent=\"{}\"", a.indent);
    }
    flag(&mut out, "justifyLastLine", a.justify_last);
    flag(&mut out, "shrinkToFit", a.shrink);
    if matches!(a.reading, 1 | 2) {
        let _ = write!(out, " readingOrder=\"{}\"", a.reading);
    }
    out.push_str("/>");
    Some(out)
}

fn xf(out: &mut String, x: &Xf, base: Option<&Xf>) {
    let _ = write!(out, "<xf numFmtId=\"{}\" fontId=\"{}\" fillId=\"{}\" borderId=\"{}\"", x.format, x.font, x.fill, x.border);
    let apply = [
        ("applyNumberFormat", own::FORMAT, base.is_some_and(|b| b.format != x.format)),
        ("applyFont", own::FONT, base.is_some_and(|b| b.font != x.font)),
        ("applyFill", own::FILL, base.is_some_and(|b| b.fill != x.fill)),
        ("applyBorder", own::BORDER, base.is_some_and(|b| b.border != x.border)),
        ("applyAlignment", own::ALIGN, base.is_some_and(|b| b.align != x.align)),
        ("applyProtection", own::PROTECTION, base.is_some_and(|b| (b.locked, b.hidden) != (x.locked, x.hidden))),
    ];
    if base.is_some() {
        let _ = write!(out, " xfId=\"{}\"", x.base);
    }
    flag(out, "quotePrefix", x.quote);
    for (name, bit, differs) in apply {
        match base {
            Some(_) => flag(out, name, differs || x.own & bit != 0),
            // A named style has all of these unless it says not.
            None if x.own & bit == 0 => _ = write!(out, " {name}=\"0\""),
            None => {}
        }
    }
    let align = alignment(&x.align);
    if align.is_none() && x.locked && !x.hidden {
        out.push_str("/>");
        return;
    }
    out.push('>');
    out.push_str(&align.unwrap_or_default());
    if !x.locked || x.hidden {
        let _ = write!(out, "<protection locked=\"{}\" hidden=\"{}\"/>", x.locked as u8, x.hidden as u8);
    }
    out.push_str("</xf>");
}

/// Excel's own names for its styles, by number. A number needs its own name.
const STYLES: [&str; 54] = [
    "Normal",
    "RowLevel_",
    "ColLevel_",
    "Comma",
    "Currency",
    "Percent",
    "Comma [0]",
    "Currency [0]",
    "Hyperlink",
    "Followed Hyperlink",
    "Note",
    "Warning Text",
    "Emphasis 1",
    "Emphasis 2",
    "Emphasis 3",
    "Title",
    "Heading 1",
    "Heading 2",
    "Heading 3",
    "Heading 4",
    "Input",
    "Output",
    "Calculation",
    "Check Cell",
    "Linked Cell",
    "Total",
    "Good",
    "Bad",
    "Neutral",
    "Accent1",
    "20% - Accent1",
    "40% - Accent1",
    "60% - Accent1",
    "Accent2",
    "20% - Accent2",
    "40% - Accent2",
    "60% - Accent2",
    "Accent3",
    "20% - Accent3",
    "40% - Accent3",
    "60% - Accent3",
    "Accent4",
    "20% - Accent4",
    "40% - Accent4",
    "60% - Accent4",
    "Accent5",
    "20% - Accent5",
    "40% - Accent5",
    "60% - Accent5",
    "Accent6",
    "20% - Accent6",
    "40% - Accent6",
    "60% - Accent6",
    "Explanatory Text",
];

/// The name Excel's own style with this number has.
pub fn built_in_style(id: u8, level: u8) -> Option<String> {
    let name = *STYLES.get(id as usize)?;
    Some(if matches!(id, 1 | 2) { format!("{name}{}", level.min(6) + 1) } else { name.to_string() })
}

/// A list with its count, unless it's empty.
fn list<T>(out: &mut String, tag: &str, items: &[T], mut each: impl FnMut(&mut String, &T)) {
    if items.is_empty() {
        return;
    }
    let _ = write!(out, "<{tag} count=\"{}\">", items.len());
    items.iter().for_each(|i| each(out, i));
    let _ = write!(out, "</{tag}>");
}

fn styles(book: &mut Book) -> String {
    let s = &mut book.styles;
    s.fonts.add(Font::default());
    s.fills.add(Fill::Pattern(0, None, None));
    s.borders.add(Border::default());
    s.cells.add(Xf::default());
    if s.bases.is_empty() {
        s.bases.push(Xf { own: 0x3F, ..Xf::default() });
    }
    // Each name and each of Excel's own numbers once, and always one that's normal.
    let (mut names, mut numbers) = (HashSet::new(), HashSet::new());
    s.named.retain(|n| !n.name.is_empty() && names.insert(n.name.to_lowercase()) && n.builtin.is_none_or(|b| numbers.insert((b, n.level))));
    if !numbers.contains(&(0, 0)) {
        s.named.retain(|n| !n.name.eq_ignore_ascii_case("normal"));
        s.named.insert(0, CellStyle { name: "Normal".into(), base: 0, builtin: Some(0), level: 0, hidden: false });
    }

    let mut out = format!("<styleSheet {MAIN}>");
    let formats: Vec<_> = s.formats.iter().collect();
    list(&mut out, "numFmts", &formats, |out, (id, code)| {
        let _ = write!(out, "<numFmt numFmtId=\"{id}\" formatCode=\"{}\"/>", escape(code));
    });
    list(&mut out, "fonts", &s.fonts.list, |out, f| {
        out.push_str("<font>");
        font(out, f, "name");
        out.push_str("</font>");
    });
    list(&mut out, "fills", &s.fills.list, fill);
    list(&mut out, "borders", &s.borders.list, border);
    list(&mut out, "cellStyleXfs", &s.bases, |out, x| xf(out, x, None));
    let last = s.bases.len() as u32 - 1;
    list(&mut out, "cellXfs", &s.cells.list, |out, x| {
        let x = Xf { base: x.base.min(last), ..*x };
        xf(out, &x, Some(&s.bases[x.base as usize]));
    });
    list(&mut out, "cellStyles", &s.named, |out, n| {
        let _ = write!(out, "<cellStyle name=\"{}\" xfId=\"{}\"", escape(cut(&n.name, 255)), n.base.min(last));
        if let Some(id) = n.builtin {
            let _ = write!(out, " builtinId=\"{id}\"");
            if matches!(id, 1 | 2) {
                let _ = write!(out, " iLevel=\"{}\"", n.level.min(6));
            }
        }
        flag(out, "hidden", n.hidden);
        out.push_str("/>");
    });
    list(&mut out, "dxfs", &s.changes.list, |out, d| _ = write!(out, "<dxf>{d}</dxf>"));
    if let Some(palette) = &book.palette {
        out.push_str("<colors><indexedColors>");
        for [r, g, b] in palette {
            let _ = write!(out, "<rgbColor rgb=\"FF{r:02X}{g:02X}{b:02X}\"/>");
        }
        out.push_str("</indexedColors></colors>");
    }
    out.push_str("</styleSheet>");
    out
}

/// `<t>`, with its spaces kept.
fn t(out: &mut String, text: &str) {
    let edge = |c: Option<char>| c.is_some_and(char::is_whitespace);
    let keep = edge(text.chars().next()) || edge(text.chars().next_back()) || text.contains('\n');
    let _ = write!(out, "<t{}>{}</t>", if keep { " xml:space=\"preserve\"" } else { "" }, string(text));
}

/// A text's inside, for a cell or a note.
fn text(out: &mut String, text: &Text, styles: &Styles) {
    if let [(only, None)] = &text.0[..] {
        t(out, cut(only, LONGEST_TEXT));
        return;
    }
    let mut left = LONGEST_TEXT;
    for (piece, look) in &text.0 {
        let piece = cut(piece, left);
        left -= piece.encode_utf16().count();
        if piece.is_empty() {
            continue;
        }
        out.push_str("<r>");
        if let Some(f) = look.and_then(|f| styles.fonts.list.get(f as usize)) {
            out.push_str("<rPr>");
            font(out, f, "rFont");
            out.push_str("</rPr>");
        }
        t(out, piece);
        out.push_str("</r>");
    }
    if left == LONGEST_TEXT {
        out.push_str("<t/>");
    }
}

fn cell(out: &mut String, row: u32, c: &Cell, texts: &[Text]) {
    let _ = write!(out, "<c r=\"{}{}\"", Column(c.col), row + 1);
    if c.style > 0 {
        let _ = write!(out, " s=\"{}\"", c.style);
    }
    // A number no cell can hold.
    let value = match c.value {
        Value::Number(n) if !n.is_finite() => &Value::Error("#NUM!"),
        // A formula keeps its text itself, and one without a formula shares it.
        Value::Shared(n) if texts.get(n as usize).is_none_or(Text::is_empty) => &Value::Empty,
        _ => &c.value,
    };
    let kind = match value {
        Value::Empty | Value::Number(_) => "",
        Value::Shared(_) => " t=\"s\"",
        Value::Text(_) => " t=\"str\"",
        Value::Bool(_) => " t=\"b\"",
        Value::Error(_) => " t=\"e\"",
    };
    out.push_str(kind);
    if matches!(value, Value::Empty) && c.formula.is_none() {
        out.push_str("/>");
        return;
    }
    out.push('>');
    match c.formula.as_deref() {
        Some(Formula::Cell(f)) => _ = write!(out, "<f>{}</f>", formula(f)),
        Some(Formula::Array(f, area)) => _ = write!(out, "<f t=\"array\" ref=\"{area}\">{}</f>", formula(f)),
        Some(Formula::Table { area, two, row, inputs }) => {
            let _ = write!(out, "<f t=\"dataTable\" ref=\"{area}\" dt2D=\"{}\" dtr=\"{}\"", *two as u8, *row as u8);
            for (n, input) in inputs.iter().enumerate() {
                match input {
                    Some(at) => _ = write!(out, " r{}=\"{at}\"", n + 1),
                    None if n == 0 || *two => _ = write!(out, " del{}=\"1\" r{}=\"A1\"", n + 1, n + 1),
                    None => {}
                }
            }
            out.push_str("/>");
        }
        None => {}
    }
    match value {
        Value::Empty => {}
        Value::Number(n) => {
            out.push_str("<v>");
            number(out, *n);
            out.push_str("</v>");
        }
        Value::Shared(n) => _ = write!(out, "<v>{n}</v>"),
        Value::Text(s) => _ = write!(out, "<v>{}</v>", string(cut(s, LONGEST_TEXT))),
        Value::Bool(b) => _ = write!(out, "<v>{}</v>", *b as u8),
        Value::Error(e) => _ = write!(out, "<v>{e}</v>"),
    }
    out.push_str("</c>");
}

/// The merged areas without those that overlap one before them.
fn apart(mut merges: Vec<Area>) -> Vec<Area> {
    merges.sort_unstable();
    merges.dedup();
    // The last area over each stretch of columns, by where it starts.
    let mut open: BTreeMap<u32, (u32, u32)> = BTreeMap::new();
    merges.retain(|m| {
        while let Some((&left, &(right, bottom))) = open.range(..=m.right).next_back() {
            if right < m.left {
                break;
            }
            if bottom >= m.top {
                return false;
            }
            open.remove(&left);
        }
        open.insert(m.left, (m.right, m.bottom));
        true
    });
    merges
}

const PANES: [&str; 4] = ["bottomRight", "topRight", "bottomLeft", "topLeft"];

fn view(out: &mut String, v: &View, is_chart: bool) {
    out.push_str("<sheetViews><sheetView");
    if !is_chart {
        flag(out, "showFormulas", v.formulas);
        for (name, on) in
            [("showGridLines", v.gridlines), ("showRowColHeaders", v.headings), ("showZeros", v.zeros), ("showOutlineSymbols", v.outline)]
        {
            if !on {
                let _ = write!(out, " {name}=\"0\"");
            }
        }
        flag(out, "rightToLeft", v.right_to_left);
    }
    flag(out, "tabSelected", v.selected);
    if !is_chart {
        if v.page_breaks {
            out.push_str(" view=\"pageBreakPreview\"");
        }
        if (v.top, v.left) != (0, 0) {
            let _ = write!(out, " topLeftCell=\"{}\"", Area::cell(v.top.min(ROWS - 1), v.left.min(COLS - 1)));
        }
        if let Some(n) = v.grid_color.filter(|n| *n < 64) {
            let _ = write!(out, " defaultGridColor=\"0\" colorId=\"{n}\"");
        }
    }
    let zoom = if v.zoom == 0 { 100 } else { v.zoom.clamp(10, 400) };
    if zoom != 100 {
        let _ = write!(out, " zoomScale=\"{zoom}\"");
        if !is_chart {
            let _ = write!(out, " {}=\"{zoom}\"", if v.page_breaks { "zoomScaleSheetLayoutView" } else { "zoomScaleNormal" });
        }
    }
    out.push_str(" workbookViewId=\"0\">");
    if is_chart {
        out.push_str("</sheetView></sheetViews>");
        return;
    }
    let pane = v.pane.as_ref().filter(|p| p.x > 0.0 || p.y > 0.0);
    // Only the parts there are.
    let exists = |part: u8| match pane {
        Some(p) => (p.x > 0.0 || part & 1 == 1) && (p.y > 0.0 || part & 2 == 2),
        None => part == 3,
    };
    if let Some(p) = pane {
        out.push_str("<pane");
        for (name, v) in [("xSplit", p.x), ("ySplit", p.y)] {
            if v > 0.0 {
                let _ = write!(out, " {name}=\"{v}\"");
            }
        }
        let active = if exists(p.active) { p.active } else { [0, 1, 2, 3].into_iter().find(|n| exists(*n)).unwrap_or(3) };
        let _ = write!(
            out,
            " topLeftCell=\"{}\" activePane=\"{}\"{}/>",
            Area::cell(p.top.min(ROWS - 1), p.left.min(COLS - 1)),
            PANES[active as usize & 3],
            if p.frozen { " state=\"frozen\"" } else { "" }
        );
    }
    let mut seen = HashSet::new();
    for (part, at, selected) in &v.selections {
        if !exists(*part) || !seen.insert(*part) {
            continue;
        }
        out.push_str("<selection");
        if *part != 3 || pane.is_some() {
            let _ = write!(out, " pane=\"{}\"", PANES[*part as usize & 3]);
        }
        let place = selected.iter().position(|a| a.has(at.top, at.left));
        let _ = write!(out, " activeCell=\"{at}\"");
        match place {
            Some(n) if n > 0 => _ = write!(out, " activeCellId=\"{n}\""),
            _ => {}
        }
        let _ = write!(out, " sqref=\"{}\"/>", if place.is_some() { areas(selected) } else { at.to_string() });
    }
    out.push_str("</sheetView></sheetViews>");
}

/// The columns in order, none twice.
fn columns(out: &mut String, cols: &mut Vec<Col>, default: f64) {
    cols.sort_by_key(|c| c.first);
    let mut next = 0;
    let mut open = false;
    for c in cols {
        let (first, last) = (c.first.max(next), c.last.min(COLS - 1));
        if first > last {
            continue;
        }
        next = last + 1;
        if !std::mem::replace(&mut open, true) {
            out.push_str("<cols>");
        }
        let _ = write!(out, "<col min=\"{}\" max=\"{}\" width=\"{}\"", first + 1, last + 1, c.width.unwrap_or(default).clamp(0.0, 255.0));
        if c.style > 0 {
            let _ = write!(out, " style=\"{}\"", c.style);
        }
        flag(out, "hidden", c.hidden);
        flag(out, "customWidth", c.width.is_some());
        if c.level > 0 {
            let _ = write!(out, " outlineLevel=\"{}\"", c.level.min(7));
        }
        flag(out, "collapsed", c.collapsed);
        out.push_str("/>");
    }
    if open {
        out.push_str("</cols>");
    }
}

fn page(out: &mut String, p: &Page, is_chart: bool) {
    if !is_chart {
        let options =
            [("horizontalCentered", p.center.0), ("verticalCentered", p.center.1), ("headings", p.headings), ("gridLines", p.gridlines)];
        if options.iter().any(|o| o.1) {
            out.push_str("<printOptions");
            options.iter().for_each(|(name, on)| flag(out, name, *on));
            out.push_str("/>");
        }
    }
    out.push_str("<pageMargins");
    for (name, v) in ["left", "right", "top", "bottom", "header", "footer"].iter().zip(p.margins) {
        let _ = write!(out, " {name}=\"{}\"", if (0.0..49.0).contains(&v) { (v * 1e6).round() / 1e6 } else { 0.75 });
    }
    out.push_str("/>");
    let mut setup = String::new();
    if let Some(n) = p.paper.filter(|n| (1..=118).contains(n)) {
        let _ = write!(setup, " paperSize=\"{n}\"");
    }
    if p.scale != 100 && (10..=400).contains(&p.scale) && !is_chart {
        let _ = write!(setup, " scale=\"{}\"", p.scale);
    }
    if let Some(n) = p.first {
        let _ = write!(setup, " firstPageNumber=\"{n}\"");
    }
    if let Some((wide, tall)) = p.fit.filter(|_| !is_chart) {
        for (name, n) in [("fitToWidth", wide), ("fitToHeight", tall)] {
            if n != 1 {
                let _ = write!(setup, " {name}=\"{}\"", n.min(32_767));
            }
        }
    }
    if p.across_first && !is_chart {
        setup.push_str(" pageOrder=\"overThenDown\"");
    }
    if let Some(landscape) = p.landscape {
        let _ = write!(setup, " orientation=\"{}\"", if landscape { "landscape" } else { "portrait" });
    }
    flag(&mut setup, "blackAndWhite", p.gray);
    flag(&mut setup, "draft", p.draft);
    if let Some(name) = [None, Some("asDisplayed"), Some("atEnd")].get(p.notes as usize).copied().flatten().filter(|_| !is_chart) {
        let _ = write!(setup, " cellComments=\"{name}\"");
    }
    flag(&mut setup, "useFirstPageNumber", p.first.is_some());
    if !setup.is_empty() {
        let _ = write!(out, "<pageSetup{setup}/>");
    }
    let sides = [Some(&p.odd), p.even.as_ref(), p.start.as_ref()];
    if sides.iter().skip(1).any(Option::is_some) || p.odd.iter().any(|t| !t.is_empty()) {
        out.push_str("<headerFooter");
        flag(out, "differentOddEven", p.even.is_some());
        flag(out, "differentFirst", p.start.is_some());
        out.push('>');
        for (name, side) in ["odd", "even", "first"].iter().zip(sides) {
            for (end, text) in ["Header", "Footer"].iter().zip(side.into_iter().flatten()) {
                // Excel takes no more than this.
                if !text.is_empty() && fits(text, 255) {
                    let _ = write!(out, "<{name}{end}>{}</{name}{end}>", string(text));
                }
            }
        }
        out.push_str("</headerFooter>");
    }
}

fn breaks(out: &mut String, tag: &str, list: &mut Vec<(u32, u32, u32)>, most: u32) {
    list.sort_unstable();
    list.dedup_by_key(|b| b.0);
    list.retain(|b| b.0 > 0 && b.0 < most);
    list.truncate(1026);
    if list.is_empty() {
        return;
    }
    let _ = write!(out, "<{tag} count=\"{0}\" manualBreakCount=\"{0}\">", list.len());
    for (at, from, to) in list {
        let _ = write!(out, "<brk id=\"{at}\" min=\"{from}\" max=\"{to}\" man=\"1\"/>");
    }
    let _ = write!(out, "</{tag}>");
}

const KINDS: [&str; 8] = ["none", "whole", "decimal", "list", "date", "time", "textLength", "custom"];
const OPERATORS: [&str; 8] =
    ["between", "notBetween", "equal", "notEqual", "greaterThan", "lessThan", "greaterThanOrEqual", "lessThanOrEqual"];

fn validations(out: &mut String, list: &mut Vec<Validation>) {
    // One without its formula would let nothing in, or make Excel repair the file.
    list.retain(|v| !v.areas.is_empty() && (v.kind == 0 || (v.kind < 8 && !v.formulas[0].is_empty())));
    list.truncate(MOST_LINKS);
    if list.is_empty() {
        return;
    }
    let _ = write!(out, "<dataValidations count=\"{}\">", list.len());
    for v in list {
        out.push_str("<dataValidation");
        if v.kind > 0 {
            let _ = write!(out, " type=\"{}\"", KINDS[v.kind as usize]);
        }
        if let Some(name) = [None, Some("warning"), Some("information")].get(v.severity as usize).copied().flatten() {
            let _ = write!(out, " errorStyle=\"{name}\"");
        }
        if v.operator > 0 && !matches!(v.kind, 0 | 3 | 7) {
            let _ = write!(out, " operator=\"{}\"", OPERATORS[v.operator as usize & 7]);
        }
        flag(out, "allowBlank", v.blank);
        flag(out, "showDropDown", v.no_arrow);
        flag(out, "showInputMessage", v.prompts);
        flag(out, "showErrorMessage", v.alerts);
        let texts = [
            ("errorTitle", &v.error[0], 32),
            ("error", &v.error[1], 255),
            ("promptTitle", &v.prompt[0], 32),
            ("prompt", &v.prompt[1], 255),
        ];
        for (name, text, most) in texts {
            if !text.is_empty() {
                let _ = write!(out, " {name}=\"{}\"", lines(cut(text, most)));
            }
        }
        let _ = write!(out, " sqref=\"{}\">", areas(&v.areas));
        for (n, f) in v.formulas.iter().enumerate() {
            // Only between two values is there a second.
            let used = n == 0 || (v.operator < 2 && !matches!(v.kind, 3 | 7));
            if v.kind > 0 && used && !f.is_empty() {
                let _ = write!(out, "<formula{0}>{1}</formula{0}>", n + 1, formula(f));
            }
        }
        out.push_str("</dataValidation>");
    }
    out.push_str("</dataValidations>");
}

/// An address as a relationship can have it: Excel calls a file corrupt over one with a space or two `#`.
pub fn address(url: &str) -> String {
    let mut out = String::with_capacity(url.len());
    let bytes = url.as_bytes();
    let mut place = false;
    for (at, c) in url.char_indices() {
        match c {
            '%' if !(bytes.get(at + 1).is_some_and(u8::is_ascii_hexdigit) && bytes.get(at + 2).is_some_and(u8::is_ascii_hexdigit)) => {
                out.push_str("%25")
            }
            '#' if std::mem::replace(&mut place, true) => out.push_str("%23"),
            '\0'..=' ' | '<' | '>' | '"' | '{' | '}' | '|' | '^' | '`' => _ = write!(out, "%{:02X}", c as u32),
            _ => out.push(c),
        }
    }
    out
}

fn links(out: &mut String, list: &[Link], relations: &mut Relations) {
    let mut open = false;
    for l in list.iter().take(MOST_LINKS) {
        let address = l.address.as_deref().map(address).filter(|a| !a.is_empty() && fits(a, 2079));
        let place = l.place.as_deref().filter(|p| !p.is_empty() && fits(p, 2084));
        if address.is_none() && place.is_none() {
            continue;
        }
        if !std::mem::replace(&mut open, true) {
            out.push_str("<hyperlinks>");
        }
        let _ = write!(out, "<hyperlink ref=\"{}\"", l.area);
        if let Some(a) = address {
            let _ = write!(out, " r:id=\"{}\"", relations.web(&a));
        }
        if let Some(p) = place {
            let _ = write!(out, " location=\"{}\"", escape(p));
        }
        if let Some(tip) = l.tip.as_deref().filter(|t| !t.is_empty()) {
            let _ = write!(out, " tooltip=\"{}\"", lines(cut(tip, 255)));
        }
        out.push_str("/>");
    }
    if open {
        out.push_str("</hyperlinks>");
    }
}

/// The notes' part and the shapes that show them, which Excel keeps in VML.
fn notes(sheet: &mut Sheet, n: usize, styles: &Styles, parts: &mut Parts, relations: &mut Relations) -> Result<String, String> {
    let mut seen = HashSet::new();
    sheet.notes.retain(|c| c.row < ROWS && c.col < COLS && seen.insert((c.row, c.col)));
    if sheet.notes.is_empty() && sheet.controls.is_empty() && sheet.legacy.is_none() {
        return Ok(String::new());
    }
    sheet.notes.sort_by_key(|c| (c.row, c.col));
    let mut authors: Set<&str> = Set::default();
    let mut list = String::new();
    // Shapes' numbers come in blocks of 1,024.
    let blocks: Vec<String> = (1..=(sheet.notes.len() + sheet.controls.len()) / 1024 + 1).map(|n| n.to_string()).collect();
    let mut vml = format!(
        "<xml xmlns:v=\"urn:schemas-microsoft-com:vml\" xmlns:o=\"urn:schemas-microsoft-com:office:office\" \
         xmlns:x=\"urn:schemas-microsoft-com:office:excel\"><o:shapelayout v:ext=\"edit\"><o:idmap v:ext=\"edit\" data=\"{}\"/></o:shapelayout>\
         <v:shapetype id=\"_x0000_t202\" coordsize=\"21600,21600\" o:spt=\"202\" path=\"m,l,21600r21600,l21600,xe\">\
         <v:stroke joinstyle=\"miter\"/><v:path gradientshapeok=\"t\" o:connecttype=\"rect\"/></v:shapetype>\
         <v:shapetype id=\"_x0000_t201\" coordsize=\"21600,21600\" o:spt=\"201\" path=\"m,l,21600r21600,l21600,xe\">\
         <v:stroke joinstyle=\"miter\"/><v:path shadowok=\"f\" o:extrusionok=\"f\" strokeok=\"f\" fillok=\"f\" o:connecttype=\"rect\"/>\
         <o:lock v:ext=\"edit\" shapetype=\"t\"/></v:shapetype>",
        blocks.join(",")
    );
    for (i, c) in sheet.notes.iter().enumerate() {
        let author = authors.add(&c.author);
        let _ = write!(list, "<comment ref=\"{}\" authorId=\"{author}\"><text>", Area::cell(c.row, c.col));
        text(&mut list, &c.text, styles);
        list.push_str("</text></comment>");
        let a = c.anchor.unwrap_or_else(|| {
            let (row, col) = (c.row.min(ROWS - 6), c.col.min(COLS - 4));
            [col + 1, 15, row.saturating_sub(1), 10, col + 3, 15, row + 4, 4]
        });
        let [r, g, b] = c.color.unwrap_or([255, 255, 225]);
        let _ = write!(
            vml,
            "<v:shape id=\"_x0000_s{}\" type=\"#_x0000_t202\" style=\"position:absolute;margin-left:80pt;margin-top:5pt;width:104pt;height:64pt;\
             z-index:{};visibility:{}\" fillcolor=\"#{r:02x}{g:02x}{b:02x}\" o:insetmode=\"auto\"><v:fill color2=\"#{r:02x}{g:02x}{b:02x}\"/>\
             <v:shadow on=\"t\" color=\"black\" obscured=\"t\"/><v:path o:connecttype=\"none\"/><v:textbox style=\"mso-direction-alt:auto\">\
             <div style=\"text-align:left\"></div></v:textbox><x:ClientData ObjectType=\"Note\"><x:MoveWithCells/><x:SizeWithCells/>\
             <x:Anchor>{}, {}, {}, {}, {}, {}, {}, {}</x:Anchor><x:AutoFill>False</x:AutoFill><x:Row>{}</x:Row><x:Column>{}</x:Column>{}\
             </x:ClientData></v:shape>",
            1025 + i,
            i + 1,
            if c.visible { "visible" } else { "hidden" },
            a[0],
            a[1],
            a[2],
            a[3],
            a[4],
            a[5],
            a[6],
            a[7],
            c.row,
            c.col,
            if c.visible { "<x:Visible/>" } else { "" }
        );
    }
    for (i, c) in sheet.controls.iter().enumerate() {
        let n = sheet.notes.len() + i;
        let button = if c.kind == "Button" {
            " o:button=\"t\" fillcolor=\"buttonFace [67]\" strokecolor=\"windowText [64]\""
        } else {
            " filled=\"f\" stroked=\"f\""
        };
        let a = c.anchor;
        let _ = write!(
            vml,
            "<v:shape id=\"_x0000_s{}\" type=\"#_x0000_t201\" style=\"position:absolute;margin-left:80pt;margin-top:5pt;width:104pt;height:20pt;\
             z-index:{}\"{button} o:insetmode=\"auto\"><v:textbox style=\"mso-direction-alt:auto\" o:singleclick=\"f\"><div style=\"text-align:left\">{}</div></v:textbox>\
             <x:ClientData ObjectType=\"{}\"><x:SizeWithCells/><x:Anchor>{}, {}, {}, {}, {}, {}, {}, {}</x:Anchor><x:AutoFill>False</x:AutoFill>{}\
             </x:ClientData></v:shape>",
            1025 + n,
            n + 1,
            c.text,
            c.kind,
            a[0],
            a[1],
            a[2],
            a[3],
            a[4],
            a[5],
            a[6],
            a[7],
            c.data
        );
    }
    vml.push_str("</xml>");
    let mut out = format!("<comments {MAIN}><authors>");
    authors.list.iter().for_each(|a| _ = write!(out, "<author>{}</author>", string(cut(a, 255))));
    let _ = write!(out, "</authors><commentList>{list}</commentList></comments>");
    if !sheet.notes.is_empty() {
        parts.package.part(&format!("xl/comments{n}.xml"), &format!("{SHEET}comments"), &out, &Relations::default())?;
        relations.to("comments", &format!("../comments{n}.xml"));
    }
    let name = format!("xl/drawings/notes{n}.vml");
    if let Some(own) = &sheet.legacy {
        return Ok(format!("<legacyDrawing r:id=\"{}\"/>", relations.to(own.kind, &own.target)));
    }
    parts.package.raw(&name, Some("application/vnd.openxmlformats-officedocument.vmlDrawing"), vml.as_bytes())?;
    Ok(format!("<legacyDrawing r:id=\"{}\"/>", relations.to("vmlDrawing", &format!("../drawings/notes{n}.vml"))))
}

fn too_large(out: &str) -> Result<(), String> {
    if out.len() > LARGEST_PART {
        return Err("this workbook has a sheet that's too large to open".into());
    }
    Ok(())
}

fn sheet(sheet: &mut Sheet, n: usize, texts: &[Text], styles: &Styles, parts: &mut Parts) -> Result<(), String> {
    let mut relations = Relations::default();
    let is_chart = sheet.is_chart;
    let tag = if is_chart { "chartsheet" } else { "worksheet" };
    let mut out = format!("<{tag} {MAIN}>");
    let outline = sheet.summary_above || sheet.summary_left;
    if sheet.tab.is_some() || (!is_chart && (outline || sheet.page.fit.is_some())) {
        out.push_str("<sheetPr>");
        if let Some(c) = sheet.tab {
            color(&mut out, "tabColor", c);
        }
        if !is_chart {
            if outline {
                let _ = write!(
                    out,
                    "<outlinePr summaryBelow=\"{}\" summaryRight=\"{}\"/>",
                    !sheet.summary_above as u8, !sheet.summary_left as u8
                );
            }
            if sheet.page.fit.is_some() {
                out.push_str("<pageSetUpPr fitToPage=\"1\"/>");
            }
        }
        out.push_str("</sheetPr>");
    }
    if is_chart {
        view(&mut out, &sheet.view, true);
    } else {
        cells(&mut out, sheet, texts)?;
    }
    if let Some(p) = &sheet.protection {
        out.push_str("<sheetProtection");
        if p.password != 0 {
            let _ = write!(out, " password=\"{:04X}\"", p.password);
        }
        if is_chart {
            out.push_str(" content=\"1\"");
        } else {
            out.push_str(" sheet=\"1\"");
        }
        flag(&mut out, "objects", p.objects);
        if !is_chart {
            flag(&mut out, "scenarios", p.scenarios);
            out.push_str(&p.attrs);
        }
        out.push_str("/>");
    }
    if !is_chart {
        rules(&mut out, sheet, &mut relations);
    }
    page(&mut out, &sheet.page, is_chart);
    if !is_chart {
        breaks(&mut out, "rowBreaks", &mut sheet.row_breaks, ROWS);
        breaks(&mut out, "colBreaks", &mut sheet.col_breaks, COLS);
    }
    if let Some(d) = sheet.drawing.take() {
        let xml = format!(
            "<xdr:wsDr xmlns:xdr=\"http://schemas.openxmlformats.org/drawingml/2006/spreadsheetDrawing\" \
             xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
             xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\">{}</xdr:wsDr>",
            d.xml
        );
        parts.package.part(&format!("xl/drawings/drawing{n}.xml"), "officedocument.drawing", &xml, &d.relations)?;
        let _ = write!(out, "<drawing r:id=\"{}\"/>", relations.to("drawing", &format!("../drawings/drawing{n}.xml")));
    } else if let Some(d) = &sheet.drawn {
        let _ = write!(out, "<drawing r:id=\"{}\"/>", relations.to(d.kind, &d.target));
    }
    if !is_chart {
        out.push_str(&notes(sheet, n, styles, parts, &mut relations)?);
        if let Some(d) = &sheet.legacy_header {
            let _ = write!(out, "<legacyDrawingHF r:id=\"{}\"/>", relations.to(d.kind, &d.target));
        }
        if let Some(name) = &sheet.background {
            let _ = write!(out, "<picture r:id=\"{}\"/>", relations.to("image", name));
        }
        list(&mut out, "tableParts", &sheet.tables, |out, t| {
            let _ = write!(out, "<tablePart r:id=\"{}\"/>", relations.to(t.kind, &t.target));
        });
    }
    let _ = write!(out, "</{tag}>");
    parts.package.part(&format!("xl/{tag}s/sheet{n}.xml"), &format!("{SHEET}{tag}"), &out, &relations)
}

fn cells(out: &mut String, sheet: &mut Sheet, texts: &[Text]) -> Result<(), String> {
    let used = sheet.rows.iter().filter(|(_, r)| !r.cells.is_empty());
    let mut size: Option<Area> = None;
    for (&n, row) in used {
        let (left, right) = (row.cells[0].col, row.cells[row.cells.len() - 1].col);
        let a = size.get_or_insert(Area { top: n, left, bottom: n, right });
        (a.bottom, a.left, a.right) = (n, a.left.min(left), a.right.max(right));
    }
    let _ = write!(out, "<dimension ref=\"{}\"/>", size.unwrap_or(Area::cell(0, 0)));
    view(out, &sheet.view, false);
    let base = sheet.base_width.unwrap_or(8);
    out.push_str("<sheetFormatPr");
    if base != 8 {
        let _ = write!(out, " baseColWidth=\"{}\"", base.min(255));
    }
    if let Some(w) = sheet.default_width {
        let _ = write!(out, " defaultColWidth=\"{}\"", w.clamp(0.0, 255.0));
    }
    let height = sheet.default_height.unwrap_or(255);
    let _ = write!(out, " defaultRowHeight=\"{}\"", height.min(8180) as f64 / 20.0);
    flag(out, "customHeight", sheet.default_set);
    flag(out, "zeroHeight", sheet.default_hidden);
    let levels = sheet.rows.values().map(|r| r.level).max().unwrap_or(0).min(7);
    let across = sheet.cols.iter().map(|c| c.level).max().unwrap_or(0).min(7);
    for (name, n) in [("outlineLevelRow", levels), ("outlineLevelCol", across)] {
        if n > 0 {
            let _ = write!(out, " {name}=\"{n}\"");
        }
    }
    out.push_str("/>");
    columns(out, &mut sheet.cols, sheet.default_width.unwrap_or(base as f64 + 5.0 / 7.0));

    out.push_str("<sheetData>");
    for (n, row) in std::mem::take(&mut sheet.rows) {
        if n >= ROWS {
            break;
        }
        let _ = write!(out, "<row r=\"{}\"", n + 1);
        if let Some(s) = row.style {
            let _ = write!(out, " s=\"{s}\" customFormat=\"1\"");
        }
        if let Some(h) = row.height {
            let _ = write!(out, " ht=\"{}\"", h.min(8191) as f64 / 20.0);
        }
        flag(out, "hidden", row.hidden);
        flag(out, "customHeight", row.set && row.height.is_some());
        if row.level > 0 {
            let _ = write!(out, " outlineLevel=\"{}\"", row.level.min(7));
        }
        flag(out, "collapsed", row.collapsed);
        if row.cells.is_empty() {
            out.push_str("/>");
            continue;
        }
        out.push('>');
        row.cells.iter().for_each(|c| cell(out, n, c, texts));
        out.push_str("</row>");
        too_large(out)?;
    }
    out.push_str("</sheetData>");
    Ok(())
}

/// What's between a sheet's cells and its page: its filter, merged cells, rules and links.
fn rules(out: &mut String, sheet: &mut Sheet, relations: &mut Relations) {
    if let Some((area, f)) = sheet.filter.as_mut().and_then(|f| Some((f.area?, f))) {
        let _ = write!(out, "<autoFilter ref=\"{area}\"");
        f.columns.sort_by_key(|c| c.0);
        f.columns.dedup_by_key(|c| c.0);
        f.columns.retain(|c| c.0 <= area.right - area.left);
        if f.columns.is_empty() {
            out.push_str("/>");
        } else {
            out.push('>');
            f.columns.iter().for_each(|(n, xml)| _ = write!(out, "<filterColumn colId=\"{n}\">{xml}</filterColumn>"));
            out.push_str("</autoFilter>");
        }
    }
    let merges = apart(std::mem::take(&mut sheet.merges));
    list(out, "mergeCells", &merges, |out, m| _ = write!(out, "<mergeCell ref=\"{m}\"/>"));
    for c in sheet.conditionals.iter().filter(|c| !c.areas.is_empty()) {
        // Rules that couldn't be read say nothing.
        let mut rules = c.rules.iter().filter(|r| !r.attrs.is_empty()).peekable();
        if rules.peek().is_none() {
            continue;
        }
        let _ = write!(out, "<conditionalFormatting sqref=\"{}\">", areas(&c.areas));
        for r in rules {
            let _ = write!(out, "<cfRule {}", r.attrs);
            if let Some(d) = r.change {
                let _ = write!(out, " dxfId=\"{d}\"");
            }
            let _ = write!(out, " priority=\"{}\"", r.priority.max(1));
            flag(out, "stopIfTrue", r.stop);
            let _ = if r.inner.is_empty() { write!(out, "/>") } else { write!(out, ">{}</cfRule>", r.inner) };
        }
        out.push_str("</conditionalFormatting>");
    }
    validations(out, &mut sheet.validations);
    links(out, &sheet.links, relations);
}

fn external(e: &External, n: usize, parts: &mut Parts) -> Result<(), String> {
    let mut relations = Relations::default();
    let id = relations.outside("externalLinkPath", &address(&e.target));
    let mut out = format!("<externalLink {MAIN}><externalBook r:id=\"{id}\">");
    if !e.sheets.is_empty() {
        out.push_str("<sheetNames>");
        e.sheets.iter().for_each(|s| _ = write!(out, "<sheetName val=\"{}\"/>", escape(s)));
        out.push_str("</sheetNames>");
    }
    if !e.names.is_empty() {
        out.push_str("<definedNames>");
        let mut seen = HashSet::new();
        for name in e.names.iter().filter(|n| !n.is_empty() && seen.insert(n.to_lowercase())) {
            let _ = write!(out, "<definedName name=\"{}\"/>", escape(name));
        }
        out.push_str("</definedNames>");
    }
    let mut open = None;
    for ((s, row), cells) in e.cells.iter().filter(|((s, row), _)| *s < e.sheets.len() && *row < ROWS) {
        if open != Some(*s) {
            out.push_str(if open.is_some() { "</sheetData>" } else { "<sheetDataSet>" });
            let _ = write!(out, "<sheetData sheetId=\"{s}\">");
            open = Some(*s);
        }
        let _ = write!(out, "<row r=\"{}\">", row + 1);
        let cells: BTreeMap<u32, &Value> = cells.iter().filter(|c| c.0 < COLS).map(|(c, v)| (*c, v)).collect();
        for (col, value) in cells {
            let (kind, text) = match value {
                Value::Number(v) if v.is_finite() => {
                    let mut text = String::new();
                    number(&mut text, *v);
                    ("", text)
                }
                Value::Text(s) => (" t=\"str\"", string(cut(s, LONGEST_TEXT)).into_owned()),
                Value::Bool(b) => (" t=\"b\"", (*b as u8).to_string()),
                Value::Error(e) => (" t=\"e\"", e.to_string()),
                _ => continue,
            };
            let _ = write!(out, "<cell r=\"{}{}\"{kind}><v>{text}</v></cell>", Column(col), row + 1);
        }
        out.push_str("</row>");
        too_large(&out)?;
    }
    if open.is_some() {
        out.push_str("</sheetData></sheetDataSet>");
    }
    out.push_str("</externalBook></externalLink>");
    parts.package.part(&format!("xl/externalLinks/externalLink{n}.xml"), &format!("{SHEET}externalLink"), &out, &relations)
}

pub fn write(mut book: Book, mut parts: Parts) -> Result<Vec<u8>, String> {
    if book.sheets.is_empty() {
        return Err("Writan can't find any sheets in this workbook.".into());
    }
    // One sheet has to show, and it's the one in front that does.
    if !book.sheets.iter().any(|s| s.shown == Shown::Yes) {
        book.sheets[0].shown = Shown::Yes;
    }
    if book.sheets.get(book.active).is_none_or(|s| s.shown != Shown::Yes) {
        book.active = book.sheets.iter().position(|s| s.shown == Shown::Yes).unwrap_or(0);
    }
    for (n, s) in book.sheets.iter_mut().enumerate() {
        s.view.selected = n == book.active;
    }

    for row in book.sheets.iter_mut().flat_map(|s| s.rows.values_mut()) {
        if !row.cells.is_sorted_by(|a, b| a.col < b.col) {
            // The last one of a cell counts, but not over one that has something.
            row.cells.reverse();
            row.cells.sort_by_key(|c| (c.col, matches!(c.value, Value::Empty) && c.formula.is_none()));
            row.cells.dedup_by_key(|c| c.col);
        }
    }
    let mut points = super::chart::ALL_POINTS;
    for (n, mut chart) in std::mem::take(&mut parts.charts).into_iter().enumerate() {
        chart.fill_in(&book, &mut points);
        let name = format!("xl/charts/chart{}.xml", n + 1);
        parts.package.part(&name, "officedocument.drawingml.chart", &chart.xml(), &Relations::default())?;
    }

    let mut relations = Relations::default();
    let mut xml = format!("<workbook {MAIN}><workbookPr");
    flag(&mut xml, "date1904", book.from_1904);
    xml.push_str("/>");
    if book.locked {
        xml.push_str("<workbookProtection lockStructure=\"1\"/>");
    }
    xml.push_str("<bookViews><workbookView");
    if book.active > 0 {
        let _ = write!(xml, " activeTab=\"{}\"", book.active);
    }
    xml.push_str("/></bookViews><sheets>");
    let styles_xml = styles(&mut book);
    let Book { sheets, texts, styles, .. } = &mut book;
    for (i, s) in sheets.iter_mut().enumerate() {
        let n = i + 1;
        sheet(s, n, &texts.list, styles, &mut parts)?;
        let kind = if s.is_chart { "chartsheet" } else { "worksheet" };
        let id = relations.to(kind, &format!("{kind}s/sheet{n}.xml"));
        let _ = write!(xml, "<sheet name=\"{}\" sheetId=\"{n}\"", escape(&s.name));
        match s.shown {
            Shown::Yes => {}
            Shown::Hidden => xml.push_str(" state=\"hidden\""),
            Shown::VeryHidden => xml.push_str(" state=\"veryHidden\""),
        }
        let _ = write!(xml, " r:id=\"{id}\"/>");
    }
    xml.push_str("</sheets>");
    parts.package.part("xl/styles.xml", &format!("{SHEET}styles"), &styles_xml, &Relations::default())?;
    relations.to("styles", "styles.xml");
    match &book.theme {
        Some(theme) => parts.package.raw("xl/theme/theme1.xml", Some("application/vnd.openxmlformats-officedocument.theme+xml"), theme)?,
        None => parts.package.part("xl/theme/theme1.xml", "officedocument.theme", super::theme::OFFICE, &Relations::default())?,
    }
    relations.to("theme", "theme/theme1.xml");
    if !book.texts.list.is_empty() {
        let mut out = format!("<sst {MAIN}>");
        for s in &book.texts.list {
            out.push_str("<si>");
            text(&mut out, s, &book.styles);
            out.push_str("</si>");
            too_large(&out)?;
        }
        out.push_str("</sst>");
        parts.package.part("xl/sharedStrings.xml", &format!("{SHEET}sharedStrings"), &out, &Relations::default())?;
        relations.to("sharedStrings", "sharedStrings.xml");
    }
    if !book.externals.is_empty() {
        xml.push_str("<externalReferences>");
        for (i, e) in book.externals.iter().enumerate() {
            external(e, i + 1, &mut parts)?;
            let id = relations.to("externalLink", &format!("externalLinks/externalLink{}.xml", i + 1));
            let _ = write!(xml, "<externalReference r:id=\"{id}\"/>");
        }
        xml.push_str("</externalReferences>");
    }
    let count = book.sheets.len();
    let mut seen = HashSet::new();
    book.names.retain(|n| !n.formula.is_empty() && n.sheet.is_none_or(|s| s < count) && seen.insert((n.name.to_lowercase(), n.sheet)));
    if !book.names.is_empty() {
        xml.push_str("<definedNames>");
        for n in &book.names {
            let _ = write!(xml, "<definedName name=\"{}\"", escape(&n.name));
            if !n.note.is_empty() {
                let _ = write!(xml, " comment=\"{}\"", lines(cut(&n.note, 255)));
            }
            if let Some(s) = n.sheet {
                let _ = write!(xml, " localSheetId=\"{s}\"");
            }
            flag(&mut xml, "hidden", n.hidden);
            let _ = write!(xml, ">{}</definedName>", formula(&n.formula));
        }
        xml.push_str("</definedNames>");
    }
    xml.push_str("<calcPr");
    if book.manual {
        xml.push_str(" calcMode=\"manual\"");
    }
    if let Some((times, change)) = book.iterate {
        let _ = write!(xml, " iterate=\"1\" iterateCount=\"{}\"", times.clamp(1, 32_767));
        if change.is_finite() && change >= 0.0 {
            xml.push_str(" iterateDelta=\"");
            number(&mut xml, change);
            xml.push('"');
        }
    }
    if book.as_shown {
        xml.push_str(" fullPrecision=\"0\"");
    }
    xml.push_str("/></workbook>");
    parts.package.part("xl/workbook.xml", &format!("{SHEET}sheet.main"), &xml, &relations)?;
    parts.package.properties(book.title.as_deref(), book.author.as_deref())?;
    parts.package.finish()
}
