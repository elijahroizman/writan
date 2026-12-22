//! Column widths. Excel stores them in characters: how many of the widest digit of the workbook's
//! default font fit, with that digit rounded to whole pixels and the cell's padding counted in.

/// Excel's default font and size, when the style sheet says nothing.
pub(crate) const DEFAULT_FONT: &str = "Calibri";
pub(crate) const DEFAULT_PT: f64 = 11.0;
/// Excel's default column width in characters, padding not counted.
const DEFAULT_CHARS: f64 = 8.0;

/// How wide a font's widest digit is, in ems, for fonts workbooks often have as their default.
/// The rest get what gives Excel's 8 pixels for the East Asian ones at 11 points.
fn digit_em(font: &str) -> f64 {
    let font = font.trim().to_lowercase();
    // Longer names go before the names they start with.
    const FONTS: [(&str, f64); 24] = [
        ("calibri", 0.507),
        ("carlito", 0.507),
        ("arial narrow", 0.456),
        ("arial", 0.556),
        ("helvetica", 0.556),
        ("liberation sans narrow", 0.456),
        ("liberation sans", 0.556),
        ("aptos narrow", 0.49),
        ("aptos", 0.561),
        ("times", 0.5),
        ("liberation serif", 0.5),
        ("cambria", 0.554),
        ("caladea", 0.554),
        ("courier new", 0.6),
        // Windows has this one as a bitmap, narrower than Courier New.
        ("courier", 0.563),
        ("liberation mono", 0.6),
        ("consolas", 0.55),
        ("verdana", 0.636),
        ("tahoma", 0.546),
        ("segoe ui", 0.539),
        ("trebuchet", 0.524),
        ("century gothic", 0.554),
        ("georgia", 0.614),
        ("gill sans", 0.5),
    ];
    FONTS.iter().find(|(name, _)| font.starts_with(name)).map_or(0.53, |f| f.1)
}

/// A font's widest digit in whole pixels, as Excel has it on a screen that isn't scaled: 7 for
/// Calibri 11.
fn digit_px(font: Option<&str>, points: Option<f64>) -> f64 {
    digit(font, points).round().max(1.0)
}

/// The same before Excel's rounding.
fn digit(font: Option<&str>, points: Option<f64>) -> f64 {
    let points = points.filter(|p| p.is_finite() && *p > 0.0).unwrap_or(DEFAULT_PT);
    digit_em(font.unwrap_or(DEFAULT_FONT)) * points * 96.0 / 72.0
}

/// How wide Excel has a font's digits, for how wide they are here, where they aren't rounded to
/// whole pixels. At most 1.
pub(crate) fn digit_ratio(font: Option<&str>, points: Option<f64>) -> f64 {
    (digit_px(font, points) / digit(font, points)).clamp(0.85, 1.0)
}

/// What a workbook's widths are measured in.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct CharWidth(f64);

impl CharWidth {
    /// By the font of the workbook's Normal style, or the theme's if the style goes by that.
    pub(crate) fn of(doc: &office_core::Document) -> CharWidth {
        let font = crate::excel(doc).and_then(|x| x.styles.normal_font());
        let own = font.and_then(|f| f.name.as_deref());
        let theme = font.and_then(|f| f.scheme.as_deref()).zip(doc.theme.as_ref()).and_then(|(scheme, theme)| match scheme {
            "major" => Some(&theme.fonts.major),
            "minor" => Some(&theme.fonts.minor),
            _ => None,
        });
        // The style also says the name Excel found last, which in Japan, say, is the theme's font
        // for Japanese. One that isn't the theme's is out of date.
        let named = |set: &office_core::drawing::FontSet| {
            own.is_some_and(|own| own == set.latin || own == set.east_asian || set.scripts.iter().any(|(_, font)| own == font))
        };
        let name = theme.filter(|set| !set.latin.is_empty() && !named(set)).map(|set| set.latin.as_str()).or(own);
        CharWidth(digit_px(name, font.and_then(|f| f.size)))
    }

    /// A stored width in pixels, cut to whole ones as ECMA-376 part 1, 18.3.1.13 has it: half a
    /// pixel is added in 256ths of a character first.
    pub(crate) fn px(self, chars: f64) -> f64 {
        ((chars * 256.0 + (128.0 / self.0).floor()) / 256.0 * self.0).floor()
    }

    /// As Excel stores it, in 256ths of a character.
    pub(crate) fn chars(self, px: f64) -> f64 {
        (px.max(0.0) / self.0 * 256.0).floor() / 256.0
    }

    /// A column's width in a sheet that says none: the usual characters (`baseColWidth`) and the
    /// padding, up to a multiple of 8 pixels.
    pub(crate) fn default_px(self, base: Option<f64>) -> f64 {
        let base = base.filter(|b| b.is_finite() && (0.0..=255.0).contains(b)).unwrap_or(DEFAULT_CHARS);
        ((base * self.0 + 5.0) / 8.0).ceil() * 8.0
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn digits_are_as_wide_as_excel_has_them() {
        // From the widths Excel stored in published workbooks with these default fonts.
        for (font, points, px) in [
            ("Calibri", 11.0, 7.0),
            ("Calibri", 12.0, 8.0),
            ("Aptos Narrow", 11.0, 7.0),
            ("Arial", 10.0, 7.0),
            ("Arial", 11.0, 8.0),
            ("Helvetica", 12.0, 9.0),
            ("Verdana", 10.0, 8.0),
            ("Times New Roman", 12.0, 8.0),
            ("Century Gothic", 11.0, 8.0),
            ("Courier", 12.0, 9.0),
            ("游ゴシック", 11.0, 8.0),
        ] {
            assert_eq!(digit_px(Some(font), Some(points)), px, "{font} {points}");
        }
        let calibri = CharWidth(7.0);
        assert_eq!((calibri.default_px(None), CharWidth(9.0).default_px(None)), (64.0, 80.0));
        // Cut, not rounded: 11.5 is 80.99 pixels by the formula.
        assert_eq!((calibri.px(11.5), calibri.px(10.0), CharWidth(9.0).px(7.0546875)), (80.0, 70.0, 63.0));
        // Excel's own 9.140625 is 64 pixels, and every width comes back as it went in.
        assert_eq!((calibri.px(9.140625), calibri.chars(64.0)), (64.0, 9.140625));
        for px in 0..2000 {
            for unit in 1..20 {
                let unit = CharWidth(f64::from(unit));
                assert_eq!(unit.px(unit.chars(f64::from(px))), f64::from(px));
            }
        }
    }
}
