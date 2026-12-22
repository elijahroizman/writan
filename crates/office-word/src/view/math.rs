//! Office Math (`m:oMath`) in Word text. Equations are laid out as built-up math by
//! `office_math` and drawn as the math font's outlines. Until the app has sent that font they
//! show as text: a linear form close to the one Word shows when an equation is switched to
//! linear, with accents as combining marks, scripts as Unicode superscripts and subscripts where
//! they exist, and fractions and roots written out.

use std::rc::Rc;

use office_core::drawing::{Rgb, Rgba};
use office_core::model::RunProps;
use office_core::xml::{ns, Element};
use office_engine::display::{self, Item};
use office_engine::para::Ctx;
use office_engine::style::TextStyle;
use office_math::{Layout, Prim};

/// Equations are laid out at this size and scaled: layout is linear in size, so one cached
/// layout serves every size an equation shows at.
const LAYOUT_PX: f64 = 100.0;

/// The equation in a raw inline: Office Math itself, or the math inside Writan's LaTeX content
/// control (`w:sdt`).
pub fn equation(el: &Element) -> Option<&Element> {
    if is_math(el) {
        return Some(el);
    }
    if el.is(ns::W, "sdt") {
        return el.child(ns::W, "sdtContent")?.elements().find(|c| is_math(c));
    }
    None
}

/// An equation laid out at `LAYOUT_PX`, from its LaTeX when Writan's tag still matches it (the
/// source the editor shows), else from its Office Math. `None` until the math font arrives.
pub fn layout(raw: &Element) -> Option<Rc<Layout>> {
    layout_keyed(raw).map(|(_, l)| l)
}

/// Like [`layout`], also returning its cache key for [`paint`].
pub fn layout_keyed(raw: &Element) -> Option<(u64, Rc<Layout>)> {
    let eq = equation(raw)?;
    let key = office_math::hash_element(raw, 0x6d61_7468);
    let l = office_math::cached(key, || {
        let math = super::resolve::resolved_latex_spec(raw)
            .and_then(|(latex, display, _)| office_math::tex::parse(&latex, display).ok())
            .or_else(|| office_math::omml::read(eq))?;
        office_math::layout(&math, LAYOUT_PX)
    })?;
    Some((key, l))
}

/// The colour an equation is drawn in: its LaTeX tag's, or its first run's, or black.
pub fn color(raw: &Element) -> String {
    if let Some((_, _, color)) = super::resolve::resolved_latex_spec(raw) {
        return color;
    }
    equation(raw)
        .and_then(|e| e.descendant(ns::W, "color"))
        .and_then(|c| c.attr_ns(ns::W, "val"))
        .filter(|v| v.len() == 6 && v.chars().all(|c| c.is_ascii_hexdigit()))
        .map(|v| format!("#{}", v.to_ascii_uppercase()))
        .unwrap_or_else(|| "#000000".into())
}

/// The width, ascent and descent of an equation drawn with an em of `px` pixels.
pub fn size(l: &Layout, px: f64) -> (f64, f64, f64) {
    let k = px / LAYOUT_PX;
    (l.width * k, l.ascent * k, l.descent * k)
}

/// Draws an equation into the box `(x, y, w, h)` it was given (its top left, width, and ascent
/// plus descent), as a group of paths `id` names for selecting.
pub fn paint(ctx: &mut Ctx, key: u64, l: &Layout, color: &str, (x, y, w, h): display::Rect, id: Option<String>) -> Item {
    let total = l.ascent + l.descent;
    let k = if total > 0.0 {
        h / total
    } else if l.width > 0.0 {
        w / l.width
    } else {
        1.0
    };
    let mut items: Vec<Item> = office_math::cached_paths(key, k, l)
        .iter()
        .map(|(c, d)| Item::Path {
            x: 0.0,
            y: display::r(l.ascent * k),
            d: d.clone(),
            fill: Some(c.map(|c| format!("#{c:06X}")).unwrap_or_else(|| color.to_string())),
            stroke: None,
            sw: 0.0,
            dash: "",
            ink: true,
        })
        .collect();
    // What the math font lacks, in Word's own font for equations or whichever the system has.
    for p in &l.prims {
        let Prim::Text { x, y, w, ch, size, color: own } = *p else { continue };
        let rgb = own.map(|c| Rgb((c >> 16) as u8, (c >> 8) as u8, c as u8)).or_else(|| Rgb::parse(color.trim_start_matches('#')));
        let props = RunProps { font: Some("Cambria Math".into()), ..Default::default() };
        let mut style = TextStyle::from_props(&props, size * k, &|_| Rgba { rgb: Rgb::BLACK, alpha: 1.0 });
        style.color.rgb = rgb.unwrap_or(Rgb::BLACK);
        items.push(Item::Text {
            x: display::r(x * k),
            y: display::r((l.ascent + y) * k),
            w: display::r(w * k),
            s: ctx.styles.add(ctx.measure, style).0,
            text: ch.to_string(),
            ws: 0.0,
            link: None,
            rtl: false,
        });
    }
    Item::Group { x, y, w: display::r(w), h: display::r(h), rot: 0.0, fh: false, fv: false, clip: false, id, items }
}

/// Whether `el` is an equation, inline (`m:oMath`) or a display block (`m:oMathPara`).
pub fn is_math(el: &Element) -> bool {
    el.is(ns::M, "oMath") || el.is(ns::M, "oMathPara")
}

/// The text an equation shows.
pub fn linear(el: &Element) -> String {
    let mut out = String::new();
    if el.is(ns::M, "oMathPara") {
        let parts: Vec<String> = el.children_named(ns::M, "oMath").map(linear).filter(|s| !s.is_empty()).collect();
        return parts.join("    ");
    }
    push_children(el, &mut out);
    out
}

fn push_children(el: &Element, out: &mut String) {
    for c in el.elements() {
        push(c, out);
    }
}

fn arg(el: &Element, name: &str) -> String {
    let mut s = String::new();
    if let Some(c) = el.child(ns::M, name) {
        push_children(c, &mut s);
    }
    s
}

/// A property's `m:val`: `None` when the property is absent.
fn prop<'a>(el: &'a Element, pr: &str, name: &str) -> Option<&'a str> {
    el.path(ns::M, &[pr, name]).map(|p| p.attr_ns(ns::M, "val").unwrap_or(""))
}

fn on(el: &Element, pr: &str, name: &str) -> bool {
    prop(el, pr, name).is_some_and(|v| !matches!(v, "0" | "false" | "off"))
}

fn push(el: &Element, out: &mut String) {
    if el.in_ns(ns::W) {
        match el.local.as_str() {
            "t" => out.push_str(&el.text()),
            "tab" => out.push(' '),
            "del" | "delText" | "rPr" | "instrText" => {}
            _ => push_children(el, out),
        }
        return;
    }
    if !el.in_ns(ns::M) {
        push_children(el, out);
        return;
    }
    match el.local.as_str() {
        "t" => out.push_str(&el.text()),
        "r" => {
            if hidden(el) {
                return;
            }
            for c in el.elements() {
                if c.is(ns::M, "t") || c.in_ns(ns::W) {
                    push(c, out);
                }
            }
        }
        "acc" => {
            let base = arg(el, "e");
            let chr = prop(el, "accPr", "chr").and_then(|v| v.chars().next()).unwrap_or('\u{0302}');
            // A mark on its own would sit on the last character only, so a longer base is bracketed.
            if base.chars().filter(|c| !is_mark(*c)).count() > 1 {
                out.push_str(&format!("({base})"));
            } else {
                out.push_str(&base);
            }
            out.push(combining(chr));
        }
        "bar" => {
            let mark = if prop(el, "barPr", "pos") == Some("top") { '\u{0305}' } else { '\u{0332}' };
            for c in arg(el, "e").chars() {
                out.push(c);
                if !c.is_whitespace() {
                    out.push(mark);
                }
            }
        }
        "f" => {
            let (num, den) = (arg(el, "num"), arg(el, "den"));
            if prop(el, "fPr", "type") == Some("noBar") {
                out.push_str(&format!("({num} ¦ {den})"));
            } else {
                out.push_str(&format!("{}/{}", group(&num), group(&den)));
            }
        }
        "sSup" => {
            out.push_str(&arg(el, "e"));
            out.push_str(&script(&arg(el, "sup"), true));
        }
        "sSub" => {
            out.push_str(&arg(el, "e"));
            out.push_str(&script(&arg(el, "sub"), false));
        }
        "sSubSup" => {
            out.push_str(&arg(el, "e"));
            out.push_str(&script(&arg(el, "sub"), false));
            out.push_str(&script(&arg(el, "sup"), true));
        }
        "sPre" => {
            out.push_str(&script(&arg(el, "sub"), false));
            out.push_str(&script(&arg(el, "sup"), true));
            out.push_str(&arg(el, "e"));
        }
        "rad" => {
            let deg = if on(el, "radPr", "degHide") { String::new() } else { arg(el, "deg") };
            match deg.trim() {
                "" | "2" => out.push('√'),
                "3" => out.push('∛'),
                "4" => out.push('∜'),
                d => {
                    out.push_str(&script(d, true));
                    out.push('√');
                }
            }
            out.push_str(&group(&arg(el, "e")));
        }
        "d" => {
            let beg = prop(el, "dPr", "begChr").unwrap_or("(");
            let end = prop(el, "dPr", "endChr").unwrap_or(")");
            let sep = prop(el, "dPr", "sepChr").unwrap_or("|");
            out.push_str(beg);
            let parts: Vec<String> = el
                .children_named(ns::M, "e")
                .map(|e| {
                    let mut s = String::new();
                    push_children(e, &mut s);
                    s
                })
                .collect();
            out.push_str(&parts.join(sep));
            out.push_str(end);
        }
        "nary" => {
            out.push_str(prop(el, "naryPr", "chr").filter(|c| !c.is_empty()).unwrap_or("∫"));
            if !on(el, "naryPr", "subHide") {
                out.push_str(&script(&arg(el, "sub"), false));
            }
            if !on(el, "naryPr", "supHide") {
                out.push_str(&script(&arg(el, "sup"), true));
            }
            let e = arg(el, "e");
            if !e.is_empty() {
                out.push('\u{2009}');
                out.push_str(&e);
            }
        }
        "func" => {
            out.push_str(&arg(el, "fName"));
            out.push('\u{2009}');
            out.push_str(&arg(el, "e"));
        }
        "limLow" => {
            out.push_str(&arg(el, "e"));
            out.push_str(&script(&arg(el, "lim"), false));
        }
        "limUpp" => {
            out.push_str(&arg(el, "e"));
            out.push_str(&script(&arg(el, "lim"), true));
        }
        "phant" => {
            if !prop(el, "phantPr", "show").is_some_and(|v| matches!(v, "0" | "false" | "off")) {
                out.push_str(&arg(el, "e"));
            }
        }
        "eqArr" => {
            let rows: Vec<String> = el
                .children_named(ns::M, "e")
                .map(|e| {
                    let mut s = String::new();
                    push_children(e, &mut s);
                    s
                })
                .collect();
            out.push_str(&rows.join("    "));
        }
        "m" => {
            let rows: Vec<String> = el
                .children_named(ns::M, "mr")
                .map(|r| {
                    r.children_named(ns::M, "e")
                        .map(|e| {
                            let mut s = String::new();
                            push_children(e, &mut s);
                            s
                        })
                        .collect::<Vec<_>>()
                        .join("  ")
                })
                .collect();
            out.push_str(&rows.join("; "));
        }
        "oMath" => push_children(el, out),
        // Properties: how a part looks, not what it shows.
        local if local.ends_with("Pr") => {}
        // Groups, boxes and the arguments of everything else show their content.
        _ => push_children(el, out),
    }
}

/// A run whose Word properties hide it (`w:vanish`).
fn hidden(run: &Element) -> bool {
    run.elements()
        .filter(|c| c.is(ns::W, "rPr"))
        .flat_map(|p| p.elements())
        .any(|v| v.is(ns::W, "vanish") && !matches!(v.attr_ns(ns::W, "val"), Some("0" | "false" | "off")))
}

fn is_mark(c: char) -> bool {
    matches!(c, '\u{0300}'..='\u{036F}' | '\u{20D0}'..='\u{20FF}')
}

/// An operand, in parentheses unless it is a single number or name.
fn group(s: &str) -> String {
    if s.chars().count() <= 1 || s.chars().all(|c| c.is_alphanumeric() || c == '.') {
        s.to_string()
    } else {
        format!("({s})")
    }
}

/// A superscript or subscript: Unicode script characters when each one has one, else `^`/`_`.
fn script(s: &str, sup: bool) -> String {
    if s.is_empty() {
        return String::new();
    }
    let mapped: Option<String> = s.chars().map(|c| if sup { superscript(c) } else { subscript(c) }).collect();
    match mapped {
        Some(m) => m,
        None if s.chars().count() == 1 => format!("{}{s}", if sup { '^' } else { '_' }),
        None => format!("{}({s})", if sup { '^' } else { '_' }),
    }
}

fn superscript(c: char) -> Option<char> {
    Some(match c {
        '0' => '⁰',
        '1' => '¹',
        '2' => '²',
        '3' => '³',
        '4'..='9' => char::from_u32(0x2074 + (c as u32 - '4' as u32))?,
        '+' => '⁺',
        '-' | '−' => '⁻',
        '=' => '⁼',
        '(' => '⁽',
        ')' => '⁾',
        'n' => 'ⁿ',
        'i' => 'ⁱ',
        '′' | '″' | '‴' | '*' | '∗' | '∘' | '°' => c,
        _ => return None,
    })
}

fn subscript(c: char) -> Option<char> {
    Some(match c {
        '0'..='9' => char::from_u32(0x2080 + (c as u32 - '0' as u32))?,
        '+' => '₊',
        '-' | '−' => '₋',
        '=' => '₌',
        '(' => '₍',
        ')' => '₎',
        'a' => 'ₐ',
        'e' => 'ₑ',
        'o' => 'ₒ',
        'x' => 'ₓ',
        'h' => 'ₕ',
        'k' => 'ₖ',
        'l' => 'ₗ',
        'm' => 'ₘ',
        'n' => 'ₙ',
        'p' => 'ₚ',
        's' => 'ₛ',
        't' => 'ₜ',
        'i' => 'ᵢ',
        'j' => 'ⱼ',
        'r' => 'ᵣ',
        'u' => 'ᵤ',
        'v' => 'ᵥ',
        _ => return None,
    })
}

/// The combining mark for an accent character: Word files name accents either way.
fn combining(c: char) -> char {
    match c {
        '`' => '\u{0300}',
        '´' => '\u{0301}',
        '^' | 'ˆ' => '\u{0302}',
        '~' | '˜' => '\u{0303}',
        '¯' | 'ˉ' => '\u{0304}',
        '‾' => '\u{0305}',
        '˘' => '\u{0306}',
        '˙' => '\u{0307}',
        '¨' => '\u{0308}',
        '˚' => '\u{030A}',
        'ˇ' => '\u{030C}',
        '→' => '\u{20D7}',
        '←' => '\u{20D6}',
        '↔' => '\u{20E1}',
        c => c,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn math(body: &str) -> String {
        let xml = format!(r#"<m:oMath xmlns:m="{}" xmlns:w="{}">{body}</m:oMath>"#, ns::M, ns::W);
        linear(&office_core::xml::parse_element(&xml).unwrap())
    }

    fn r(t: &str) -> String {
        format!("<m:r><m:t>{t}</m:t></m:r>")
    }

    #[test]
    fn accents_and_bars_become_combining_marks() {
        let acc = |chr: &str| format!(r#"<m:acc><m:accPr><m:chr m:val="{chr}"/></m:accPr><m:e>{}</m:e></m:acc>"#, r("a"));
        assert_eq!(math(&acc("\u{0301}")), "a\u{0301}");
        assert_eq!(math(&acc("˙")), "a\u{0307}");
        assert_eq!(math(&format!("<m:acc><m:e>{}</m:e></m:acc>", r("x"))), "x\u{0302}");
        assert_eq!(math(&format!("<m:acc><m:e>{}</m:e></m:acc>", r("x+y"))), "(x+y)\u{0302}");
        assert_eq!(math(&format!("<m:acc><m:e>{}</m:e></m:acc>", r("a\u{0301}"))), "a\u{0301}\u{0302}");
        assert_eq!(math(&format!("<m:bar><m:e>{}</m:e></m:bar>", r("ab"))), "a\u{0332}b\u{0332}");
        assert_eq!(math(&format!(r#"<m:bar><m:barPr><m:pos m:val="top"/></m:barPr><m:e>{}</m:e></m:bar>"#, r("a"))), "a\u{0305}");
    }

    #[test]
    fn fractions_scripts_roots_and_delimiters() {
        let frac = format!("<m:f><m:num>{}</m:num><m:den>{}</m:den></m:f>", r("a+b"), r("2"));
        assert_eq!(math(&frac), "(a+b)/2");
        let sup = format!("<m:sSup><m:e>{}</m:e><m:sup>{}</m:sup></m:sSup>", r("x"), r("2"));
        assert_eq!(math(&sup), "x²");
        let sub = format!("<m:sSub><m:e>{}</m:e><m:sub>{}</m:sub></m:sSub>", r("x"), r("i+1"));
        assert_eq!(math(&sub), "xᵢ₊₁");
        let odd = format!("<m:sSup><m:e>{}</m:e><m:sup>{}</m:sup></m:sSup>", r("e"), r("πx"));
        assert_eq!(math(&odd), "e^(πx)");
        let rad = format!(r#"<m:rad><m:radPr><m:degHide m:val="1"/></m:radPr><m:deg/><m:e>{}</m:e></m:rad>"#, r("b²-4ac"));
        assert_eq!(math(&rad), "√(b²-4ac)");
        let cube = format!("<m:rad><m:deg>{}</m:deg><m:e>{}</m:e></m:rad>", r("3"), r("x"));
        assert_eq!(math(&cube), "∛x");
        let d =
            format!(r#"<m:d><m:dPr><m:begChr m:val="["/><m:endChr m:val="]"/></m:dPr><m:e>{}</m:e><m:e>{}</m:e></m:d>"#, r("a"), r("b"));
        assert_eq!(math(&d), "[a|b]");
        let sum = format!(
            r#"<m:nary><m:naryPr><m:chr m:val="∑"/></m:naryPr><m:sub>{}</m:sub><m:sup>{}</m:sup><m:e>{}</m:e></m:nary>"#,
            r("i=1"),
            r("n"),
            r("i")
        );
        assert_eq!(math(&sum), "∑ᵢ₌₁ⁿ\u{2009}i");
        let func = format!("<m:func><m:fName>{}</m:fName><m:e>{}</m:e></m:func>", r("sin"), r("x"));
        assert_eq!(math(&func), "sin\u{2009}x");
    }

    #[test]
    fn properties_and_deleted_text_show_nothing() {
        let body = r#"<m:r><w:rPr><w:rFonts w:ascii="Cambria Math"/></w:rPr><m:t>x</m:t></m:r><w:del><m:r><m:t>y</m:t></m:r></w:del><m:ctrlPr><w:rPr/></m:ctrlPr>"#;
        assert_eq!(math(body), "x");
        let hidden = format!(
            r#"{}<m:r><w:rPr><w:vanish/></w:rPr><m:t>y</m:t></m:r><m:r><w:rPr><w:vanish w:val="0"/></w:rPr><m:t>z</m:t></m:r>"#,
            r("x")
        );
        assert_eq!(math(&hidden), "xz");
    }
}
