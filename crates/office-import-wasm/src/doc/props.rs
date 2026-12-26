//! Formatting: lists of single changes to it (`grpprl`), each a number that says which property it is and
//! a value ([MS-DOC] 2.6).

use office_legacy::language::language_tag;
use office_legacy::records::{u16_at, u32_at};

use super::styles::Styles;
use crate::word::model::*;

/// The properties in a list, by number, with their values.
pub struct Changes<'a>(pub &'a [u8]);

impl<'a> Iterator for Changes<'a> {
    type Item = (u16, &'a [u8]);

    fn next(&mut self) -> Option<(u16, &'a [u8])> {
        let id = u16_at(self.0, 0)?;
        let rest = &self.0[2..];
        let (skip, len) = match id >> 13 {
            0 | 1 => (0, 1),
            2 | 4 | 5 => (0, 2),
            3 => (0, 4),
            7 => (0, 3),
            // Its own length comes first, which for a table's cells takes two bytes and counts one too many.
            _ if id == 0xD608 => (2, (u16_at(rest, 0)? as usize).saturating_sub(1)),
            // More tabs than fit in the length are counted by hand.
            _ if id == 0xC615 && rest.first() == Some(&255) => {
                let gone = *rest.get(1)? as usize;
                let added = *rest.get(2 + gone * 4)? as usize;
                (1, 2 + gone * 4 + added * 3)
            }
            _ => (1, *rest.first()? as usize),
        };
        let rest = rest.get(skip..)?;
        // What there is of one cut short isn't worth guessing at.
        let (value, rest) = rest.split_at_checked(len)?;
        self.0 = rest;
        Some((id, value))
    }
}

/// The one property a piece can have without a list of its own ([MS-DOC] 2.9.215).
pub fn short_change(change: u16) -> Option<[u8; 3]> {
    let id: u16 = match change >> 1 & 0x7F {
        0x05 => 0x2403,
        0x07 => 0x2405,
        0x08 => 0x2406,
        0x09 => 0x2407,
        0x0C => 0x260A,
        0x0E => 0x240C,
        0x18 => 0x2416,
        0x19 => 0x2417,
        0x33 => 0x2431,
        0x41 => 0x0800,
        0x42 => 0x0801,
        0x4D => 0x2A0C,
        0x4E => 0x0858,
        0x53 => 0x2A33,
        0x55 => 0x0835,
        0x56 => 0x0836,
        0x57 => 0x0837,
        0x58 => 0x0838,
        0x59 => 0x0839,
        0x5A => 0x083A,
        0x5B => 0x083B,
        0x5C => 0x083C,
        0x5E => 0x2A3E,
        0x62 => 0x2A42,
        0x68 => 0x2A48,
        0x73 => 0x2A53,
        0x74 => 0x0854,
        _ => return None,
    };
    let [low, high] = id.to_le_bytes();
    Some([low, high, (change >> 8) as u8])
}

fn i16_of(v: &[u8]) -> i32 {
    u16_at(v, 0).unwrap_or(0) as i16 as i32
}

/// A color: red, green, blue, and whether it's automatic.
pub fn ink(v: &[u8]) -> Ink {
    match v {
        [r, g, b, 0, ..] => Ink::Rgb(*r, *g, *b),
        _ => Ink::Auto,
    }
}

/// One of the sixteen colors older versions have.
pub fn old_ink(i: u8) -> Ink {
    const COLORS: [(u8, u8, u8); 16] = [
        (0, 0, 0),
        (0, 0, 255),
        (0, 255, 255),
        (0, 255, 0),
        (255, 0, 255),
        (255, 0, 0),
        (255, 255, 0),
        (255, 255, 255),
        (0, 0, 128),
        (0, 128, 128),
        (0, 128, 0),
        (128, 0, 128),
        (128, 0, 0),
        (128, 128, 0),
        (128, 128, 128),
        (192, 192, 192),
    ];
    (i as usize).checked_sub(1).and_then(|i| COLORS.get(i)).map_or(Ink::Auto, |&(r, g, b)| Ink::Rgb(r, g, b))
}

pub fn highlight(i: u8) -> &'static str {
    const NAMES: [&str; 17] = [
        "none",
        "black",
        "blue",
        "cyan",
        "green",
        "magenta",
        "red",
        "yellow",
        "white",
        "darkBlue",
        "darkCyan",
        "darkGreen",
        "darkMagenta",
        "darkRed",
        "darkYellow",
        "darkGray",
        "lightGray",
    ];
    NAMES.get(i as usize).copied().unwrap_or("none")
}

pub fn underline(i: u8) -> &'static str {
    match i {
        1 => "single",
        2 => "words",
        3 => "double",
        4 => "dotted",
        6 => "thick",
        7 => "dash",
        9 => "dotDash",
        10 => "dotDotDash",
        11 => "wave",
        20 => "dottedHeavy",
        23 => "dashedHeavy",
        25 => "dashDotHeavy",
        26 => "dashDotDotHeavy",
        27 => "wavyHeavy",
        39 => "dashLong",
        43 => "wavyDouble",
        55 => "dashLongHeavy",
        _ => "none",
    }
}

fn border_style(kind: u8) -> &'static str {
    const NAMES: [&str; 28] = [
        "nil",
        "single",
        "thick",
        "double",
        "single",
        "single",
        "dotted",
        "dashed",
        "dotDash",
        "dotDotDash",
        "triple",
        "thinThickSmallGap",
        "thickThinSmallGap",
        "thinThickThinSmallGap",
        "thinThickMediumGap",
        "thickThinMediumGap",
        "thinThickThinMediumGap",
        "thinThickLargeGap",
        "thickThinLargeGap",
        "thinThickThinLargeGap",
        "wave",
        "doubleWave",
        "dashSmallGap",
        "dashDotStroked",
        "threeDEmboss",
        "threeDEngrave",
        "outset",
        "inset",
    ];
    NAMES.get(kind as usize).copied().unwrap_or("nil")
}

/// A border as Word 97 has it (`Brc80`), or as Word 2000 and later do (`Brc`), with any color.
pub fn border(v: &[u8]) -> Border {
    let (size, kind, color, space) = match v {
        [size, kind, color, space] => (*size, *kind, old_ink(*color), *space),
        [_, _, _, _, size, kind, space, _] => (*size, *kind, ink(v), *space),
        _ => return Border::NONE,
    };
    let style = border_style(kind);
    if style == "nil" {
        return Border::NONE;
    }
    // A hairline is as thin as they come.
    let size = if kind == 5 { 2 } else { size as u16 };
    Border { style, size, space: (space & 0x1F) as u16, color, shadow: space & 0x20 != 0 }
}

fn pattern(i: u16) -> &'static str {
    match i {
        1 => "solid",
        2 | 0x23 | 0x24 => "pct5",
        3 => "pct10",
        4 => "pct20",
        5 | 0x28 => "pct25",
        6 | 0x29 => "pct30",
        7 => "pct40",
        8 => "pct50",
        9 => "pct60",
        10 => "pct70",
        11 | 0x36 => "pct75",
        12 | 0x37 | 0x38 => "pct80",
        13 | 0x3B => "pct90",
        14 => "horzStripe",
        15 => "vertStripe",
        16 => "reverseDiagStripe",
        17 => "diagStripe",
        18 => "horzCross",
        19 => "diagCross",
        20 => "thinHorzStripe",
        21 => "thinVertStripe",
        22 => "thinReverseDiagStripe",
        23 => "thinDiagStripe",
        24 => "thinHorzCross",
        25 => "thinDiagCross",
        0x25 => "pct12",
        0x26 | 0x27 => "pct15",
        0x2A | 0x2B => "pct35",
        0x2C => "pct37",
        0x2D..=0x2F => "pct45",
        0x30..=0x32 => "pct55",
        0x33 => "pct62",
        0x34 | 0x35 => "pct65",
        0x39 => "pct85",
        0x3A => "pct87",
        0x3C..=0x3E => "pct95",
        _ => "clear",
    }
}

/// The color behind something, as Word 97 has it (`Shd80`, two bytes) or as later ones do (`Shd`, ten).
pub fn shade(v: &[u8]) -> Option<Shade> {
    let (color, fill, kind) = if v.len() >= 10 {
        (ink(&v[..4]), ink(&v[4..8]), u16_at(v, 8)?)
    } else {
        let v = u16_at(v, 0)?;
        if v == 0xFFFF {
            return None;
        }
        (old_ink((v & 0x1F) as u8), old_ink((v >> 5 & 0x1F) as u8), v >> 10)
    };
    Some(Shade { pattern: pattern(kind), color, fill })
}

/// `2024-05-01T10:00:00Z`, from the bits of a `DTTM`.
pub fn date(v: u32) -> Option<String> {
    let (minute, hour, day, month, year) = (v & 0x3F, v >> 6 & 0x1F, v >> 11 & 0x1F, v >> 16 & 0xF, (v >> 20 & 0x1FF) + 1900);
    let fits = minute < 60 && hour < 24 && (1..=31).contains(&day) && (1..=12).contains(&month);
    fits.then(|| format!("{year:04}-{month:02}-{day:02}T{hour:02}:{minute:02}:00Z"))
}

/// What a file's formatting refers to by number.
pub struct Names {
    pub fonts: Vec<String>,
    pub authors: Vec<String>,
}

impl Names {
    fn font(&self, i: &[u8]) -> Option<String> {
        self.fonts.get(u16_at(i, 0)? as usize).filter(|f| !f.is_empty()).cloned()
    }

    fn author(&self, i: &[u8]) -> String {
        u16_at(i, 0).and_then(|i| self.authors.get(i as usize)).cloned().unwrap_or_else(|| "Unknown".into())
    }
}

/// A run's formatting, and what makes its characters more than text.
#[derive(Clone, Debug, Default)]
pub struct Run {
    pub chars: Chars,
    /// Its characters stand for something, such as a picture or a note.
    pub special: bool,
    /// Where its picture, or a form field's data, is in the data stream.
    pub picture: Option<u32>,
    pub is_data: bool,
    pub symbol: Option<(String, u16)>,
}

/// Properties that can be turned over in a style (`1` for bold, `2` for italic…), which text then has the
/// other way round.
pub const TOGGLES: [u16; 12] = [0x0835, 0x0836, 0x0837, 0x0838, 0x0839, 0x083A, 0x083B, 0x083C, 0x0858, 0x0854, 0x085C, 0x085D];

fn toggled(c: &mut Chars, i: usize) -> &mut Option<bool> {
    match i {
        0 => &mut c.bold,
        1 => &mut c.italic,
        2 => &mut c.strike,
        3 => &mut c.outline,
        4 => &mut c.shadow,
        5 => &mut c.small_caps,
        6 => &mut c.caps,
        7 => &mut c.hidden,
        8 => &mut c.emboss,
        9 => &mut c.imprint,
        10 => &mut c.bold_complex,
        _ => &mut c.italic_complex,
    }
}

/// Which toggles this formatting turns on, over `base`'s.
pub fn toggles(c: &Chars, base: u16) -> u16 {
    let mut c = c.clone();
    (0..TOGGLES.len()).fold(base, |all, i| match *toggled(&mut c, i) {
        Some(true) => all | 1 << i,
        Some(false) => all & !(1 << i),
        None => all,
    })
}

impl Run {
    /// Applies a list of properties. `base` has the toggles its paragraph's style turns on.
    pub fn apply(&mut self, list: &[u8], base: u16, names: &Names, styles: &Styles) {
        let mut base_now = base ^ self.chars.style.as_deref().map_or(0, |s| styles.toggles_of(s));
        for (id, v) in Changes(list) {
            let first = v.first().copied().unwrap_or(0);
            if let Some(i) = TOGGLES.iter().position(|t| *t == id) {
                *toggled(&mut self.chars, i) = match first {
                    0 => Some(false),
                    1 => Some(true),
                    0x81 => Some(base_now & 1 << i == 0),
                    _ => None,
                };
                continue;
            }
            let c = &mut self.chars;
            let yes = Some(first != 0);
            match id {
                0x0800 if first != 0 => _ = c.deleted.get_or_insert_default(),
                0x0800 => c.deleted = None,
                0x0801 if first != 0 => _ = c.inserted.get_or_insert_default(),
                0x0801 => c.inserted = None,
                0x4804 => c.inserted.get_or_insert_default().author = names.author(v),
                0x6805 => c.inserted.get_or_insert_default().date = u32_at(v, 0).and_then(date),
                0x4863 => c.deleted.get_or_insert_default().author = names.author(v),
                0x6864 => c.deleted.get_or_insert_default().date = u32_at(v, 0).and_then(date),
                0x6A03 => {
                    self.picture = u32_at(v, 0);
                    self.special = true;
                }
                0x0806 => self.is_data = first != 0,
                0x6A09 => {
                    self.symbol = names.font(v).zip(u16_at(v, 2));
                    self.special = true;
                }
                0x0855 => self.special = first != 0,
                0x2A0C => c.highlight = Some(highlight(first)),
                0x4A30 => {
                    c.style = u16_at(v, 0).and_then(|i| styles.id(i)).filter(|_| u16_at(v, 0) != Some(10)).map(str::to_string);
                    base_now = base ^ c.style.as_deref().map_or(0, |s| styles.toggles_of(s));
                }
                // Back to what the style says.
                0x2A33 => *c = Chars { style: c.style.take(), inserted: c.inserted.take(), deleted: c.deleted.take(), ..Chars::default() },
                0x2A34 => c.emphasis = Some(["none", "dot", "comma", "circle", "underDot"].get(first as usize).copied().unwrap_or("none")),
                0x2A3E => {
                    let color = c.underline.take().and_then(|u| u.color);
                    c.underline = Some(Underline { style: underline(first), color });
                }
                0x6877 => {
                    let color = Some(ink(v));
                    match &mut c.underline {
                        Some(u) => u.color = color,
                        // The color can come before the line.
                        None => c.underline = Some(Underline { style: "none", color }),
                    }
                }
                0x8840 => c.spacing = Some(i16_of(v)),
                0x2A42 => c.color = Some(old_ink(first)),
                0x6870 => c.color = Some(ink(v)),
                0x4A43 => c.size = u16_at(v, 0),
                0x4A61 => c.size_complex = u16_at(v, 0),
                0x4845 => c.position = Some(i16_of(v)),
                0x2A48 => c.vertical = Some(["baseline", "superscript", "subscript"].get(first as usize).copied().unwrap_or("baseline")),
                0x484B => c.kern = u16_at(v, 0),
                0x4A4F => c.font = names.font(v),
                0x4A50 => c.font_asian = names.font(v),
                0x4A5E => c.font_complex = names.font(v),
                0x4852 => c.scale = u16_at(v, 0),
                0x2A53 => c.double_strike = yes,
                0x085A => c.rtl = yes,
                0x0882 => c.complex = yes,
                0x0875 => c.no_proof = yes,
                0x6865 | 0xCA72 => c.border = Some(border(v)),
                0x4866 | 0xCA71 => c.shade = shade(v),
                0x486D | 0x4873 => c.lang = u16_at(v, 0).and_then(language_tag).map(str::to_string),
                0x486E | 0x4874 => c.lang_asian = u16_at(v, 0).and_then(language_tag).map(str::to_string),
                0x485F => c.lang_complex = u16_at(v, 0).and_then(language_tag).map(str::to_string),
                _ => {}
            }
        }
    }
}

/// A paragraph's formatting, and its place in a table.
#[derive(Clone, Debug, Default)]
pub struct ParaState {
    pub para: Para,
    /// How many tables it's in.
    pub depth: u8,
    pub in_table: bool,
    pub row_end: bool,
    pub inner_cell_end: bool,
    pub inner_row_end: bool,
    /// The way it's aligned counts from the page's left, whichever way its text runs.
    physical: bool,
    level: Option<u8>,
    list: Option<u16>,
}

impl ParaState {
    pub fn apply(&mut self, list: &[u8], data: &[u8]) {
        self.apply_within(list, data, true);
    }

    fn apply_within(&mut self, list: &[u8], data: &[u8], outer: bool) {
        for (id, v) in Changes(list) {
            let first = v.first().copied().unwrap_or(0);
            let yes = Some(first != 0);
            let p = &mut self.para;
            match id {
                // One too long for its place is in the data stream.
                0x6645 | 0x6646 if outer => {
                    if let Some(more) = u32_at(v, 0).and_then(|at| long_list(data, at)) {
                        self.apply_within(more, data, false);
                    }
                }
                0x2403 | 0x2461 => {
                    p.align = Some(match first {
                        1 => "center",
                        2 => "right",
                        3 | 5..=9 => "both",
                        4 => "distribute",
                        _ => "left",
                    });
                    self.physical = id == 0x2403;
                }
                0x2405 => p.keep_lines = yes,
                0x2406 => p.keep_next = yes,
                0x2407 => p.page_break_before = yes,
                0x260A => self.level = Some(first),
                0x460B => self.list = u16_at(v, 0),
                0x240C => p.no_line_numbers = yes,
                0xC60D => tabs(p, v, false),
                0xC615 => tabs(p, v, true),
                0x840E | 0x845D => p.right = Some(i16_of(v)),
                0x840F | 0x845E => p.left = Some(i16_of(v)),
                0x8411 | 0x8460 => p.first = Some(i16_of(v)),
                0x6412 => {
                    let height = i16_of(v);
                    p.line = Some(match (height, u16_at(v, 2)) {
                        (0, _) => LineHeight::Lines(240),
                        (h, Some(1)) => LineHeight::Lines(h.abs()),
                        (h, _) if h < 0 => LineHeight::Exactly(-h),
                        (h, _) => LineHeight::AtLeast(h),
                    });
                }
                0xA413 => p.before = Some(i16_of(v)),
                0xA414 => p.after = Some(i16_of(v)),
                0x245B => p.before_auto = yes,
                0x245C => p.after_auto = yes,
                0x246D => p.contextual = yes,
                0x2416 => self.in_table = first != 0,
                0x2417 => self.row_end = first != 0,
                0x244B => self.inner_cell_end = first != 0,
                0x244C => self.inner_row_end = first != 0,
                0x6649 => self.depth = u32_at(v, 0).unwrap_or(0).min(255) as u8,
                0x8418 => {
                    let (x, align) = across(i16_of(v));
                    let f = p.frame.get_or_insert_default();
                    (f.x, f.x_align) = (x, align);
                }
                0x8419 => {
                    let (y, align) = down(i16_of(v));
                    let f = p.frame.get_or_insert_default();
                    (f.y, f.y_align) = (y, align);
                }
                0x841A => p.frame.get_or_insert_default().width = Some(i16_of(v)).filter(|w| *w > 0),
                0x261B => {
                    let f = p.frame.get_or_insert_default();
                    (f.h_anchor, f.v_anchor) = anchors(first);
                }
                0x2423 => {
                    p.frame.get_or_insert_default().wrap =
                        ["auto", "notBeside", "around", "none", "tight", "through"].get(first as usize).copied();
                }
                0x442B => {
                    let v = u16_at(v, 0).unwrap_or(0);
                    let f = p.frame.get_or_insert_default();
                    f.height = Some((v & 0x7FFF) as i32).filter(|h| *h > 0);
                    f.exact_height = v & 0x8000 == 0;
                }
                0x442C => {
                    let f = p.frame.get_or_insert_default();
                    f.drop_cap = [None, Some("drop"), Some("margin")].get((first & 7) as usize).copied().flatten();
                    f.lines = Some(first >> 3).filter(|n| *n > 0);
                }
                0x842E => p.frame.get_or_insert_default().v_space = Some(i16_of(v)),
                0x842F => p.frame.get_or_insert_default().h_space = Some(i16_of(v)),
                0x6424 | 0xC64E => p.top = Some(border(v)),
                0x6425 | 0xC64F => p.left_border = Some(border(v)),
                0x6426 | 0xC650 => p.bottom = Some(border(v)),
                0x6427 | 0xC651 => p.right_border = Some(border(v)),
                0x6428 | 0xC652 => p.between = Some(border(v)),
                0x6629 | 0xC653 => p.bar = Some(border(v)),
                0x442D | 0xC64D => p.shade = shade(v),
                0x242A => p.no_hyphens = yes,
                0x2431 => p.widow_control = yes,
                0x2640 => p.outline = Some(first.min(9)),
                0x2441 => p.rtl = yes,
                _ => {}
            }
        }
    }

    /// The formatting, once every list that adds to it has been applied. `rtl` and `frame` are its style's.
    pub fn finish(&mut self, rtl: bool, frame: Option<&Frame>) -> Para {
        let mut p = std::mem::take(&mut self.para);
        // A frame is one thing in the new format, and what's said about it is spread over styles here.
        p.frame = match (p.frame, frame) {
            (Some(own), Some(base)) => Some(own.over(base)),
            (own, base) => own.or_else(|| base.cloned()),
        };
        if self.physical && p.rtl.unwrap_or(rtl) {
            p.align = match p.align {
                Some("left") => Some("right"),
                Some("right") => Some("left"),
                other => other,
            };
        }
        match (self.list, self.level) {
            // 2,047 is a list from Word 6, whose numbers aren't in the lists' table.
            (Some(list), level) if list < 2047 => p.list = Some((list as u32, level.unwrap_or(0))),
            _ => {}
        }
        // Properties that put it nowhere in particular don't make it a frame.
        let placed = p.frame.as_ref().is_some_and(|f| {
            f.width.is_some()
                || f.height.is_some()
                || f.drop_cap.is_some()
                || f.x.is_some_and(|x| x != 0)
                || f.y.is_some_and(|y| y != 0)
                || f.x_align.is_some_and(|a| a != "left")
                || f.y_align.is_some_and(|a| a != "inline")
        });
        if !placed {
            p.frame = None;
        }
        p
    }

    /// Its level in a list, which can be all it says when its style has the list.
    pub fn level(&self) -> Option<u8> {
        self.level
    }
}

pub fn long_list(data: &[u8], at: u32) -> Option<&[u8]> {
    let len = u16_at(data, at as usize)? as usize;
    data.get(at as usize + 2..)?.get(..len)
}

/// Where a frame or table is across the page: a place, or one of the values that mean a side.
pub fn across(v: i32) -> (Option<i32>, Option<&'static str>) {
    match v {
        0 => (None, Some("left")),
        -4 => (None, Some("center")),
        -8 => (None, Some("right")),
        -12 => (None, Some("inside")),
        -16 => (None, Some("outside")),
        v => (Some(v), None),
    }
}

pub fn down(v: i32) -> (Option<i32>, Option<&'static str>) {
    match v {
        0 => (None, Some("inline")),
        -4 => (None, Some("top")),
        -8 => (None, Some("center")),
        -12 => (None, Some("bottom")),
        -16 => (None, Some("inside")),
        -20 => (None, Some("outside")),
        v => (Some(v), None),
    }
}

pub fn anchors(v: u8) -> (Option<&'static str>, Option<&'static str>) {
    let h = ["text", "margin", "page", "text"][(v >> 6 & 3) as usize];
    let v = ["margin", "page", "text", "text"][(v >> 4 & 3) as usize];
    (Some(h), Some(v))
}

fn tabs(p: &mut Para, v: &[u8], close: bool) {
    let at = |start: usize, i: usize| u16_at(v, start + i * 2).unwrap_or(0) as i16 as i32;
    let gone = v.first().copied().unwrap_or(0) as usize;
    for i in 0..gone {
        let place = at(1, i);
        p.tabs.retain(|t| t.at != place);
        p.tabs.push(Tab { kind: "clear", at: place, leader: "none" });
    }
    // The list of what's taken out can say how close a tab must be to one of them.
    let start = 1 + gone * if close { 4 } else { 2 };
    let added = v.get(start).copied().unwrap_or(0) as usize;
    for i in 0..added {
        let Some(how) = v.get(start + 1 + added * 2 + i) else { break };
        let place = at(start + 1, i);
        p.tabs.retain(|t| t.at != place);
        p.tabs.push(Tab {
            kind: ["left", "center", "right", "decimal", "bar", "left", "left", "left"][(how & 7) as usize],
            at: place,
            leader: ["none", "dot", "hyphen", "underscore", "heavy", "middleDot", "none", "none"][(how >> 3 & 7) as usize],
        });
    }
    p.tabs.sort_by_key(|t| t.at);
    p.tabs.truncate(64);
}

/// A section, from its properties over Word's own defaults.
pub fn section(list: &[u8]) -> Section {
    let mut s = Section { left: 1800, right: 1800, ..Section::default() };
    let (mut even, mut widths, mut gaps) = (true, [0i32; 45], [0i32; 45]);
    let (mut count_by, mut line_start, mut line_gap, mut line_restart) = (0u16, 0u16, 0, "newPage");
    let mut restart = false;
    for (id, v) in Changes(list) {
        let first = v.first().copied().unwrap_or(0);
        let word = u16_at(v, 0).unwrap_or(0);
        match id {
            0xF203 | 0xF204 => {
                if let Some(place) = if id == 0xF203 { &mut widths } else { &mut gaps }.get_mut(first as usize) {
                    *place = u16_at(v, 1).unwrap_or(0) as i32;
                }
            }
            0x3005 => even = first != 0,
            0x3009 => {
                s.start = ["continuous", "nextColumn", "nextPage", "evenPage", "oddPage"].get(first as usize).copied().unwrap_or("nextPage")
            }
            0x300A => s.title_page = first != 0,
            0x500B => s.columns = word.min(44) + 1,
            0x900C => s.column_gap = word as i32,
            0x300E => s.page_format = Some(super::lists::format(first)).filter(|f| *f != "decimal"),
            0x3011 => restart = first != 0,
            0x3013 => line_restart = ["newPage", "newSection", "continuous"].get(first as usize).copied().unwrap_or("newPage"),
            0x5015 => count_by = word,
            0x9016 => line_gap = word as i32,
            0x501B => line_start = word,
            0xB017 => s.header = word as i32,
            0xB018 => s.footer = word as i32,
            0x3019 => s.column_line = first != 0,
            0x301A => s.vertical = [None, Some("center"), Some("both"), Some("bottom")].get(first as usize).copied().flatten(),
            0x501C => s.page_start = Some(word as u32),
            0x7044 => s.page_start = u32_at(v, 0),
            0x301D => s.landscape = first == 2,
            0xB01F => s.width = word as i32,
            0xB020 => s.height = word as i32,
            0xB021 => s.left = word as i32,
            0xB022 => s.right = word as i32,
            0x9023 => s.top = word as i16 as i32,
            0x9024 => s.bottom = word as i16 as i32,
            0xB025 => s.gutter = word as i32,
            0x3228 => s.rtl = first != 0,
            0x702B | 0xD234 => s.borders.top = Some(border(v)),
            0x702C | 0xD235 => s.borders.left = Some(border(v)),
            0x702D | 0xD236 => s.borders.bottom = Some(border(v)),
            0x702E | 0xD237 => s.borders.right = Some(border(v)),
            0x522F => s.borders_from_page = word >> 5 & 7 == 1,
            0x9031 => s.grid = Some((s.grid.map_or("default", |g| g.0), word as i32)),
            0x5032 => {
                let kind = ["default", "linesAndChars", "lines", "snapToChars"].get(word as usize).copied().unwrap_or("default");
                s.grid = Some((kind, s.grid.map_or(360, |g| g.1)));
            }
            0x5033 => {
                s.direction = [None, Some("tbRl"), None, Some("btLr"), Some("lrTbV"), Some("tbRlV")].get(word as usize).copied().flatten()
            }
            _ => {}
        }
    }
    if !restart {
        s.page_start = None;
    }
    if !even && s.columns > 1 {
        s.column_widths = (0..s.columns as usize).map(|i| (widths[i], gaps[i])).collect();
        if s.column_widths.iter().any(|w| w.0 == 0) {
            s.column_widths.clear();
        }
    }
    if count_by > 0 {
        s.line_numbers = Some((count_by, line_start, line_gap, line_restart));
    }
    s
}
