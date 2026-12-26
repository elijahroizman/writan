//! Formatting as the difference from a style's. Some formats say everything about each paragraph, whatever
//! its style is, and the new one only what differs.

use super::model::*;

/// For each field: `top`'s, or `base`'s where it says nothing.
macro_rules! over {
    ($type:ident, $top:expr, $base:expr, $($field:ident)*) => {
        $type { $($field: $top.$field.clone().or_else(|| $base.$field.clone()),)* ..$top.clone() }
    };
}

/// For each field: nothing where `now` and `style` say the same, and `$default` where only the style says something.
macro_rules! against {
    ($out:ident, $now:expr, $style:expr, $($field:ident: $default:expr,)*) => {
        $($out.$field = match (&$now.$field, &$style.$field) {
            (a, b) if a == b => None,
            (Some(a), _) => Some(a.clone()),
            (None, _) => $default,
        };)*
    };
}

const NO_SHADE: Shade = Shade { pattern: "clear", color: Ink::Auto, fill: Ink::Auto };

pub fn chars_over(top: &Chars, base: &Chars) -> Chars {
    over!(Chars, top, base, font font_asian font_complex bold bold_complex italic italic_complex caps small_caps strike double_strike
        outline shadow emboss imprint no_proof hidden color spacing scale kern position size size_complex highlight underline border shade
        vertical rtl complex emphasis lang lang_asian lang_complex)
}

/// What `now` has to say on its own over a style that comes to `style`.
pub fn chars_against(now: &Chars, style: &Chars) -> Chars {
    let mut out = now.clone();
    against!(out, now, style,
        font: None, font_asian: None, font_complex: None,
        bold: Some(false), bold_complex: Some(false), italic: Some(false), italic_complex: Some(false),
        caps: Some(false), small_caps: Some(false), strike: Some(false), double_strike: Some(false),
        outline: Some(false), shadow: Some(false), emboss: Some(false), imprint: Some(false),
        no_proof: None, hidden: Some(false), color: Some(Ink::Auto), spacing: Some(0), scale: Some(100), kern: Some(0),
        position: Some(0), size: None, size_complex: None, highlight: Some("none"),
        underline: Some(Underline { style: "none", color: None }), border: Some(Border::NONE), shade: Some(NO_SHADE),
        vertical: Some("baseline"), rtl: Some(false), complex: Some(false), emphasis: Some("none"),
        lang: None, lang_asian: None, lang_complex: None,
    );
    out
}

pub fn para_over(top: &Para, base: &Para) -> Para {
    let mut out = over!(Para, top, base, keep_next keep_lines page_break_before widow_control list no_line_numbers top left_border bottom
        right_border between bar shade no_hyphens rtl before after before_auto after_auto line left right first contextual align outline);
    let own = |t: &&Tab| !top.tabs.iter().any(|o| o.at == t.at);
    out.tabs.extend(base.tabs.iter().filter(own).copied());
    out.tabs.retain(|t| t.kind != "clear");
    out.tabs.sort_by_key(|t| t.at);
    out
}

/// What `now` has to say on its own over a style that comes to `style`.
pub fn para_against(now: &Para, style: &Para) -> Para {
    let mut out = now.clone();
    against!(out, now, style,
        keep_next: Some(false), keep_lines: Some(false), page_break_before: Some(false), widow_control: Some(false),
        list: Some((0, 0)), no_line_numbers: Some(false), top: Some(Border::NONE), left_border: Some(Border::NONE),
        bottom: Some(Border::NONE), right_border: Some(Border::NONE), between: Some(Border::NONE), bar: Some(Border::NONE),
        shade: Some(NO_SHADE), no_hyphens: Some(false), rtl: Some(false), before: Some(0), after: Some(0),
        before_auto: Some(false), after_auto: Some(false), line: Some(LineHeight::Lines(240)),
        left: Some(0), right: Some(0), first: Some(0), contextual: Some(false), align: Some("left"), outline: Some(9),
    );
    out.tabs.retain(|t| !style.tabs.contains(t));
    let gone = |t: &&Tab| !now.tabs.iter().any(|n| n.at == t.at);
    out.tabs.extend(style.tabs.iter().filter(gone).map(|t| Tab { kind: "clear", ..*t }));
    out.tabs.sort_by_key(|t| t.at);
    out
}
