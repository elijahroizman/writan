//! Office Math Markup (OMML), how Word and PowerPoint store equations, read into the math tree
//! and written from it. The tree also writes out as LaTeX, so Writan's LaTeX equation editor can
//! edit an equation that came from Word.

use std::fmt::Write as _;

use crate::node::*;
#[cfg(feature = "omml-read")]
use office_core::xml::{ns, Element};

const NS_M: &str = "http://schemas.openxmlformats.org/officeDocument/2006/math";
const NS_W: &str = "http://schemas.openxmlformats.org/wordprocessingml/2006/main";
const NS_A: &str = "http://schemas.openxmlformats.org/drawingml/2006/main";

// ---- characters ----

/// Large operators: Word writes them as `m:nary`.
pub(crate) fn is_large_op(c: char) -> bool {
    matches!(
        c,
        '∑' | '∏'
            | '∐'
            | '∫'
            | '∬'
            | '∭'
            | '∮'
            | '∯'
            | '∰'
            | '⋀'
            | '⋁'
            | '⋂'
            | '⋃'
            | '⨀'
            | '⨁'
            | '⨂'
            | '⨄'
            | '⨆'
            | '⨌'
    )
}

/// Integrals keep their limits beside them unless told otherwise.
pub(crate) fn is_integral(c: char) -> bool {
    matches!(c, '\u{222B}'..='\u{2233}' | '\u{2A0B}'..='\u{2A1C}')
}

/// The TeX class an operator character takes.
pub(crate) fn operator_class(c: char) -> Class {
    match c {
        '='
        | '<'
        | '>'
        | ':'
        | '≤'
        | '≥'
        | '≠'
        | '≈'
        | '≡'
        | '∼'
        | '≃'
        | '≅'
        | '∝'
        | '∈'
        | '∉'
        | '∋'
        | '∌'
        | '⊂'
        | '⊃'
        | '⊆'
        | '⊇'
        | '⊊'
        | '⊋'
        | '⊄'
        | '⊅'
        | '⊈'
        | '⊉'
        | '⊏'
        | '⊐'
        | '⊑'
        | '⊒'
        | '∣'
        | '∤'
        | '∥'
        | '∦'
        | '⊥'
        | '≪'
        | '≫'
        | '≺'
        | '≻'
        | '⪯'
        | '⪰'
        | '≮'
        | '≯'
        | '≰'
        | '≱'
        | '≁'
        | '≇'
        | '≉'
        | '≢'
        | '≍'
        | '≐'
        | '≔'
        | '≜'
        | '≲'
        | '≳'
        | '≦'
        | '≧'
        | '⩽'
        | '⩾'
        | '⊢'
        | '⊣'
        | '⊨'
        | '⋈'
        | '⌣'
        | '⌢'
        | '\u{2190}'..='\u{21FF}'
        | '\u{27F0}'..='\u{27FF}'
        | '\u{2900}'..='\u{297F}' => Class::Rel,
        '+' | '-' | '−' | '±' | '∓' | '×' | '÷' | '·' | '∘' | '∗' | '∩' | '∪' | '∧' | '∨' | '⊕' | '⊖' | '⊗' | '⊘' | '⊙' | '∖' | '⋅'
        | '⊎' | '⊓' | '⊔' | '⋆' | '⋄' | '†' | '‡' | '≀' | '⨿' | '•' => Class::Bin,
        ',' | ';' => Class::Punct,
        '(' | '[' | '{' | '⟨' | '⌈' | '⌊' | '⟦' => Class::Open,
        ')' | ']' | '}' | '⟩' | '⌉' | '⌋' | '⟧' => Class::Close,
        c if is_large_op(c) => Class::Op,
        _ => Class::Ord,
    }
}

/// The Latin alphabets of the Mathematical Alphanumeric Symbols block, in block order from
/// U+1D400: 52 code points each, capitals then small letters.
#[cfg(feature = "omml-read")]
const LATIN: [Variant; 13] = [
    Variant::Bold,
    Variant::Italic,
    Variant::BoldItalic,
    Variant::Script,
    Variant::BoldScript,
    Variant::Fraktur,
    Variant::DoubleStruck,
    Variant::BoldFraktur,
    Variant::SansSerif,
    Variant::SansBold,
    Variant::SansItalic,
    Variant::SansBoldItalic,
    Variant::Monospace,
];
#[cfg(feature = "omml-read")]
/// The Greek alphabets, from U+1D6A8, 58 code points each in the order of [`GREEK_ORDER`].
const GREEK: [Variant; 5] = [Variant::Bold, Variant::Italic, Variant::BoldItalic, Variant::SansBold, Variant::SansBoldItalic];
/// Capitals (ϴ in the place of the unused U+03A2), ∇, small letters, ∂, then the variant forms.
const GREEK_ORDER: &str = "ΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡϴΣΤΥΦΧΨΩ∇αβγδεζηθικλμνξοπρςστυφχψω∂ϵϑϰϕϱϖ";
#[cfg(feature = "omml-read")]
/// The digit alphabets, from U+1D7CE, 10 code points each.
const DIGITS: [Variant; 5] = [Variant::Bold, Variant::DoubleStruck, Variant::SansSerif, Variant::SansBold, Variant::Monospace];
#[cfg(feature = "omml-read")]
/// Letters whose place in the block is empty because Unicode already had them as letterlike
/// symbols.
const HOLES: [(char, Variant, char); 24] = [
    ('h', Variant::Italic, 'ℎ'),
    ('B', Variant::Script, 'ℬ'),
    ('E', Variant::Script, 'ℰ'),
    ('F', Variant::Script, 'ℱ'),
    ('H', Variant::Script, 'ℋ'),
    ('I', Variant::Script, 'ℐ'),
    ('L', Variant::Script, 'ℒ'),
    ('M', Variant::Script, 'ℳ'),
    ('R', Variant::Script, 'ℛ'),
    ('e', Variant::Script, 'ℯ'),
    ('g', Variant::Script, 'ℊ'),
    ('o', Variant::Script, 'ℴ'),
    ('C', Variant::Fraktur, 'ℭ'),
    ('H', Variant::Fraktur, 'ℌ'),
    ('I', Variant::Fraktur, 'ℑ'),
    ('R', Variant::Fraktur, 'ℜ'),
    ('Z', Variant::Fraktur, 'ℨ'),
    ('C', Variant::DoubleStruck, 'ℂ'),
    ('H', Variant::DoubleStruck, 'ℍ'),
    ('N', Variant::DoubleStruck, 'ℕ'),
    ('P', Variant::DoubleStruck, 'ℙ'),
    ('Q', Variant::DoubleStruck, 'ℚ'),
    ('R', Variant::DoubleStruck, 'ℝ'),
    ('Z', Variant::DoubleStruck, 'ℤ'),
];

/// `c` in the alphabet `v`: a Mathematical Alphanumeric Symbol, or `c` itself when the alphabet
/// has no such letter.
pub(crate) fn to_alphanumeric(c: char, v: Variant) -> char {
    if v == Variant::Normal {
        return c;
    }
    let hole = match (c, v) {
        ('h', Variant::Italic) => Some('ℎ'),
        ('B', Variant::Script) => Some('ℬ'),
        ('E', Variant::Script) => Some('ℰ'),
        ('F', Variant::Script) => Some('ℱ'),
        ('H', Variant::Script) => Some('ℋ'),
        ('I', Variant::Script) => Some('ℐ'),
        ('L', Variant::Script) => Some('ℒ'),
        ('M', Variant::Script) => Some('ℳ'),
        ('R', Variant::Script) => Some('ℛ'),
        ('e', Variant::Script) => Some('ℯ'),
        ('g', Variant::Script) => Some('ℊ'),
        ('o', Variant::Script) => Some('ℴ'),
        ('C', Variant::Fraktur) => Some('ℭ'),
        ('H', Variant::Fraktur) => Some('ℌ'),
        ('I', Variant::Fraktur) => Some('ℑ'),
        ('R', Variant::Fraktur) => Some('ℜ'),
        ('Z', Variant::Fraktur) => Some('ℨ'),
        ('C', Variant::DoubleStruck) => Some('ℂ'),
        ('H', Variant::DoubleStruck) => Some('ℍ'),
        ('N', Variant::DoubleStruck) => Some('ℕ'),
        ('P', Variant::DoubleStruck) => Some('ℙ'),
        ('Q', Variant::DoubleStruck) => Some('ℚ'),
        ('R', Variant::DoubleStruck) => Some('ℝ'),
        ('Z', Variant::DoubleStruck) => Some('ℤ'),
        _ => None,
    };
    if let Some(u) = hole {
        return u;
    }
    let mapped = match c {
        'A'..='Z' | 'a'..='z' => {
            let k = match v {
                Variant::Bold => 0,
                Variant::Italic => 1,
                Variant::BoldItalic => 2,
                Variant::Script => 3,
                Variant::BoldScript => 4,
                Variant::Fraktur => 5,
                Variant::DoubleStruck => 6,
                Variant::BoldFraktur => 7,
                Variant::SansSerif => 8,
                Variant::SansBold => 9,
                Variant::SansItalic => 10,
                Variant::SansBoldItalic => 11,
                Variant::Monospace => 12,
                Variant::Normal => return c,
            };
            let i = if c.is_ascii_uppercase() { c as u32 - 'A' as u32 } else { 26 + c as u32 - 'a' as u32 };
            char::from_u32(0x1D400 + k * 52 + i)
        }
        '0'..='9' => {
            let k = match v {
                Variant::Bold => 0,
                Variant::DoubleStruck => 1,
                Variant::SansSerif => 2,
                Variant::SansBold => 3,
                Variant::Monospace => 4,
                _ => return c,
            };
            char::from_u32(0x1D7CE + k * 10 + (c as u32 - '0' as u32))
        }
        'ı' => (v == Variant::Italic).then_some('𝚤'),
        'ȷ' => (v == Variant::Italic).then_some('𝚥'),
        _ => {
            let k = match v {
                Variant::Bold => 0,
                Variant::Italic => 1,
                Variant::BoldItalic => 2,
                Variant::SansBold => 3,
                Variant::SansBoldItalic => 4,
                _ => return c,
            };
            GREEK_ORDER.chars().position(|g| g == c).and_then(|i| char::from_u32(0x1D6A8 + k * 58 + i as u32))
        }
    };
    mapped.unwrap_or(c)
}

#[cfg(feature = "omml-read")]
/// The plain letter and alphabet of a Mathematical Alphanumeric Symbol; anything else comes back
/// as itself, `Normal`.
pub(crate) fn from_alphanumeric(c: char) -> (char, Variant) {
    if let Some(&(plain, v, _)) = HOLES.iter().find(|h| h.2 == c) {
        return (plain, v);
    }
    let u = c as u32;
    match u {
        0x1D400..=0x1D6A3 => {
            let (k, i) = ((u - 0x1D400) / 52, ((u - 0x1D400) % 52) as u8);
            let plain = if i < 26 { b'A' + i } else { b'a' + i - 26 };
            (plain as char, LATIN[k as usize])
        }
        0x1D6A4 => ('ı', Variant::Italic),
        0x1D6A5 => ('ȷ', Variant::Italic),
        0x1D6A8..=0x1D7C9 => {
            let (k, i) = ((u - 0x1D6A8) / 58, (u - 0x1D6A8) % 58);
            (GREEK_ORDER.chars().nth(i as usize).unwrap_or(c), GREEK[k as usize])
        }
        0x1D7CE..=0x1D7FF => {
            let (k, i) = ((u - 0x1D7CE) / 10, (u - 0x1D7CE) % 10);
            ((b'0' + i as u8) as char, DIGITS[k as usize])
        }
        _ => (c, Variant::Normal),
    }
}

/// Letters Word and TeX set in italic unless told otherwise: Latin letters and small Greek ones.
fn default_italic(c: char) -> bool {
    c.is_ascii_alphabetic() || ('α'..='ω').contains(&c) || "ϵϑϰϕϱϖıȷ".contains(c)
}

#[cfg(feature = "omml-read")]
fn off(v: &str) -> bool {
    matches!(v, "0" | "false" | "off")
}

// ---- reading ----

#[cfg(feature = "omml-read")]
mod reader {
    use super::*;

    /// Reads an equation: an `m:oMath`, an `m:oMathPara`, or the first of either inside `el` (a
    /// `w:sdt`, a paragraph, a slide shape). A display block holding several equations becomes a
    /// gathered table, one row each, lined up as the block says.
    pub fn read(el: &Element) -> Option<Math> {
        let el = find_math(el)?;
        if el.is(ns::M, "oMath") {
            return Some(Math { root: Node::row(read_nodes(el)), display: false, tag: None });
        }
        let mut rows: Vec<Node> = el.children_named(ns::M, "oMath").map(|m| Node::row(read_nodes(m))).collect();
        let root = match rows.len() {
            0 => Node::empty(),
            1 => rows.remove(0),
            _ => {
                // Lines are centered as a group unless it says otherwise: each starts where the others do.
                let align = match prop(el, "oMathParaPr", "jc") {
                    Some("center") => ColAlign::Center,
                    Some("right") => ColAlign::Right,
                    _ => ColAlign::Left,
                };
                table(rows.into_iter().map(|r| vec![r]).collect(), TableKind::Gather, vec![align])
            }
        };
        Some(Math { root, display: true, tag: None })
    }

    fn find_math(el: &Element) -> Option<&Element> {
        if el.is(ns::M, "oMathPara") || el.is(ns::M, "oMath") {
            return Some(el);
        }
        el.elements().find_map(find_math)
    }

    fn table(rows: Vec<Vec<Node>>, kind: TableKind, align: Vec<ColAlign>) -> Node {
        Node::Table {
            rows,
            kind,
            align,
            col_lines: Vec::new(),
            row_lines: Vec::new(),
            tags: Vec::new(),
            open: None,
            close: None,
            row_gap: 0.0,
        }
    }

    /// A property's `m:val`: `None` when the property is absent, "" when it has no value.
    pub(super) fn prop<'a>(el: &'a Element, pr: &str, name: &str) -> Option<&'a str> {
        el.path(ns::M, &[pr, name]).map(|p| p.attr_ns(ns::M, "val").unwrap_or(""))
    }

    fn on(el: &Element, pr: &str, name: &str) -> bool {
        prop(el, pr, name).is_some_and(|v| !off(v))
    }

    /// A one-character property; `default` when absent, `None` when set to "".
    fn prop_char(el: &Element, pr: &str, name: &str, default: char) -> Option<char> {
        match prop(el, pr, name) {
            None => Some(default),
            Some(v) => v.chars().next(),
        }
    }

    /// The children of `el`, read in order, with neighbouring runs of one color under one style.
    fn read_nodes(el: &Element) -> Vec<Node> {
        let mut out = Vec::new();
        for c in el.elements() {
            read_into(c, &mut out);
        }
        merge_styles(out)
    }

    /// The argument `name` (`m:e`, `m:num`, ...): empty when absent.
    fn arg(el: &Element, name: &str) -> Box<Node> {
        Box::new(el.child(ns::M, name).map(|c| Node::row(read_nodes(c))).unwrap_or_else(Node::empty))
    }

    /// A script or limit: `None` when absent or empty.
    fn opt_arg(el: &Element, name: &str) -> Option<Box<Node>> {
        Some(arg(el, name)).filter(|n| !n.is_empty())
    }

    fn read_into(el: &Element, out: &mut Vec<Node>) {
        let local = el.local.as_str();
        // Properties say how a part looks, not what it shows.
        if local.ends_with("Pr") {
            return;
        }
        if el.is(ns::MC, "AlternateContent") {
            if let Some(choice) = el.elements().next() {
                out.extend(read_nodes(choice));
            }
            return;
        }
        if el.in_ns(ns::W) {
            match local {
                "r" => read_text_run(el, out),
                "del" | "moveFrom" | "delText" | "instrText" => {}
                _ => out.extend(read_nodes(el)),
            }
            return;
        }
        if !el.in_ns(ns::M) {
            out.extend(read_nodes(el));
            return;
        }
        let node = match local {
            "r" => return read_run(el, out),
            "f" => Node::Frac {
                num: arg(el, "num"),
                den: arg(el, "den"),
                rule: (prop(el, "fPr", "type") == Some("noBar")).then_some(0.0),
                style: None,
                open: None,
                close: None,
            },
            "sSup" | "sSub" | "sSubSup" => {
                Node::Scripts { base: arg(el, "e"), sub: opt_arg(el, "sub"), sup: opt_arg(el, "sup"), limits: Limits::Auto }
            }
            "sPre" => Node::PreScripts { base: arg(el, "e"), sub: opt_arg(el, "sub"), sup: opt_arg(el, "sup") },
            "rad" => Node::Root { body: arg(el, "e"), index: if on(el, "radPr", "degHide") { None } else { opt_arg(el, "deg") } },
            "d" => read_delimiters(el),
            "nary" => read_nary(el),
            "func" => {
                let name = named(Node::row(el.child(ns::M, "fName").map(read_nodes).unwrap_or_default()), false);
                let e = arg(el, "e");
                if e.is_empty() {
                    name
                } else {
                    Node::Row(vec![name, *e])
                }
            }
            "limLow" | "limUpp" => {
                let lim = opt_arg(el, "lim");
                match (*arg(el, "e"), local == "limLow") {
                    // Word stacks a limit above one below by nesting `limUpp` around `limLow`.
                    (Node::UnderOver { base, under, over: None }, false) => Node::UnderOver { base, under, over: lim },
                    (base, true) => Node::UnderOver { base: Box::new(base), under: lim, over: None },
                    (base, false) => Node::UnderOver { base: Box::new(base), under: None, over: lim },
                }
            }
            "acc" => {
                let accent = prop_char(el, "accPr", "chr", '\u{0302}').unwrap_or('\u{0302}');
                let base = arg(el, "e");
                // Word widens a hat or tilde over more than one character.
                let stretchy = matches!(accent, '\u{0302}' | '\u{0303}') && base.text().chars().count() > 1;
                Node::Accent { base, accent, over: true, stretchy }
            }
            "bar" => Node::Bar { base: arg(el, "e"), over: prop(el, "barPr", "pos") == Some("top") },
            "groupChr" => Node::Accent {
                base: arg(el, "e"),
                accent: prop_char(el, "groupChrPr", "chr", '⏟').unwrap_or('⏟'),
                over: prop(el, "groupChrPr", "pos") == Some("top"),
                stretchy: true,
            },
            "borderBox" => read_border_box(el),
            "phant" => read_phantom(el),
            "eqArr" => read_equation_array(el),
            "m" => read_matrix(el),
            // Boxes, nested equations and anything unknown show their content.
            _ => {
                out.extend(read_nodes(el));
                return;
            }
        };
        out.push(node);
    }

    /// A run of math text, split into tokens the way Word reads it.
    fn read_run(r: &Element, out: &mut Vec<Node>) {
        if hidden(r) {
            return;
        }
        // A tracked insertion can be inside the run, round its text.
        fn texts(el: &Element, out: &mut String) {
            for c in el.elements() {
                if c.is(ns::M, "t") {
                    out.push_str(&c.text());
                } else if c.is(ns::W, "ins") || c.is(ns::W, "moveTo") {
                    texts(c, out);
                }
            }
        }
        let mut text = String::new();
        texts(r, &mut text);
        if text.is_empty() {
            return;
        }
        let mpr = |name: &str| r.path(ns::M, &["rPr", name]).map(|p| p.attr_ns(ns::M, "val").unwrap_or(""));
        let tokens = if mpr("nor").is_some_and(|v| !off(v)) {
            vec![Node::Tok(Token::text(text, text_variant(r, mpr("sty"))))]
        } else {
            tokenize(&text, mpr("sty"), mpr("scr"))
        };
        push_styled(tokens, run_color(r), out);
    }

    /// A Word run inside an equation: normal text.
    fn read_text_run(r: &Element, out: &mut Vec<Node>) {
        if hidden(r) {
            return;
        }
        let text: String = r
            .elements()
            .filter_map(|c| match c.local.as_str() {
                "t" if c.in_ns(ns::W) => Some(c.text()),
                "tab" if c.in_ns(ns::W) => Some(" ".into()),
                _ => None,
            })
            .collect();
        if !text.is_empty() {
            push_styled(vec![Node::Tok(Token::text(text, text_variant(r, None)))], run_color(r), out);
        }
    }

    /// A run whose Word properties hide it (`w:vanish`).
    fn hidden(run: &Element) -> bool {
        run.children_named(ns::W, "rPr")
            .flat_map(|p| p.elements())
            .any(|v| v.is(ns::W, "vanish") && !v.attr_ns(ns::W, "val").is_some_and(off))
    }

    /// The run's color: Word's `w:color` or PowerPoint's `a:solidFill`.
    fn run_color(r: &Element) -> Option<u32> {
        let hex = r
            .path(ns::W, &["rPr", "color"])
            .and_then(|c| c.attr_ns(ns::W, "val"))
            .or_else(|| r.path(ns::A, &["rPr", "solidFill", "srgbClr"]).and_then(|c| c.attr("val")))?;
        if hex.len() != 6 {
            return None;
        }
        u32::from_str_radix(hex, 16).ok()
    }

    /// Normal text's alphabet: bold and italic from the Word or DrawingML run properties, or from
    /// `m:sty`.
    fn text_variant(r: &Element, sty: Option<&str>) -> Variant {
        let word = |name: &str| r.path(ns::W, &["rPr", name]).is_some_and(|e| !e.attr_ns(ns::W, "val").is_some_and(off));
        let drawing = |name: &str| r.child(ns::A, "rPr").and_then(|p| p.attr(name)).is_some_and(|v| !off(v));
        let bold = word("b") || drawing("b") || matches!(sty, Some("b" | "bi"));
        let italic = word("i") || drawing("i") || matches!(sty, Some("i" | "bi"));
        match (bold, italic) {
            (true, true) => Variant::BoldItalic,
            (true, false) => Variant::Bold,
            (false, true) => Variant::Italic,
            (false, false) => Variant::Normal,
        }
    }

    /// The alphabet a plain character takes in a run with `m:sty` and `m:scr`.
    fn run_variant(c: char, sty: Option<&str>, scr: Option<&str>) -> Variant {
        use Variant::*;
        let bold = matches!(sty, Some("b" | "bi"));
        let italic = match sty {
            Some("i" | "bi") => true,
            Some(_) => false,
            None => default_italic(c),
        };
        let v = match (scr.unwrap_or("roman"), bold, italic) {
            ("double-struck", ..) => DoubleStruck,
            ("script", true, _) => BoldScript,
            ("script", false, _) => Script,
            ("fraktur", true, _) => BoldFraktur,
            ("fraktur", false, _) => Fraktur,
            ("sans-serif", true, true) => SansBoldItalic,
            ("sans-serif", true, false) => SansBold,
            ("sans-serif", false, true) => SansItalic,
            ("sans-serif", false, false) => SansSerif,
            ("monospace", ..) => Monospace,
            (_, true, true) => BoldItalic,
            (_, true, false) => Bold,
            (_, false, true) => Italic,
            (_, false, false) => Normal,
        };
        if !c.is_ascii_digit() {
            return v;
        }
        // Digits come only upright, in five alphabets.
        match v {
            Bold | BoldItalic | BoldScript | BoldFraktur => Bold,
            SansSerif | SansItalic => SansSerif,
            SansBold | SansBoldItalic => SansBold,
            DoubleStruck | Monospace => v,
            _ => Normal,
        }
    }

    /// The width in ems of a space character; 0 for spaces Word's math ignores.
    fn space_width(c: char) -> Option<f64> {
        Some(match c {
            ' ' | '\t' | '\u{200b}' | '\u{2061}'..='\u{2064}' => 0.0,
            '\u{2003}' => 1.0,
            '\u{2002}' | '\u{2007}' => 0.5,
            '\u{2004}' => 1.0 / 3.0,
            // What Office keeps of a space typed between words.
            '\u{a0}' => 5.0 / 18.0,
            '\u{2005}' => 0.25,
            '\u{2006}' | '\u{2009}' => 1.0 / 6.0,
            '\u{2008}' => 0.2,
            '\u{200a}' => 1.0 / 12.0,
            '\u{205f}' => 2.0 / 9.0,
            _ => return None,
        })
    }

    /// Splits run text into tokens: a number for each run of digits, an identifier for each letter
    /// (a whole upright word when the run is `m:sty p`, as Word writes function names), and an
    /// operator for anything else.
    fn tokenize(text: &str, sty: Option<&str>, scr: Option<&str>) -> Vec<Node> {
        let chars: Vec<(char, Variant)> = text
            .chars()
            .map(|c| match from_alphanumeric(c) {
                (plain, v) if plain != c => (plain, v),
                _ => (c, run_variant(c, sty, scr)),
            })
            .collect();
        let words = sty == Some("p");
        let mut out = Vec::new();
        let mut i = 0;
        while i < chars.len() {
            let (c, v) = chars[i];
            i += 1;
            if let Some(mut w) = space_width(c) {
                while let Some(x) = chars.get(i).and_then(|&(c, _)| space_width(c)) {
                    w += x;
                    i += 1;
                }
                if w > 0.0 {
                    out.push(Node::Space(w));
                }
            } else if c.is_ascii_digit() {
                let mut s = String::from(c);
                while let Some(&(d, dv)) = chars.get(i) {
                    let decimal = d == '.' && chars.get(i + 1).is_some_and(|&(n, nv)| n.is_ascii_digit() && nv == v);
                    if !(decimal || (d.is_ascii_digit() && dv == v)) {
                        break;
                    }
                    s.push(d);
                    i += 1;
                }
                out.push(Node::Tok(Token::new(s, TokKind::Number, v, Class::Ord)));
            } else if c.is_alphabetic() {
                let mut s = String::from(c);
                while let Some(&(n, nv)) = chars.get(i).filter(|_| words && v == Variant::Normal) {
                    if !n.is_alphabetic() || nv != v {
                        break;
                    }
                    s.push(n);
                    i += 1;
                }
                out.push(Node::Tok(Token::new(s, TokKind::Ident, v, Class::Ord)));
            } else {
                let c = match c {
                    '-' => '−',
                    '*' => '∗',
                    c => c,
                };
                let mut t = Token::new(c, TokKind::Operator, v, operator_class(c));
                t.large = is_large_op(c);
                out.push(Node::Tok(t));
            }
        }
        out
    }

    /// An `&` in an equation array's text: where its columns line up.
    fn is_amp(n: &Node) -> bool {
        matches!(n, Node::Tok(t) if t.kind == TokKind::Operator && t.text == "&")
    }

    /// Appends a run's tokens, under one style when the run has a color. Alignment marks stay
    /// outside it so an equation array can split its rows there.
    fn push_styled(tokens: Vec<Node>, color: Option<u32>, out: &mut Vec<Node>) {
        let Some(color) = color else {
            out.extend(tokens);
            return;
        };
        let mut group = Vec::new();
        let flush = |group: &mut Vec<Node>, out: &mut Vec<Node>| {
            if !group.is_empty() {
                let body = Box::new(Node::row(std::mem::take(group)));
                out.push(Node::Style { style: None, color: Some(color), scale: None, body });
            }
        };
        for t in tokens {
            if is_amp(&t) {
                flush(&mut group, out);
                out.push(t);
            } else {
                group.push(t);
            }
        }
        flush(&mut group, out);
    }

    /// The color of a style that sets only a color.
    fn color_only(n: &Node) -> Option<u32> {
        match n {
            Node::Style { style: None, scale: None, color, .. } => *color,
            _ => None,
        }
    }

    fn flatten(n: Node) -> Vec<Node> {
        match n {
            Node::Row(v) => v,
            n => vec![n],
        }
    }

    /// Joins neighbouring styles of one color, as one colored word split into runs.
    fn merge_styles(nodes: Vec<Node>) -> Vec<Node> {
        let mut out: Vec<Node> = Vec::with_capacity(nodes.len());
        for n in nodes {
            if color_only(&n).is_some() && color_only(&n) == out.last().and_then(color_only) {
                if let (Node::Style { body, .. }, Some(Node::Style { body: prev, .. })) = (n, out.last_mut()) {
                    let mut items = flatten(std::mem::replace(&mut **prev, Node::empty()));
                    items.extend(flatten(*body));
                    **prev = Node::Row(items);
                }
                continue;
            }
            out.push(n);
        }
        out
    }

    fn read_delimiters(el: &Element) -> Node {
        let open = prop_char(el, "dPr", "begChr", '(');
        let close = prop_char(el, "dPr", "endChr", ')');
        let mut parts: Vec<Node> = el.children_named(ns::M, "e").map(|e| Node::row(read_nodes(e))).collect();
        // Word fences a matrix or a case list with delimiters around it: the table takes them.
        if let [Node::Table { open: o @ None, close: c @ None, kind, align, .. }] = parts.as_mut_slice() {
            *o = open;
            *c = close;
            if matches!(kind, TableKind::Gather | TableKind::Align) && matches!((open, close), (Some('{'), None) | (None, Some('}'))) {
                *kind = TableKind::Cases;
                *align = vec![ColAlign::Left];
            }
            return parts.remove(0);
        }
        let seps = match prop_char(el, "dPr", "sepChr", '|') {
            Some(s) if parts.len() > 1 => vec![s],
            _ => Vec::new(),
        };
        Node::Fenced { open, close, parts, seps }
    }

    /// A large operator, then its body: `[scripts, body]`, so that writing it back gives the same
    /// `m:nary`.
    fn read_nary(el: &Element) -> Node {
        let chr = prop(el, "naryPr", "chr").and_then(|v| v.chars().next()).unwrap_or('∫');
        let integral = is_integral(chr);
        // `undOvr` is what TeX does in display style for sums, and inline Word moves them beside too.
        let limits = match prop(el, "naryPr", "limLoc") {
            Some("undOvr") if integral => Limits::Limits,
            Some("subSup") => Limits::NoLimits,
            None if integral => Limits::NoLimits,
            _ => Limits::Auto,
        };
        let sub = if on(el, "naryPr", "subHide") { None } else { opt_arg(el, "sub") };
        let sup = if on(el, "naryPr", "supHide") { None } else { opt_arg(el, "sup") };
        let mut op = Token::op(chr, Class::Op);
        op.large = true;
        let op = match (sub, sup) {
            (None, None) => Node::Tok(op),
            (sub, sup) => Node::Scripts { base: Box::new(Node::Tok(op)), sub, sup, limits },
        };
        let body = arg(el, "e");
        if body.is_empty() {
            op
        } else {
            Node::Row(vec![op, *body])
        }
    }

    /// A function name (`m:fName`): an upright operator. Under a limit (`lim`) it takes limits.
    fn named(n: Node, limits: bool) -> Node {
        match n {
            Node::UnderOver { base, under, over } => Node::UnderOver { base: Box::new(named(*base, true)), under, over },
            Node::Scripts { base, sub, sup, limits: l } => Node::Scripts { base: Box::new(named(*base, limits)), sub, sup, limits: l },
            n @ Node::Class { .. } => n,
            n => Node::Class { class: Class::Op, body: Box::new(upright(n)), limits },
        }
    }

    /// Sets italic identifiers upright and joins neighbouring ones into one name.
    fn upright(n: Node) -> Node {
        let is_name = |t: &Token| t.kind == TokKind::Ident && t.variant == Variant::Normal;
        match n {
            Node::Tok(mut t) if t.kind == TokKind::Ident && t.variant == Variant::Italic => {
                t.variant = Variant::Normal;
                Node::Tok(t)
            }
            Node::Row(v) => {
                let mut out: Vec<Node> = Vec::new();
                for n in v.into_iter().map(upright) {
                    if let (Node::Tok(t), Some(Node::Tok(prev))) = (&n, out.last_mut()) {
                        if is_name(t) && is_name(prev) {
                            prev.text.push_str(&t.text);
                            continue;
                        }
                    }
                    out.push(n);
                }
                Node::row(out)
            }
            n => n,
        }
    }

    fn read_border_box(el: &Element) -> Node {
        let sides =
            [("hideTop", Notation::Top), ("hideBot", Notation::Bottom), ("hideLeft", Notation::Left), ("hideRight", Notation::Right)];
        let shown: Vec<Notation> = sides.iter().filter(|(name, _)| !on(el, "borderBoxPr", name)).map(|(_, n)| *n).collect();
        let mut notations = if shown.len() == sides.len() { vec![Notation::Box] } else { shown };
        let strikes = [
            ("strikeH", Notation::HorizontalStrike),
            ("strikeV", Notation::VerticalStrike),
            ("strikeBLTR", Notation::UpStrike),
            ("strikeTLBR", Notation::DownStrike),
        ];
        notations.extend(strikes.iter().filter(|(name, _)| on(el, "borderBoxPr", name)).map(|(_, n)| *n));
        Node::Enclose { body: arg(el, "e"), notations, color: None, background: None, pad: BOX_PAD, label: None }
    }

    /// The gap between a border box and its content, in ems: Word draws it close.
    const BOX_PAD: f64 = 0.15;

    /// `m:phant`: hidden content that takes space, or shown content that takes less.
    fn read_phantom(el: &Element) -> Node {
        let body = arg(el, "e");
        let show = !prop(el, "phantPr", "show").is_some_and(off);
        let (wid, asc, desc) = (on(el, "phantPr", "zeroWid"), on(el, "phantPr", "zeroAsc"), on(el, "phantPr", "zeroDesc"));
        if !show {
            Node::Phantom { body, width: !wid, height: !(asc && desc) }
        } else if asc || desc {
            Node::Smash { body, top: asc, bottom: desc }
        } else if wid {
            Node::Lap { body, align: ColAlign::Center }
        } else {
            *body
        }
    }

    /// `m:eqArr`: equations one under another, lined up at the `&` marks in their text if they have
    /// any.
    fn read_equation_array(el: &Element) -> Node {
        let rows: Vec<Vec<Node>> = el.children_named(ns::M, "e").map(read_nodes).collect();
        if !rows.iter().flatten().any(is_amp) {
            return table(rows.into_iter().map(|r| vec![Node::row(r)]).collect(), TableKind::Gather, vec![ColAlign::Center]);
        }
        let rows = rows
            .into_iter()
            .map(|row| {
                let mut cells = vec![Vec::new()];
                for n in row {
                    if is_amp(&n) {
                        cells.push(Vec::new());
                    } else if let Some(cell) = cells.last_mut() {
                        cell.push(n);
                    }
                }
                cells.into_iter().map(Node::row).collect()
            })
            .collect();
        table(rows, TableKind::Align, vec![ColAlign::Right, ColAlign::Left])
    }

    fn read_matrix(el: &Element) -> Node {
        let rows: Vec<Vec<Node>> =
            el.children_named(ns::M, "mr").map(|r| r.children_named(ns::M, "e").map(|e| Node::row(read_nodes(e))).collect()).collect();
        let cols = rows.iter().map(Vec::len).max().unwrap_or(0);
        let mut align = Vec::new();
        for mc in el.path(ns::M, &["mPr", "mcs"]).into_iter().flat_map(|mcs| mcs.children_named(ns::M, "mc")) {
            let count: usize = prop(mc, "mcPr", "count").and_then(|v| v.parse().ok()).unwrap_or(1);
            let jc = match prop(mc, "mcPr", "mcJc") {
                Some("left") => ColAlign::Left,
                Some("right") => ColAlign::Right,
                _ => ColAlign::Center,
            };
            align.extend(std::iter::repeat_n(jc, count.min(cols.saturating_sub(align.len()))));
        }
        // The tree repeats the last alignment, so trailing repeats go.
        while align.len() > 1 && align[align.len() - 1] == align[align.len() - 2] {
            align.pop();
        }
        if align.is_empty() {
            align.push(ColAlign::Center);
        }
        table(rows, TableKind::Matrix, align)
    }
}

#[cfg(feature = "omml-read")]
pub use reader::read;

// ---- writing ----

/// Where an equation goes: Word's run properties or PowerPoint's.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum OmmlTarget {
    Word,
    Slides,
}

/// An equation written as OMML.
#[derive(Clone, Debug, PartialEq)]
pub struct Omml {
    pub xml: String,
    /// The equation's text with its structure gone, whitespace collapsed.
    pub linear: String,
    /// Every `m:t` text in order, as [`office_core::xml::omml_text_fingerprint`] reads it back:
    /// Writan compares the two to tell whether Word or PowerPoint changed the equation.
    pub fingerprint: String,
}

/// Writes `math` as OMML: an `m:oMath` for an inline Word equation, else an `m:oMathPara`
/// around one. Every run is Cambria Math at `font_size_pt` in `color` (`0xRRGGBB`) unless a
/// style in the tree colors it.
pub fn write(math: &Math, target: OmmlTarget, font_size_pt: f64, color: u32) -> Omml {
    let pt = if font_size_pt.is_finite() { font_size_pt } else { 12.0 };
    let mut w = Writer {
        target,
        half_points: (pt * 2.0).round().clamp(12.0, 288.0) as u32,
        hundredths: (pt * 100.0).round().clamp(600.0, 14400.0) as u32,
        xml: String::with_capacity(256),
        fingerprint: String::with_capacity(64),
        base: color & 0xFF_FFFF,
    };
    w.node(&math.root, color & 0xFF_FFFF);
    let (prefix, uri) = match target {
        OmmlTarget::Word => ("w", NS_W),
        OmmlTarget::Slides => ("a", NS_A),
    };
    let decl = format!(r#" xmlns:m="{NS_M}" xmlns:{prefix}="{uri}""#);
    let xml = if target == OmmlTarget::Slides || math.display {
        format!("<m:oMathPara{decl}><m:oMath>{}</m:oMath></m:oMathPara>", w.xml)
    } else {
        format!("<m:oMath{decl}>{}</m:oMath>", w.xml)
    };
    let linear = math.root.text().split_whitespace().collect::<Vec<_>>().join(" ");
    Omml { xml, linear, fingerprint: w.fingerprint }
}

struct Writer {
    target: OmmlTarget,
    half_points: u32,
    hundredths: u32,
    xml: String,
    fingerprint: String,
    /// The equation's own colour: black runs inside a coloured equation still say so.
    base: u32,
}

/// How a run's text is set: math with an optional `m:sty`, or normal text in an alphabet.
enum Look {
    Math(Option<&'static str>),
    Text(Variant),
}

/// A large operator's character, scripts and limit placement.
type Nary<'a> = (char, Option<&'a Node>, Option<&'a Node>, Limits);

fn esc_into(out: &mut String, s: &str) {
    for c in s.chars() {
        match c {
            '&' => out.push_str("&amp;"),
            '<' => out.push_str("&lt;"),
            '>' => out.push_str("&gt;"),
            '"' => out.push_str("&quot;"),
            // Control characters can't appear in XML.
            c if (c as u32) < 0x20 && !matches!(c, '\t' | '\n' | '\r') => {}
            c => out.push(c),
        }
    }
}

fn esc(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    esc_into(&mut out, s);
    out
}

fn sty_of(v: Variant) -> &'static str {
    match v {
        Variant::Bold | Variant::BoldScript | Variant::BoldFraktur | Variant::SansBold => "b",
        Variant::BoldItalic | Variant::SansBoldItalic => "bi",
        Variant::Italic | Variant::SansItalic => "i",
        _ => "p",
    }
}

fn large_char(t: &Token) -> Option<char> {
    let mut chars = t.text.chars();
    let c = chars.next()?;
    (chars.next().is_none() && (t.large || (t.class == Class::Op && is_large_op(c)))).then_some(c)
}

/// A large operator, alone or with scripts: what Word writes as `m:nary`.
fn nary_parts(n: &Node) -> Option<Nary<'_>> {
    match n {
        Node::Tok(t) => Some((large_char(t)?, None, None, Limits::Auto)),
        Node::Scripts { base, sub, sup, limits } => match &**base {
            Node::Tok(t) => Some((large_char(t)?, sub.as_deref(), sup.as_deref(), *limits)),
            _ => None,
        },
        Node::UnderOver { base, under, over } => match &**base {
            Node::Tok(t) => Some((large_char(t)?, under.as_deref(), over.as_deref(), Limits::Limits)),
            _ => None,
        },
        _ => None,
    }
}

/// What ends a large operator's body: a relation, a plus or minus, or a comma.
fn ends_nary_body(n: &Node) -> bool {
    match n.class() {
        Class::Rel | Class::Punct => true,
        Class::Bin => matches!(n.text().as_str(), "+" | "−" | "-" | "±" | "∓"),
        _ => false,
    }
}

/// Upright identifiers or text: a function name such as `sin` or `argmax`.
fn upright_name(n: &Node) -> Option<String> {
    match n {
        Node::Tok(t) if matches!(t.kind, TokKind::Ident | TokKind::Text) && t.variant == Variant::Normal => Some(t.text.clone()),
        Node::Row(v) if !v.is_empty() => v.iter().map(upright_name).collect(),
        _ => None,
    }
}

/// A named operator (`\sin`, `\operatorname{f}`), alone or with scripts or limits: Word writes
/// it and its argument as `m:func`.
fn is_function(n: &Node) -> bool {
    match n {
        Node::Class { class: Class::Op, body, .. } => upright_name(body).is_some(),
        Node::Tok(t) => t.class == Class::Op && !t.large && t.kind == TokKind::Ident && t.variant == Variant::Normal,
        Node::Scripts { base, .. } | Node::UnderOver { base, .. } => is_function(base),
        _ => false,
    }
}

/// Named operators whose scripts go under and over in display style.
const LIMIT_FUNCTIONS: [&str; 10] = ["lim", "liminf", "limsup", "max", "min", "sup", "inf", "det", "gcd", "Pr"];

fn takes_limits(n: &Node) -> bool {
    match n {
        Node::Class { class: Class::Op, limits, .. } => *limits,
        Node::Tok(t) => t.class == Class::Op && LIMIT_FUNCTIONS.contains(&t.text.as_str()),
        _ => false,
    }
}

/// A brace or arrow that Word stretches over its base with `m:groupChr`.
fn is_group_char(c: char) -> bool {
    matches!(c, '⏞' | '⏟' | '⏜' | '⏝' | '⎴' | '⎵' | '\u{2190}'..='\u{21FF}' | '\u{27F5}'..='\u{27FF}')
}

/// The combining mark Word names an accent by.
pub(crate) fn combining(c: char) -> char {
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

fn push_on_val(out: &mut String, name: &str) {
    out.push_str("<m:");
    out.push_str(name);
    out.push_str(r#" m:val="1"/>"#);
}

impl Writer {
    /// The Word or DrawingML run properties: Cambria Math, the size, the color.
    fn write_host_rpr(&mut self, color: u32, bold: bool, italic: bool) {
        match self.target {
            OmmlTarget::Word => {
                self.xml.push_str(r#"<w:rPr><w:rFonts w:ascii="Cambria Math" w:hAnsi="Cambria Math"/>"#);
                if bold {
                    self.xml.push_str("<w:b/>");
                }
                if italic {
                    self.xml.push_str("<w:i/>");
                }
                if color != 0 || self.base != 0 {
                    let _ = write!(self.xml, r#"<w:color w:val="{color:06X}"/>"#);
                }
                let _ = write!(self.xml, r#"<w:sz w:val="{0}"/><w:szCs w:val="{0}"/></w:rPr>"#, self.half_points);
            }
            OmmlTarget::Slides => {
                let _ = write!(
                    self.xml,
                    r#"<a:rPr lang="en-US" sz="{}"{}{}><a:solidFill><a:srgbClr val="{color:06X}"/></a:solidFill><a:latin typeface="Cambria Math"/></a:rPr>"#,
                    self.hundredths,
                    if bold { r#" b="1""# } else { "" },
                    if italic { r#" i="1""# } else { "" },
                );
            }
        }
    }

    fn run(&mut self, text: &str, color: u32, look: Look) {
        if text.is_empty() {
            return;
        }
        self.fingerprint.push_str(text);
        self.xml.push_str("<m:r>");
        let (bold, italic) = match look {
            Look::Math(None) => (false, false),
            Look::Math(Some(sty)) => {
                self.xml.push_str(r#"<m:rPr><m:sty m:val=""#);
                self.xml.push_str(sty);
                self.xml.push_str(r#""/></m:rPr>"#);
                (false, false)
            }
            // `m:nor` and `m:sty` exclude each other: normal text is bold or italic by its run.
            Look::Text(v) => {
                self.xml.push_str("<m:rPr><m:nor/></m:rPr>");
                (matches!(v, Variant::Bold | Variant::BoldItalic), matches!(v, Variant::Italic | Variant::BoldItalic))
            }
        };
        self.write_host_rpr(color, bold, italic);
        let preserve = text.starts_with(char::is_whitespace)
            || text.ends_with(char::is_whitespace)
            || text.chars().zip(text.chars().skip(1)).any(|(a, b)| a.is_whitespace() && b.is_whitespace());
        self.xml.push_str(if preserve { r#"<m:t xml:space="preserve">"# } else { "<m:t>" });
        esc_into(&mut self.xml, text);
        self.xml.push_str("</m:t></m:r>");
    }

    /// `<m:name>` around `n`.
    fn arg(&mut self, name: &str, n: Option<&Node>, color: u32) {
        let _ = write!(self.xml, "<m:{name}>");
        if let Some(n) = n {
            self.node(n, color);
        }
        let _ = write!(self.xml, "</m:{name}>");
    }

    fn row(&mut self, nodes: &[Node], color: u32) {
        let mut i = 0;
        while i < nodes.len() {
            let n = &nodes[i];
            i += 1;
            if let Some(op) = nary_parts(n) {
                // The operator's body runs to the next relation, plus, minus or comma.
                let start = i;
                while i < nodes.len() && !(i > start && ends_nary_body(&nodes[i])) {
                    i += 1;
                }
                self.nary(op, &nodes[start..i], color);
            } else if is_function(n) && nodes.get(i).is_some_and(|e| matches!(e.class(), Class::Ord | Class::Inner)) {
                self.xml.push_str("<m:func>");
                self.arg("fName", Some(n), color);
                self.arg("e", Some(&nodes[i]), color);
                self.xml.push_str("</m:func>");
                i += 1;
            } else {
                self.node(n, color);
            }
        }
    }

    fn nary(&mut self, (chr, sub, sup, limits): Nary, body: &[Node], color: u32) {
        let loc = match limits {
            Limits::Limits => "undOvr",
            Limits::NoLimits => "subSup",
            Limits::Auto if is_integral(chr) => "subSup",
            Limits::Auto => "undOvr",
        };
        self.xml.push_str(r#"<m:nary><m:naryPr><m:chr m:val=""#);
        let mut buf = [0u8; 4];
        esc_into(&mut self.xml, chr.encode_utf8(&mut buf));
        self.xml.push_str(r#""/><m:limLoc m:val=""#);
        self.xml.push_str(loc);
        self.xml.push_str(r#""/>"#);
        if sub.is_none() {
            push_on_val(&mut self.xml, "subHide");
        }
        if sup.is_none() {
            push_on_val(&mut self.xml, "supHide");
        }
        self.xml.push_str("</m:naryPr>");
        self.arg("sub", sub, color);
        self.arg("sup", sup, color);
        self.xml.push_str("<m:e>");
        self.row(body, color);
        self.xml.push_str("</m:e></m:nary>");
    }

    fn token(&mut self, t: &Token, color: u32) {
        if t.kind == TokKind::Text {
            return self.run(&t.text, color, Look::Text(t.variant));
        }
        // Word sets letters italic by itself.
        if t.variant == Variant::Italic && t.text.chars().all(default_italic) {
            return self.run(&t.text, color, Look::Math(None));
        }
        let mapped: String = t.text.chars().map(|c| to_alphanumeric(c, t.variant)).collect();
        // Mathematical alphanumerics already carry their alphabet; `p` keeps Word from slanting them.
        let sty = if mapped != t.text { "p" } else { sty_of(t.variant) };
        self.run(&mapped, color, Look::Math(Some(sty)));
    }

    /// Opens `m:d` with these fences and its first `m:e`.
    fn open_delimiters(&mut self, open: Option<char>, close: Option<char>, sep: Option<Option<char>>) {
        let fence = |c: Option<char>| esc(&c.map(String::from).unwrap_or_default());
        let _ = write!(self.xml, r#"<m:d><m:dPr><m:begChr m:val="{}"/>"#, fence(open));
        if let Some(sep) = sep {
            let _ = write!(self.xml, r#"<m:sepChr m:val="{}"/>"#, fence(sep));
        }
        let _ = write!(self.xml, r#"<m:endChr m:val="{}"/></m:dPr><m:e>"#, fence(close));
    }

    /// `m:limLow` and `m:limUpp` around `base`.
    fn under_over(&mut self, base: &Node, under: Option<&Node>, over: Option<&Node>, color: u32) {
        if over.is_some() {
            self.xml.push_str("<m:limUpp><m:e>");
        }
        match under {
            Some(u) => {
                self.xml.push_str("<m:limLow>");
                self.arg("e", Some(base), color);
                self.arg("lim", Some(u), color);
                self.xml.push_str("</m:limLow>");
            }
            None => self.node(base, color),
        }
        if let Some(o) = over {
            self.xml.push_str("</m:e>");
            self.arg("lim", Some(o), color);
            self.xml.push_str("</m:limUpp>");
        }
    }

    fn node(&mut self, n: &Node, color: u32) {
        if let Some(op) = nary_parts(n) {
            return self.nary(op, &[], color);
        }
        match n {
            Node::Row(v) => self.row(v, color),
            Node::Tok(t) => self.token(t, color),
            // Word spaces math itself: only a quad or more is worth writing, as em spaces.
            Node::Space(w) if *w >= 1.0 => self.run(&"\u{2003}".repeat(w.round() as usize), color, Look::Math(Some("p"))),
            Node::Space(_) => {}
            Node::Frac { num, den, rule, open, close, .. } => {
                let fenced = open.is_some() || close.is_some();
                if fenced {
                    self.open_delimiters(*open, *close, None);
                }
                self.xml.push_str("<m:f>");
                if rule.is_some_and(|r| r <= 0.0) {
                    self.xml.push_str(r#"<m:fPr><m:type m:val="noBar"/></m:fPr>"#);
                }
                self.arg("num", Some(num), color);
                self.arg("den", Some(den), color);
                self.xml.push_str("</m:f>");
                if fenced {
                    self.xml.push_str("</m:e></m:d>");
                }
            }
            Node::Root { body, index } => {
                self.xml.push_str("<m:rad>");
                match index {
                    None => self.xml.push_str(r#"<m:radPr><m:degHide m:val="1"/></m:radPr><m:deg/>"#),
                    Some(i) => self.arg("deg", Some(i), color),
                }
                self.arg("e", Some(body), color);
                self.xml.push_str("</m:rad>");
            }
            Node::Scripts { base, sub, sup, limits } => {
                if *limits == Limits::Limits || (*limits == Limits::Auto && takes_limits(base)) {
                    return self.under_over(base, sub.as_deref(), sup.as_deref(), color);
                }
                let name = match (sub, sup) {
                    (None, None) => return self.node(base, color),
                    (Some(_), None) => "sSub",
                    (None, Some(_)) => "sSup",
                    (Some(_), Some(_)) => "sSubSup",
                };
                let _ = write!(self.xml, "<m:{name}>");
                self.arg("e", Some(base), color);
                if let Some(s) = sub {
                    self.arg("sub", Some(s), color);
                }
                if let Some(s) = sup {
                    self.arg("sup", Some(s), color);
                }
                let _ = write!(self.xml, "</m:{name}>");
            }
            Node::PreScripts { base, sub, sup } => {
                self.xml.push_str("<m:sPre>");
                self.arg("sub", sub.as_deref(), color);
                self.arg("sup", sup.as_deref(), color);
                self.arg("e", Some(base), color);
                self.xml.push_str("</m:sPre>");
            }
            Node::UnderOver { base, under, over } => self.under_over(base, under.as_deref(), over.as_deref(), color),
            Node::Accent { base, accent, over, stretchy } => {
                if (*stretchy && is_group_char(*accent)) || !over {
                    let (pos, vert) = if *over { ("top", "bot") } else { ("bot", "top") };
                    let _ = write!(
                        self.xml,
                        r#"<m:groupChr><m:groupChrPr><m:chr m:val="{}"/><m:pos m:val="{pos}"/><m:vertJc m:val="{vert}"/></m:groupChrPr>"#,
                        esc(&accent.to_string())
                    );
                    self.arg("e", Some(base), color);
                    self.xml.push_str("</m:groupChr>");
                } else {
                    let _ = write!(self.xml, r#"<m:acc><m:accPr><m:chr m:val="{}"/></m:accPr>"#, esc(&combining(*accent).to_string()));
                    self.arg("e", Some(base), color);
                    self.xml.push_str("</m:acc>");
                }
            }
            Node::Bar { base, over } => {
                let _ = write!(self.xml, r#"<m:bar><m:barPr><m:pos m:val="{}"/></m:barPr>"#, if *over { "top" } else { "bot" });
                self.arg("e", Some(base), color);
                self.xml.push_str("</m:bar>");
            }
            Node::Fenced { open, close, parts, seps } => {
                let sep = (parts.len() > 1).then(|| seps.first().copied());
                self.open_delimiters(*open, *close, sep);
                for (i, p) in parts.iter().enumerate() {
                    if i > 0 {
                        self.xml.push_str("</m:e><m:e>");
                    }
                    self.node(p, color);
                }
                self.xml.push_str("</m:e></m:d>");
            }
            Node::BigDelim { delim, .. } => self.run(&delim.to_string(), color, Look::Math(Some("p"))),
            Node::XArrow { arrow, over, under } => {
                let arrow = Node::Tok(Token::op(*arrow, Class::Rel));
                self.under_over(&arrow, under.as_deref(), over.as_deref(), color);
            }
            Node::Class { body, .. } => self.node(body, color),
            Node::Table { rows, kind, align, open, close, .. } => {
                let fenced = open.is_some() || close.is_some();
                if fenced {
                    self.open_delimiters(*open, *close, None);
                }
                match kind {
                    TableKind::Align | TableKind::Gather | TableKind::Cases => self.equation_array(rows, color),
                    TableKind::Matrix | TableKind::Small | TableKind::Diagram => self.matrix(rows, align, color),
                }
                if fenced {
                    self.xml.push_str("</m:e></m:d>");
                }
            }
            Node::Style { color: c, body, .. } => self.node(body, c.map_or(color, |c| c & 0xFF_FFFF)),
            Node::Phantom { body, width, height } => {
                self.xml.push_str(r#"<m:phant><m:phantPr><m:show m:val="0"/>"#);
                if !width {
                    push_on_val(&mut self.xml, "zeroWid");
                }
                if !height {
                    push_on_val(&mut self.xml, "zeroAsc");
                    push_on_val(&mut self.xml, "zeroDesc");
                }
                self.xml.push_str("</m:phantPr>");
                self.arg("e", Some(body), color);
                self.xml.push_str("</m:phant>");
            }
            Node::Smash { body, top, bottom } if *top || *bottom => {
                self.xml.push_str("<m:phant><m:phantPr>");
                if *top {
                    push_on_val(&mut self.xml, "zeroAsc");
                }
                if *bottom {
                    push_on_val(&mut self.xml, "zeroDesc");
                }
                self.xml.push_str("</m:phantPr>");
                self.arg("e", Some(body), color);
                self.xml.push_str("</m:phant>");
            }
            Node::Smash { body, .. } | Node::Lap { body, .. } | Node::Raise { body, .. } => self.node(body, color),
            Node::Enclose { body, notations, .. } => self.border_box(body, notations, color),
            Node::Error(s) => self.run(s, color, Look::Text(Variant::Normal)),
        }
    }

    /// `m:eqArr`, one `m:e` per row, its cells joined by `&` marks where Word lines them up.
    fn equation_array(&mut self, rows: &[Vec<Node>], color: u32) {
        self.xml.push_str("<m:eqArr>");
        if rows.is_empty() {
            self.xml.push_str("<m:e/>");
        }
        for row in rows {
            self.xml.push_str("<m:e>");
            for (i, cell) in row.iter().enumerate() {
                if i > 0 {
                    self.run("&", color, Look::Math(None));
                }
                self.node(cell, color);
            }
            self.xml.push_str("</m:e>");
        }
        self.xml.push_str("</m:eqArr>");
    }

    fn matrix(&mut self, rows: &[Vec<Node>], align: &[ColAlign], color: u32) {
        let cols = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
        // Word wants every column's alignment; equal neighbours share one `m:mc`.
        let mut groups: Vec<(ColAlign, usize)> = Vec::new();
        for j in 0..cols {
            let a = align.get(j).or(align.last()).copied().unwrap_or(ColAlign::Center);
            match groups.last_mut() {
                Some((last, n)) if *last == a => *n += 1,
                _ => groups.push((a, 1)),
            }
        }
        self.xml.push_str("<m:m><m:mPr><m:mcs>");
        for (a, n) in groups {
            let jc = match a {
                ColAlign::Left => "left",
                ColAlign::Center => "center",
                ColAlign::Right => "right",
            };
            let _ = write!(self.xml, r#"<m:mc><m:mcPr><m:count m:val="{n}"/><m:mcJc m:val="{jc}"/></m:mcPr></m:mc>"#);
        }
        self.xml.push_str("</m:mcs></m:mPr>");
        for row in rows {
            self.xml.push_str("<m:mr>");
            for j in 0..cols {
                self.arg("e", row.get(j), color);
            }
            self.xml.push_str("</m:mr>");
        }
        self.xml.push_str("</m:m>");
    }

    /// `m:borderBox`: all four sides for a box, else the sides and strikes named.
    fn border_box(&mut self, body: &Node, notations: &[Notation], color: u32) {
        if notations.is_empty() {
            return self.node(body, color);
        }
        let has = |n: Notation| notations.contains(&n);
        let full = has(Notation::Box) || has(Notation::RoundedBox) || has(Notation::Circle);
        let mut pr = String::new();
        let sides =
            [(Notation::Top, "hideTop"), (Notation::Bottom, "hideBot"), (Notation::Left, "hideLeft"), (Notation::Right, "hideRight")];
        for (side, name) in sides {
            if !full && !has(side) {
                push_on_val(&mut pr, name);
            }
        }
        let strikes = [
            (has(Notation::HorizontalStrike), "strikeH"),
            (has(Notation::VerticalStrike), "strikeV"),
            (has(Notation::UpStrike) || has(Notation::UpArrow), "strikeBLTR"),
            (has(Notation::DownStrike), "strikeTLBR"),
        ];
        for (_, name) in strikes.iter().filter(|(on, _)| *on) {
            push_on_val(&mut pr, name);
        }
        self.xml.push_str("<m:borderBox>");
        if !pr.is_empty() {
            let _ = write!(self.xml, "<m:borderBoxPr>{pr}</m:borderBoxPr>");
        }
        self.arg("e", Some(body), color);
        self.xml.push_str("</m:borderBox>");
    }
}

// ---- LaTeX ----

/// Writes the tree as LaTeX (amsmath, with mathtools' `\prescript` and `\mathllap` and the
/// `cancel` and `enclose` commands) that reads back to the same tree.
pub fn to_tex(math: &Math) -> String {
    let mut t = Tex::default();
    t.node(&math.root);
    if let Some(tag) = math.tag.as_ref().filter(|_| math.display) {
        let _ = write!(t.out, " \\tag{{{}}}", text_escape(&tag.text()));
    }
    t.out.trim().to_string()
}

/// Function names TeX has a command for.
const FUNCTIONS: [&str; 32] = [
    "sin", "cos", "tan", "cot", "sec", "csc", "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh", "coth", "log", "ln", "lg", "exp",
    "lim", "liminf", "limsup", "max", "min", "sup", "inf", "det", "gcd", "deg", "dim", "ker", "arg", "hom", "Pr",
];

/// The control word for a character, when TeX has one.
fn char_macro(c: char) -> Option<&'static str> {
    Some(match c {
        'α' => "\\alpha",
        'β' => "\\beta",
        'γ' => "\\gamma",
        'δ' => "\\delta",
        'ε' => "\\varepsilon",
        'ϵ' => "\\epsilon",
        'ζ' => "\\zeta",
        'η' => "\\eta",
        'θ' => "\\theta",
        'ϑ' => "\\vartheta",
        'ι' => "\\iota",
        'κ' => "\\kappa",
        'ϰ' => "\\varkappa",
        'λ' => "\\lambda",
        'μ' => "\\mu",
        'ν' => "\\nu",
        'ξ' => "\\xi",
        'π' => "\\pi",
        'ϖ' => "\\varpi",
        'ρ' => "\\rho",
        'ϱ' => "\\varrho",
        'σ' => "\\sigma",
        'ς' => "\\varsigma",
        'τ' => "\\tau",
        'υ' => "\\upsilon",
        'φ' => "\\varphi",
        'ϕ' => "\\phi",
        'χ' => "\\chi",
        'ψ' => "\\psi",
        'ω' => "\\omega",
        'Γ' => "\\Gamma",
        'Δ' => "\\Delta",
        'Θ' => "\\Theta",
        'Λ' => "\\Lambda",
        'Ξ' => "\\Xi",
        'Π' => "\\Pi",
        'Σ' => "\\Sigma",
        'Υ' => "\\Upsilon",
        'Φ' => "\\Phi",
        'Ψ' => "\\Psi",
        'Ω' => "\\Omega",
        '∞' => "\\infty",
        '∂' => "\\partial",
        '∇' => "\\nabla",
        '∀' => "\\forall",
        '∃' => "\\exists",
        '∄' => "\\nexists",
        '∅' => "\\emptyset",
        'ℏ' => "\\hbar",
        'ℓ' => "\\ell",
        '℘' => "\\wp",
        'ℵ' => "\\aleph",
        '¬' => "\\neg",
        '…' => "\\ldots",
        '⋯' => "\\cdots",
        '⋮' => "\\vdots",
        '⋱' => "\\ddots",
        '∠' => "\\angle",
        '△' => "\\triangle",
        '⊤' => "\\top",
        '√' => "\\surd",
        '♯' => "\\sharp",
        '♭' => "\\flat",
        '♮' => "\\natural",
        '∁' => "\\complement",
        '′' => "'",
        '″' => "''",
        '‴' => "'''",
        '−' => "-",
        '∗' => "*",
        '±' => "\\pm",
        '∓' => "\\mp",
        '×' => "\\times",
        '÷' => "\\div",
        '·' | '⋅' => "\\cdot",
        '∘' => "\\circ",
        '∩' => "\\cap",
        '∪' => "\\cup",
        '∧' => "\\wedge",
        '∨' => "\\vee",
        '⊕' => "\\oplus",
        '⊖' => "\\ominus",
        '⊗' => "\\otimes",
        '⊘' => "\\oslash",
        '⊙' => "\\odot",
        '∖' => "\\setminus",
        '⊎' => "\\uplus",
        '⊓' => "\\sqcap",
        '⊔' => "\\sqcup",
        '⋆' => "\\star",
        '⋄' => "\\diamond",
        '†' => "\\dagger",
        '‡' => "\\ddagger",
        '≀' => "\\wr",
        '⨿' => "\\amalg",
        '•' => "\\bullet",
        '≤' => "\\le",
        '≥' => "\\ge",
        '≠' => "\\ne",
        '≈' => "\\approx",
        '≡' => "\\equiv",
        '∼' => "\\sim",
        '≃' => "\\simeq",
        '≅' => "\\cong",
        '∝' => "\\propto",
        '∈' => "\\in",
        '∉' => "\\notin",
        '∋' => "\\ni",
        '⊂' => "\\subset",
        '⊃' => "\\supset",
        '⊆' => "\\subseteq",
        '⊇' => "\\supseteq",
        '⊊' => "\\subsetneq",
        '⊋' => "\\supsetneq",
        '⊏' => "\\sqsubset",
        '⊐' => "\\sqsupset",
        '⊑' => "\\sqsubseteq",
        '⊒' => "\\sqsupseteq",
        '∣' => "\\mid",
        '∤' => "\\nmid",
        '∥' => "\\parallel",
        '⊥' => "\\perp",
        '≪' => "\\ll",
        '≫' => "\\gg",
        '≺' => "\\prec",
        '≻' => "\\succ",
        '⪯' => "\\preceq",
        '⪰' => "\\succeq",
        '≍' => "\\asymp",
        '≐' => "\\doteq",
        '⊢' => "\\vdash",
        '⊣' => "\\dashv",
        '⊨' => "\\models",
        '⋈' => "\\bowtie",
        '⌣' => "\\smile",
        '⌢' => "\\frown",
        '≮' => "\\nless",
        '≯' => "\\ngtr",
        '≰' => "\\nleq",
        '≱' => "\\ngeq",
        '≲' => "\\lesssim",
        '≳' => "\\gtrsim",
        '⩽' => "\\leqslant",
        '⩾' => "\\geqslant",
        '→' => "\\to",
        '←' => "\\gets",
        '↔' => "\\leftrightarrow",
        '⇒' => "\\Rightarrow",
        '⇐' => "\\Leftarrow",
        '⇔' => "\\Leftrightarrow",
        '↦' => "\\mapsto",
        '⟶' => "\\longrightarrow",
        '⟵' => "\\longleftarrow",
        '⟷' => "\\longleftrightarrow",
        '⟹' => "\\Longrightarrow",
        '⟸' => "\\Longleftarrow",
        '⟺' => "\\Longleftrightarrow",
        '⟼' => "\\longmapsto",
        '↑' => "\\uparrow",
        '↓' => "\\downarrow",
        '↕' => "\\updownarrow",
        '⇑' => "\\Uparrow",
        '⇓' => "\\Downarrow",
        '↗' => "\\nearrow",
        '↘' => "\\searrow",
        '↙' => "\\swarrow",
        '↖' => "\\nwarrow",
        '↪' => "\\hookrightarrow",
        '↩' => "\\hookleftarrow",
        '⇀' => "\\rightharpoonup",
        '↼' => "\\leftharpoonup",
        '⇌' => "\\rightleftharpoons",
        '⟨' => "\\langle",
        '⟩' => "\\rangle",
        '⌈' => "\\lceil",
        '⌉' => "\\rceil",
        '⌊' => "\\lfloor",
        '⌋' => "\\rfloor",
        '‖' => "\\|",
        '{' => "\\{",
        '}' => "\\}",
        '∑' => "\\sum",
        '∏' => "\\prod",
        '∐' => "\\coprod",
        '∫' => "\\int",
        '∬' => "\\iint",
        '∭' => "\\iiint",
        '∮' => "\\oint",
        '⋃' => "\\bigcup",
        '⋂' => "\\bigcap",
        '⨁' => "\\bigoplus",
        '⨂' => "\\bigotimes",
        '⨀' => "\\bigodot",
        '⋀' => "\\bigwedge",
        '⋁' => "\\bigvee",
        '⨄' => "\\biguplus",
        '⨆' => "\\bigsqcup",
        '#' => "\\#",
        '$' => "\\$",
        '%' => "\\%",
        '&' => "\\&",
        '_' => "\\_",
        '\\' => "\\backslash",
        '~' => "\\sim",
        '^' => "\\hat{}",
        _ => return None,
    })
}

fn char_tex(c: char) -> String {
    char_macro(c).map_or_else(|| c.to_string(), String::from)
}

/// A fence after `\left`, `\right`, `\big` or `\middle`: `.` for none.
fn delim_tex(c: Option<char>) -> String {
    match c {
        None => ".".into(),
        Some('|') => "|".into(),
        Some(c) => char_tex(c),
    }
}

/// Text for `\text{}` and `\tag{}`, its specials escaped.
fn text_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '\\' => out.push_str("\\textbackslash{}"),
            '{' | '}' | '$' | '%' | '&' | '#' | '_' => {
                out.push('\\');
                out.push(c);
            }
            '^' => out.push_str("\\textasciicircum{}"),
            '~' => out.push_str("\\textasciitilde{}"),
            c => out.push(c),
        }
    }
    out
}

/// A length in ems, as short as it can be written.
fn ems(w: f64) -> String {
    let s = format!("{w:.3}");
    let s = s.trim_end_matches('0').trim_end_matches('.');
    format!("{s}em")
}

fn space_tex(w: f64) -> String {
    let near = |x: f64| (w - x).abs() < 1e-3;
    let named =
        [(0.0, ""), (1.0 / 6.0, "\\,"), (2.0 / 9.0, "\\:"), (5.0 / 18.0, "\\;"), (1.0, "\\quad"), (2.0, "\\qquad"), (-1.0 / 6.0, "\\!")];
    match named.iter().find(|(x, _)| near(*x)) {
        Some((_, s)) => s.to_string(),
        None => format!("\\hspace{{{}}}", ems(w)),
    }
}

/// The command that sets letters in an alphabet.
fn alphabet_macro(v: Variant) -> &'static str {
    match v {
        Variant::Normal => "\\mathrm",
        Variant::Italic => "\\mathit",
        Variant::Bold => "\\mathbf",
        Variant::BoldItalic => "\\boldsymbol",
        Variant::DoubleStruck => "\\mathbb",
        Variant::Script => "\\mathcal",
        Variant::BoldScript => "\\mathbfcal",
        Variant::Fraktur => "\\mathfrak",
        Variant::BoldFraktur => "\\mathbffrak",
        Variant::SansSerif => "\\mathsf",
        Variant::SansBold => "\\mathbfsf",
        Variant::SansItalic => "\\mathsfit",
        Variant::SansBoldItalic => "\\mathbfsfit",
        Variant::Monospace => "\\mathtt",
    }
}

/// The accent command for a character over or under its base.
fn accent_macro(c: char, over: bool, stretchy: bool) -> Option<&'static str> {
    let brace = matches!(c, '⏞' | '⏟' | '⏜' | '⏝' | '⎴' | '⎵');
    Some(match (c, over) {
        _ if brace => {
            if over {
                "\\overbrace"
            } else {
                "\\underbrace"
            }
        }
        ('\u{0302}' | '^' | 'ˆ', true) => {
            if stretchy {
                "\\widehat"
            } else {
                "\\hat"
            }
        }
        ('\u{0303}' | '~' | '˜', true) => {
            if stretchy {
                "\\widetilde"
            } else {
                "\\tilde"
            }
        }
        ('\u{0304}' | '\u{0305}' | '¯' | 'ˉ' | '‾', true) => {
            if stretchy {
                "\\overline"
            } else {
                "\\bar"
            }
        }
        ('\u{20D7}' | '→', true) => {
            if stretchy {
                "\\overrightarrow"
            } else {
                "\\vec"
            }
        }
        ('\u{20D6}' | '←', true) => "\\overleftarrow",
        ('\u{20E1}' | '↔', true) => "\\overleftrightarrow",
        ('\u{0307}' | '˙', true) => "\\dot",
        ('\u{0308}' | '¨', true) => "\\ddot",
        ('\u{20DB}', true) => "\\dddot",
        ('\u{030C}' | 'ˇ', true) => "\\check",
        ('\u{0306}' | '˘', true) => "\\breve",
        ('\u{0301}' | '´', true) => "\\acute",
        ('\u{0300}' | '`', true) => "\\grave",
        ('\u{030A}' | '˚', true) => "\\mathring",
        ('\u{20EE}' | '←', false) => "\\underleftarrow",
        ('\u{20EF}' | '→', false) => "\\underrightarrow",
        ('\u{034D}' | '↔', false) => "\\underleftrightarrow",
        ('\u{0332}' | '_' | '¯' | '‾', false) => "\\underline",
        _ => return None,
    })
}

fn xarrow_macro(c: char) -> Option<&'static str> {
    Some(match c {
        '→' => "\\xrightarrow",
        '←' => "\\xleftarrow",
        '↔' => "\\xleftrightarrow",
        '⇒' => "\\xRightarrow",
        '⇐' => "\\xLeftarrow",
        '⇔' => "\\xLeftrightarrow",
        '↦' => "\\xmapsto",
        '↪' => "\\xhookrightarrow",
        '↩' => "\\xhookleftarrow",
        '⇌' => "\\xrightleftharpoons",
        '⇋' => "\\xleftrightharpoons",
        _ => return None,
    })
}

fn style_macro(s: MathStyle) -> &'static str {
    match s {
        MathStyle::Display => "\\displaystyle",
        MathStyle::Text => "\\textstyle",
        MathStyle::Script => "\\scriptstyle",
        MathStyle::ScriptScript => "\\scriptscriptstyle",
    }
}

fn notation_name(n: Notation) -> &'static str {
    match n {
        Notation::Box => "box",
        Notation::RoundedBox => "roundedbox",
        Notation::Circle => "circle",
        Notation::Top => "top",
        Notation::Bottom => "bottom",
        Notation::Left => "left",
        Notation::Right => "right",
        Notation::UpStrike => "updiagonalstrike",
        Notation::DownStrike => "downdiagonalstrike",
        Notation::HorizontalStrike => "horizontalstrike",
        Notation::VerticalStrike => "verticalstrike",
        Notation::UpArrow => "updiagonalarrow",
    }
}

/// Whether scripts after `n` would attach to only part of it, so it needs braces.
fn needs_group(n: &Node) -> bool {
    match n {
        Node::Row(v) => v.len() != 1 || needs_group(&v[0]),
        Node::Tok(t) => t.kind != TokKind::Ident && t.kind != TokKind::Text && t.text.chars().count() > 1,
        Node::Scripts { .. } | Node::PreScripts { .. } | Node::Space(_) | Node::Style { .. } => true,
        _ => false,
    }
}

#[derive(Default)]
struct Tex {
    out: String,
}

impl Tex {
    fn of(n: &Node) -> String {
        let mut t = Tex::default();
        t.node(n);
        t.out
    }

    fn group(n: &Node) -> String {
        format!("{{{}}}", Tex::of(n))
    }

    /// Characters through [`char_macro`], spaced where a control word meets a letter.
    fn chars(s: &str) -> String {
        let mut t = Tex::default();
        for c in s.chars() {
            t.push(&char_tex(c));
        }
        t.out
    }

    /// Appends `s`, with a space where it would run a control word on.
    fn push(&mut self, s: &str) {
        let tail = self.out.trim_end_matches(|c: char| c.is_ascii_alphabetic());
        if s.starts_with(|c: char| c.is_ascii_alphabetic()) && tail.len() < self.out.len() && tail.ends_with('\\') {
            self.out.push(' ');
        }
        self.out.push_str(s);
    }

    fn base(&mut self, n: &Node) {
        let s = Tex::of(n);
        if needs_group(n) {
            self.push(&format!("{{{s}}}"));
        } else {
            self.push(&s);
        }
    }

    /// `_x` or `^{...}`: braces unless the script is one letter or digit.
    fn script(&mut self, mark: &str, n: Option<&Node>) {
        let Some(n) = n else { return };
        let s = Tex::of(n);
        self.push(mark);
        if s.chars().count() == 1 && s.chars().all(|c| c.is_ascii_alphanumeric()) {
            self.push(&s);
        } else {
            self.push(&format!("{{{s}}}"));
        }
    }

    fn node(&mut self, n: &Node) {
        match n {
            Node::Row(v) => v.iter().for_each(|c| self.node(c)),
            Node::Tok(t) => self.token(t),
            Node::Space(w) => self.push(&space_tex(*w)),
            Node::Frac { num, den, rule, style, open, close } => self.frac(num, den, *rule, *style, *open, *close),
            Node::Root { body, index } => {
                self.push("\\sqrt");
                if let Some(i) = index {
                    self.push(&format!("[{}]", Tex::of(i)));
                }
                self.push(&Tex::group(body));
            }
            Node::Scripts { base, sub, sup, limits } => {
                if *limits != Limits::Auto && base.class() != Class::Op {
                    self.push("\\mathop");
                    self.push(&Tex::group(base));
                } else {
                    self.base(base);
                }
                match limits {
                    Limits::Auto => {}
                    Limits::Limits => self.push("\\limits"),
                    Limits::NoLimits => self.push("\\nolimits"),
                }
                self.script("_", sub.as_deref());
                self.script("^", sup.as_deref());
            }
            Node::PreScripts { base, sub, sup } => {
                let arg = |n: &Option<Box<Node>>| n.as_deref().map_or_else(|| "{}".into(), Tex::group);
                self.push(&format!("\\prescript{}{}{}", arg(sup), arg(sub), Tex::group(base)));
            }
            Node::UnderOver { base, under, over } => {
                // A named or large operator takes them as limits: `\lim_{x \to 0}`.
                if base.class() == Class::Op {
                    self.base(base);
                    if !takes_limits(base) {
                        self.push("\\limits");
                    }
                    self.script("_", under.as_deref());
                    self.script("^", over.as_deref());
                    return;
                }
                let mut s = Tex::of(base);
                if let Some(o) = over {
                    s = format!("\\overset{}{{{s}}}", Tex::group(o));
                }
                if let Some(u) = under {
                    s = format!("\\underset{}{{{s}}}", Tex::group(u));
                }
                self.push(&s);
            }
            Node::Accent { base, accent, over, stretchy } => match accent_macro(*accent, *over, *stretchy) {
                Some(m) => {
                    self.push(m);
                    self.push(&Tex::group(base));
                }
                None => {
                    let set = if *over { "\\overset" } else { "\\underset" };
                    self.push(&format!("{set}{{{}}}{}", char_tex(*accent), Tex::group(base)));
                }
            },
            Node::Bar { base, over } => {
                self.push(if *over { "\\overline" } else { "\\underline" });
                self.push(&Tex::group(base));
            }
            Node::Fenced { open, close, parts, seps } => {
                self.push("\\left");
                self.push(&delim_tex(*open));
                for (i, p) in parts.iter().enumerate() {
                    if let Some(&sep) = seps.get(i.wrapping_sub(1)).or(seps.last()).filter(|_| i > 0) {
                        self.push("\\middle");
                        self.push(&delim_tex(Some(sep)));
                    }
                    self.node(p);
                }
                self.push("\\right");
                self.push(&delim_tex(*close));
            }
            Node::BigDelim { delim, size, class } => {
                let name = ["big", "Big", "bigg", "Bigg"][(*size).clamp(1, 4) as usize - 1];
                let side = match class {
                    Class::Open => "l",
                    Class::Close => "r",
                    Class::Rel => "m",
                    _ => "",
                };
                self.push(&format!("\\{name}{side}"));
                self.push(&delim_tex(Some(*delim)));
            }
            Node::XArrow { arrow, over, under } => match xarrow_macro(*arrow) {
                Some(m) => {
                    self.push(m);
                    if let Some(u) = under {
                        self.push(&format!("[{}]", Tex::of(u)));
                    }
                    self.push(&over.as_deref().map_or_else(|| "{}".into(), Tex::group));
                }
                None => {
                    let mut s = char_tex(*arrow);
                    if let Some(o) = over {
                        s = format!("\\overset{}{{{s}}}", Tex::group(o));
                    }
                    if let Some(u) = under {
                        s = format!("\\underset{}{{{s}}}", Tex::group(u));
                    }
                    self.push(&format!("\\mathrel{{{s}}}"));
                }
            },
            Node::Class { class, body, limits } => self.class(*class, body, *limits),
            Node::Table { rows, kind, align, col_lines, row_lines, open, close, .. } => {
                self.table(rows, *kind, align, col_lines, row_lines, *open, *close)
            }
            Node::Style { style, color, body, .. } => {
                let mut inner = Tex::of(body);
                if let Some(s) = style {
                    inner = format!("{} {inner}", style_macro(*s));
                }
                match color {
                    Some(c) => self.push(&format!("\\textcolor[HTML]{{{:06X}}}{{{inner}}}", c & 0xFF_FFFF)),
                    None if style.is_some() => self.push(&format!("{{{inner}}}")),
                    None => self.push(&inner),
                }
            }
            Node::Phantom { body, width, height } => {
                let m = match (width, height) {
                    (true, true) => "\\phantom",
                    (true, false) => "\\hphantom",
                    (false, true) => "\\vphantom",
                    (false, false) => return,
                };
                self.push(m);
                self.push(&Tex::group(body));
            }
            Node::Smash { body, top, bottom } => {
                let m = match (top, bottom) {
                    (true, true) => "\\smash",
                    (true, false) => "\\smash[t]",
                    (false, true) => "\\smash[b]",
                    (false, false) => return self.node(body),
                };
                self.push(m);
                self.push(&Tex::group(body));
            }
            Node::Lap { body, align } => {
                self.push(match align {
                    ColAlign::Left => "\\mathllap",
                    ColAlign::Center => "\\mathclap",
                    ColAlign::Right => "\\mathrlap",
                });
                self.push(&Tex::group(body));
            }
            Node::Raise { body, .. } => self.node(body),
            Node::Enclose { body, notations, label, .. } => self.enclose(body, notations, label.as_deref()),
            Node::Error(s) => self.push(&format!("\\text{{{}}}", text_escape(s))),
        }
    }

    fn token(&mut self, t: &Token) {
        match t.kind {
            TokKind::Text => {
                let body = text_escape(&t.text);
                self.push(&match t.variant {
                    Variant::Bold => format!("\\textbf{{{body}}}"),
                    Variant::Italic => format!("\\textit{{{body}}}"),
                    Variant::BoldItalic => format!("\\textbf{{\\textit{{{body}}}}}"),
                    _ => format!("\\text{{{body}}}"),
                });
            }
            TokKind::Ident => self.ident(t),
            TokKind::Number if t.variant == Variant::Normal => self.push(&t.text),
            TokKind::Number => self.push(&format!("{}{{{}}}", alphabet_macro(t.variant), t.text)),
            TokKind::Operator => {
                // Bars and colons say which they are by their class.
                let s = match (t.text.as_str(), t.class) {
                    ("|", Class::Open) => "\\lvert",
                    ("|", Class::Close) => "\\rvert",
                    ("|", Class::Rel) => "\\mid",
                    ("‖", Class::Open) => "\\lVert",
                    ("‖", Class::Close) => "\\rVert",
                    ("‖", Class::Rel) => "\\parallel",
                    (":", Class::Punct) => "\\colon",
                    _ => return self.push(&Tex::chars(&t.text)),
                };
                self.push(s);
            }
        }
    }

    fn ident(&mut self, t: &Token) {
        let mut chars = t.text.chars();
        if let (Some(c), None) = (chars.next(), chars.next()) {
            let natural = if default_italic(c) { Variant::Italic } else { Variant::Normal };
            if t.variant == natural {
                return self.push(&char_tex(c));
            }
            return self.push(&format!("{}{{{}}}", alphabet_macro(t.variant), char_tex(c)));
        }
        if t.variant != Variant::Normal {
            return self.push(&format!("{}{{{}}}", alphabet_macro(t.variant), Tex::chars(&t.text)));
        }
        if FUNCTIONS.contains(&t.text.as_str()) {
            self.push(&format!("\\{}", t.text));
        } else if t.class == Class::Op {
            self.push(&format!("\\operatorname{{{}}}", Tex::chars(&t.text)));
        } else {
            self.push(&format!("\\mathrm{{{}}}", Tex::chars(&t.text)));
        }
    }

    fn class(&mut self, class: Class, body: &Node, limits: bool) {
        if class == Class::Op {
            if let Some(name) = upright_name(body) {
                if FUNCTIONS.contains(&name.as_str()) {
                    return self.push(&format!("\\{name}"));
                }
                let star = if limits { "*" } else { "" };
                return self.push(&format!("\\operatorname{star}{{{}}}", Tex::chars(&name)));
            }
        }
        self.push(match class {
            Class::Ord => "\\mathord",
            Class::Op => "\\mathop",
            Class::Bin => "\\mathbin",
            Class::Rel => "\\mathrel",
            Class::Open => "\\mathopen",
            Class::Close => "\\mathclose",
            Class::Punct => "\\mathpunct",
            Class::Inner => "\\mathinner",
        });
        self.push(&Tex::group(body));
    }

    fn frac(&mut self, num: &Node, den: &Node, rule: Option<f64>, style: Option<MathStyle>, open: Option<char>, close: Option<char>) {
        let no_bar = rule.is_some_and(|r| r <= 0.0);
        let name = match (rule, no_bar, open, close, style) {
            (None, _, None, None, None) => Some("\\frac"),
            (None, _, None, None, Some(MathStyle::Display)) => Some("\\dfrac"),
            (None, _, None, None, Some(MathStyle::Text)) => Some("\\tfrac"),
            (_, true, Some('('), Some(')'), None) => Some("\\binom"),
            (_, true, Some('('), Some(')'), Some(MathStyle::Display)) => Some("\\dbinom"),
            (_, true, Some('('), Some(')'), Some(MathStyle::Text)) => Some("\\tbinom"),
            _ => None,
        };
        let args = format!("{}{}", Tex::group(num), Tex::group(den));
        match name {
            Some(name) => self.push(&format!("{name}{args}")),
            None => {
                let fence = |c: Option<char>| c.map(|c| delim_tex(Some(c))).unwrap_or_default();
                let thickness = match rule {
                    None => String::new(),
                    Some(r) if r <= 0.0 => "0pt".into(),
                    Some(r) => ems(r),
                };
                let size = style.map_or(String::new(), |s| (s as u8).to_string());
                self.push(&format!("\\genfrac{{{}}}{{{}}}{{{thickness}}}{{{size}}}{args}", fence(open), fence(close)));
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn table(
        &mut self,
        rows: &[Vec<Node>],
        kind: TableKind,
        align: &[ColAlign],
        col_lines: &[Line],
        row_lines: &[Line],
        open: Option<char>,
        close: Option<char>,
    ) {
        let cols = rows.iter().map(Vec::len).max().unwrap_or(0).max(1);
        let align_of = |j: usize| align.get(j).or(align.last()).copied().unwrap_or(ColAlign::Center);
        let line_of = |lines: &[Line], i: usize| lines.get(i).or(lines.last()).copied().unwrap_or(Line::None);
        let ruled = col_lines.iter().chain(row_lines).any(|l| *l != Line::None);
        let centred = (0..cols).all(|j| align_of(j) == ColAlign::Center);
        // An environment, and whether it draws the fences itself.
        let (env, fenced) = match kind {
            TableKind::Matrix | TableKind::Diagram if centred && !ruled => match (open, close) {
                (Some('('), Some(')')) => ("pmatrix", true),
                (Some('['), Some(']')) => ("bmatrix", true),
                (Some('{'), Some('}')) => ("Bmatrix", true),
                (Some('|'), Some('|')) => ("vmatrix", true),
                (Some('‖'), Some('‖')) => ("Vmatrix", true),
                _ => ("matrix", false),
            },
            TableKind::Matrix | TableKind::Diagram => ("array", false),
            TableKind::Small => ("smallmatrix", false),
            TableKind::Align => ("aligned", false),
            TableKind::Gather => ("gathered", false),
            TableKind::Cases if open.is_none() && close == Some('}') => ("rcases", true),
            TableKind::Cases => ("cases", true),
        };
        let mut s = format!("\\begin{{{env}}}");
        if env == "array" {
            s.push('{');
            for j in 0..cols {
                if j > 0 {
                    s.push_str(match line_of(col_lines, j - 1) {
                        Line::None => "",
                        Line::Solid => "|",
                        Line::Dashed => ":",
                    });
                }
                s.push(match align_of(j) {
                    ColAlign::Left => 'l',
                    ColAlign::Center => 'c',
                    ColAlign::Right => 'r',
                });
            }
            s.push('}');
        }
        s.push(' ');
        for (i, row) in rows.iter().enumerate() {
            if i > 0 {
                s.push_str(" \\\\ ");
                if env == "array" {
                    s.push_str(match line_of(row_lines, i - 1) {
                        Line::None => "",
                        Line::Solid => "\\hline ",
                        Line::Dashed => "\\hdashline ",
                    });
                }
            }
            s.push_str(&row.iter().map(Tex::of).collect::<Vec<_>>().join(" & "));
        }
        let _ = write!(s, " \\end{{{env}}}");
        if fenced || (open.is_none() && close.is_none()) {
            return self.push(&s);
        }
        self.push("\\left");
        self.push(&delim_tex(open));
        self.push(&s);
        self.push("\\right");
        self.push(&delim_tex(close));
    }

    fn enclose(&mut self, body: &Node, notations: &[Notation], label: Option<&Node>) {
        let has = |n: Notation| notations.contains(&n);
        let m = match notations {
            [] => return self.node(body),
            [Notation::Box] => "\\boxed",
            [Notation::UpStrike] => "\\cancel",
            [Notation::DownStrike] => "\\bcancel",
            [_, _] if has(Notation::UpStrike) && has(Notation::DownStrike) => "\\xcancel",
            [Notation::UpArrow] if label.is_some() => {
                let label = label.map_or_else(String::new, Tex::group);
                return self.push(&format!("\\cancelto{label}{}", Tex::group(body)));
            }
            _ => {
                let names: Vec<&str> = notations.iter().map(|n| notation_name(*n)).collect();
                return self.push(&format!("\\enclose{{{}}}{}", names.join(","), Tex::group(body)));
            }
        };
        self.push(m);
        self.push(&Tex::group(body));
    }
}

#[cfg(all(test, feature = "omml-read"))]
mod tests {
    use super::*;
    use crate::omml::reader::prop;
    use office_core::xml::{omml_text_fingerprint, parse_element};

    fn math(body: &str) -> Math {
        let xml = format!(r#"<m:oMath xmlns:m="{}" xmlns:w="{}">{body}</m:oMath>"#, ns::M, ns::W);
        read(&parse_element(&xml).unwrap()).unwrap()
    }

    fn r(t: &str) -> String {
        format!("<m:r><m:t>{t}</m:t></m:r>")
    }

    fn rp(t: &str) -> String {
        format!(r#"<m:r><m:rPr><m:sty m:val="p"/></m:rPr><m:t>{t}</m:t></m:r>"#)
    }

    fn id(s: &str) -> Node {
        Node::Tok(Token::ident(s))
    }

    fn name(s: &str) -> Node {
        Node::Tok(Token::new(s, TokKind::Ident, Variant::Normal, Class::Ord))
    }

    fn num(s: &str) -> Node {
        Node::Tok(Token::number(s))
    }

    fn op(s: &str) -> Node {
        let c = s.chars().next().unwrap();
        let mut t = Token::op(s, operator_class(c));
        t.large = is_large_op(c);
        Node::Tok(t)
    }

    fn row(v: Vec<Node>) -> Node {
        Node::Row(v)
    }

    fn bx(n: Node) -> Box<Node> {
        Box::new(n)
    }

    fn inline(root: Node) -> Math {
        Math { root, display: false, tag: None }
    }

    /// Writes `m` for Word, checks the XML parses and its fingerprint, and returns the parsed root.
    fn written(m: &Math, target: OmmlTarget) -> (Omml, Element) {
        let out = write(m, target, 12.0, 0);
        let el = parse_element(&out.xml).unwrap_or_else(|e| panic!("{e}: {}", out.xml));
        assert_eq!(out.fingerprint, omml_text_fingerprint(&el), "{}", out.xml);
        (out, el)
    }

    fn names(el: &Element, out: &mut Vec<String>) {
        out.push(el.local.to_string());
        el.elements().for_each(|c| names(c, out));
    }

    fn has(el: &Element, local: &str) -> bool {
        let mut v = Vec::new();
        names(el, &mut v);
        v.iter().any(|n| n == local)
    }

    #[test]
    fn alphanumerics_map_both_ways() {
        let variants = [LATIN.as_slice(), &[Variant::Normal]].concat();
        for v in variants {
            for c in ('A'..='Z').chain('a'..='z') {
                let m = to_alphanumeric(c, v);
                let back = if v == Variant::Normal { (c, Variant::Normal) } else { (c, v) };
                assert_eq!(from_alphanumeric(m), back, "{c} {v:?}");
            }
        }
        for v in DIGITS {
            for c in '0'..='9' {
                assert_eq!(from_alphanumeric(to_alphanumeric(c, v)), (c, v));
            }
        }
        for v in GREEK {
            for c in GREEK_ORDER.chars() {
                assert_eq!(from_alphanumeric(to_alphanumeric(c, v)), (c, v), "{c} {v:?}");
            }
        }
        assert_eq!(to_alphanumeric('h', Variant::Italic), 'ℎ');
        assert_eq!(to_alphanumeric('x', Variant::Italic), '𝑥');
        assert_eq!(to_alphanumeric('R', Variant::DoubleStruck), 'ℝ');
        assert_eq!(to_alphanumeric('A', Variant::DoubleStruck), '𝔸');
        assert_eq!(to_alphanumeric('Γ', Variant::Italic), '𝛤');
        assert_eq!(to_alphanumeric('α', Variant::BoldItalic), '𝜶');
        assert_eq!(to_alphanumeric('ϵ', Variant::Italic), '𝜖');
        assert_eq!(to_alphanumeric('1', Variant::Bold), '𝟏');
        assert_eq!(to_alphanumeric('1', Variant::Italic), '1');
        assert_eq!(to_alphanumeric('+', Variant::Bold), '+');
        assert_eq!(from_alphanumeric('ℜ'), ('R', Variant::Fraktur));
    }

    #[test]
    fn runs_split_into_tokens() {
        let m = math(&r("2x-3.5"));
        let minus = Node::Tok(Token::op("−", Class::Bin));
        assert_eq!(m.root, row(vec![num("2"), id("x"), minus, num("3.5")]));
        // An upright run is one name; double-struck letters come back as letters.
        let ds = r#"<m:r><m:rPr><m:scr m:val="double-struck"/><m:sty m:val="p"/></m:rPr><m:t>R</m:t></m:r>"#;
        let m = math(&format!("{}{}{}", rp("sin"), ds, r("ℝ")));
        let r_ds = Node::Tok(Token::new("R", TokKind::Ident, Variant::DoubleStruck, Class::Ord));
        assert_eq!(m.root, row(vec![name("sin"), r_ds.clone(), r_ds]));
        // Spaces vanish, no-break and em spaces stay, Greek capitals stand upright.
        let m = math(&r("a b\u{a0}c\u{2003}Γ"));
        assert_eq!(m.root, row(vec![id("a"), id("b"), Node::Space(5.0 / 18.0), id("c"), Node::Space(1.0), name("Γ")]));
        // Normal text, hidden and deleted runs.
        let body = format!(
            r#"<m:r><m:rPr><m:nor/></m:rPr><m:t xml:space="preserve">if </m:t></m:r><m:r><w:rPr><w:vanish/></w:rPr><m:t>y</m:t></m:r><w:del><m:r><m:t>z</m:t></m:r></w:del><w:ins>{}</w:ins><m:ctrlPr><w:rPr/></m:ctrlPr>"#,
            r("q")
        );
        assert_eq!(math(&body).root, row(vec![Node::Tok(Token::text("if ", Variant::Normal)), id("q")]));
        let sum = math(&r("∑")).root;
        assert!(matches!(sum, Node::Tok(Token { large: true, class: Class::Op, .. })));
    }

    #[test]
    fn colored_runs_share_one_style() {
        let red = |t: &str| format!(r#"<m:r><w:rPr><w:color w:val="FF0000"/></w:rPr><m:t>{t}</m:t></m:r>"#);
        let m = math(&format!("{}{}{}", red("x+"), red("y"), r("z")));
        let style = Node::Style { style: None, color: Some(0xFF0000), scale: None, body: bx(row(vec![id("x"), op("+"), id("y")])) };
        assert_eq!(m.root, row(vec![style, id("z")]));
    }

    #[test]
    fn reads_structures() {
        let frac = math(&format!("<m:f><m:num>{}</m:num><m:den>{}</m:den></m:f>", r("a+b"), r("2")));
        assert_eq!(
            frac.root,
            Node::Frac {
                num: bx(row(vec![id("a"), op("+"), id("b")])),
                den: bx(num("2")),
                rule: None,
                style: None,
                open: None,
                close: None
            }
        );

        let sum = math(&format!(
            r#"<m:nary><m:naryPr><m:chr m:val="∑"/><m:limLoc m:val="undOvr"/></m:naryPr><m:sub>{}</m:sub><m:sup>{}</m:sup><m:e>{}</m:e></m:nary>"#,
            r("i=1"),
            r("n"),
            r("i")
        ));
        let scripts = Node::Scripts {
            base: bx(op("∑")),
            sub: Some(bx(row(vec![id("i"), op("="), num("1")]))),
            sup: Some(bx(id("n"))),
            limits: Limits::Auto,
        };
        assert_eq!(sum.root, row(vec![scripts, id("i")]));

        let int = math(&format!(
            r#"<m:nary><m:naryPr><m:supHide m:val="1"/></m:naryPr><m:sub>{}</m:sub><m:sup/><m:e>{}</m:e></m:nary>"#,
            r("D"),
            r("f")
        ));
        let Node::Row(v) = &int.root else { panic!("{:?}", int.root) };
        assert!(matches!(&v[0], Node::Scripts { sup: None, sub: Some(_), limits: Limits::NoLimits, .. }));

        let sss = math(&format!("<m:sSubSup><m:e>{}</m:e><m:sub>{}</m:sub><m:sup>{}</m:sup></m:sSubSup>", r("x"), r("i"), r("2")));
        assert_eq!(sss.root, Node::Scripts { base: bx(id("x")), sub: Some(bx(id("i"))), sup: Some(bx(num("2"))), limits: Limits::Auto });

        let d = math(&format!(
            r#"<m:d><m:dPr><m:begChr m:val="["/><m:sepChr m:val=","/><m:endChr m:val=""/></m:dPr><m:e>{}</m:e><m:e>{}</m:e></m:d>"#,
            r("a"),
            r("b")
        ));
        assert_eq!(d.root, Node::Fenced { open: Some('['), close: None, parts: vec![id("a"), id("b")], seps: vec![','] });

        let func = math(&format!("<m:func><m:funcPr/><m:fName>{}</m:fName><m:e>{}</m:e></m:func>", rp("sin"), r("x")));
        assert_eq!(func.root, row(vec![Node::Class { class: Class::Op, body: bx(name("sin")), limits: false }, id("x")]));

        let lim = math(&format!(
            "<m:func><m:fName><m:limLow><m:e>{}</m:e><m:lim>{}</m:lim></m:limLow></m:fName><m:e>{}</m:e></m:func>",
            rp("lim"),
            r("n→∞"),
            r("a")
        ));
        let Node::Row(v) = &lim.root else { panic!() };
        assert!(
            matches!(&v[0], Node::UnderOver { base, under: Some(_), over: None } if matches!(**base, Node::Class { limits: true, .. }))
        );

        let acc = math(&format!("<m:acc><m:e>{}</m:e></m:acc>", r("x")));
        assert_eq!(acc.root, Node::Accent { base: bx(id("x")), accent: '\u{0302}', over: true, stretchy: false });
        let wide = math(&format!("<m:acc><m:e>{}</m:e></m:acc>", r("xy")));
        assert!(matches!(wide.root, Node::Accent { stretchy: true, .. }));

        let brace = math(&format!("<m:groupChr><m:e>{}</m:e></m:groupChr>", r("abc")));
        assert!(matches!(brace.root, Node::Accent { accent: '⏟', over: false, stretchy: true, .. }));

        let rad = math(&format!(r#"<m:rad><m:radPr><m:degHide m:val="1"/></m:radPr><m:deg/><m:e>{}</m:e></m:rad>"#, r("2")));
        assert_eq!(rad.root, Node::Root { body: bx(num("2")), index: None });

        let bar = math(&format!(r#"<m:bar><m:barPr><m:pos m:val="top"/></m:barPr><m:e>{}</m:e></m:bar>"#, r("z")));
        assert_eq!(bar.root, Node::Bar { base: bx(id("z")), over: true });

        let boxed = math(&format!("<m:borderBox><m:e>{}</m:e></m:borderBox>", r("E")));
        assert!(matches!(&boxed.root, Node::Enclose { notations, .. } if notations == &[Notation::Box]));
        let cancel = math(&format!(
            r#"<m:borderBox><m:borderBoxPr><m:hideTop m:val="1"/><m:hideBot m:val="1"/><m:hideLeft m:val="1"/><m:hideRight m:val="1"/><m:strikeBLTR m:val="1"/></m:borderBoxPr><m:e>{}</m:e></m:borderBox>"#,
            r("E")
        ));
        assert!(matches!(&cancel.root, Node::Enclose { notations, .. } if notations == &[Notation::UpStrike]));

        let phant = math(&format!(r#"<m:phant><m:phantPr><m:show m:val="0"/></m:phantPr><m:e>{}</m:e></m:phant>"#, r("x")));
        assert_eq!(phant.root, Node::Phantom { body: bx(id("x")), width: true, height: true });
    }

    #[test]
    fn reads_tables() {
        let aligned = math(&format!("<m:eqArr><m:e>{}</m:e><m:e>{}</m:e></m:eqArr>", r("x&amp;=1"), r("y&amp;=2")));
        let Node::Table { rows, kind, .. } = &aligned.root else { panic!("{:?}", aligned.root) };
        assert_eq!(*kind, TableKind::Align);
        assert_eq!(rows[1], vec![id("y"), row(vec![op("="), num("2")])]);

        let gathered = math(&format!("<m:eqArr><m:e>{}</m:e><m:e>{}</m:e></m:eqArr>", r("a"), r("b")));
        assert!(matches!(&gathered.root, Node::Table { kind: TableKind::Gather, rows, .. } if rows.len() == 2));

        let matrix = math(&format!(
            r#"<m:d><m:e><m:m><m:mPr><m:mcs><m:mc><m:mcPr><m:count m:val="2"/><m:mcJc m:val="left"/></m:mcPr></m:mc></m:mcs></m:mPr><m:mr><m:e>{}</m:e><m:e>{}</m:e></m:mr><m:mr><m:e>{}</m:e><m:e>{}</m:e></m:mr></m:m></m:e></m:d>"#,
            r("1"),
            r("0"),
            r("0"),
            r("1")
        ));
        let Node::Table { rows, kind, align, open, close, .. } = &matrix.root else { panic!() };
        assert_eq!((*kind, align.as_slice(), *open, *close), (TableKind::Matrix, [ColAlign::Left].as_slice(), Some('('), Some(')')));
        assert_eq!(rows[0], vec![num("1"), num("0")]);

        let cases = math(&format!(
            r#"<m:d><m:dPr><m:begChr m:val="{{"/><m:endChr m:val=""/></m:dPr><m:e><m:eqArr><m:e>{}</m:e><m:e>{}</m:e></m:eqArr></m:e></m:d>"#,
            r("1&amp;x>0"),
            r("0&amp;x≤0")
        ));
        assert!(matches!(&cases.root, Node::Table { kind: TableKind::Cases, open: Some('{'), close: None, .. }));

        let para = format!(
            r#"<w:p xmlns:w="{}" xmlns:m="{}"><m:oMathPara><m:oMath>{}</m:oMath><m:oMath>{}</m:oMath></m:oMathPara></w:p>"#,
            ns::W,
            ns::M,
            r("a"),
            r("b")
        );
        let m = read(&parse_element(&para).unwrap()).unwrap();
        assert!(m.display);
        let Node::Table { rows, kind: TableKind::Gather, .. } = &m.root else { panic!() };
        assert_eq!(rows, &vec![vec![id("a")], vec![id("b")]]);
    }

    fn sum_tree() -> Node {
        // \sum_{i=1}^{n} i^2 = x
        let scripts = Node::Scripts {
            base: bx(op("∑")),
            sub: Some(bx(row(vec![id("i"), op("="), num("1")]))),
            sup: Some(bx(id("n"))),
            limits: Limits::Auto,
        };
        let sq = Node::Scripts { base: bx(id("i")), sub: None, sup: Some(bx(num("2"))), limits: Limits::Auto };
        row(vec![scripts, sq, op("="), id("x")])
    }

    #[test]
    fn writes_word_and_slides_xml() {
        let m = inline(sum_tree());
        let (out, el) = written(&m, OmmlTarget::Word);
        assert!(el.is(ns::M, "oMath"));
        let nary = el.descendant(ns::M, "nary").unwrap();
        assert_eq!(prop(nary, "naryPr", "chr"), Some("∑"));
        assert_eq!(prop(nary, "naryPr", "limLoc"), Some("undOvr"));
        // The body runs to the `=`.
        assert_eq!(nary.child(ns::M, "e").unwrap().text(), "i2");
        assert!(out.xml.contains(r#"<w:rFonts w:ascii="Cambria Math" w:hAnsi="Cambria Math"/><w:sz w:val="24"/>"#));
        assert_eq!(out.fingerprint, "i=1ni2=x");
        assert_eq!(out.linear, "∑i=1ni2=x");

        let display = Math { display: true, ..m.clone() };
        let (_, el) = written(&display, OmmlTarget::Word);
        assert!(el.is(ns::M, "oMathPara") && el.child(ns::M, "oMath").is_some());

        let colored = inline(Node::Style { style: None, color: Some(0x0000FF), scale: None, body: bx(id("x")) });
        let out = write(&colored, OmmlTarget::Slides, 18.0, 0xFF0000);
        let el = parse_element(&out.xml).unwrap();
        assert!(el.is(ns::M, "oMathPara"));
        assert!(out.xml.contains(r#"<a:rPr lang="en-US" sz="1800"><a:solidFill><a:srgbClr val="0000FF"/>"#), "{}", out.xml);
        assert!(out.xml.contains(&format!(r#"xmlns:a="{}""#, ns::A)));
    }

    #[test]
    fn writes_every_kind_of_node() {
        let text = Node::Tok(Token::text("if  x < 1 & y", Variant::Normal));
        let bold = Node::Tok(Token::new("v", TokKind::Ident, Variant::Bold, Class::Ord));
        let matrix = Node::Table {
            rows: vec![vec![num("1"), num("2")], vec![num("3")]],
            kind: TableKind::Matrix,
            align: vec![ColAlign::Center],
            col_lines: vec![],
            row_lines: vec![],
            tags: vec![],
            open: Some('['),
            close: Some(']'),
            row_gap: 0.0,
        };
        let cases = Node::Table {
            rows: vec![vec![num("1"), text.clone()], vec![num("0"), Node::Tok(Token::text("else", Variant::Normal))]],
            kind: TableKind::Cases,
            align: vec![ColAlign::Left],
            col_lines: vec![],
            row_lines: vec![],
            tags: vec![],
            open: Some('{'),
            close: None,
            row_gap: 0.0,
        };
        let tree = row(vec![
            Node::Frac { num: bx(id("a")), den: bx(id("b")), rule: Some(0.0), style: None, open: Some('('), close: Some(')') },
            Node::Root { body: bx(id("x")), index: Some(bx(num("3"))) },
            Node::PreScripts { base: bx(id("C")), sub: Some(bx(id("n"))), sup: None },
            Node::Accent { base: bx(row(vec![id("a"), id("b")])), accent: '⏞', over: true, stretchy: true },
            Node::Accent { base: bx(id("v")), accent: '→', over: true, stretchy: false },
            Node::Bar { base: bx(id("z")), over: false },
            Node::XArrow { arrow: '→', over: Some(bx(id("f"))), under: None },
            Node::BigDelim { delim: '(', size: 2, class: Class::Open },
            Node::Space(2.0),
            Node::Space(0.2),
            bold,
            matrix,
            cases,
            Node::Phantom { body: bx(id("x")), width: true, height: false },
            Node::Smash { body: bx(id("y")), top: true, bottom: false },
            Node::Enclose { body: bx(id("E")), notations: vec![Notation::UpStrike], color: None, background: None, pad: 0.0, label: None },
            Node::Error("\\oops".into()),
            Node::Fenced { open: Some('⟨'), close: Some('⟩'), parts: vec![id("a"), id("b")], seps: vec!['|'] },
        ]);
        for target in [OmmlTarget::Word, OmmlTarget::Slides] {
            let (out, el) = written(&inline(tree.clone()), target);
            for local in ["f", "rad", "sPre", "groupChr", "acc", "bar", "limUpp", "m", "eqArr", "phant", "borderBox", "d"] {
                assert!(has(&el, local), "no m:{local} in {}", out.xml);
            }
            assert!(out.xml.contains(r#"<m:t xml:space="preserve">if  x &lt; 1 &amp; y</m:t>"#), "{}", out.xml);
            assert!(out.xml.contains("<m:t>𝐯</m:t>"));
            assert!(out.xml.contains(">\u{2003}\u{2003}</m:t>"));
        }
    }

    #[test]
    fn writes_functions() {
        let sin = Node::Class { class: Class::Op, body: bx(name("sin")), limits: false };
        let (_, el) = written(&inline(row(vec![sin.clone(), id("x")])), OmmlTarget::Word);
        let func = el.descendant(ns::M, "func").unwrap();
        assert_eq!(func.child(ns::M, "fName").unwrap().text(), "sin");
        // Before a parenthesis it is a plain run.
        let (_, el) = written(&inline(row(vec![sin, op("("), id("x"), op(")")])), OmmlTarget::Word);
        assert!(el.descendant(ns::M, "func").is_none());
    }

    #[test]
    fn round_trips() {
        let sin = Node::Class { class: Class::Op, body: bx(name("sin")), limits: false };
        let red = Node::Style { style: None, color: Some(0xC00000), scale: None, body: bx(row(vec![id("x"), op("+"), id("y")])) };
        let Node::Row(sum) = sum_tree() else { unreachable!() };
        // A large operator reads back with its body: `[[∑, i²], =, x]`.
        let mut sum = sum.into_iter();
        let nary = row(vec![sum.next().unwrap(), sum.next().unwrap()]);
        let trees = vec![
            row([vec![nary], sum.collect()].concat()),
            row(vec![sin, id("θ")]),
            red,
            Node::Frac {
                num: bx(id("a")),
                den: bx(row(vec![id("b"), op("−"), num("1")])),
                rule: None,
                style: None,
                open: None,
                close: None,
            },
            Node::Fenced { open: Some('|'), close: Some('|'), parts: vec![id("x")], seps: vec![] },
            Node::Fenced { open: Some('('), close: Some(')'), parts: vec![id("a"), id("b")], seps: vec![','] },
            Node::Accent { base: bx(row(vec![id("a"), op("+"), id("b")])), accent: '⏟', over: false, stretchy: true },
            Node::Phantom { body: bx(id("x")), width: false, height: true },
            Node::UnderOver { base: bx(id("X")), under: Some(bx(id("a"))), over: Some(bx(id("b"))) },
            Node::Table {
                rows: vec![vec![id("x"), row(vec![op("="), num("1")])], vec![Node::empty(), row(vec![op("="), num("2")])]],
                kind: TableKind::Align,
                align: vec![ColAlign::Right, ColAlign::Left],
                col_lines: vec![],
                row_lines: vec![],
                tags: vec![],
                open: None,
                close: None,
                row_gap: 0.0,
            },
            Node::Table {
                rows: vec![vec![num("1"), num("0")], vec![num("0"), num("1")]],
                kind: TableKind::Matrix,
                align: vec![ColAlign::Right],
                col_lines: vec![],
                row_lines: vec![],
                tags: vec![],
                open: Some('('),
                close: Some(')'),
                row_gap: 0.0,
            },
            row(vec![Node::Tok(Token::new("A", TokKind::Ident, Variant::Fraktur, Class::Ord)), Node::Space(1.0), id("α")]),
        ];
        for tree in trees {
            let m = inline(tree);
            let (_, el) = written(&m, OmmlTarget::Word);
            assert_eq!(read(&el).unwrap(), m);
        }
    }

    fn tex(root: Node) -> String {
        to_tex(&inline(root))
    }

    #[test]
    fn writes_tex() {
        assert_eq!(tex(sum_tree()), "\\sum_{i=1}^ni^2=x");
        assert_eq!(tex(row(vec![Node::Class { class: Class::Op, body: bx(name("sin")), limits: false }, id("x")])), "\\sin x");
        assert_eq!(tex(row(vec![id("α"), id("x"), name("Γ"), op("≤"), num("12")])), "\\alpha x\\Gamma\\le12");
        assert_eq!(
            tex(Node::Frac { num: bx(id("n")), den: bx(id("k")), rule: Some(0.0), style: None, open: Some('('), close: Some(')') }),
            "\\binom{n}{k}"
        );
        assert_eq!(
            tex(Node::Fenced { open: Some('⟨'), close: None, parts: vec![id("a"), id("b")], seps: vec!['|'] }),
            "\\left\\langle a\\middle|b\\right."
        );
        assert_eq!(tex(Node::Root { body: bx(id("x")), index: Some(bx(num("3"))) }), "\\sqrt[3]{x}");
        assert_eq!(
            tex(Node::Accent { base: bx(row(vec![id("a"), id("b")])), accent: '\u{0302}', over: true, stretchy: true }),
            "\\widehat{ab}"
        );
        assert_eq!(tex(Node::Accent { base: bx(id("x")), accent: '⏟', over: false, stretchy: true }), "\\underbrace{x}");
        let ds = Node::Tok(Token::new("R", TokKind::Ident, Variant::DoubleStruck, Class::Ord));
        assert_eq!(tex(row(vec![id("x"), op("∈"), ds])), "x\\in\\mathbb{R}");
        assert_eq!(tex(name("d")), "\\mathrm{d}");
        assert_eq!(tex(Node::Tok(Token::new("argmax", TokKind::Ident, Variant::Normal, Class::Op))), "\\operatorname{argmax}");
        assert_eq!(tex(Node::Tok(Token::text("if x_1", Variant::Normal))), "\\text{if x\\_1}");
        let lim = Node::UnderOver {
            base: bx(Node::Class { class: Class::Op, body: bx(name("lim")), limits: true }),
            under: Some(bx(row(vec![id("n"), op("→"), op("∞")]))),
            over: None,
        };
        assert_eq!(tex(lim), "\\lim_{n\\to\\infty}");
        let pm = Node::Table {
            rows: vec![vec![id("a"), id("b")], vec![id("c"), id("d")]],
            kind: TableKind::Matrix,
            align: vec![ColAlign::Center],
            col_lines: vec![],
            row_lines: vec![],
            tags: vec![],
            open: Some('('),
            close: Some(')'),
            row_gap: 0.0,
        };
        assert_eq!(tex(pm), "\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}");
        let cases = Node::Table {
            rows: vec![vec![num("1"), Node::Tok(Token::text("if ", Variant::Normal))]],
            kind: TableKind::Cases,
            align: vec![ColAlign::Left],
            col_lines: vec![Line::Solid],
            row_lines: vec![],
            tags: vec![],
            open: Some('{'),
            close: None,
            row_gap: 0.0,
        };
        assert_eq!(tex(cases), "\\begin{cases} 1 & \\text{if } \\end{cases}");
        let colored = Node::Style { style: Some(MathStyle::Display), color: Some(0xFF0000), scale: None, body: bx(id("x")) };
        assert_eq!(tex(colored), "\\textcolor[HTML]{FF0000}{\\displaystyle x}");
        assert_eq!(
            tex(row(vec![id("a"), Node::Space(1.0), id("b"), Node::Space(1.0 / 6.0), id("c"), Node::Space(0.5)])),
            "a\\quad b\\,c\\hspace{0.5em}"
        );
        let both = Node::Enclose {
            body: bx(id("x")),
            notations: vec![Notation::DownStrike, Notation::UpStrike],
            color: None,
            background: None,
            pad: 0.0,
            label: None,
        };
        assert_eq!(tex(both), "\\xcancel{x}");
        assert_eq!(tex(Node::XArrow { arrow: '→', over: Some(bx(id("f"))), under: Some(bx(id("g"))) }), "\\xrightarrow[g]{f}");
        assert_eq!(tex(Node::PreScripts { base: bx(id("C")), sub: Some(bx(id("n"))), sup: Some(bx(id("k"))) }), "\\prescript{k}{n}{C}");
        let int = Node::Scripts { base: bx(op("∫")), sub: Some(bx(num("0"))), sup: Some(bx(num("1"))), limits: Limits::Limits };
        assert_eq!(tex(int), "\\int\\limits_0^1");
        let bold = Node::Tok(Token::new("x", TokKind::Ident, Variant::BoldItalic, Class::Ord));
        assert_eq!(
            tex(Node::Scripts { base: bx(bold), sub: None, sup: Some(bx(row(vec![num("2"), id("n")]))), limits: Limits::Auto }),
            "\\boldsymbol{x}^{2n}"
        );
        assert_eq!(tex(Node::Scripts { base: bx(num("10")), sub: None, sup: Some(bx(num("3"))), limits: Limits::Auto }), "{10}^3");
        let tagged = Math { root: id("E"), display: true, tag: Some(Node::Tok(Token::text("1", Variant::Normal))) };
        assert_eq!(to_tex(&tagged), "E \\tag{1}");
    }

    #[test]
    fn word_round_trip_to_tex() {
        // A Word equation as the editor would show it.
        let body = format!(
            r#"<m:sSup><m:e>{}</m:e><m:sup>{}</m:sup></m:sSup>{}<m:f><m:num>{}</m:num><m:den>{}</m:den></m:f>"#,
            r("e"),
            r("iπ"),
            r("+"),
            r("1"),
            r("2")
        );
        assert_eq!(to_tex(&math(&body)), "e^{i\\pi}+\\frac{1}{2}");
    }
}
