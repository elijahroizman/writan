//! Fonts for the Word document. A PDF carries its fonts and a Word document only names them, so
//! text in a font few computers have would be drawn in whatever stands in for it, wider or
//! narrower. Such a font becomes the closest common one here, spaced to the PDF's widths.
use super::{PageIn, SpanIn};
use std::collections::HashMap;

/// Advance widths in 250ths of the font size, from the free fonts with the same widths:
/// characters 32 to 126 and then [`EXTRA`], for each face of [`FACES`] in turn.
static WIDTHS: &[u8] = include_bytes!("widths.bin");
const EXTRA: &str = "–—‘’“”•…€£©®°±§";
const GLYPHS: usize = 110;

struct Face {
    name: &'static str,
    at: usize,
    /// Four styles (regular, bold, italic, bold italic) or two (regular, bold).
    styles: usize,
    kind: Kind,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
enum Kind {
    Sans,
    Serif,
}

const FACES: [Face; 5] = [
    Face { name: "Arial", at: 0, styles: 2, kind: Kind::Sans },
    Face { name: "Arial Narrow", at: 2, styles: 2, kind: Kind::Sans },
    Face { name: "Calibri", at: 4, styles: 4, kind: Kind::Sans },
    Face { name: "Times New Roman", at: 8, styles: 4, kind: Kind::Serif },
    Face { name: "Cambria", at: 12, styles: 4, kind: Kind::Serif },
];

/// Fonts that come with Word, kept as they are.
const COMMON: &[&str] = &[
    "aptos",
    "arial",
    "arial black",
    "arial narrow",
    "baskerville old face",
    "book antiqua",
    "bookman old style",
    "calibri",
    "calibri light",
    "cambria",
    "cambria math",
    "candara",
    "century",
    "century gothic",
    "century schoolbook",
    "comic sans ms",
    "consolas",
    "constantia",
    "corbel",
    "courier new",
    "ebrima",
    "franklin gothic book",
    "franklin gothic medium",
    "garamond",
    "georgia",
    "gill sans mt",
    "impact",
    "lucida console",
    "lucida sans unicode",
    "palatino linotype",
    "perpetua",
    "rockwell",
    "segoe ui",
    "segoe ui symbol",
    "sylfaen",
    "symbol",
    "tahoma",
    "times new roman",
    "trebuchet ms",
    "tw cen mt",
    "verdana",
    "webdings",
    "wingdings",
    "wingdings 2",
    "wingdings 3",
];

/// Fonts known by another name.
fn same_as(key: &str) -> Option<&'static str> {
    Some(match key {
        _ if key.contains("times") || key == "nimbus roman" || key == "liberation serif" => "Times New Roman",
        "helvetica" | "helvetica neue" | "liberation sans" | "nimbus sans" | "arial mt" | "arial unicode ms" => "Arial",
        "helvetica narrow" | "liberation sans narrow" | "helvetica condensed" => "Arial Narrow",
        "carlito" => "Calibri",
        "caladea" => "Cambria",
        "gill sans" => "Gill Sans MT",
        "agaramond pro" | "adobe garamond pro" | "agaramond" => "Garamond",
        "franklin gothic" => "Franklin Gothic Book",
        "courier" | "liberation mono" | "nimbus mono" => "Courier New",
        "zapf dingbats" | "zapf dingbats itc" => "Wingdings",
        _ => return None,
    })
}

fn kind_of(key: &str) -> Option<Kind> {
    const SANS: &[&str] = &[
        "sans",
        "arial",
        "helvet",
        "gill",
        "myriad",
        "gothic",
        "frutiger",
        "univers",
        "futura",
        "verdana",
        "tahoma",
        "optima",
        "avenir",
        "lucida",
        "eurostile",
        "humanist",
        "swiss",
        "roboto",
        "inter",
        "lato",
        "officina",
        "din",
        "meta",
        "deja vu",
        "dejavu",
        "vera",
        "calibri",
        "akkurat",
    ];
    const SERIF: &[&str] = &[
        "times",
        "garamond",
        "minion",
        "palatino",
        "schoolbook",
        "bookman",
        "baskerville",
        "caslon",
        "bodoni",
        "sabon",
        "utopia",
        "charter",
        "georgia",
        "cambria",
        "goudy",
        "janson",
        "bembo",
        "footlight",
        "roman",
        "computer modern",
        "century",
    ];
    // Short names that are also parts of others start a word: Harding isn't DIN.
    const STARTS: &[&str] = &["din", "gill", "inter", "lato", "meta", "vera"];
    let named = |k: &&str| if STARTS.contains(k) { key.split(' ').any(|word| word.starts_with(*k)) } else { key.contains(*k) };
    if key.contains("slab") || (key.contains("serif") && !key.contains("sans")) {
        Some(Kind::Serif)
    } else if SANS.iter().any(named) {
        Some(Kind::Sans)
    } else if SERIF.iter().any(named) {
        Some(Kind::Serif)
    } else {
        None
    }
}

/// How wide `text` is in a face, as a multiple of its size.
/// Nothing when it has letters whose widths aren't known.
fn measure(face: &Face, bold: bool, italic: bool, text: &str) -> Option<f64> {
    let style = (bold as usize + 2 * italic as usize) % face.styles;
    let table = &WIDTHS[(face.at + style) * GLYPHS..][..GLYPHS];
    text.chars()
        .map(|c| {
            let c = if c == '\u{A0}' { ' ' } else { c };
            let i = if (' '..='~').contains(&c) { Some(c as usize - 32) } else { EXTRA.chars().position(|e| e == c).map(|i| 95 + i) };
            if let Some(i) = i {
                return Some(table[i] as f64 / 250.0);
            }
            Some(match c {
                '−' | '×' | '≤' | '≥' | '≠' | '≈' => 0.55,
                '·' | '′' | '´' => 0.25,
                '\u{A1}'..='\u{FF}' | 'α'..='ω' => table['n' as usize - 32] as f64 / 250.0,
                _ => return None,
            })
        })
        .sum()
}

/// Fonts of signs that call them by other letters, without saying what they are: a minus sign
/// reads as `2`. A typesetter many journals use makes these (PLOS and Elsevier among them), and
/// each sign here was read off pages that use it.
const SIGNS: [(&str, &str, &str); 18] = [
    ("AdvP7DA6", "29,.$#?", "−′<>≥≤·"),
    ("AdvP3D3256", "6", "±"),
    ("AdvP3EAA99", "bcdg", "βγδη"),
    ("AdvP43A417", "cd", "γδ"),
    ("AdvP43B38B", "am", "αμ"),
    ("AdvP44E6F4", "u", "°"),
    ("AdvP697C", "m", "μ"),
    ("AdvP7CAC", "HR", "®→"),
    ("AdvP7DB7", ",", "~"),
    ("AdvP40798", "1z|~", "§+×="),
    ("AdvP4C4E74", "0¼½Þðþ!-", "′=[)(+→•"),
    ("AdvP4C4E51", ":;", ".,"),
    ("AdvP4C9543", "¡", "−"),
    ("AdvPSMP4", "\\", "<"),
    ("AdvPi1", "456e{}*", "><×ε†§~"),
    ("AdvPi2", "%[e{", "‰∈ε‡"),
    ("AdvPi3", "1", "®"),
    ("AdvPSSym", "ª", "©"),
];
/// Bold fonts of the same maker, whose names don't say so.
const BOLD: [&str; 2] = ["AdvP41461E", "AdvP43A417"];

/// Single line spacing in a font, as a multiple of its size.
pub(super) fn line_height(font: Option<&str>) -> f64 {
    match font.unwrap_or("Calibri") {
        "Arial" | "Arial Narrow" | "Times New Roman" => 1.149,
        "Cambria" => 1.172,
        "Courier New" | "Georgia" | "Garamond" => 1.13,
        "Trebuchet MS" | "Century Schoolbook" => 1.16,
        _ => 1.22,
    }
}

/// How wide a span would be drawn without extra letter spacing, if its font is one of [`FACES`].
pub(super) fn natural(span: &super::Span) -> Option<f64> {
    if span.font.as_deref() == Some("Courier New") {
        return Some(span.text.chars().count() as f64 * 0.6 * span.size);
    }
    let face = FACES.iter().find(|f| Some(f.name) == span.font.as_deref())?;
    Some(measure(face, span.bold, span.italic, &span.text)? * span.size)
}

type Key = (Option<String>, bool, bool);

/// The middle letter spacing (as a multiple of the size) that gives each sample its PDF width,
/// and how far from it samples are.
fn fit(face: &Face, key: &Key, samples: &[(String, f64)]) -> (f64, f64) {
    let mut gaps: Vec<f64> =
        samples.iter().map(|(t, w)| (w - measure(face, key.1, key.2, t).unwrap_or(*w)) / t.chars().count() as f64).collect();
    gaps.sort_by(f64::total_cmp);
    // Justified lines are stretched, so lean towards the tighter ones.
    let mid = gaps[gaps.len() * 2 / 5];
    let mut off: Vec<f64> = gaps.iter().map(|g| (g - mid).abs()).collect();
    off.sort_by(f64::total_cmp);
    (mid, off[off.len() / 2])
}

/// Whether a font's letters are all as wide, going by how wide its lines are.
fn even(styles: &[Key], samples: &HashMap<Key, Vec<(String, f64)>>) -> bool {
    let each: Vec<f64> = styles.iter().filter_map(|k| samples.get(k)).flatten().map(|(t, w)| w / t.chars().count() as f64).collect();
    let mean = each.iter().sum::<f64>() / each.len().max(1) as f64;
    each.iter().filter(|w| (*w - mean).abs() < 0.03).count() * 10 >= each.len() * 9
}

/// Gives every span a font a Word document can count on, and the letter spacing that keeps the
/// PDF's widths.
pub(super) fn settle(pages: &mut [PageIn], missing: &[String]) {
    for s in pages.iter_mut().flat_map(|p| &mut p.fragments).flat_map(|f| &mut f.spans) {
        let Some(name) = s.font.as_deref().filter(|f| f.starts_with("Adv")).map(|f| f.replace(' ', "")) else { continue };
        // The same font again, for the letters of another part of Unicode: `AdvOT07517017+20`.
        if let Some((base, _)) = name.rsplit_once('+').filter(|(_, p)| p.len() == 2 && p.chars().all(|c| c.is_ascii_hexdigit())) {
            s.font = Some(base.to_string());
            continue;
        }
        s.font = Some(name.clone());
        s.bold |= BOLD.contains(&name.as_str());
        if let Some((_, from, to)) = SIGNS.iter().find(|(font, ..)| *font == name) {
            s.text = s.text.chars().map(|c| from.chars().zip(to.chars()).find(|m| m.0 == c).map_or(c, |m| m.1)).collect();
            s.font = None;
        }
    }
    let key = |s: &SpanIn| (s.font.clone(), s.bold, s.italic);
    let mut samples: HashMap<Key, Vec<(String, f64)>> = HashMap::new();
    let mut serif: HashMap<Option<String>, bool> = HashMap::new();
    let mut mono: HashMap<Option<String>, bool> = HashMap::new();
    let mut foreign: HashMap<Option<String>, (usize, usize)> = HashMap::new();
    for f in pages.iter().flat_map(|p| &p.fragments).filter(|f| !f.ocr) {
        for s in &f.spans {
            let latin = s.text.chars().filter(|c| c.is_ascii_alphanumeric()).count();
            let other = s.text.chars().filter(|c| !c.is_ascii() && !EXTRA.contains(*c) && !('\u{A0}'..='\u{24F}').contains(c)).count();
            let n = foreign.entry(s.font.clone()).or_default();
            *n = (n.0 + latin, n.1 + other);
            serif.entry(s.font.clone()).or_insert(s.serif);
            mono.entry(s.font.clone()).or_insert(s.mono);
            let list = samples.entry(key(s)).or_default();
            if let Some(w) = s.w.filter(|_| list.len() < 400 && f.angle.abs() < 1.0 && s.size > 1.0) {
                let text = s.text.trim();
                if text.chars().count() >= 3 && latin >= 2 && other == 0 {
                    list.push((text.to_string(), w / s.size));
                }
            }
        }
    }
    // The font with the most text, for those with only signs in them.
    let main = foreign.iter().max_by_key(|(_, n)| n.0).map(|(f, _)| f.clone()).unwrap_or_default();
    let mut order: Vec<Option<String>> = serif.keys().cloned().collect();
    order.sort_by_key(|f| (*f != main, f.clone()));
    let mut chosen: HashMap<Key, (Option<String>, f64)> = HashMap::new();
    for font in &order {
        let name = font.as_deref().map(|n| n.trim().to_string());
        let low = name.as_deref().unwrap_or("").to_lowercase();
        let (latin, other) = foreign[font];
        let styles = [(false, false), (true, false), (false, true), (true, true)].map(|(b, i)| (font.clone(), b, i));
        let some = |k: &Key| samples.get(k).filter(|v| v.len() >= 2);
        let keep = COMMON.contains(&low.as_str()).then(|| name.clone().unwrap()).or_else(|| same_as(&low).map(str::to_string));
        // One this computer doesn't have would be drawn in something else, as wide as that is. (Nothing stands in for signs.)
        let signs = |name: &str| ["symbol", "webdings", "wingdings"].iter().any(|s| name.to_lowercase().contains(s));
        let keep = keep.filter(|name| signs(name) || !missing.iter().any(|m| m.eq_ignore_ascii_case(name)));
        let pick = match keep {
            Some(name) => Some(name),
            // Letters these faces don't have: leave the font to the reader's computer.
            None if latin == 0 && other == 0 => chosen.get(&(main.clone(), false, false)).and_then(|c| c.0.clone()).or(name),
            None if other * 4 > latin || latin == 0 => name,
            None if low.contains("courier") || ((mono[font] || low.contains("mono")) && even(&styles, &samples)) => {
                Some("Courier New".to_string())
            }
            None => {
                let kind = kind_of(&low).unwrap_or(if serif[font] { Kind::Serif } else { Kind::Sans });
                FACES
                    .iter()
                    .filter(|f| f.kind == kind)
                    .map(|face| {
                        let cost: f64 = styles
                            .iter()
                            .filter_map(|k| some(k).map(|v| (v.len(), fit(face, k, v))))
                            .map(|(n, (mid, off))| (mid.abs() + off * 2.0) * n as f64)
                            .sum();
                        (face, cost)
                    })
                    .min_by(|a, b| a.1.total_cmp(&b.1))
                    .map(|(face, _)| face.name.to_string())
            }
        };
        let face = pick.as_deref().and_then(|n| FACES.iter().find(|f| f.name == n));
        for k in styles {
            let gap = match (face, some(&k)) {
                (Some(face), Some(v)) => fit(face, &k, v).0,
                _ => 0.0,
            };
            // The same font set to its own widths comes out a hair off.
            let gap = if gap.abs() < 0.006 { 0.0 } else { gap.clamp(-0.08, 0.12) };
            chosen.insert(k, (pick.clone(), gap));
        }
    }
    for s in pages.iter_mut().flat_map(|p| &mut p.fragments).filter(|f| !f.ocr).flat_map(|f| &mut f.spans) {
        if let Some((font, gap)) = chosen.get(&key(s)) {
            s.spacing = gap * s.size;
            s.font.clone_from(font);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_inside_another_says_nothing_about_a_font() {
        for (name, kind) in [
            ("harding text", None),
            ("winter", None),
            ("din next", Some(Kind::Sans)),
            ("meta", Some(Kind::Sans)),
            ("meta serif", Some(Kind::Serif)),
            ("roboto slab", Some(Kind::Serif)),
            ("microsoft sans serif", Some(Kind::Sans)),
            ("lmroman10", Some(Kind::Serif)),
        ] {
            assert_eq!(kind_of(name), kind, "{name}");
        }
    }
}
