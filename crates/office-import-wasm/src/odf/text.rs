//! Text and paragraph properties, read into the word model's [`Chars`] and [`Para`]. Presentations use
//! them too: twips and half points are fine enough for both.

use std::collections::HashMap;

use super::{color, percent, points, twips, Element, File};
use crate::word::model::{Border, Chars, Font, Ink, LineHeight, Para, Shade, Tab, Underline};

/// Formatting in layers, each saying only some of it.
macro_rules! layers {
    ($name:ident: $($field:ident)*) => {
        impl $name {
            /// This, and `base`'s where it says nothing.
            pub fn over(mut self, base: &$name) -> $name {
                $(if self.$field.is_none() { self.$field.clone_from(&base.$field); })*
                self
            }

            /// Only what isn't the same in `base`.
            pub fn unlike(mut self, base: &$name) -> $name {
                $(if self.$field == base.$field { self.$field = None; })*
                self
            }

            /// Only what `other` says nothing about.
            pub fn without(mut self, other: &$name) -> $name {
                $(if other.$field.is_some() { self.$field = None; })*
                self
            }
        }
    };
}

layers!(Chars: style font font_asian font_complex bold bold_complex italic italic_complex caps small_caps strike double_strike
    outline shadow emboss imprint no_proof hidden color spacing scale kern position size size_complex highlight underline border
    shade vertical rtl complex emphasis lang lang_asian lang_complex inserted deleted);
layers!(Para: style keep_next keep_lines page_break_before widow_control list no_line_numbers top left_border bottom right_border
    between bar shade no_hyphens rtl before after before_auto after_auto line left right first contextual align outline frame);

/// The fonts a file names (`office:font-face-decls`).
#[derive(Default)]
pub struct Fonts(HashMap<String, (String, bool)>);

impl Fonts {
    pub fn read(file: &File) -> Fonts {
        let mut out = HashMap::new();
        for part in [&file.styles, &file.content] {
            for face in part.child("office:font-face-decls").into_iter().flat_map(|l| l.all("style:font-face")) {
                let (Some(name), Some(family)) = (face.attr("style:name"), face.attr("svg:font-family")) else { continue };
                let symbols = face.attr("style:font-charset") == Some("x-symbol");
                out.insert(name.to_string(), (family_name(family), symbols));
            }
        }
        Fonts(out)
    }

    fn name(&self, e: &Element, script: &str) -> Option<String> {
        let named = e.attr(&format!("style:font-name{script}"));
        let family = || e.attr(&if script.is_empty() { "fo:font-family".into() } else { format!("style:font-family{script}") });
        let name = match named.and_then(|n| self.0.get(n)) {
            Some((family, _)) => family.clone(),
            None => family().map(family_name).or_else(|| named.map(family_name))?,
        };
        Some(name).filter(|n| !n.is_empty())
    }

    /// What each font is like, for a computer that doesn't have it.
    pub fn kinds(file: &File) -> Vec<Font> {
        let mut out: Vec<Font> = Vec::new();
        for part in [&file.styles, &file.content] {
            for face in part.child("office:font-face-decls").into_iter().flat_map(|l| l.all("style:font-face")).take(500) {
                let family = match face.attr("style:font-family-generic") {
                    Some("roman") => "roman",
                    Some("swiss") => "swiss",
                    Some("modern") => "modern",
                    Some("script") => "script",
                    Some("decorative") => "decorative",
                    _ => continue,
                };
                let name = face.attr("svg:font-family").map(family_name).unwrap_or_default();
                if !name.is_empty() && !out.iter().any(|f| f.name == name) {
                    out.push(Font {
                        name,
                        family: Some(family),
                        fixed: face.attr("style:font-pitch") == Some("fixed"),
                        symbol: face.attr("style:font-charset") == Some("x-symbol"),
                        ..Font::default()
                    });
                }
            }
        }
        out
    }

    /// Whether a font has symbols in place of letters.
    pub fn is_symbol(&self, font: &str) -> bool {
        matches!(font.to_ascii_lowercase().as_str(), "symbol" | "wingdings" | "wingdings 2" | "wingdings 3" | "webdings")
            || self.0.values().any(|(name, symbols)| *symbols && name == font)
    }
}

/// `'Liberation Serif', serif` as Liberation Serif. LibreOffice puts a font's features after a colon.
fn family_name(list: &str) -> String {
    let first = list.split([',', ';']).next().unwrap_or("").trim().trim_matches(['\'', '"']);
    first.split(':').next().unwrap_or("").trim().to_string()
}

fn yes(e: &Element, name: &str) -> Option<bool> {
    e.attr(name).map(|v| v == "true")
}

pub fn ink(v: &str) -> Option<Ink> {
    color(v).map(|[r, g, b]| Ink::Rgb(r, g, b))
}

/// A `fo:background-color` or the like: a color, or none on purpose.
pub fn shade(v: &str) -> Option<Shade> {
    if v == "transparent" {
        Some(Shade::fill(Ink::Auto))
    } else {
        ink(v).map(Shade::fill)
    }
}

/// A run's formatting from `style:text-properties`. `size` is the text's before, in half points, for a
/// size that's a share of it.
pub fn chars(e: &Element, fonts: &Fonts, size: u16) -> Chars {
    let bold = |v: Option<&str>| match v? {
        "bold" => Some(true),
        "normal" => Some(false),
        n => n.parse::<u32>().ok().map(|n| n >= 600),
    };
    let italic = |v: Option<&str>| v.map(|v| matches!(v, "italic" | "oblique"));
    let sized = |v: Option<&str>| {
        let v = v?;
        let half = percent(v).map(|p| p / 100.0 * size as f64).or_else(|| points(v).map(|p| p * 2.0))?;
        (half >= 1.0).then(|| half.round().min(3276.0) as u16)
    };
    let lang = |script: &str| {
        let language = e.attr(&if script.is_empty() { "fo:language".into() } else { format!("style:language{script}") })?;
        let country = e.attr(&if script.is_empty() { "fo:country".into() } else { format!("style:country{script}") });
        let plain = |v: &str| (2..=8).contains(&v.len()) && v.bytes().all(|b| b.is_ascii_alphanumeric());
        let country = country.filter(|c| *c != "none" && plain(c)).map(|c| format!("-{c}")).unwrap_or_default();
        (plain(language) && !matches!(language, "none" | "zxx")).then(|| format!("{language}{country}"))
    };
    let mut out = Chars {
        font: fonts.name(e, ""),
        font_asian: fonts.name(e, "-asian"),
        font_complex: fonts.name(e, "-complex"),
        bold: bold(e.attr("fo:font-weight")),
        bold_complex: bold(e.attr("style:font-weight-complex")),
        italic: italic(e.attr("fo:font-style")),
        italic_complex: italic(e.attr("style:font-style-complex")),
        caps: e.attr("fo:text-transform").map(|v| v == "uppercase"),
        small_caps: e.attr("fo:font-variant").map(|v| v == "small-caps"),
        outline: yes(e, "style:text-outline"),
        shadow: e.attr("fo:text-shadow").map(|v| v != "none"),
        emboss: e.attr("style:font-relief").map(|v| v == "embossed"),
        imprint: e.attr("style:font-relief").map(|v| v == "engraved"),
        no_proof: (e.attr("fo:language") == Some("zxx")).then_some(true),
        hidden: e.attr("text:display").map(|v| v == "none"),
        color: e.attr("fo:color").and_then(ink),
        spacing: e.attr("fo:letter-spacing").and_then(|v| if v == "normal" { Some(0) } else { twips(v) }),
        scale: e.attr("style:text-scale").and_then(percent).filter(|p| *p >= 1.0).map(|p| p.min(600.0) as u16),
        // Word says from which size on.
        kern: yes(e, "style:letter-kerning").map(|v| if v { 2 } else { 0 }),
        size: sized(e.attr("fo:font-size")),
        size_complex: sized(e.attr("style:font-size-complex")),
        shade: e.attr("fo:background-color").and_then(shade),
        border: e.attr("fo:border").map(|v| border(v, e.attr("fo:padding"))),
        emphasis: e.attr("style:text-emphasize").map(|v| {
            let below = v.ends_with("below");
            match v.split(' ').next() {
                Some("none") | None => "none",
                Some("accent") => "comma",
                Some("circle") => "circle",
                _ if below => "underDot",
                _ => "dot",
            }
        }),
        lang: lang(""),
        lang_asian: lang("-asian"),
        lang_complex: lang("-complex"),
        ..Chars::default()
    };
    if yes(e, "style:use-window-font-color") == Some(true) {
        out.color = Some(Ink::Auto);
    }
    let line = |kind: &str| {
        let get = |part: &str| e.attr(&format!("style:text-{kind}-{part}"));
        let style = get("style").or(get("type").map(|t| if t == "none" { "none" } else { "solid" }))?;
        Some((if get("type") == Some("none") { "none" } else { style }, get("type") == Some("double"), get("width"), get("mode")))
    };
    if let Some((style, double, width, mode)) = line("underline") {
        let heavy = width.is_some_and(|w| matches!(w, "bold" | "thick") || points(w).is_some_and(|p| p > 1.0));
        let style = match (style, double, heavy) {
            ("none", ..) => "none",
            ("wave", true, _) => "wavyDouble",
            (_, true, _) => "double",
            ("dotted", _, false) => "dotted",
            ("dotted", _, true) => "dottedHeavy",
            ("dash", _, false) => "dash",
            ("dash", _, true) => "dashedHeavy",
            ("long-dash", _, false) => "dashLong",
            ("long-dash", _, true) => "dashLongHeavy",
            ("dot-dash", _, false) => "dotDash",
            ("dot-dash", _, true) => "dashDotHeavy",
            ("dot-dot-dash", _, false) => "dotDotDash",
            ("dot-dot-dash", _, true) => "dashDotDotHeavy",
            ("wave", _, false) => "wave",
            ("wave", _, true) => "wavyHeavy",
            _ if mode == Some("skip-white-space") => "words",
            (_, _, true) => "thick",
            _ => "single",
        };
        out.underline = Some(Underline { style, color: e.attr("style:text-underline-color").and_then(ink) });
    }
    if let Some((style, double, ..)) = line("line-through") {
        out.strike = Some(style != "none" && !double);
        out.double_strike = Some(style != "none" && double);
    }
    if let Some(v) = e.attr("style:text-position") {
        let mut parts = v.split_whitespace();
        let (up, share) = (parts.next().unwrap_or(""), parts.next().and_then(percent).unwrap_or(58.0));
        let raised = match up {
            "super" => 33.0,
            "sub" => -33.0,
            v => percent(v).unwrap_or(0.0),
        };
        // Smaller letters above or below the line are what Word calls super- and subscript.
        out.vertical = Some(match raised {
            0.0 => "baseline",
            _ if share >= 95.0 => "baseline",
            r if r > 0.0 => "superscript",
            _ => "subscript",
        });
        if raised != 0.0 && share >= 95.0 {
            out.position = Some((raised / 100.0 * out.size.unwrap_or(size) as f64).round().clamp(-3168.0, 3168.0) as i32);
        }
    }
    out
}

/// A border as XSL writes it: `0.06pt solid #000000`. `padding` is the space to the text.
pub fn border(v: &str, padding: Option<&str>) -> Border {
    let mut out =
        Border { style: "single", space: padding.and_then(points).map_or(0, |p| p.round().clamp(0.0, 31.0) as u16), ..Border::NONE };
    let mut width = 0.75;
    for word in v.split_whitespace() {
        match word {
            "none" | "hidden" => return Border::NONE,
            "solid" => out.style = "single",
            "dotted" => out.style = "dotted",
            "dashed" => out.style = "dashed",
            "fine-dashed" => out.style = "dashSmallGap",
            "dash-dot" => out.style = "dotDash",
            "dash-dot-dot" => out.style = "dotDotDash",
            "double" | "double-thin" => out.style = "double",
            "groove" => out.style = "threeDEngrave",
            "ridge" => out.style = "threeDEmboss",
            "inset" => out.style = "inset",
            "outset" => out.style = "outset",
            "thin" => width = 0.75,
            "medium" => width = 1.5,
            "thick" => width = 2.5,
            _ => match (ink(word), points(word)) {
                (Some(c), _) => out.color = c,
                (_, Some(w)) => width = w,
                _ => {}
            },
        }
    }
    if width <= 0.0 {
        return Border::NONE;
    }
    // Word's width is of one of the two lines, and ODF's of both and the gap.
    if out.style == "double" {
        width /= 3.0;
    }
    out.size = (width * 8.0).round().clamp(2.0, 96.0) as u16;
    out
}

/// The four sides of something, each from its own attribute or the one for all: top, left, bottom, right.
pub fn sides<'a>(e: &'a Element, name: &str) -> [Option<&'a str>; 4] {
    ["top", "left", "bottom", "right"].map(|side| e.attr(&format!("{name}-{side}")).or_else(|| e.attr(name)))
}

pub fn borders(e: &Element) -> [Option<Border>; 4] {
    let (lines, spaces) = (sides(e, "fo:border"), sides(e, "fo:padding"));
    std::array::from_fn(|i| lines[i].map(|v| border(v, spaces[i])))
}

/// A paragraph's formatting from `style:paragraph-properties`. Tabs are as the file has them: from the
/// paragraph's own indent, in most.
pub fn para(e: &Element) -> Para {
    let margin = |side: &str| e.attr(&format!("fo:margin-{side}")).or_else(|| e.attr("fo:margin")).and_then(twips);
    let [top, left_border, bottom, right_border] = borders(e);
    let tabs = e.child("style:tab-stops").into_iter().flat_map(|t| t.all("style:tab-stop"));
    let auto = yes(e, "style:auto-text-indent") == Some(true);
    Para {
        keep_next: e.attr("fo:keep-with-next").map(|v| v == "always"),
        keep_lines: e.attr("fo:keep-together").map(|v| v == "always"),
        page_break_before: e.attr("fo:break-before").map(|v| matches!(v, "page" | "even-page" | "odd-page")),
        widow_control: e.attr("fo:widows").or_else(|| e.attr("fo:orphans")).map(|_| {
            let least = |name| e.attr(name).and_then(|v| v.parse::<u32>().ok()).unwrap_or(0);
            least("fo:widows") >= 2 || least("fo:orphans") >= 2
        }),
        top,
        left_border,
        bottom,
        right_border,
        shade: e.attr("fo:background-color").and_then(shade),
        tabs: tabs.filter_map(tab).collect(),
        rtl: e.attr("style:writing-mode").filter(|v| *v != "page").map(|v| matches!(v, "rl-tb" | "rl")),
        before: margin("top"),
        after: margin("bottom"),
        line: line_height(e),
        left: margin("left"),
        right: margin("right"),
        // Word has no indent that follows the letters' size: this is one of 12 points.
        first: if auto { Some(240) } else { e.attr("fo:text-indent").and_then(twips) },
        contextual: yes(e, "style:contextual-spacing").or_else(|| yes(e, "loext:contextual-spacing")),
        align: e.attr("fo:text-align").and_then(|v| {
            Some(match v {
                "start" => "left",
                "end" => "right",
                "left" => "left",
                "right" => "right",
                "center" => "center",
                "justify" if e.attr("fo:text-align-last") == Some("justify") => "distribute",
                "justify" => "both",
                _ => return None,
            })
        }),
        ..Para::default()
    }
}

fn line_height(e: &Element) -> Option<LineHeight> {
    if let Some(v) = e.attr("style:line-height-at-least").and_then(twips).filter(|v| *v > 0) {
        return Some(LineHeight::AtLeast(v));
    }
    let v = e.attr("fo:line-height")?;
    if v == "normal" {
        return Some(LineHeight::Lines(240));
    }
    match percent(v) {
        Some(p) => (p > 0.0).then(|| LineHeight::Lines((p * 2.4).round().min(31_680.0) as i32)),
        None => twips(v).filter(|v| *v > 0).map(LineHeight::Exactly),
    }
}

fn tab(e: &Element) -> Option<Tab> {
    Some(Tab {
        at: e.attr("style:position").and_then(twips)?,
        kind: match e.attr("style:type") {
            Some("center") => "center",
            Some("right") => "right",
            Some("char") => "decimal",
            _ => "left",
        },
        leader: match (e.attr("style:leader-style").or_else(|| e.attr("style:leader-type")), e.attr("style:leader-text")) {
            (None | Some("none"), None | Some(" ")) | (Some("none"), _) => "none",
            (_, Some("_")) => "underscore",
            (_, Some("-")) => "hyphen",
            (_, Some("·")) => "middleDot",
            (Some("solid"), None) => "underscore",
            (Some("dash"), None) => "hyphen",
            _ => "dot",
        },
    })
}
