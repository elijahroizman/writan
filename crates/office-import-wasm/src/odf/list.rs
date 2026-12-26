//! List styles: how each level is numbered or marked, and where its text goes.

use super::{twips, Element};

#[derive(Clone, Debug, Default)]
pub struct ListLevel<'a> {
    /// The mark, on a level that isn't numbered.
    pub bullet: Option<String>,
    /// A picture for a mark.
    pub picture: Option<&'a str>,
    /// How its number is written, by WordprocessingML's name. `none` shows only what's around it.
    pub format: &'static str,
    pub prefix: String,
    pub suffix: String,
    /// How many levels' numbers it shows, its own included.
    pub shown: u32,
    pub start: u32,
    /// How the mark looks: its own properties, and a character style.
    pub text: Option<&'a Element>,
    pub style: Option<&'a str>,
    /// Where text starts, and the first line from there, in twips.
    pub left: i32,
    pub first: i32,
    /// Where the text after the mark starts, if not at `left`.
    pub tab: Option<i32>,
    /// `tab`, `space` or `nothing`.
    pub follow: &'static str,
    /// `left`, `center` or `right`.
    pub align: &'static str,
    /// The paragraph's own indent adds to these, as it did before OpenDocument 1.2.
    pub adds: bool,
}

impl ListLevel<'_> {
    /// How much larger its mark has to be to look the same: LibreOffice's is a large dot made small, and
    /// other fonts have it as a bullet.
    pub fn enlarged(&self) -> f64 {
        if self.bullet.as_deref().is_some_and(|b| b.starts_with(['●', '\u{E00C}'])) {
            100.0 / 45.0
        } else {
            1.0
        }
    }

    /// Its number as Word writes it, with `%1` for the first level's.
    pub fn pattern(&self, level: usize) -> String {
        let mut out = self.prefix.clone();
        if self.format != "none" {
            let first = (level + 1).saturating_sub(self.shown.max(1) as usize);
            for n in first..=level {
                out.push_str(if n > first { "." } else { "" });
                out.push_str(&format!("%{}", n + 1));
            }
        }
        out + &self.suffix
    }
}

/// A number format (`style:num-format`) by WordprocessingML's name.
pub fn number_format(v: &str) -> &'static str {
    match v {
        "" => "none",
        "a" => "lowerLetter",
        "A" => "upperLetter",
        "i" => "lowerRoman",
        "I" => "upperRoman",
        "1st" => "ordinal",
        "01, 02, 03, ..." => "decimalZero",
        "一, 二, 三, ..." => "chineseCounting",
        "①, ②, ③, ..." => "decimalEnclosedCircle",
        "ア, イ, ウ, ..." => "aiueoFullWidth",
        "가, 나, 다, ..." => "ganada",
        "א, י, ק, ..." | "א, ב, ג, ..." => "hebrew1",
        "أ, ب, ت, ..." => "arabicAlpha",
        "А, Б, .., Аа, Аб, ... (ru)" => "russianUpper",
        "а, б, .., аа, аб, ... (ru)" => "russianLower",
        _ => "decimal",
    }
}

/// The levels of a list style, or of the outline's, by number from 0.
pub fn levels(style: &Element) -> [Option<ListLevel<'_>>; 10] {
    let mut out = [const { None }; 10];
    for e in style.elements() {
        let at = e.attr("text:level").and_then(|v| v.parse::<usize>().ok()).unwrap_or(0);
        if (1..=10).contains(&at) {
            out[at - 1] = Some(level(e));
        }
    }
    out
}

fn level(e: &Element) -> ListLevel<'_> {
    let number = |name: &str| e.attr(name).and_then(|v| v.parse::<u32>().ok());
    let text = |name: &str| e.attr(name).unwrap_or("").to_string();
    let mut out = ListLevel {
        format: number_format(e.attr("style:num-format").unwrap_or("")),
        prefix: text("style:num-prefix"),
        suffix: text("style:num-suffix"),
        shown: number("text:display-levels").unwrap_or(1).clamp(1, 10),
        start: number("text:start-value").unwrap_or(1).min(32_767),
        text: e.child("style:text-properties"),
        style: e.attr("text:style-name"),
        follow: "tab",
        align: "left",
        ..ListLevel::default()
    };
    match e.name.as_str() {
        "text:list-level-style-bullet" => {
            out.bullet = Some(e.attr("text:bullet-char").filter(|c| !c.is_empty()).unwrap_or("•").to_string());
        }
        "text:list-level-style-image" => {
            out.bullet = Some("•".into());
            out.picture = e.attr("xlink:href");
        }
        _ => {}
    }
    let Some(place) = e.child("style:list-level-properties") else { return out };
    out.align = match place.attr("fo:text-align") {
        Some("center") => "center",
        Some("end" | "right") => "right",
        _ => "left",
    };
    let length = |e: &Element, name: &str| e.attr(name).and_then(twips);
    match place.child("style:list-level-label-alignment") {
        Some(label) if place.attr("text:list-level-position-and-space-mode") == Some("label-alignment") => {
            out.left = length(label, "fo:margin-left").unwrap_or(0);
            out.first = length(label, "fo:text-indent").unwrap_or(0);
            out.tab = length(label, "text:list-tab-stop-position");
            out.follow = match label.attr("text:label-followed-by") {
                Some("space") => "space",
                Some("nothing") => "nothing",
                _ => "tab",
            };
        }
        _ => {
            let width = length(place, "text:min-label-width").unwrap_or(0).max(0);
            out.left = length(place, "text:space-before").unwrap_or(0) + width;
            out.first = -width;
            out.adds = true;
            // No room set aside for the mark: the text comes right after it.
            if width == 0 {
                out.follow = if length(place, "text:min-label-distance").unwrap_or(0) > 0 { "space" } else { "nothing" };
            }
        }
    }
    out
}

/// A mark from LibreOffice's own symbol font, where other fonts have it.
pub fn plain_bullet(mark: &str) -> Option<&'static str> {
    Some(match mark.chars().next()? {
        '\u{E00C}' | '\u{F0B7}' | '\u{2022}' | '\u{25CF}' => "•",
        '\u{E00A}' | '\u{F0A7}' | '\u{25A0}' => "■",
        '\u{E003}' | '\u{E005}' | '\u{25C6}' => "◆",
        '\u{E001}' | '\u{25E6}' => "◦",
        '\u{E00D}' | '\u{27A2}' => "➢",
        '\u{E00E}' | '\u{E4C4}' | '\u{2714}' | '\u{2713}' => "✓",
        '\u{E00B}' => "□",
        '\u{E4C5}' => "✗",
        _ => return None,
    })
}
