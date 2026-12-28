//! Reads the formulas on a page. One small network says which characters are math and where each
//! formula starts, and another writes a formula's structure by pointing at its symbols, so it can't
//! make one up or leave one out. `docs/internals/pdf-and-ocr.md` describes them.
use std::collections::HashMap;

use office_math::node::{Class, ColAlign, Limits, Node, TableKind, TokKind, Token, Variant};
use office_math::omml::{is_large_op, operator_class};

use super::net::{add, blend, dot, exp, relu, Linear, Norm, Reader};
use super::*;

/// One character as the page draws it, or a line with no code or size.
#[derive(Clone, Copy, Debug, Default)]
pub(super) struct Glyph {
    /// The box around its ink: left, top, right and bottom.
    pub b: [f32; 4],
    /// Where it stands on its line.
    pub at: [f32; 2],
    pub size: f32,
    /// What it is, by its number in the model's list of characters.
    class: usize,
    pub char: char,
    variant: Option<Variant>,
    /// Drawn upright in a text font.
    plain: bool,
}

const UNKNOWN: usize = 0;
const RULE: usize = 1;
/// The first of a formula's symbols among what the reader can write.
const POINT: usize = 17;
const PAIRS: usize = 15;
const FEATS: usize = 14;
const TAGS: usize = 8;
/// More symbols than this aren't read as one formula.
const MOST: usize = 260;

#[derive(Clone, Copy, PartialEq, Debug)]
enum W {
    Bos,
    Eos,
    End,
    Sep,
    Frac,
    Stack,
    Root,
    Sub,
    Sup,
    Under,
    Over,
    Cover,
    Of,
    Group,
    Table,
    Row,
    Cell,
}
const WORDS: [W; POINT] = [
    W::Bos,
    W::Eos,
    W::End,
    W::Sep,
    W::Frac,
    W::Stack,
    W::Root,
    W::Sub,
    W::Sup,
    W::Under,
    W::Over,
    W::Cover,
    W::Of,
    W::Group,
    W::Table,
    W::Row,
    W::Cell,
];

struct Attend {
    q: Linear,
    kv: Linear,
    mix: Linear,
}

struct Encoder {
    n1: Norm,
    a: Attend,
    n2: Norm,
    up: Linear,
    down: Linear,
}

struct Decoder {
    n1: Norm,
    a: Attend,
    n2: Norm,
    c: Attend,
    n3: Norm,
    up: Linear,
    down: Linear,
}

/// Keys and values: a key's numbers lie `n` apart, all of one number together.
struct Memory {
    keys: Vec<f32>,
    values: Vec<f32>,
    n: usize,
}

pub(super) struct Model {
    chars: HashMap<char, usize>,
    /// What a font means by a code, when that isn't the character PDFium says.
    codes: HashMap<(String, u32), (char, Option<Variant>)>,
    /// Fonts whose letters are slanted without their name saying so.
    slanted: std::collections::HashSet<String>,
    /// Characters drawn in pieces.
    joins: Vec<(Vec<char>, char)>,
    tag_class: Vec<f32>,
    tag_in: Linear,
    tag: Vec<(Norm, Linear, Linear)>,
    tag_out: Linear,
    tag_width: usize,
    width: usize,
    heads: usize,
    class: Vec<f32>,
    inp: Linear,
    rel1: Linear,
    rel2: Linear,
    enc: Vec<Encoder>,
    ne: Norm,
    word: Vec<f32>,
    point: Linear,
    near: Linear,
    ago: Vec<f32>,
    dec: Vec<Decoder>,
    nd: Norm,
    say: Linear,
    want: Linear,
}

/// How far apart each convolution's characters are.
const STEPS: [usize; 6] = [1, 2, 4, 8, 1, 2];

fn variant_of(s: &str) -> Option<Variant> {
    Some(match s {
        "i" => Variant::Italic,
        "b" => Variant::Bold,
        "bi" => Variant::BoldItalic,
        "bb" => Variant::DoubleStruck,
        "cal" => Variant::Script,
        "bcal" => Variant::BoldScript,
        "frak" => Variant::Fraktur,
        "bfrak" => Variant::BoldFraktur,
        "sf" => Variant::SansSerif,
        "sfb" => Variant::SansBold,
        "sfi" => Variant::SansItalic,
        "sfbi" => Variant::SansBoldItalic,
        "tt" => Variant::Monospace,
        _ => return None,
    })
}

/// A font's family, without the size and subset in its name.
pub(super) fn family(font: &str) -> String {
    let font = match font.split_once('+') {
        Some((tag, rest)) if tag.len() == 6 && tag.bytes().all(|b| b.is_ascii_uppercase()) => rest,
        _ => font,
    };
    if font.bytes().all(|b| b.is_ascii_alphanumeric()) && font.starts_with(|c: char| c.is_ascii_alphabetic()) {
        return font.trim_end_matches(|c: char| c.is_ascii_digit()).to_string();
    }
    let mut out = String::new();
    let mut rest = font;
    while let Some(at) = rest.find(|c: char| c.is_ascii_digit()) {
        let end = rest[at..].find(|c: char| !c.is_ascii_digit()).map_or(rest.len(), |n| at + n);
        out.push_str(&rest[..at]);
        let after_letter = out.ends_with(|c: char| c.is_ascii_alphabetic());
        if !(after_letter && (end == rest.len() || rest[end..].starts_with('-'))) {
            out.push_str(&rest[at..end]);
        }
        rest = &rest[end..];
    }
    out + rest
}

/// A letter of Unicode's math alphabets as the plain one and its alphabet.
fn plain(code: u32) -> (char, Option<Variant>) {
    use Variant::*;
    let c = char::from_u32(code).unwrap_or('\u{FFFD}');
    let one = |c, v| (c, Some(v));
    match c {
        'ℎ' => return one('h', Italic),
        'ℬ' => return one('B', Script),
        'ℰ' => return one('E', Script),
        'ℱ' => return one('F', Script),
        'ℋ' => return one('H', Script),
        'ℐ' => return one('I', Script),
        'ℒ' => return one('L', Script),
        'ℳ' => return one('M', Script),
        'ℛ' => return one('R', Script),
        'ℂ' => return one('C', DoubleStruck),
        'ℍ' => return one('H', DoubleStruck),
        'ℕ' => return one('N', DoubleStruck),
        'ℙ' => return one('P', DoubleStruck),
        'ℚ' => return one('Q', DoubleStruck),
        'ℝ' => return one('R', DoubleStruck),
        'ℤ' => return one('Z', DoubleStruck),
        _ => {}
    }
    let latin = [
        Bold,
        Italic,
        BoldItalic,
        Script,
        BoldScript,
        Fraktur,
        DoubleStruck,
        BoldFraktur,
        SansSerif,
        SansBold,
        SansItalic,
        SansBoldItalic,
        Monospace,
    ];
    if (0x1D400..0x1D6A4).contains(&code) {
        let n = code - 0x1D400;
        let k = (n % 52) as u8;
        return one((if k < 26 { b'A' + k } else { b'a' + k - 26 }) as char, latin[(n / 52) as usize]);
    }
    if (0x1D6A8..0x1D7CA).contains(&code) {
        let n = code - 0x1D6A8;
        const GREEK: &str = "ΑΒΓΔΕΖΗΘΙΚΛΜΝΞΟΠΡϴΣΤΥΦΧΨΩ∇αβγδεζηθικλμνξοπρςστυφχψω∂ϵϑϰϕϱϖ";
        let v = [Bold, Italic, BoldItalic, SansBold, SansBoldItalic][(n / 58) as usize];
        return one(GREEK.chars().nth((n % 58) as usize).unwrap_or('\u{FFFD}'), v);
    }
    if (0x1D7CE..0x1D800).contains(&code) {
        let n = code - 0x1D7CE;
        let v = [Bold, DoubleStruck, SansSerif, SansBold, Monospace][(n / 10) as usize];
        return one((b'0' + (n % 10) as u8) as char, v);
    }
    (c, None)
}

/// TeX's own numbering of its math fonts' characters, for fonts whose names for them PDFium doesn't
/// know (MathTime's), so that it gives the number itself.
const LETTERS: &str =
    "ΓΔΘΛΞΠΣΥΦΨΩαβγδϵζηθικλμνξπρστυϕχψωεϑϖϱςφ↼↽⇀⇁↩↪▹◃0123456789.,</>⋆∂ABCDEFGHIJKLMNOPQRSTUVWXYZ♭♮♯⌣⌢ℓabcdefghijklmnopqrstuvwxyzıȷ℘⃗";
const SIGNS: &str =
    "−⋅×∗÷⋄±∓⊕⊖⊗⊘⊙○∘∙≍≡⊆⊇≤≥⪯⪰∼≈⊂⊃≪≫≺≻←→↑↓↔↗↘≃⇐⇒⇑⇓⇔↖↙∝′∞∈∋△▽/|∀∃¬∅ℜℑ⊤⊥ℵABCDEFGHIJKLMNOPQRSTUVWXYZ∪∩⊎∧∨⊢⊣⌊⌋⌈⌉{}⟨⟩|∥↕⇕∖≀√⨿∇∫⊔⊓⊑⊒§†‡¶♣♢♡♠";
const TALL: &str =
    "()[]⌊⌋⌈⌉{}⟨⟩|∥/∖()()[]⌊⌋⌈⌉{}⟨⟩/∖()[]⌊⌋⌈⌉{}⟨⟩/∖/∖()[][][]{}{}{}{|()()⟨⟩⨆⨆∮∮⨀⨀⨁⨁⨂⨂∑∏∫⋃⋂⨄⋀⋁∑∏∫⋃⋂⨄⋀⋁∐∐ˆˆˆ˜˜˜[]⌊⌋⌈⌉{}√√√√√√√‖↑↓⏞⏞⏟⏟⇑⇓";

fn numbered(family: &str, code: u32) -> Option<(char, Option<Variant>)> {
    if family.starts_with("CMSY") && (code < 0x20 || (0x60..0x7B).contains(&code)) {
        return SIGNS.chars().nth(code as usize).map(|c| (c, None));
    }
    let kind = family.strip_prefix("MT2")?;
    if kind.starts_with("MI") {
        // It has parentheses where Computer Modern has two triangles.
        let c = match code {
            0x2E => '(',
            0x2F => ')',
            _ => LETTERS.chars().nth(code as usize)?,
        };
        let upright = !c.is_alphabetic() || (code < 11);
        return Some((c, (!upright).then_some(Variant::Italic)));
    }
    if kind.starts_with("SY") {
        // It has these where Computer Modern has script capitals, which come from another font.
        let c = match code {
            0x2E => '(',
            0x2F => ')',
            0x43 => '+',
            0x44 => '=',
            0x57 => ':',
            _ => SIGNS.chars().nth(code as usize)?,
        };
        return Some((c, c.is_ascii_uppercase().then_some(Variant::Script)));
    }
    // The pieces of braces laid on their side, which PDFium takes for quotes and daggers.
    if kind.starts_with("EX") && matches!(char::from_u32(code)?, '\u{80}'..='\u{9F}' | '‚' | 'ƒ' | '„' | '…' | '†' | '‡' | 'ˆ' | '‰')
    {
        return Some(('⏟', None));
    }
    kind.starts_with("EX").then(|| TALL.chars().nth(code as usize)).flatten().map(|c| (c, None))
}

impl Attend {
    fn read(r: &mut Reader, w: usize) -> Option<Attend> {
        Some(Attend { q: r.linear(w, w)?, kv: r.linear(w, 2 * w)?, mix: r.linear(w, w)? })
    }

    fn remember(&self, x: &[f32]) -> Memory {
        let w = self.q.outputs();
        let kv = self.kv.run(x);
        let n = x.len() / w;
        let mut keys = vec![0.0; w * n];
        let mut values = Vec::with_capacity(w * n);
        for (i, row) in kv.chunks_exact(2 * w).enumerate() {
            row[..w].iter().enumerate().for_each(|(d, v)| keys[d * n + i] = *v);
            values.extend_from_slice(&row[w..]);
        }
        Memory { keys, values, n }
    }

    /// Adds one more row to what's remembered, for [`Attend::recall`].
    fn keep(&self, x: &[f32], past: &mut Vec<f32>) {
        past.extend(self.kv.run(x));
    }

    /// What one row finds in the rows kept, the last of them its own. `ago(h, i)` is how much likelier
    /// the one `i` rows back is to be looked at.
    fn recall(&self, x: &[f32], past: &[f32], heads: usize, ago: &dyn Fn(usize, usize) -> f32) -> Vec<f32> {
        let w = self.q.outputs();
        let size = w / heads;
        let scale = 1.0 / (size as f32).sqrt();
        let q = self.q.run(x);
        let rows = past.len() / (2 * w);
        let mut mixed = vec![0.0; w];
        for h in 0..heads {
            let mut p: Vec<f32> = past
                .chunks_exact(2 * w)
                .enumerate()
                .map(|(i, row)| dot(&q[h * size..][..size], &row[h * size..][..size]) * scale + ago(h, rows - 1 - i))
                .collect();
            let top = p.iter().copied().fold(f32::MIN, f32::max);
            p.iter_mut().for_each(|p| *p = exp(*p - top));
            let sum: f32 = p.iter().sum();
            p.iter_mut().for_each(|p| *p /= sum);
            blend(&mut mixed[h * size..][..size], &p, &past[w + h * size..], 2 * w);
        }
        self.mix.run(&mixed)
    }

    /// What `x` finds in `m`. `bias(row, head, out)` says how much likelier each is to be looked at.
    fn look(&self, x: &[f32], m: &Memory, heads: usize, bias: &dyn Fn(usize, usize, &mut [f32])) -> Vec<f32> {
        let w = self.q.outputs();
        let size = w / heads;
        let scale = 1.0 / (size as f32).sqrt();
        let q = self.q.run(x);
        let mut mixed = vec![0.0; q.len()];
        let mut p = vec![0.0f32; m.n];
        for (i, row) in q.chunks_exact(w).enumerate() {
            for h in 0..heads {
                bias(i, h, &mut p);
                let one: Vec<f32> = row[h * size..][..size].iter().map(|v| v * scale).collect();
                blend(&mut p, &one, &m.keys[h * size * m.n..], m.n);
                let top = p.iter().copied().fold(f32::MIN, f32::max);
                p.iter_mut().for_each(|p| *p = exp(*p - top));
                let sum: f32 = p.iter().sum();
                p.iter_mut().for_each(|p| *p /= sum);
                blend(&mut mixed[i * w + h * size..][..size], &p, &m.values[h * size..], w);
            }
        }
        self.mix.run(&mixed)
    }
}

fn feed(x: &mut [f32], n: &Norm, up: &Linear, down: &Linear) {
    let mut mid = up.run(&n.run(x));
    relu(&mut mid);
    add(x, &down.run(&mid));
}

fn soft(d: f32) -> f32 {
    d / (1.0 + d.abs())
}

fn near(d: f32) -> f32 {
    1.0 / (1.0 + d * d * 4.0)
}

/// How two symbols lie to each other, in letter sizes.
fn pair(a: &Glyph, b: &Glyph, u: f32, out: &mut [f32]) {
    for k in 0..2 {
        let (al, ah, bl, bh) = (a.b[k], a.b[k + 2], b.b[k], b.b[k + 2]);
        let mid = ((al + ah) - (bl + bh)) * 0.5 / u;
        let gap = (al.max(bl) - ah.min(bh)) / u;
        out[k] = near((al - bl) / u);
        out[2 + k] = near((ah - bh) / u);
        out[4 + k] = near(mid);
        out[6 + k] = soft(mid * 0.5);
        out[8 + k] = soft(gap);
        out[10 + k] = soft(gap * 4.0);
        out[12 + k] = soft((a.at[k] - b.at[k]) / u * 3.0);
    }
    out[14] = (a.size - b.size) / u;
}

/// The middle of the sizes, the lower one of two.
fn letter_size(g: &[Glyph]) -> f32 {
    let mut s: Vec<f32> = g.iter().map(|g| g.size).filter(|s| *s > 0.0).collect();
    s.sort_by(f32::total_cmp);
    s.get(s.len().saturating_sub(1) / 2).copied().unwrap_or(10.0).max(0.5)
}

/// What can still be written, given what's been.
struct Grammar {
    /// Each thing that's open, which part of it is being written, and how many things are in that part.
    open: Vec<(W, u8, usize)>,
    used: Vec<bool>,
    /// The line of each fraction and root that's open, and what each part last pointed at.
    lines: Vec<(Option<usize>, Option<usize>)>,
}

impl Grammar {
    fn allows(&self, w: usize, g: &[Glyph]) -> bool {
        let &(kind, part, len) = self.open.last().unwrap();
        let naming = matches!(kind, W::Frac | W::Cover) && part == 0;
        let sign = kind == W::Root && part == 0 && len == 0;
        if w >= POINT {
            let g = &g[w - POINT];
            if self.used[w - POINT] {
                return false;
            }
            return match kind {
                W::Frac if part == 0 => g.class == RULE,
                W::Root if sign => g.char == '√',
                // A line stands for itself only over or under something.
                _ => g.class != RULE || kind == W::Cover && part == 0 || kind == W::Root && part == 0,
            };
        }
        let word = WORDS[w];
        if naming || sign {
            return word == W::Of && kind == W::Cover && len > 0;
        }
        match word {
            W::Bos | W::Of => false,
            W::Eos => self.open.len() == 1 && len > 0 && self.used.iter().zip(g).all(|(u, g)| *u || g.class == RULE),
            W::End => match kind {
                W::Bos => false,
                W::Frac | W::Stack | W::Root => part == 2 && len > 0,
                W::Table => true,
                _ => len > 0,
            },
            W::Sep => (matches!(kind, W::Frac | W::Stack) && part == 1 && len > 0) || (kind == W::Root && part == 0),
            W::Row | W::Cell => kind == W::Table,
            W::Sub | W::Sup | W::Under | W::Over => len > 0,
            // Each of these has to have something left to hold.
            word => {
                self.open.len() < 24
                    && self.used.iter().zip(g).any(|(u, g)| {
                        !u && match word {
                            W::Frac => g.class == RULE,
                            W::Root => g.char == '√',
                            _ => true,
                        }
                    })
            }
        }
    }

    fn write(&mut self, w: usize, g: &[Glyph]) {
        let top = self.open.last_mut().unwrap();
        let line = self.lines.last_mut().unwrap();
        if w >= POINT {
            self.used[w - POINT] = true;
            if g[w - POINT].class == RULE {
                line.0 = line.0.or(Some(w - POINT));
            } else {
                line.1 = Some(w - POINT);
            }
            if top.0 == W::Frac && top.1 == 0 {
                *top = (W::Frac, 1, 0);
            } else if top.0 == W::Root && top.1 == 0 && g[w - POINT].class == RULE {
            } else {
                top.2 += 1;
            }
            return;
        }
        match WORDS[w] {
            W::End => {
                let (kind, ..) = self.open.pop().unwrap();
                self.lines.pop();
                if !matches!(kind, W::Sub | W::Sup | W::Under | W::Over) {
                    self.open.last_mut().unwrap().2 += 1;
                }
            }
            W::Sep => (*top, line.1) = ((top.0, 2, 0), None),
            W::Of => (*top, line.1) = ((W::Cover, 1, 0), None),
            W::Row | W::Cell => (top.2, line.1) = (0, None),
            W::Eos | W::Bos => {}
            word => {
                self.open.push((word, if word == W::Stack { 1 } else { 0 }, 0));
                self.lines.push((None, None));
            }
        }
    }

    /// Whether the next thing on the line is a sum or another big sign that nothing goes over or
    /// round: then that's written before anything else is opened.
    fn sum_next(&self, g: &[Glyph], u: f32) -> bool {
        let row = |&(kind, part, _): &(W, u8, usize)| kind == W::Bos || matches!(kind, W::Frac | W::Root) && part > 0;
        if !self.open.iter().all(row) || self.lines.iter().any(|l| l.0.is_some()) {
            return false;
        }
        let left = || self.used.iter().zip(g).filter(|(used, _)| !**used).map(|(_, g)| g);
        let Some(sum) = left().filter(|g| is_large_op(g.char)).min_by(|a, b| a.b[0].total_cmp(&b.b[0])) else { return false };
        let middle = (sum.b[1] + sum.b[3]) * 0.5;
        !left().any(|o| {
            let holds = (o.class == RULE || is_tall(o.char)) && o.b[0] <= sum.b[0] + u * 0.3 && o.b[2] >= sum.b[0];
            let before = o.b[2] < sum.b[0] && (o.b[1]..=o.b[3]).contains(&middle);
            holds || before
        })
    }

    /// How far a symbol is from where it would have to be to come next: over or under its fraction's
    /// line, and with nothing passed over to its left. Long formulas can lead the network astray.
    fn doubt(&self, p: usize, g: &[Glyph], u: f32) -> f32 {
        let middle = |g: &Glyph| [(g.b[0] + g.b[2]) * 0.5, (g.b[1] + g.b[3]) * 0.5];
        let (at, sign) = (middle(&g[p]), &g[p]);
        let mut doubt = 0.0;
        let inside = |m: [f32; 2]| {
            self.open.iter().zip(&self.lines).all(|(&(kind, part, _), (line, _))| {
                let Some(line) = line.filter(|l| *l != p).map(|l| &g[l]) else { return true };
                let across = m[0] > line.b[0] - u * 0.3 && m[0] < line.b[2] + u * 0.3;
                match (kind, part) {
                    (W::Frac, 1) => across && m[1] < line.b[1] + u * 0.1,
                    (W::Frac, 2) => across && m[1] > line.b[3] - u * 0.1,
                    (W::Root, 2) => m[0] < line.b[2] + u * 0.3 && m[1] > line.b[1] - u * 0.1,
                    _ => true,
                }
            })
        };
        if !inside(at) {
            doubt += 12.0;
        }
        if self.open.last().is_some_and(|o| o.0 == W::Cover && o.1 == 0) && is_large_op(sign.char) {
            doubt += 12.0;
        }
        let row = |&(kind, part, _): &(W, u8, usize)| {
            matches!(kind, W::Bos | W::Cover | W::Group) || matches!(kind, W::Frac | W::Root) && part > 0
        };
        if sign.class != RULE && self.open.iter().all(row) {
            let passed = self.used.iter().zip(g).any(|(used, o)| {
                let m = middle(o);
                !used
                    && o.class != RULE
                    && o.size > sign.size * 0.8
                    && o.b[2] < sign.b[0] - u * 0.2
                    && (o.at[1] - sign.at[1]).abs() < u * 0.1
                    && !is_tall(o.char)
                    && inside(m)
                    || !used
                        && is_large_op(o.char)
                        && is_large_op(sign.char)
                        && o.b[2] < sign.b[0]
                        && (m[1] - at[1]).abs() < u * 0.2
                        && inside(m)
                    || !used
                        && is_large_op(o.char)
                        && !is_large_op(sign.char)
                        && o.b[2] < sign.b[0]
                        && o.b[1] < sign.at[1]
                        && o.b[3] > sign.at[1] - u * 0.3
                        && inside(m)
            });
            if passed {
                doubt += 8.0;
            }
        }
        doubt
    }
}

impl Model {
    pub(super) fn read(bytes: &[u8]) -> Option<Model> {
        let mut r = Reader(bytes);
        if r.take(4)? != b"WMR1" {
            return None;
        }
        let head: Vec<usize> = r.take(16)?.as_chunks::<2>().0.iter().map(|b| u16::from_le_bytes(*b) as usize).collect();
        let [vocab, width, heads, enc, dec, tag_width, layers, _] = head[..] else { return None };
        // A damaged file says anything.
        let sound = (1..=512).contains(&width) && (1..=512).contains(&tag_width) && (1..=16).contains(&heads) && width % heads == 0;
        if !sound || vocab < 3 || enc > 16 || dec == 0 || dec > 16 || layers > STEPS.len() {
            return None;
        }
        let mut text = || -> Option<String> {
            let n = u32::from_le_bytes(r.take(4)?.try_into().ok()?) as usize;
            String::from_utf8(r.take(n)?.to_vec()).ok()
        };
        let chars = text()?.split('\n').enumerate().filter_map(|(i, c)| Some((c.chars().next()?, i + 2))).filter(|c| c.1 < vocab).collect();
        let codes = text()?;
        let slanted = codes.lines().filter_map(|l| l.strip_suffix("\ti\tx")).map(str::to_string).collect();
        let codes = codes
            .lines()
            .filter_map(|l| {
                let mut l = l.split('\t');
                let (font, code, says) = (l.next()?, l.next()?.parse().ok()?, l.next()?);
                let c = says.chars().next()?;
                Some(((font.to_string(), code), (c, variant_of(&says[c.len_utf8()..]))))
            })
            .collect();
        let joins = text()?
            .lines()
            .filter_map(|l| l.split_once('\t').and_then(|(a, b)| Some((a.chars().collect::<Vec<char>>(), b.chars().next()?))))
            .filter(|(a, _)| a.len() > 1)
            .collect();
        let w = width;
        let model = Model {
            chars,
            codes,
            slanted,
            joins,
            tag_class: r.rows(vocab, tag_width)?,
            tag_in: r.linear(TAGS, tag_width)?,
            tag: (0..layers)
                .map(|_| Some((r.norm(tag_width)?, r.linear(5, tag_width)?, r.linear(tag_width, tag_width)?)))
                .collect::<Option<_>>()?,
            tag_out: r.linear(tag_width, 3)?,
            tag_width,
            width,
            heads,
            class: r.rows(vocab, w)?,
            inp: r.linear(FEATS, w)?,
            rel1: r.linear(PAIRS, 32)?,
            rel2: r.linear(32, heads)?,
            enc: (0..enc)
                .map(|_| {
                    Some(Encoder {
                        n1: r.norm(w)?,
                        a: Attend::read(&mut r, w)?,
                        n2: r.norm(w)?,
                        up: r.linear(w, 3 * w)?,
                        down: r.linear(3 * w, w)?,
                    })
                })
                .collect::<Option<_>>()?,
            ne: r.norm(w)?,
            word: r.rows(POINT, w)?,
            point: r.linear(w, w)?,
            near: r.linear(PAIRS, heads)?,
            ago: r.floats(heads * 32)?,
            dec: (0..dec)
                .map(|_| {
                    Some(Decoder {
                        n1: r.norm(w)?,
                        a: Attend::read(&mut r, w)?,
                        n2: r.norm(w)?,
                        c: Attend::read(&mut r, w)?,
                        n3: r.norm(w)?,
                        up: r.linear(w, 3 * w)?,
                        down: r.linear(3 * w, w)?,
                    })
                })
                .collect::<Option<_>>()?,
            nd: r.norm(w)?,
            say: r.linear(w, POINT)?,
            want: r.linear(w, w)?,
        };
        r.0.is_empty().then_some(model)
    }

    /// A character of `font`, drawn in box `b` and standing at `at`.
    #[allow(clippy::too_many_arguments)]
    pub(super) fn glyph(&self, font: &str, code: u32, b: [f32; 4], at: [f32; 2], size: f32, italic: bool, bold: bool) -> Glyph {
        let family = family(font);
        let math = is_math_font(font);
        let known = self.codes.get(&(family.clone(), code)).copied().or_else(|| numbered(&family, code));
        let (char, mut variant) = known.unwrap_or_else(|| plain(code));
        // (Those stand for formulas and fields. A font's own say nothing.)
        let char = if char as u32 >= FIRST { '\u{FFFD}' } else { char };
        if variant.is_none() && char.is_alphabetic() {
            // Capital Greek letters stand upright in them.
            let italic = italic || self.slanted.contains(&family) && !('Α'..='Ω').contains(&char);
            variant = match (italic, bold) {
                (true, true) => Some(Variant::BoldItalic),
                (true, false) => Some(Variant::Italic),
                (false, true) => Some(Variant::Bold),
                _ => None,
            };
        }
        Glyph { b, at, size, class: self.chars.get(&char).copied().unwrap_or(UNKNOWN), char, variant, plain: !math }
    }

    /// For each character in the order they're drawn: 0 for text, 1 for the start of a formula and 2 for more of it.
    pub(super) fn tag(&self, g: &[Glyph], fonts: &[&str]) -> Vec<u8> {
        let n = g.len();
        if n == 0 {
            return Vec::new();
        }
        let half = |s: f32| (s * 2.0).round() as i32;
        let mut count: HashMap<(&str, i32), usize> = HashMap::new();
        for (g, f) in g.iter().zip(fonts) {
            *count.entry((f, half(g.size))).or_default() += 1;
        }
        let (&(body, twice), _) = count.iter().max_by_key(|(k, n)| (**n, k.1, k.0)).unwrap();
        let body_size = (twice as f32 / 2.0).max(0.5);
        let looks: HashMap<&str, [f32; 4]> = fonts
            .iter()
            .map(|f| {
                let low = f.to_lowercase();
                let end = f.trim_end_matches(|c: char| c.is_ascii_digit());
                let italic = ["ital", "obli", "-it", "slant", "cmti", "sfti"].iter().any(|s| low.contains(s))
                    || end.ends_with("MI")
                    || end.ends_with("mi");
                let bold = ["bold", "medi", "cmbx", "sfbx", "-bd", "demi"].iter().any(|s| low.contains(s));
                (*f, [*f == body, italic, bold, is_math_font(f)].map(|v| v as u8 as f32))
            })
            .collect();
        let w = self.tag_width;
        let mut x = Vec::with_capacity(n * TAGS);
        for (i, a) in g.iter().enumerate() {
            let size = a.size.max(0.5);
            let (dx, dy) = i.checked_sub(1).map_or((0.0, 0.0), |p| ((a.at[0] - g[p].b[2]) / size, (a.at[1] - g[p].at[1]) / size));
            x.extend([dx.clamp(-3.0, 3.0), dy.clamp(-3.0, 3.0), size / body_size - 1.0]);
            x.extend(looks[fonts[i]]);
            x.push(((a.b[2] - a.b[0]) / size).clamp(0.0, 3.0));
        }
        let mut h = self.tag_in.run(&x);
        for (row, g) in h.chunks_exact_mut(w).zip(g) {
            add(row, &self.tag_class[g.class * w..][..w]);
        }
        for ((norm, conv, mix), step) in self.tag.iter().zip(STEPS) {
            // Each number of a character is mixed with the same one of those around it.
            let from = norm.run(&h);
            let mut y = Vec::with_capacity(n * w);
            for i in 0..n {
                let at = y.len();
                y.extend_from_slice(&conv.b);
                let out = &mut y[at..];
                for (k, by) in conv.w.chunks_exact(w).enumerate() {
                    let Some(j) = (i + k * step).checked_sub(2 * step).filter(|j| *j < n) else { continue };
                    out.iter_mut().zip(by.iter().zip(&from[j * w..][..w])).for_each(|(o, (a, b))| *o += a * b);
                }
            }
            relu(&mut y);
            add(&mut h, &mix.run(&y));
        }
        let top = |v: &[f32]| (0..3).max_by(|a, b| v[*a].total_cmp(&v[*b])).unwrap() as u8;
        self.tag_out.run(&h).as_chunks::<3>().0.iter().map(|s| top(s)).collect()
    }

    /// Reads one formula, from its symbols and the lines among them.
    pub(super) fn formula(&self, g: &[Glyph]) -> Option<Node> {
        if g.is_empty() || g.len() > MOST {
            return None;
        }
        let mut order: Vec<usize> = (0..g.len()).collect();
        order.sort_by(|a, b| g[*a].b[0].total_cmp(&g[*b].b[0]).then(g[*a].b[1].total_cmp(&g[*b].b[1])));
        let g: Vec<Glyph> = order.iter().map(|i| g[*i]).collect();
        if let [one] = &g[..] {
            return (one.class != RULE).then(|| Node::Tok(symbol(one.char, one.variant)));
        }
        let written = self.write(&g)?;
        let mut at = 0;
        let node = self.sequence(&written, &mut at, &g);
        (at == written.len()).then_some(node)
    }

    /// The structure of a formula, as the numbers of words and symbols.
    fn write(&self, g: &[Glyph]) -> Option<Vec<usize>> {
        let (n, w, heads) = (g.len(), self.width, self.heads);
        let u = letter_size(g);
        let least = |k: usize| g.iter().map(|g| g.b[k]).fold(f32::MAX, f32::min);
        let most = |k: usize| g.iter().map(|g| g.b[k]).fold(f32::MIN, f32::max);
        let (start, end) = ([least(0), least(1)], [most(2), most(3)]);
        let mut x = Vec::with_capacity(n * FEATS);
        for a in g {
            let pos = [0, 1].map(|k| (a.b[k] + a.b[k + 2]) * 0.5);
            let ext = [0, 1].map(|k| (end[k] - start[k]).max(0.01));
            let from = x.len();
            x.extend([0, 1].map(|k| (a.b[k] - start[k]) / ext[k]));
            x.extend([0, 1].map(|k| (a.b[k + 2] - start[k]) / ext[k]));
            x.extend([0, 1].map(|k| (pos[k] - start[k]) / u * 0.05));
            x.extend([0, 1].map(|k| (end[k] - pos[k]) / u * 0.05));
            x.extend([0, 1].map(|k| ((a.b[k + 2] - a.b[k]).max(0.0) / u).ln_1p()));
            x.extend([0, 1].map(|k| (a.at[k] - pos[k]) / u));
            x.extend([a.size / u, (a.size > 0.0) as u8 as f32]);
            x[from..].iter_mut().for_each(|v| *v = v.clamp(-4.0, 4.0));
        }
        let mut z = self.inp.run(&x);
        for (row, g) in z.chunks_exact_mut(w).zip(g) {
            add(row, &self.class[g.class * w..][..w]);
        }
        let mut rel = vec![vec![0.0f32; n * n]; heads];
        let mut pairs = vec![0.0; PAIRS * n];
        let look = |i: usize, pairs: &mut [f32]| pairs.as_chunks_mut::<PAIRS>().0.iter_mut().zip(g).for_each(|(p, b)| pair(&g[i], b, u, p));
        for i in 0..n {
            look(i, &mut pairs);
            let mut mid = self.rel1.run(&pairs);
            relu(&mut mid);
            for (j, row) in self.rel2.run(&mid).chunks_exact(heads).enumerate() {
                row.iter().enumerate().for_each(|(h, v)| rel[h][i * n + j] = *v);
            }
        }
        for l in &self.enc {
            let y = l.n1.run(&z);
            let m = l.a.remember(&y);
            add(&mut z, &l.a.look(&y, &m, heads, &|i, h, p| p.copy_from_slice(&rel[h][i * n..][..n])));
            feed(&mut z, &l.n2, &l.up, &l.down);
        }
        let page = self.ne.run(&z);
        let points = self.point.run(&page);
        let cross: Vec<Memory> = self.dec.iter().map(|l| l.c.remember(&page)).collect();

        let mut past: Vec<Vec<f32>> = vec![Vec::new(); self.dec.len()];
        let mut grammar = Grammar { open: vec![(W::Bos, 0, 0)], used: vec![false; n], lines: vec![(None, None)] };
        let (mut out, mut last, mut now) = (Vec::new(), None, 0usize);
        // Where the last symbol is, for looking around it.
        let mut around = vec![0.0f32; n * heads];
        for _ in 0..3 * n + 24 {
            let mut x = if now < POINT { self.word[now * w..][..w].to_vec() } else { points[(now - POINT) * w..][..w].to_vec() };
            if last != (now >= POINT).then_some(now) && now >= POINT {
                last = Some(now);
                look(now - POINT, &mut pairs);
                around = self.near.run(&pairs);
            }
            for ((l, past), cross) in self.dec.iter().zip(&mut past).zip(&cross) {
                let y = l.n1.run(&x);
                l.a.keep(&y, past);
                let ago = |i: usize| if i < 16 { i } else { (16 + ((i as f32 / 16.0).log2() * 4.0) as usize).min(31) };
                add(&mut x, &l.a.recall(&y, past, heads, &|h, i| self.ago[h * 32 + ago(i)]));
                let y = l.n2.run(&x);
                add(&mut x, &l.c.look(&y, cross, heads, &|_, h, p| p.iter_mut().enumerate().for_each(|(j, p)| *p = around[j * heads + h])));
                feed(&mut x, &l.n3, &l.up, &l.down);
            }
            let x = self.nd.run(&x);
            let mut scores = self.say.run(&x);
            let want = self.want.run(&x);
            let k = 1.0 / (w as f32).sqrt();
            for j in 0..n {
                let dot: f32 = want.iter().zip(&points[j * w..]).map(|(a, b)| a * b).sum();
                scores.push(dot * k + around[j * heads..][..heads].iter().sum::<f32>() / heads as f32);
            }
            for (j, score) in scores[POINT..].iter_mut().enumerate().filter(|(j, _)| !grammar.used[*j]) {
                *score -= grammar.doubt(j, g, u);
            }
            if grammar.sum_next(g, u) {
                [W::Frac, W::Stack, W::Root, W::Cover].iter().for_each(|w| scores[*w as usize] -= 8.0);
            }
            now = (0..scores.len()).filter(|i| grammar.allows(*i, g)).max_by(|a, b| scores[*a].total_cmp(&scores[*b]))?;
            if WORDS.get(now) == Some(&W::Eos) {
                return Some(out);
            }
            grammar.write(now, g);
            out.push(now);
        }
        None
    }

    /// Builds what's written up to the end of a part, which it stops at.
    fn sequence(&self, s: &[usize], at: &mut usize, g: &[Glyph]) -> Node {
        // What's been written, with the symbols of what's still only symbols.
        let mut parts: Vec<Part> = Vec::new();
        while let Some(&w) = s.get(*at) {
            if w >= POINT {
                *at += 1;
                parts.push(Part::Symbol(g[w - POINT]));
                continue;
            }
            let word = WORDS[w];
            if matches!(word, W::End | W::Sep | W::Row | W::Cell | W::Eos) {
                break;
            }
            *at += 1;
            let point = |at: &mut usize| {
                let p = s.get(*at).filter(|w| **w >= POINT).map(|w| g[w - POINT]);
                *at += p.is_some() as usize;
                p
            };
            let made = match word {
                W::Frac | W::Stack => {
                    if word == W::Frac {
                        point(at);
                    }
                    let num = self.sequence(s, at, g);
                    *at += 1;
                    let den = self.sequence(s, at, g);
                    let rule = (word == W::Stack).then_some(0.0);
                    Node::Frac { num: Box::new(num), den: Box::new(den), rule, style: None, open: None, close: None }
                }
                W::Root => {
                    point(at);
                    while s
                        .get(*at)
                        .is_some_and(|w| *w >= POINT && matches!(g[w - POINT], Glyph { class: RULE, .. } | Glyph { char: '√', .. }))
                    {
                        *at += 1;
                    }
                    let index = self.sequence(s, at, g);
                    *at += 1;
                    let body = self.sequence(s, at, g);
                    Node::Root { body: Box::new(body), index: (!matches!(&index, Node::Row(v) if v.is_empty())).then(|| Box::new(index)) }
                }
                W::Cover => {
                    let mut signs = Vec::new();
                    while let Some(p) = point(at) {
                        signs.push(p);
                    }
                    *at += 1;
                    let from = *at;
                    let body = Box::new(self.sequence(s, at, g));
                    let middle =
                        |v: &mut dyn Iterator<Item = &Glyph>| super::median(v.map(|g| ((g.b[1] + g.b[3]) / 2.0) as f64)).unwrap_or(0.0);
                    let over =
                        middle(&mut signs.iter()) <= middle(&mut s[from..*at].iter().filter(|w| **w >= POINT).map(|w| &g[w - POINT]));
                    let sign = signs.iter().find(|s| s.class != RULE);
                    match sign {
                        None => Node::Bar { base: body, over },
                        Some(s) => {
                            let wide = signs.iter().map(|s| s.b[2]).fold(f32::MIN, f32::max)
                                - signs.iter().map(|s| s.b[0]).fold(f32::MAX, f32::min);
                            let stretchy = signs.len() > 1 || matches!(s.char, '⏞' | '⏟') || wide > s.size * 0.62;
                            let accent = match s.char {
                                '⏞' | '⏟' if over => '⏞',
                                '⏞' | '⏟' => '⏟',
                                c => c,
                            };
                            Node::Accent { base: body, accent, over, stretchy }
                        }
                    }
                }
                W::Group => self.sequence(s, at, g),
                W::Table => {
                    let mut rows = vec![vec![]];
                    loop {
                        let cell = self.sequence(s, at, g);
                        rows.last_mut().unwrap().push(cell);
                        match s.get(*at).map(|w| WORDS.get(*w)) {
                            Some(Some(W::Row)) => rows.push(vec![]),
                            Some(Some(W::Cell)) => {}
                            _ => break,
                        }
                        *at += 1;
                    }
                    let single = rows.iter().all(|r| r.len() == 1);
                    Node::Table {
                        rows,
                        kind: if single { TableKind::Align } else { TableKind::Matrix },
                        align: vec![if single { ColAlign::Left } else { ColAlign::Center }],
                        col_lines: vec![],
                        row_lines: vec![],
                        tags: vec![],
                        open: None,
                        close: None,
                        row_gap: 0.0,
                    }
                }
                W::Sub | W::Sup | W::Under | W::Over => {
                    let script = Box::new(self.sequence(s, at, g));
                    *at += 1;
                    self.attach(&mut parts, word, script);
                    continue;
                }
                _ => Node::Row(vec![]),
            };
            *at += 1;
            parts.push(Part::Made(made));
        }
        self.settle(parts)
    }

    /// Hangs a script on the last thing before it: a whole number or name, or one symbol.
    fn attach(&self, parts: &mut Vec<Part>, word: W, script: Box<Node>) {
        // A brace's label is in the middle of it.
        let word = match (parts.last(), word) {
            (Some(Part::Made(Node::Accent { accent: '⏟', over: false, .. })), W::Sub) => W::Under,
            (Some(Part::Made(Node::Accent { accent: '⏞', over: true, .. })), W::Sup) => W::Over,
            _ => word,
        };
        if let Some(Part::Scripts(have)) = parts.last_mut() {
            have.push((word, script));
        } else {
            parts.push(Part::Scripts(vec![(word, script)]));
        }
    }

    /// Joins symbols drawn in pieces, digits and names, and hangs scripts and fences on what they belong to.
    fn settle(&self, parts: Vec<Part>) -> Node {
        let mut out: Vec<Node> = Vec::new();
        let mut from = 0;
        while from < parts.len() {
            match &parts[from] {
                Part::Symbol(_) => {
                    let run: Vec<Glyph> =
                        parts[from..].iter().map_while(|p| if let Part::Symbol(g) = p { Some(*g) } else { None }).collect();
                    from += run.len();
                    self.symbols(&run, &mut out);
                }
                Part::Made(n) => {
                    out.push(n.clone());
                    from += 1;
                }
                Part::Scripts(scripts) => {
                    from += 1;
                    let Some(base) = out.pop() else { continue };
                    out.push(with_scripts(base, scripts));
                }
            }
        }
        fence(&mut out);
        Node::row(out)
    }

    fn symbols(&self, run: &[Glyph], out: &mut Vec<Node>) {
        let mut i = 0;
        while i < run.len() {
            let g = &run[i];
            // One tall sign in pieces on top of each other.
            let mut n = 1;
            while i + n < run.len()
                && run[i + n].char == g.char
                && is_tall(g.char)
                && (run[i + n].b[0] - g.b[0]).abs() < g.size * 0.3
                && run[i + n].b[1] > run[i + n - 1].b[1] + 0.1
            {
                n += 1;
            }
            if n > 1 {
                out.push(Node::Tok(Token::op(g.char, operator_class(g.char))));
                i += n;
                continue;
            }
            let join = self.joins.iter().find(|(from, _)| {
                run[i..].len() >= from.len() && run[i..].iter().zip(from).all(|(g, c)| g.char == *c) && close(&run[i..i + from.len()])
            });
            if let Some((from, to)) = join {
                out.push(Node::Tok(symbol(*to, g.variant.filter(|_| to.is_alphabetic()))));
                i += from.len();
                continue;
            }
            let along = |f: &dyn Fn(&Glyph) -> bool| {
                run[i..].windows(2).take_while(|w| f(&w[1]) && w[1].b[0] - w[0].b[2] < w[0].size * 0.22).count() + 1
            };
            let digit = |g: &Glyph| g.char.is_ascii_digit();
            if digit(g) {
                let mut n = along(&|g| digit(g) || g.char == '.' && g.variant.is_none());
                if run[i + n - 1].char == '.' {
                    n -= 1;
                }
                let text: String = run[i..i + n].iter().map(|g| g.char).collect();
                out.push(Node::Tok(Token::new(
                    text,
                    TokKind::Number,
                    g.variant.filter(|v| *v == Variant::Bold).unwrap_or(Variant::Normal),
                    Class::Ord,
                )));
                i += n;
                continue;
            }
            let upright = |g: &Glyph| g.char.is_ascii_alphabetic() && g.variant.is_none();
            if upright(g) {
                let n = along(&upright);
                let text: String = run[i..i + n].iter().map(|g| g.char).collect();
                let class = if FUNCTIONS.contains(&text.as_str()) { Class::Op } else { Class::Ord };
                out.push(Node::Tok(Token::new(text, TokKind::Ident, Variant::Normal, class)));
                i += n;
                continue;
            }
            out.push(Node::Tok(symbol(g.char, g.variant)));
            i += 1;
        }
    }
}

enum Part {
    Symbol(Glyph),
    Made(Node),
    Scripts(Vec<(W, Box<Node>)>),
}

const FUNCTIONS: [&str; 34] = [
    "sin", "cos", "tan", "cot", "sec", "csc", "arcsin", "arccos", "arctan", "sinh", "cosh", "tanh", "coth", "log", "ln", "lg", "exp",
    "lim", "liminf", "limsup", "max", "min", "sup", "inf", "det", "gcd", "deg", "dim", "ker", "arg", "hom", "Pr", "argmax", "argmin",
];

fn is_tall(c: char) -> bool {
    matches!(c, '(' | ')' | '[' | ']' | '{' | '}' | '|' | '‖' | '∥' | '⌊' | '⌋' | '⌈' | '⌉' | '⟨' | '⟩' | '√' | '∣')
}

/// Whether symbols follow each other without a gap.
fn close(run: &[Glyph]) -> bool {
    run.windows(2).all(|w| w[1].b[0] - w[0].b[2] < w[0].size * if w[0].char == '.' || w[0].char == '⋅' { 0.5 } else { 0.1 })
}

fn symbol(c: char, variant: Option<Variant>) -> Token {
    if c.is_alphabetic() || matches!(c, '∞' | '∂' | '∇' | '∅' | '℘' | '′' | '⊤' | '∀' | '∃' | 'ℵ' | '…' | '⋯' | '⋮' | '⋱')
    {
        return Token::new(c, TokKind::Ident, variant.unwrap_or(Variant::Normal), Class::Ord);
    }
    let mut t = Token::op(c, if is_large_op(c) { Class::Op } else { operator_class(c) });
    t.large = is_large_op(c);
    t
}

fn with_scripts(base: Node, scripts: &[(W, Box<Node>)]) -> Node {
    let mut found: [Option<Box<Node>>; 4] = Default::default();
    for (w, n) in scripts {
        let k = [W::Sub, W::Sup, W::Under, W::Over].iter().position(|x| x == w).unwrap_or(0);
        found[k] = Some(match found[k].take() {
            Some(have) => Box::new(Node::row(vec![*have, (**n).clone()])),
            None => n.clone(),
        });
    }
    let [sub, sup, under, over] = found;
    let mut node = base;
    if sub.is_some() || sup.is_some() {
        node = Node::Scripts { base: Box::new(node), sub, sup, limits: Limits::Auto };
    }
    if under.is_some() || over.is_some() {
        node = Node::UnderOver { base: Box::new(node), under, over };
    }
    node
}

fn delimiter(n: &Node) -> Option<char> {
    match n {
        Node::Tok(t) if t.kind == TokKind::Operator => t.text.chars().next().filter(|c| is_tall(*c)),
        _ => None,
    }
}

/// Whether something is higher than a line of letters, so a fence around it should grow.
fn is_high(n: &Node) -> bool {
    match n {
        Node::Frac { .. } | Node::Table { .. } | Node::UnderOver { .. } => true,
        Node::Row(v) => v.iter().any(is_high),
        Node::Scripts { base, .. } => is_high(base),
        Node::Tok(t) => t.large,
        Node::Root { body, .. } | Node::Accent { base: body, .. } | Node::Bar { base: body, .. } => is_high(body),
        Node::Fenced { .. } => true,
        _ => false,
    }
}

/// Makes fences that grow of the ones around something high.
fn fence(nodes: &mut Vec<Node>) {
    let mate = |c: char| match c {
        '(' => Some(')'),
        '[' => Some(']'),
        '{' => Some('}'),
        '⌊' => Some('⌋'),
        '⌈' => Some('⌉'),
        '⟨' => Some('⟩'),
        '|' | '∣' => Some('|'),
        '‖' | '∥' => Some('‖'),
        _ => None,
    };
    let same = |a: char, b: char| a == b || matches!((a, b), ('|', '∣') | ('‖', '∥'));
    let mut i = 0;
    while i < nodes.len() {
        let Some((open, shut)) = delimiter(&nodes[i]).and_then(|c| Some((c, mate(c)?))) else {
            i += 1;
            continue;
        };
        let mut depth = 0;
        let end = (i + 1..nodes.len()).find(|&j| {
            // The closing one can have scripts.
            let c = match &nodes[j] {
                Node::Scripts { base, .. } => delimiter(base),
                n => delimiter(n),
            };
            match c {
                Some(c) if same(shut, c) && depth == 0 => true,
                Some(c) if same(shut, c) => {
                    depth -= 1;
                    false
                }
                Some(c) if c == open => {
                    depth += 1;
                    false
                }
                _ => false,
            }
        });
        match end {
            Some(end) if nodes[i + 1..end].iter().any(is_high) => {
                let mut inner: Vec<Node> = nodes.drain(i..=end).collect();
                let last = inner.pop().unwrap();
                inner.remove(0);
                fence(&mut inner);
                let whole = Node::Fenced { open: Some(open), close: Some(shut), parts: vec![Node::row(inner)], seps: vec![] };
                let whole = match last {
                    Node::Scripts { sub, sup, limits, .. } => Node::Scripts { base: Box::new(whole), sub, sup, limits },
                    _ => whole,
                };
                nodes.insert(i, whole);
            }
            // A brace with nothing to close it, beside its cases.
            None if open == '{' && matches!(nodes.get(i + 1), Some(Node::Table { .. })) => {
                let table = nodes.remove(i + 1);
                nodes[i] = Node::Fenced { open: Some('{'), close: None, parts: vec![table], seps: vec![] };
            }
            _ => {}
        }
        i += 1;
    }
}

/// Whether a font's letters are all as wide, by its name.
fn is_typewriter(font: &str) -> bool {
    let low = font.to_lowercase();
    ["cmtt", "sftt", "lmmono", "nimbusmon", "courier", "consolas", "txtt", "mono", "typewriter"].iter().any(|s| low.contains(s))
}

/// Whether a font is one that only math is set in.
pub(super) fn is_math_font(font: &str) -> bool {
    let name = match font.split_once('+') {
        Some((tag, rest)) if tag.len() == 6 => rest,
        _ => font,
    };
    let kinds = |s: &str| ["MI", "SY", "EX", "BSY", "BMI", "FM", "RM", "SM"].iter().any(|k| s.starts_with(k));
    ["CM", "LM", "HFBR", "HFBB", "EU"].iter().any(|p| name.strip_prefix(p).is_some_and(kinds))
        || ["MT2MI", "MT2SY", "MT2EX", "MSAM", "MSBM", "rsfs", "StandardSym", "Symbol"].iter().any(|p| name.starts_with(p))
        || name.contains("Math")
        || ["MI", "mi", "sy", "ex", "SY", "EX"]
            .iter()
            .any(|k| name.rfind(k).is_some_and(|at| name[at + 2..].bytes().all(|b| b.is_ascii_alphabetic() || b == b'_')))
}

/// A formula read off the page.
pub(super) struct Equation {
    pub node: Node,
    /// On a line of its own.
    pub display: bool,
    pub size: f64,
    pub color: Option<Rgb>,
}

/// Stands for an equation in the text, which is laid out as if it were one character: the first of
/// Unicode's private characters that no font has.
const FIRST: u32 = 0xF0000;

/// How many formulas a document's text can hold. After that, they stay text.
const MOST_EQUATIONS: usize = 0xFFFE;

pub(super) fn stand_in(i: usize) -> char {
    char::from_u32(FIRST + i as u32).unwrap_or('\u{FFFD}')
}

pub(super) fn stands_for(c: char) -> Option<usize> {
    (FIRST..FIRST + MOST_EQUATIONS as u32).contains(&(c as u32)).then(|| (c as u32 - FIRST) as usize)
}

/// Finds the formulas of a page and puts a stand-in for each where its symbols were.
pub(super) fn find(model: &Model, page: &mut PageIn, out: &mut Vec<Equation>) {
    // (No page of text has as much as this: it would take minutes to read.)
    let Some(input) = page.glyphs.take().filter(|g| g.chars.len() <= 9 * 20_000 && page.rules.len() <= 10_000) else { return };
    let fonts: Vec<&str> = input.fonts.iter().map(String::as_str).collect();
    let looks: Vec<(bool, bool)> = fonts
        .iter()
        .map(|f| {
            let low = f.to_lowercase();
            (
                ["ital", "obli", "slant", "cmti", "sfti"].iter().any(|s| low.contains(s)),
                ["bold", "medi", "cmbx", "sfbx", "demi"].iter().any(|s| low.contains(s)),
            )
        })
        .collect();
    let mut glyphs = Vec::new();
    let mut names = Vec::new();
    for c in input.chars.as_chunks::<9>().0 {
        let font = (c[8] as usize).min(fonts.len().saturating_sub(1));
        let Some(name) = fonts.get(font) else { return };
        let v = c.map(|v| v as f32);
        glyphs.push(model.glyph(name, c[7] as u32, [v[0], v[1], v[2], v[3]], [v[4], v[5]], v[6].max(0.1), looks[font].0, looks[font].1));
        names.push(*name);
    }
    let mut tags = model.tag(&glyphs, &names);
    // Code has the signs of math, in letters that are all as wide.
    let typed: Vec<bool> = fonts.iter().map(|f| is_typewriter(f)).collect();
    for (tag, c) in tags.iter_mut().zip(input.chars.as_chunks::<9>().0) {
        if typed.get(c[8] as usize) == Some(&true) {
            *tag = 0;
        }
    }
    // A word is math or not as a whole.
    let mut i = 0;
    while i < glyphs.len() {
        let mut end = i + 1;
        while end < glyphs.len()
            && glyphs[end - 1].plain
            && glyphs[end].plain
            && names[end] == names[i]
            && glyphs[end].char.is_alphabetic()
            && glyphs[end - 1].char.is_alphabetic()
            && (glyphs[end].at[1] - glyphs[i].at[1]).abs() < 0.5
            && (-0.3..0.2).contains(&((glyphs[end].b[0] - glyphs[end - 1].b[2]) / glyphs[end].size))
        {
            end += 1;
        }
        if end - i >= 2 {
            let math = tags[i..end].iter().filter(|t| **t != 0).count();
            // One between formulas is text, unless it's a function's name or an index.
            let word: String = glyphs[i..end].iter().map(|g| g.char).collect();
            let size = glyphs[i].size;
            let level = |g: &Glyph| (g.at[1] - glyphs[i].at[1]).abs() < size * 0.1;
            let holds = glyphs.get(end).is_some_and(|g| g.b[0] - glyphs[end - 1].b[2] < size * 0.2 && (g.char == '(' || !level(g)));
            let index = i > 0 && tags[i - 1] != 0 && !level(&glyphs[i - 1]);
            // (In a bracket as high as two lines, it's one of the cases.)
            let middle = (glyphs[i].b[1] + glyphs[i].b[3]) * 0.5;
            let cases = (0..i).rev().take_while(|j| tags[*j] != 0).any(|j| {
                let g = &glyphs[j];
                is_tall(g.char) && g.b[3] - g.b[1] > size * 1.6 && g.b[1] < middle && g.b[3] > middle
            });
            let between = glyphs[i].variant.is_none()
                && !holds
                && !index
                && !cases
                && !FUNCTIONS.contains(&word.as_str())
                && !page.rules.iter().any(|r| {
                    // (Over or under a fraction's line, it's part of that.)
                    r.w > r.h
                        && r.w < 260.0
                        && r.x <= glyphs[i].b[0] as f64
                        && r.x + r.w >= glyphs[end - 1].b[2] as f64
                        && (r.y - glyphs[i].at[1] as f64).abs() < size as f64 * 1.3
                });
            if math * 2 <= end - i || between {
                if tags.get(end) == Some(&2) {
                    tags[end] = 1;
                }
                tags[i..end].fill(0);
            } else {
                tags[i..end].iter_mut().filter(|t| **t == 0).for_each(|t| *t = 2);
            }
        }
        i = end;
    }
    // A formula's number at the end of its line isn't in it.
    for end in 0..glyphs.len() {
        let last = tags[end] != 0 && tags.get(end + 1).is_none_or(|t| *t != 2);
        if !last || glyphs[end].char != ')' {
            continue;
        }
        let from = (end.saturating_sub(8)..end).rev().take_while(|i| tags[*i] != 0).find(|i| glyphs[*i].char == '(');
        let Some(from) = from.filter(|f| *f > 0 && tags[*f - 1] != 0) else { continue };
        let inner = &glyphs[from + 1..end];
        let size = glyphs[end].size;
        let far = glyphs[from].b[0]
            - glyphs[..from]
                .iter()
                .rev()
                .take(24)
                .filter(|g| (g.at[1] - glyphs[end].at[1]).abs() < size * 3.0)
                .map(|g| g.b[2])
                .fold(0.0, f32::max)
            > size * 1.4;
        if far
            && !inner.is_empty()
            && inner.iter().all(|g| g.char.is_ascii_digit() || g.char == '.' || g.char.is_ascii_alphabetic() && g.plain)
        {
            tags[from..=end].fill(0);
        }
    }
    // Which formula each character is in.
    let mut of: Vec<Option<usize>> = vec![None; glyphs.len()];
    let mut groups: Vec<Vec<usize>> = Vec::new();
    for (i, tag) in tags.iter().enumerate() {
        if *tag == 0 {
            continue;
        }
        // What's under a fraction's line goes with what's over it.
        let under = |i: usize| {
            let (b, u) = (&glyphs[i], glyphs[i].size);
            let back = b.b[0] < glyphs[i - 1].b[2] - u * 0.3 && b.b[1] > glyphs[i - 1].at[1];
            back && page.rules.iter().any(|r| {
                let (x, y) = (r.x as f32, (r.y + r.h * 0.5) as f32);
                let over = |g: &Glyph| (g.b[0] + g.b[2]) * 0.5 > x - u * 0.2 && (g.b[0] + g.b[2]) * 0.5 < x + r.w as f32 + u * 0.2;
                r.w > r.h * 1.5
                    && over(b)
                    && over(&glyphs[i - 1])
                    && y < b.b[1] + u * 0.1
                    && b.b[1] - y < u
                    && y > glyphs[i - 1].at[1] - u * 0.1
                    && y - glyphs[i - 1].at[1] < u
            })
        };
        let goes_on = i > 0 && tags[i - 1] != 0 && (*tag == 2 || under(i));
        // Cells of a table side by side: a line between them, or a gap over or under one across them.
        let parted = goes_on && {
            let (a, b) = (&glyphs[i - 1], &glyphs[i]);
            let (from, to, y) = (a.b[2] as f64, b.b[0] as f64, (b.b[1] + b.b[3]) as f64 / 2.0);
            let wide = to - from > b.size as f64 * 0.8;
            to > from
                && page.rules.iter().any(|r| {
                    let wall = r.h > r.w && r.h > b.size as f64 && r.x > from - 1.0 && r.x < to + 1.0 && r.y < y && r.y + r.h > y;
                    let across = r.w > r.h * 8.0 && r.x < from - b.size as f64 && r.x + r.w > to + b.size as f64;
                    wall || wide && across && (r.y - b.at[1] as f64).abs() < b.size as f64 * 1.6
                })
        };
        let near = goes_on && !parted && {
            // One that goes on on the text's next line is another formula there.
            let (a, b) = (&glyphs[i - 1], &glyphs[i]);
            let back = b.b[0] < glyphs[groups.last().unwrap()[0]].b[0] - b.size * 2.0;
            let below = b.at[1] > a.at[1] + a.size.max(b.size) * 0.9;
            // Formulas one under the other, clear of each other, are one each: their numbers go beside them.
            let clear = || {
                let first = groups.last().unwrap()[0];
                let end = (i + 1..glyphs.len()).find(|j| tags[*j] != 2).unwrap_or(glyphs.len());
                let bottom = glyphs[first..i].iter().map(|g| g.b[3]).fold(f32::MIN, f32::max);
                let top = glyphs[i..end].iter().map(|g| g.b[1]).fold(f32::MAX, f32::min);
                let size = glyphs[first..end].iter().map(|g| g.size).fold(0.0, f32::max);
                b.b[0] < a.b[0] && top - bottom > size * 0.55
            };
            under(i) || !(back && below && shares_line(&glyphs, &tags, i) || clear())
        };
        if !near {
            groups.push(Vec::new());
        }
        groups.last_mut().unwrap().push(i);
        of[i] = Some(groups.len() - 1);
    }
    let mut taken = vec![false; page.rules.len()];
    let mut made: Vec<Option<(usize, Found)>> = Vec::with_capacity(groups.len());
    for group in &groups {
        let own: Vec<Glyph> = group.iter().map(|i| glyphs[*i]).collect();
        let simple = own.iter().all(|g| g.plain && (g.char.is_ascii_digit() || matches!(g.char, '.' | ',' | '%' | '-')));
        let letter = own.len() == 1 && own[0].char.is_ascii_alphabetic() && matches!(own[0].variant, Some(Variant::Italic) | None);
        let word = own.len() >= 2 && own.iter().all(|g| g.plain && g.char.is_ascii_alphabetic());
        if simple || word || letter && own[0].plain || out.len() >= MOST_EQUATIONS {
            made.push(None);
            continue;
        }
        let around = own.iter().fold([f32::MAX, f32::MAX, f32::MIN, f32::MIN], |a, g| {
            [a[0].min(g.b[0]), a[1].min(g.b[1]), a[2].max(g.b[2]), a[3].max(g.b[3])]
        });
        // The size of its letters on the line, not of its indices.
        let u = own.iter().filter(|g| !is_tall(g.char) && !is_large_op(g.char)).map(|g| g.size).fold(0.0, f32::max);
        let u = if u > 0.0 { u } else { letter_size(&own) };
        // The text beside it stands as far off as its letters' own margins.
        let mut reach = around;
        let beside = |i: Option<usize>| i.and_then(|i| glyphs.get(i)).filter(|g| (g.at[1] - own[0].at[1]).abs() < u * 0.6);
        if let Some(next) = beside(group.last().map(|i| i + 1)).filter(|g| (0.0..u * 0.2).contains(&(g.b[0] - around[2]))) {
            reach[2] = next.b[0];
        }
        if let Some(last) = beside(group[0].checked_sub(1)).filter(|g| (0.0..u * 0.2).contains(&(around[0] - g.b[2]))) {
            reach[0] = last.b[2];
        }
        let mut lines = Vec::new();
        let mut whole = own.clone();
        for (r, rule) in page.rules.iter().enumerate().filter(|(r, _)| !taken[*r]) {
            let b = [rule.x as f32, rule.y as f32, (rule.x + rule.w) as f32, (rule.y + rule.h) as f32];
            let level = rule.w > rule.h * 1.5;
            if level
                && b[0] >= around[0] - u * 0.4
                && b[2] <= around[2] + u * 0.4
                && b[1] >= around[1] - u * 0.45
                && b[3] <= around[3] + u * 0.45
                && whole.len() < MOST
            {
                lines.push(r);
                whole.push(Glyph { b, at: [b[0], (b[1] + b[3]) / 2.0], class: RULE, char: '—', ..Default::default() });
            }
        }
        let node = model.formula(&whole).or_else(|| model.formula(&own)).unwrap_or_else(|| {
            // Too long to read: its symbols in order.
            Node::row(own.iter().map(|g| Node::Tok(symbol(g.char, g.variant))).collect())
        });
        lines.iter().for_each(|r| taken[*r] = true);
        // It stands on the line its first letters of full size stand on.
        let full = own.iter().filter(|g| g.size > u * 0.85 && !is_large_op(g.char) && !is_tall(g.char));
        // An equals sign is on it wherever most letters are, over and under a fraction's line.
        let sign = own.iter().filter(|g| g.size > u * 0.85 && "=<>≤≥≈≡∼≃≪≫→←↔⇒⇔∈⊂⊆∝".contains(g.char)).map(|g| g.at[1] as f64);
        let line = whole.iter().filter(|r| r.class == RULE && r.b[2] - r.b[0] > (around[2] - around[0]) * 0.5).map(|r| r.b[3]);
        let fraction =
            line.filter(|y| own.iter().any(|g| g.at[1] < *y) && own.iter().any(|g| g.b[1] >= *y - 0.1)).map(|y| (y + u * 0.25) as f64);
        let baseline = super::median(sign).or_else(|| super::median(fraction)).or_else(|| super::median(full.map(|g| g.at[1] as f64)));
        let baseline = baseline.unwrap_or(own[0].at[1] as f64);
        let alone = !glyphs.iter().zip(&of).any(|(g, f)| {
            f.is_none() && g.b[0] < around[0] && around[0] - g.b[2] < u * 12.0 && (g.at[1] as f64 - baseline).abs() < u as f64 * 0.5
        }) && !glyphs.iter().zip(&of).any(|(g, f)| {
            f.is_none() && g.b[0] > around[2] && g.b[0] - around[2] < u * 2.0 && (g.at[1] as f64 - baseline).abs() < u as f64 * 0.5
        });
        let id = out.len();
        out.push(Equation { node, display: alone, size: u as f64, color: None });
        made.push(Some((id, Found { b: reach, baseline, size: u as f64, placed: false })));
    }
    let mut i = 0;
    page.rules.retain(|_| {
        i += 1;
        !taken[i - 1]
    });
    let fragments = std::mem::take(&mut page.fragments);
    for mut f in fragments {
        if f.spans.iter().all(|s| s.g.is_empty()) {
            page.fragments.push(f);
            continue;
        }
        let mut spans: Vec<SpanIn> = Vec::new();
        let mut only: Option<Found> = None;
        let mut text = false;
        // Spaces inside a formula go; those beside one stay.
        let mut held: Option<char> = None;
        for s in std::mem::take(&mut f.spans) {
            let g = s.g.clone();
            let mut open = false;
            for (c, at) in s.text.chars().zip(g.iter().copied().chain(std::iter::repeat(-1))) {
                let at = usize::try_from(at).ok().filter(|i| *i < glyphs.len());
                if let Some((id, found)) = at.and_then(|i| of[i]).and_then(|k| made[k].as_mut()) {
                    open = false;
                    let space = held.take();
                    if !found.placed {
                        found.placed = true;
                        if let (Some(space), Some(last)) = (space, spans.last_mut()) {
                            last.text.push(space);
                        }
                        out[*id].color = s.color.as_deref().and_then(Rgb::parse);
                        let b = found.b.map(|v| v as f64);
                        spans.push(SpanIn {
                            text: stand_in(*id).to_string(),
                            baseline: Some(found.baseline),
                            size: found.size,
                            x: Some(b[0]),
                            w: Some(b[2] - b[0]),
                            color: s.color.clone(),
                            ..Default::default()
                        });
                        only = Some(found.clone());
                    }
                    continue;
                }
                if c.is_whitespace() {
                    held = Some(c);
                    continue;
                }
                let b = at.map(|i| glyphs[i].b);
                if !open {
                    let mut new = SpanIn { text: String::new(), x: b.map(|b| b[0] as f64), w: Some(0.0), g: vec![], ..s.clone() };
                    new.x = new.x.or_else(|| spans.last().and_then(|p| Some(p.x? + p.w?))).or(s.x);
                    spans.push(new);
                    open = true;
                }
                text |= !c.is_whitespace();
                // (An index leaves a gap before what follows the formula that looks like a space.)
                let after = spans.len() >= 2
                    && spans[spans.len() - 1].text.is_empty()
                    && spans[spans.len() - 2].text.ends_with(|c| stands_for(c).is_some());
                if after && matches!(c, ',' | '.' | ';' | ':' | ')') {
                    held = None;
                }
                let new = spans.last_mut().unwrap();
                new.text.extend(held.take());
                // A sign that isn't in a formula is still what its font says it is.
                new.text.push(at.map(|i| &glyphs[i]).filter(|g| !g.plain).map_or(c, |g| g.char));
                if let (Some(b), Some(x)) = (b, new.x) {
                    new.x = Some(x.min(b[0] as f64));
                    new.w = Some((x + new.w.unwrap_or(0.0)).max(b[2] as f64) - x.min(b[0] as f64));
                }
            }
        }
        if spans.is_empty() || !text && only.is_none() {
            continue;
        }
        if let (false, Some(found)) = (text, &only) {
            // Laid out as a line of text would be, however high it is.
            f.baseline = found.baseline;
            f.size = found.size;
            f.y = (found.b[1] as f64).min(found.baseline - found.size * 0.8);
            f.h = (found.b[3] as f64).max(found.baseline + found.size * 0.2) - f.y;
        }
        if let (true, Some(found)) = (text, &only) {
            let (top, bottom) = (f.y.min(found.b[1] as f64), (f.y + f.h).max(found.b[3] as f64));
            // A tall sign can have been what its line was measured by. Its text is.
            let words =
                spans.iter().filter(|s| !s.text.contains(|c| stands_for(c).is_some())).max_by_key(|s| s.text.trim().chars().count());
            if let Some((baseline, size)) = words.and_then(|s| Some((s.baseline?, s.size))) {
                (f.baseline, f.size) = (baseline, size);
            }
            (f.y, f.h) = (top, bottom - top);
        }
        let left = spans.iter().filter_map(|s| s.x).fold(f64::MAX, f64::min);
        let right = spans.iter().filter_map(|s| Some(s.x? + s.w?)).fold(f64::MIN, f64::max);
        if right > left {
            f.x = left;
            f.w = right - left;
        }
        f.spans = spans;
        page.fragments.push(f);
    }
}

#[derive(Clone)]
struct Found {
    b: [f32; 4],
    baseline: f64,
    size: f64,
    placed: bool,
}

/// Whether there's text on the line character `i` stands on.
fn shares_line(g: &[Glyph], tags: &[u8], i: usize) -> bool {
    g.iter()
        .zip(tags)
        .any(|(o, t)| *t == 0 && (o.at[1] - g[i].at[1]).abs() < g[i].size * 0.3 && (o.b[0] - g[i].b[0]).abs() < g[i].size * 60.0)
}

/// Puts the equations where their stand-ins are.
pub(super) fn place(paragraph: &mut Paragraph, equations: &[Equation]) {
    let centered = paragraph.props.align == Some(Align::Center);
    let content = &mut paragraph.content;
    let has = |i: &Inline| matches!(i, Inline::Text(r) if r.text.chars().any(|c| stands_for(c).is_some()));
    if !content.iter().any(has) {
        return;
    }
    // On its own in the paragraph, but for a number or a full stop beside it.
    let alone = content.iter().all(|i| match i {
        Inline::Text(r) => r.text.chars().all(|c| c.is_whitespace() || stands_for(c).is_some()),
        _ => false,
    });
    for inline in std::mem::take(content) {
        let Inline::Text(run) = inline else {
            content.push(inline);
            continue;
        };
        let mut rest = String::new();
        for c in run.text.chars() {
            let Some(eq) = stands_for(c).and_then(|i| equations.get(i)) else {
                rest.push(c);
                continue;
            };
            if !rest.is_empty() {
                content.push(Inline::Text(Run { text: std::mem::take(&mut rest), ..run.clone() }));
            }
            let math = office_math::Math { root: eq.node.clone(), display: alone && eq.display, tag: None };
            let size = run.props.size.map_or(eq.size, |s| s.points());
            let color = eq.color.map_or(0, |c| (c.0 as u32) << 16 | (c.1 as u32) << 8 | c.2 as u32);
            let omml = office_math::omml::write(&math, office_math::OmmlTarget::Word, size, color);
            // Word puts a formula on its own in the middle unless told not to.
            let left =
                if math.display && !centered { "<m:oMathParaPr><m:jc m:val=\"left\"/></m:oMathParaPr><m:oMath>" } else { "<m:oMath>" };
            if let Ok(xml) = office_core::xml::parse_element(&omml.xml.replacen("<m:oMath>", left, 1)) {
                content.push(Inline::Raw { xml });
            }
        }
        if !rest.is_empty() {
            content.push(Inline::Text(Run { text: rest, ..run }));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A page LaTeX made, with formulas in its text and on lines of their own.
    #[test]
    fn formulas_become_equations_with_their_numbers_beside_them() {
        let model = include_bytes!("../../../../src/lib/mathModel.bin");
        let models = Models { math: Some(model), ..Default::default() };
        let bytes = pdf_document_to_docx_by_models(include_str!("math_test.json"), &[], models).unwrap();
        let doc = Compiler::new().with_layer(Words).read(&bytes, Some("out.docx")).unwrap();
        let lines: Vec<String> = office_word::paragraphs(&doc)
            .into_iter()
            .map(|p| {
                p.content
                    .iter()
                    .map(|i| match i {
                        Inline::Text(r) => r.text.clone(),
                        Inline::Raw { xml } => {
                            office_math::omml::read(xml).map_or(String::new(), |m| format!("${}$", office_math::omml::to_tex(&m)))
                        }
                        _ => String::new(),
                    })
                    .collect::<String>()
            })
            .filter(|t| !t.trim().is_empty())
            .collect();
        assert_eq!(lines, LINES);
    }

    #[test]
    fn a_fonts_private_characters_stand_for_nothing() {
        let model = Model::read(include_bytes!("../../../../src/lib/mathModel.bin")).unwrap();
        for code in [0xF0000, 0x100000, 0x10FFFD] {
            assert_eq!(model.glyph("CMMI10-Mono", code, [0.0; 4], [0.0; 2], 10.0, false, false).char, '\u{FFFD}');
        }
    }

    #[test]
    fn a_file_that_is_no_model_is_turned_down() {
        assert!(Model::read(b"WMR1").is_none());
        assert!(Model::read(&[0; 64]).is_none());
        let whole = include_bytes!("../../../../src/lib/mathModel.bin");
        assert!(Model::read(&whole[..whole.len() / 2]).is_none());
        // Every size in it made nothing, or as much as it can be.
        for at in (4..20).step_by(2) {
            for damage in [0, u16::MAX] {
                let mut bytes = whole.to_vec();
                bytes[at..at + 2].copy_from_slice(&damage.to_le_bytes());
                if let Some(model) = Model::read(&bytes) {
                    model.tag(&[Glyph::default(); 3], &["CMR10"; 3]);
                }
            }
        }
    }

    const LINES: &[&str] = &[
        "Energy is $E=mc^2$, and we may assume $\\int\\nolimits_Mdm=1$ for the different forms.",
        "$x=\\frac{-b\\pm\\sqrt{b^2-4ac}}{2a}$",
        "\t$\\sum_{i=1}^ni^2=\\frac{n(n+1)(2n+1)}{6}$\t(1)",
        "$q(x)=\\underset{L}{\\underbrace{f(x)}}+\\begin{pmatrix} a & b \\\\ c & d \\end{pmatrix}$",
    ];
}
