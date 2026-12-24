//! How text looks once a layer has resolved its formatting: the font the host measures and draws
//! with, colors ready to paint, and the decorations. Layers resolve [`RunProps`] (styles,
//! placeholders, themes) and hand the result to [`TextStyle::from_props`].

use office_core::drawing::{Rgb, Rgba};
use office_core::model::{Baseline, RunProps, Strike};
use office_core::symbols;
use serde::Serialize;

use crate::display;
use crate::flow::BorderLine;
use crate::measure::Font;

/// Resolved text formatting.
#[derive(Clone, Debug, PartialEq)]
pub struct TextStyle {
    /// The font text is measured in: for superscript and subscript, already the smaller size.
    pub font: Font,
    pub color: Rgba,
    /// Painted under all the text around it (`display::paint_flow`), so not part of [`PaintStyle`].
    pub highlight: Option<Rgba>,
    /// A box drawn around the text (Word's `w:bdr`).
    pub frame: Option<Box<BorderLine>>,
    /// Word's underline name (`single`, `double`, `wave`…), if underlined.
    pub underline: Option<String>,
    pub strike: Option<Strike>,
    pub baseline: Option<Baseline>,
    pub caps: bool,
    pub small_caps: bool,
    /// The symbol font whose letters this text is in (Symbol, Wingdings), drawn as Unicode.
    pub symbols: Option<String>,
    /// Part of a hyperlink.
    pub link: bool,
    /// Size before superscript or subscript shrank it, in pixels: where the line's height and the
    /// raised or lowered baseline come from.
    pub full_px: f64,
    /// In a run marked right to left (`w:rtl`), which orders numbers joined by a slash its own way.
    pub rtl: bool,
    /// Extra space after each character, in pixels.
    pub letter_spacing: f64,
    /// How far the text is raised, in pixels, or lowered when negative (Word's `w:position`).
    pub raise: f64,
    /// How wide the letters are drawn, as a share of their own width (Word's `w:w`): 1 is as is.
    pub scale: f64,
    /// Drawn as outlines (Word's `w:outline`).
    pub outline: bool,
    /// How wide the line of those is, in pixels, when it says.
    pub line: Option<f64>,
    /// Drawn over the letters: a line around them in another color, this wide (WordArt's outline).
    pub stroke: Option<(Rgba, f64)>,
    /// What's drawn under the letters in their shape: Word's shadow and glow. (Their blur is as in CSS: twice the
    /// standard deviation.)
    pub shadows: Vec<Shadow>,
    /// A shadow behind the text, which the layer that lays the text out draws.
    pub shadow: Option<Shadow>,
    /// What else its letters are drawn with, as the layer that lays the text out numbers it. 0 is
    /// nothing: the color alone.
    pub look: u32,
}

/// A shadow behind text: how far it falls, its blur's standard deviation, and its color.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Shadow {
    pub dx: f64,
    pub dy: f64,
    pub blur: f64,
    pub color: Rgba,
}

/// The size superscript and subscript text is drawn at, relative to the text around it (Word's).
pub const SCRIPT_SCALE: f64 = 0.65;

impl TextStyle {
    /// A style from resolved run properties. `color` turns a model color into paint (theme colors
    /// need the layer's theme and color map); `default_px` is the size when none is set.
    pub fn from_props(props: &RunProps, default_px: f64, color: &dyn Fn(&office_core::drawing::Color) -> Rgba) -> TextStyle {
        let full_px = props.size.map(|s| s.points() * 96.0 / 72.0).unwrap_or(default_px);
        let px = if props.baseline.is_some() { full_px * SCRIPT_SCALE } else { full_px };
        let family = props.font.as_deref().unwrap_or("Calibri");
        let drawn = symbols::text_font(family);
        TextStyle {
            font: Font {
                family: css_family(drawn.unwrap_or(family)),
                bold: props.bold.unwrap_or(false),
                italic: props.italic.unwrap_or(false),
                size: (px * 100.0).round().max(1.0) as u32,
            },
            color: props.color.as_ref().map(color).unwrap_or(Rgba { rgb: Rgb::BLACK, alpha: 1.0 }),
            highlight: props.highlight.as_ref().map(color),
            frame: None,
            underline: props.underline.clone().filter(|u| u != "none"),
            strike: props.strike.filter(|s| *s != Strike::None),
            baseline: props.baseline,
            caps: props.caps.unwrap_or(false),
            small_caps: props.small_caps.unwrap_or(false),
            symbols: drawn.map(|_| family.to_string()),
            link: false,
            full_px,
            rtl: props.rtl == Some(true),
            letter_spacing: 0.0,
            raise: 0.0,
            scale: 1.0,
            outline: false,
            line: None,
            stroke: None,
            shadows: Vec::new(),
            shadow: None,
            look: 0,
        }
    }

    /// The style of the line around the letters, for text that's drawn with one over it.
    pub fn stroked(&self) -> Option<TextStyle> {
        let (color, width) = self.stroke?;
        let plain = TextStyle { stroke: None, underline: None, strike: None, highlight: None, frame: None, link: false, ..self.clone() };
        Some(TextStyle { color, outline: true, line: Some(width), ..plain })
    }

    /// How far the baseline moves up (positive) for superscript and raised text, or down for
    /// subscript and lowered text.
    pub fn baseline_shift(&self) -> f64 {
        self.raise
            + match self.baseline {
                Some(Baseline::Superscript) => self.full_px * 0.33,
                Some(Baseline::Subscript) => -self.full_px * 0.14,
                None => 0.0,
            }
    }

    /// Text as it's drawn: a symbol font's letters as what they draw, and all capitals for caps. Small capitals are drawn by the host
    /// (`font-variant`), and measured as capitals, which is close.
    pub fn transform<'a>(&self, text: &'a str) -> std::borrow::Cow<'a, str> {
        if let Some(font) = &self.symbols {
            symbols::to_unicode(font, text)
        } else if self.caps || self.small_caps {
            std::borrow::Cow::Owned(text.to_uppercase())
        } else {
            std::borrow::Cow::Borrowed(text)
        }
    }

    /// What the host needs to draw text in this style.
    pub fn paint(&self) -> PaintStyle {
        let mut deco = Vec::new();
        if self.underline.is_some() {
            deco.push("underline");
        }
        if self.strike.is_some() {
            deco.push("line-through");
        }
        let decoration = (!deco.is_empty()).then(|| {
            let mut d = deco.join(" ");
            match self.underline.as_deref() {
                Some("double") => d.push_str(" double"),
                Some("dotted" | "dottedHeavy") => d.push_str(" dotted"),
                Some(u) if u.starts_with("dash") || u.starts_with("dot") => d.push_str(" dashed"),
                Some(u) if u.starts_with("wav") => d.push_str(" wavy"),
                _ if self.strike == Some(Strike::Double) => d.push_str(" double"),
                _ => {}
            }
            d
        });
        PaintStyle {
            font: self.font.css(),
            color: self.color.css(),
            decoration,
            small_caps: self.small_caps && !self.caps,
            shift: (self.baseline_shift() * 100.0).round() / 100.0,
            letter_spacing: self.letter_spacing,
            scale: self.scale,
            // About as thick as Word draws it.
            outline: match self.line {
                _ if !self.outline => 0.0,
                Some(w) => (w * 100.0).round() / 100.0,
                None => (self.full_px / 24.0 * 100.0).round().max(50.0) / 100.0,
            },
            shadows: self.shadows.iter().map(|s| (display::r(s.dx), display::r(s.dy), display::r(s.blur), s.color.css())).collect(),
        }
    }
}

/// Text style as the host paints it: CSS values.
#[derive(Clone, Debug, PartialEq, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct PaintStyle {
    pub font: String,
    pub color: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub decoration: Option<String>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub small_caps: bool,
    /// Baseline shift in pixels, up positive.
    #[serde(skip_serializing_if = "is_zero")]
    pub shift: f64,
    #[serde(skip_serializing_if = "is_zero")]
    pub letter_spacing: f64,
    /// How wide the letters are drawn, as a share of their own width.
    #[serde(skip_serializing_if = "is_one")]
    pub scale: f64,
    /// The width of the line letters are drawn with, in pixels, for text drawn as outlines.
    #[serde(skip_serializing_if = "is_zero")]
    pub outline: f64,
    /// What's drawn under the letters: how far across and down, how blurred, and in what color.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub shadows: Vec<(f64, f64, f64, String)>,
}

fn is_zero(v: &f64) -> bool {
    *v == 0.0
}

fn is_one(v: &f64) -> bool {
    *v == 1.0
}

/// Open-licensed fonts with the same metrics as common Office fonts, which the app ships, so a
/// document lays out the same where the original isn't installed.
const SUBSTITUTES: &[(&str, &str)] = &[
    ("calibri", "Carlito"),
    ("calibri light", "Carlito"),
    ("cambria", "Caladea"),
    ("cambria math", "Caladea"),
    ("arial", "Liberation Sans"),
    ("helvetica", "Liberation Sans"),
    ("helvetica neue", "Liberation Sans"),
    ("arial nova", "Liberation Sans"),
    ("arial narrow", "Writan Sans Narrow"),
    ("liberation sans narrow", "Writan Sans Narrow"),
    ("liberation sans", "Liberation Sans"),
    ("times new roman", "Liberation Serif"),
    ("times", "Liberation Serif"),
    ("liberation serif", "Liberation Serif"),
    ("courier new", "Liberation Mono"),
    ("courier", "Liberation Mono"),
    ("liberation mono", "Liberation Mono"),
];

/// The CSS family list for a document font: the font itself if the system has it, then the
/// shipped font with its metrics (or the closest kind), then a generic family.
pub fn css_family(name: &str) -> String {
    let name = name.trim().trim_matches('"');
    // Fast path for the most common Office font names without allocating lowercase/quoted copies.
    match name {
        "Calibri" => return "\"Calibri\", \"Carlito\", sans-serif".to_string(),
        "Calibri Light" => return "\"Calibri Light\", \"Carlito\", sans-serif".to_string(),
        "Times New Roman" => return "\"Times New Roman\", \"Liberation Serif\", serif".to_string(),
        "Arial" => return "\"Arial\", \"Liberation Sans\", sans-serif".to_string(),
        "Cambria" => return "\"Cambria\", \"Caladea\", serif".to_string(),
        "Cambria Math" => return "\"Cambria Math\", \"Caladea\", serif".to_string(),
        "Courier New" => return "\"Courier New\", \"Liberation Mono\", monospace".to_string(),
        "Helvetica" => return "\"Helvetica\", \"Liberation Sans\", sans-serif".to_string(),
        "Carlito" | "" => return "\"Carlito\", sans-serif".to_string(),
        "Liberation Sans" => return "\"Liberation Sans\", sans-serif".to_string(),
        "Liberation Serif" => return "\"Liberation Serif\", serif".to_string(),
        "Liberation Mono" => return "\"Liberation Mono\", monospace".to_string(),
        _ => {}
    }
    let lower = name.to_ascii_lowercase();
    let generic = generic_family(&lower);
    let substitute = SUBSTITUTES.iter().find(|(n, _)| *n == lower).map(|(_, s)| *s).unwrap_or(match generic {
        "serif" => "Liberation Serif",
        "monospace" => "Liberation Mono",
        _ => "Carlito",
    });
    let quoted = |f: &str| format!("\"{}\"", f.replace('"', ""));
    if name.is_empty() || name.eq_ignore_ascii_case(substitute) {
        format!("{}, {generic}", quoted(substitute))
    } else {
        format!("{}, {}, {generic}", quoted(name), quoted(substitute))
    }
}

fn generic_family(lower: &str) -> &'static str {
    const MONO: &[&str] = &["mono", "courier", "consolas", "menlo", "code", "typewriter", "lucida console"];
    const SERIF: &[&str] = &["serif", "times", "georgia", "garamond", "cambria", "book", "palatino", "baskerville", "minion", "caladea"];
    if lower.contains("sans") {
        "sans-serif"
    } else if MONO.iter().any(|m| lower.contains(m)) {
        "monospace"
    } else if SERIF.iter().any(|m| lower.contains(m)) {
        "serif"
    } else {
        "sans-serif"
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_core::units::FontSize;

    #[test]
    fn families_fall_back_to_metric_twins() {
        assert_eq!(css_family("Calibri"), "\"Calibri\", \"Carlito\", sans-serif");
        assert_eq!(css_family("Times New Roman"), "\"Times New Roman\", \"Liberation Serif\", serif");
        assert_eq!(css_family("Arial Narrow"), "\"Arial Narrow\", \"Writan Sans Narrow\", sans-serif");
        assert_eq!(css_family("Fira Code"), "\"Fira Code\", \"Liberation Mono\", monospace");
        assert_eq!(css_family("Carlito"), "\"Carlito\", sans-serif");
        assert_eq!(css_family("Georgia"), "\"Georgia\", \"Liberation Serif\", serif");
    }

    #[test]
    fn superscript_is_smaller_and_raised() {
        let props = RunProps { size: Some(FontSize::from_points(12.0)), baseline: Some(Baseline::Superscript), ..Default::default() };
        let s = TextStyle::from_props(&props, 14.67, &|_| Rgba { rgb: Rgb::BLACK, alpha: 1.0 });
        assert_eq!(s.full_px, 16.0);
        assert_eq!(s.font.size, 1040);
        assert!(s.baseline_shift() > 5.0);
    }

    #[test]
    fn symbol_fonts_draw_unicode_in_a_font_that_has_it() {
        let props = RunProps { font: Some("Symbol".into()), caps: Some(true), ..Default::default() };
        let s = TextStyle::from_props(&props, 14.67, &|_| Rgba { rgb: Rgb::BLACK, alpha: 1.0 });
        assert_eq!((s.transform("Dg").as_ref(), s.font.family.contains("Times New Roman")), ("Δγ", true));
    }

    #[test]
    fn decorations() {
        let props = RunProps { underline: Some("double".into()), strike: Some(Strike::Single), ..Default::default() };
        let p = TextStyle::from_props(&props, 14.67, &|_| Rgba { rgb: Rgb::BLACK, alpha: 1.0 }).paint();
        assert_eq!(p.decoration.as_deref(), Some("underline line-through double"));
        let none = RunProps { underline: Some("none".into()), ..Default::default() };
        assert_eq!(TextStyle::from_props(&none, 14.67, &|_| Rgba { rgb: Rgb::BLACK, alpha: 1.0 }).paint().decoration, None);
    }
}
