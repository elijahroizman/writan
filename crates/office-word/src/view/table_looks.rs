//! Word's own table styles (Table Grid Light, and the Plain, Grid and List Tables in black and six accent
//! colors), as Word 2013 and later define them. Few documents use one, so they load on demand, and one that's
//! used goes in the document's style sheet as Word puts it there.

use std::fmt::Write;

use office_core::drawing::Theme;
use office_core::formats::docx::read_shading;
use office_core::xml::{ns, word_markup, Element};

use super::resolve::paint_color;

const PARTS: [&str; 6] = ["firstRow", "lastRow", "firstCol", "lastCol", "band1Vert", "band1Horz"];

/// A theme color as Word writes one: its name, and how much lighter or darker (`t99`, `sBF`), or as it is.
#[derive(Clone, Copy)]
struct Ink<'a>(&'a str, &'static str);

struct Maker<'a> {
    theme: &'a Theme,
}

impl Maker<'_> {
    /// The attributes of a color, for `w:color`, a border or `w:shd` (whose names start with `themeFill`).
    fn ink(&self, Ink(name, by): Ink, fill: bool) -> String {
        let (value, theme) = if fill { ("fill", "themeFill") } else { ("color", "themeColor") };
        let (tone, amount) = by.split_at(by.len().min(1));
        let tone = match tone {
            "t" => "Tint",
            "s" => "Shade",
            _ => "",
        };
        let shade = |prefix: &str| if tone.is_empty() { String::new() } else { format!(r#" w:{prefix}{tone}="{amount}""#) };
        // Beside the name Word writes what it comes to.
        let probe = word_markup(&format!(r#"<w:shd w:val="clear" w:themeFill="{name}"{}/>"#, shade("themeFill")));
        let hex = read_shading(&probe).map_or_else(|| "000000".to_string(), |c| paint_color(Some(self.theme), &c).rgb.hex());
        format!(r#"w:{value}="{hex}" w:{theme}="{name}"{}"#, shade(if fill { "themeFill" } else { "theme" }))
    }

    /// Borders on some sides, by name; a side in `off` has none though the whole table does.
    fn borders(&self, on: &[(&str, &str, u32, Ink)], off: &[&str]) -> String {
        let mut out = String::new();
        for side in ["top", "left", "bottom", "right", "insideH", "insideV"] {
            if let Some((_, line, size, ink)) = on.iter().find(|b| b.0 == side) {
                let _ = write!(out, r#"<w:{side} w:val="{line}" w:sz="{size}" w:space="0" {}/>"#, self.ink(*ink, false));
            } else if off.contains(&side) {
                let _ = write!(out, r#"<w:{side} w:val="nil"/>"#);
            }
        }
        out
    }

    fn fill(&self, ink: Ink) -> String {
        format!(r#"<w:shd w:val="clear" w:color="auto" {}/>"#, self.ink(ink, true))
    }
}

/// One conditional part: its paragraph, text and cell properties.
fn part(kind: &str, ppr: &str, rpr: &str, borders: &str, fill: &str) -> String {
    let wrap = |name: &str, s: &str| if s.is_empty() { String::new() } else { format!("<w:{name}>{s}</w:{name}>") };
    let tc = wrap("tcBorders", borders) + fill;
    format!(
        r#"<w:tblStylePr w:type="{kind}">{}{}<w:tblPr/>{}</w:tblStylePr>"#,
        wrap("pPr", ppr),
        wrap("rPr", rpr),
        if tc.is_empty() { "<w:tcPr/>".to_string() } else { wrap("tcPr", &tc) }
    )
}

const ALL: [&str; 6] = ["top", "left", "bottom", "right", "insideH", "insideV"];
const BOX: [&str; 4] = ["top", "left", "bottom", "right"];
const INSIDE: [&str; 2] = ["insideH", "insideV"];
const BOLD: &str = "<w:b/><w:bCs/>";
const KINDS: [&str; 20] = [
    "Table Grid Light",
    "Plain Table 1",
    "Plain Table 2",
    "Plain Table 3",
    "Plain Table 4",
    "Plain Table 5",
    "Grid Table 1 Light",
    "Grid Table 2",
    "Grid Table 3",
    "Grid Table 4",
    "Grid Table 5 Dark",
    "Grid Table 6 Colorful",
    "Grid Table 7 Colorful",
    "List Table 1 Light",
    "List Table 2",
    "List Table 3",
    "List Table 4",
    "List Table 5 Dark",
    "List Table 6 Colorful",
    "List Table 7 Colorful",
];

/// Every one's name: the Grid and List Tables in black, then in each accent color.
pub(super) fn names() -> Vec<String> {
    let mut out: Vec<String> = KINDS.iter().map(|k| k.to_string()).collect();
    for accent in 1..=6 {
        out.extend(KINDS.iter().skip(6).map(|k| format!("{k} Accent {accent}")));
    }
    out
}

/// The id Word gives one: `GridTable4-Accent1`.
pub(super) fn id_of(name: &str) -> String {
    match name.split_once(" Accent ") {
        Some((kind, accent)) => format!("{}-Accent{accent}", kind.replace(' ', "")),
        None => name.replace(' ', ""),
    }
}

/// The style called `name`, in the document's own colors.
pub(super) fn style(name: &str, theme: &Theme, base: Option<&str>) -> Option<Element> {
    let (kind, accent) = name.split_once(" Accent ").map_or((name, None), |(k, a)| (k, Some(a)));
    let at = KINDS.iter().position(|k| *k == kind)?;
    let color = accent.map_or_else(|| "text1".to_string(), |a| format!("accent{a}"));
    let m = Maker { theme };
    let of = |by: &'static str| Ink(&color, by);
    let (full, line, pale, mid, deep) = (of(""), of("t99"), of("t33"), of("t66"), of("sBF"));
    let (white, gray, light) = (Ink("background1", ""), Ink("text1", "t80"), Ink("background1", "sF2"));
    let on = |sides: &[&'static str], how: &'static str, size: u32, ink| sides.iter().map(|s| (*s, how, size, ink)).collect::<Vec<_>>();
    let text = |ink| format!("<w:color {}/>", m.ink(ink, false).replacen("w:color=", "w:val=", 1));
    let (mut run, mut table, mut shade) = (String::new(), String::new(), String::new());
    let mut parts: [String; 6] = Default::default();
    let mut set = |i: usize, ppr: &str, rpr: &str, borders: String, fill: String| parts[i] = part(PARTS[i], ppr, rpr, &borders, &fill);
    let none = String::new;
    let bands = |set: &mut dyn FnMut(usize, &str, &str, String, String), ink: Ink| {
        set(4, "", "", none(), m.fill(ink));
        set(5, "", "", none(), m.fill(ink));
    };
    let bold_columns = |set: &mut dyn FnMut(usize, &str, &str, String, String)| {
        set(2, "", BOLD, none(), none());
        set(3, "", BOLD, none(), none());
    };
    let (right, left) = (r#"<w:jc w:val="right"/>"#, r#"<w:jc w:val="left"/>"#);
    let italic = "<w:i/><w:iCs/>";
    let on_white = format!("{BOLD}{}", text(white));
    match at {
        0 => table = m.borders(&on(&ALL, "single", 4, Ink("background1", "sBF")), &[]),
        1 => {
            let edge = Ink("background1", "sBF");
            table = m.borders(&on(&ALL, "single", 4, edge), &[]);
            set(0, "", BOLD, none(), none());
            set(1, "", BOLD, m.borders(&on(&["top"], "double", 4, edge), &[]), none());
            bold_columns(&mut set);
            bands(&mut set, light);
        }
        2 => {
            table = m.borders(&on(&["top", "bottom"], "single", 4, gray), &[]);
            set(0, "", BOLD, m.borders(&on(&["bottom"], "single", 4, gray), &[]), none());
            set(1, "", BOLD, m.borders(&on(&["top"], "single", 4, gray), &[]), none());
            bold_columns(&mut set);
            set(4, "", "", m.borders(&on(&["left", "right"], "single", 4, gray), &[]), none());
            set(5, "", "", m.borders(&on(&["top", "bottom"], "single", 4, gray), &[]), none());
        }
        3 => {
            let caps = format!("{BOLD}<w:caps/>");
            set(0, "", &caps, m.borders(&on(&["bottom"], "single", 4, gray), &[]), none());
            set(1, "", &caps, m.borders(&[], &["top"]), none());
            set(2, "", &caps, m.borders(&on(&["right"], "single", 4, gray), &[]), none());
            set(3, "", &caps, m.borders(&[], &["left"]), none());
            bands(&mut set, light);
        }
        4 => {
            set(0, "", BOLD, none(), none());
            set(1, "", BOLD, none(), none());
            bold_columns(&mut set);
            bands(&mut set, light);
        }
        5 => {
            let look = format!(
                r#"<w:rFonts w:asciiTheme="majorHAnsi" w:eastAsiaTheme="majorEastAsia" w:hAnsiTheme="majorHAnsi" w:cstheme="majorBidi"/>{italic}<w:sz w:val="26"/>"#
            );
            let edge = |side| m.borders(&on(&[side], "single", 4, gray), &[]);
            set(0, "", &look, edge("bottom"), m.fill(white));
            set(1, "", &look, edge("top"), m.fill(white));
            set(2, right, &look, edge("right"), m.fill(white));
            set(3, "", &look, edge("left"), m.fill(white));
            bands(&mut set, light);
        }
        6 => {
            table = m.borders(&on(&ALL, "single", 4, mid), &[]);
            set(0, "", BOLD, m.borders(&on(&["bottom"], "single", 12, line), &[]), none());
            set(1, "", BOLD, m.borders(&on(&["top"], "double", 2, line), &[]), none());
            bold_columns(&mut set);
        }
        7 => {
            table = m.borders(&on(&["top", "bottom", "insideH", "insideV"], "single", 2, line), &[]);
            set(0, "", BOLD, m.borders(&on(&["bottom"], "single", 12, line), &["top", "insideH", "insideV"]), m.fill(white));
            set(1, "", BOLD, m.borders(&on(&["top"], "double", 2, line), &["bottom", "insideH", "insideV"]), m.fill(white));
            bold_columns(&mut set);
            bands(&mut set, pale);
        }
        8 | 12 => {
            table = m.borders(&on(&ALL, "single", 4, line), &[]);
            run = if at == 12 { text(deep) } else { none() };
            set(
                0,
                "",
                BOLD,
                m.borders(&on(&["bottom"], "single", 4, line), &["top", "left", "right", "insideH", "insideV"]),
                m.fill(white),
            );
            set(
                1,
                "",
                BOLD,
                m.borders(&on(&["top"], "single", 4, line), &["left", "bottom", "right", "insideH", "insideV"]),
                m.fill(white),
            );
            set(
                2,
                right,
                italic,
                m.borders(&on(&["right"], "single", 4, line), &["top", "left", "bottom", "insideH", "insideV"]),
                m.fill(white),
            );
            set(
                3,
                left,
                italic,
                m.borders(&on(&["left"], "single", 4, line), &["top", "bottom", "right", "insideH", "insideV"]),
                m.fill(white),
            );
            bands(&mut set, pale);
        }
        9 => {
            table = m.borders(&on(&ALL, "single", 4, line), &[]);
            set(0, "", &on_white, m.borders(&on(&BOX, "single", 4, full), &INSIDE), m.fill(full));
            set(1, "", BOLD, m.borders(&on(&["top"], "double", 4, full), &[]), none());
            bold_columns(&mut set);
            bands(&mut set, pale);
        }
        10 => {
            table = m.borders(&on(&ALL, "single", 4, white), &[]);
            shade = m.fill(pale);
            set(0, "", &on_white, m.borders(&on(&["top", "left", "right"], "single", 4, white), &INSIDE), m.fill(full));
            set(1, "", &on_white, m.borders(&on(&["left", "bottom", "right"], "single", 4, white), &INSIDE), m.fill(full));
            set(2, "", &on_white, m.borders(&on(&["top", "left", "bottom"], "single", 4, white), &["insideV"]), m.fill(full));
            set(3, "", &on_white, m.borders(&on(&["top", "bottom", "right"], "single", 4, white), &["insideV"]), m.fill(full));
            bands(&mut set, mid);
        }
        11 => {
            table = m.borders(&on(&ALL, "single", 4, line), &[]);
            run = text(deep);
            set(0, "", BOLD, m.borders(&on(&["bottom"], "single", 12, line), &[]), none());
            set(1, "", BOLD, m.borders(&on(&["top"], "double", 4, line), &[]), none());
            bold_columns(&mut set);
            bands(&mut set, pale);
        }
        13 => {
            set(0, "", BOLD, m.borders(&on(&["bottom"], "single", 4, line), &[]), none());
            set(1, "", BOLD, m.borders(&on(&["top"], "single", 4, line), &[]), none());
            bold_columns(&mut set);
            bands(&mut set, pale);
        }
        14 => {
            table = m.borders(&on(&["top", "bottom", "insideH"], "single", 4, line), &[]);
            set(0, "", BOLD, none(), none());
            set(1, "", BOLD, none(), none());
            bold_columns(&mut set);
            bands(&mut set, pale);
        }
        15 => {
            table = m.borders(&on(&BOX, "single", 4, full), &[]);
            set(0, "", &on_white, none(), m.fill(full));
            set(1, "", BOLD, m.borders(&on(&["top"], "double", 4, full), &[]), m.fill(white));
            bold_columns(&mut set);
            set(4, "", "", m.borders(&on(&["left", "right"], "single", 4, full), &[]), none());
            set(5, "", "", m.borders(&on(&["top", "bottom"], "single", 4, full), &["insideH"]), none());
        }
        16 => {
            table = m.borders(&on(&["top", "left", "bottom", "right", "insideH"], "single", 4, line), &[]);
            set(0, "", &on_white, m.borders(&on(&BOX, "single", 4, full), &["insideH"]), m.fill(full));
            set(1, "", BOLD, m.borders(&on(&["top"], "double", 4, line), &[]), none());
            bold_columns(&mut set);
            bands(&mut set, pale);
        }
        17 => {
            table = m.borders(&on(&BOX, "single", 24, full), &[]);
            run = text(white);
            shade = m.fill(full);
            let edge = |side, size| m.borders(&on(&[side], "single", size, white), &[]);
            set(0, "", BOLD, edge("bottom", 18), none());
            set(1, "", BOLD, edge("top", 4), none());
            set(2, "", BOLD, edge("right", 4), none());
            set(3, "", BOLD, edge("left", 4), none());
            set(4, "", "", m.borders(&on(&["left", "right"], "single", 4, white), &[]), none());
            set(5, "", "", m.borders(&on(&["top", "bottom"], "single", 4, white), &[]), none());
        }
        18 => {
            table = m.borders(&on(&["top", "bottom"], "single", 4, full), &[]);
            run = text(deep);
            set(0, "", BOLD, m.borders(&on(&["bottom"], "single", 4, full), &[]), none());
            set(1, "", BOLD, m.borders(&on(&["top"], "double", 4, full), &[]), none());
            bold_columns(&mut set);
            bands(&mut set, pale);
        }
        _ => {
            run = text(deep);
            let look = format!(
                r#"<w:rFonts w:asciiTheme="majorHAnsi" w:eastAsiaTheme="majorEastAsia" w:hAnsiTheme="majorHAnsi" w:cstheme="majorBidi"/>{italic}<w:sz w:val="26"/>"#
            );
            let edge = |side| m.borders(&on(&[side], "single", 4, full), &[]);
            set(0, "", &look, edge("bottom"), m.fill(white));
            set(1, "", &look, edge("top"), m.fill(white));
            set(2, right, &look, edge("right"), m.fill(white));
            set(3, "", &look, edge("left"), m.fill(white));
            bands(&mut set, pale);
        }
    }
    let priority = [40, 41, 42, 43, 44, 45, 46, 47, 48, 49, 50, 51, 52, 46, 47, 48, 49, 50, 51, 52][at];
    let wrap = |name: &str, s: &str| if s.is_empty() { String::new() } else { format!("<w:{name}>{s}</w:{name}>") };
    let mut el = word_markup(&format!(
        r#"<w:style w:type="table" w:styleId="{}"><w:name w:val="{name}"/><w:uiPriority w:val="{priority}"/><w:pPr><w:spacing w:after="0" w:line="240" w:lineRule="auto"/></w:pPr>{}<w:tblPr><w:tblStyleRowBandSize w:val="1"/><w:tblStyleColBandSize w:val="1"/>{}</w:tblPr>{}{}</w:style>"#,
        id_of(name),
        wrap("rPr", &run),
        wrap("tblBorders", &table),
        wrap("tcPr", &shade),
        parts.concat()
    ));
    // (An id is whatever the file has.)
    if let Some(base) = base {
        crate::styles::place(&mut el, Element::new(ns::W, "basedOn").with_attr(ns::W, "val", base));
    }
    Some(el)
}

/// Whether `el` is a table style.
pub(super) fn is_table(el: &Element) -> bool {
    el.attr_ns(ns::W, "type") == Some("table")
}
