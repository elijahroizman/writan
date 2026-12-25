//! Number formats: how Excel shows a cell's value, from format codes like `#,##0.00`,
//! `0%`, `d-mmm-yy` and `[Red](#,##0);0`. Formatting follows Excel's US English rules: a dot
//! for decimals and a comma between thousands. Month and day names are in the language the format
//! names (`[$-407]`), else English.

use std::cell::RefCell;
use std::collections::HashMap;
use std::rc::Rc;

use crate::model::Value;

use super::dates::{from_serial, DateSystem};
use super::names::{self, Names};

/// The format codes behind Excel's built-in format numbers (US English). Numbers not listed
/// are East Asian formats, shown as General here.
pub fn builtin(id: u32) -> Option<&'static str> {
    Some(match id {
        0 => "General",
        1 => "0",
        2 => "0.00",
        3 => "#,##0",
        4 => "#,##0.00",
        5 => "\"$\"#,##0_);\\(\"$\"#,##0\\)",
        6 => "\"$\"#,##0_);[Red]\\(\"$\"#,##0\\)",
        7 => "\"$\"#,##0.00_);\\(\"$\"#,##0.00\\)",
        8 => "\"$\"#,##0.00_);[Red]\\(\"$\"#,##0.00\\)",
        9 => "0%",
        10 => "0.00%",
        11 => "0.00E+00",
        12 => "# ?/?",
        13 => "# ??/??",
        14 => "m/d/yyyy",
        15 => "d-mmm-yy",
        16 => "d-mmm",
        17 => "mmm-yy",
        18 => "h:mm AM/PM",
        19 => "h:mm:ss AM/PM",
        20 => "h:mm",
        21 => "h:mm:ss",
        22 => "m/d/yyyy h:mm",
        37 => "#,##0 ;(#,##0)",
        38 => "#,##0 ;[Red](#,##0)",
        39 => "#,##0.00;(#,##0.00)",
        40 => "#,##0.00;[Red](#,##0.00)",
        41 => "_(* #,##0_);_(* \\(#,##0\\);_(* \"-\"_);_(@_)",
        42 => "_(\"$\"* #,##0_);_(\"$\"* \\(#,##0\\);_(\"$\"* \"-\"_);_(@_)",
        43 => "_(* #,##0.00_);_(* \\(#,##0.00\\);_(* \"-\"??_);_(@_)",
        44 => "_(\"$\"* #,##0.00_);_(\"$\"* \\(#,##0.00\\);_(\"$\"* \"-\"??_);_(@_)",
        45 => "mm:ss",
        46 => "[h]:mm:ss",
        47 => "mmss.0",
        48 => "##0.0E+0",
        49 => "@",
        _ => return None,
    })
}

/// A value as Excel shows it with a format.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Formatted {
    pub text: String,
    /// A color the format asks for (`[Red]`), lowercase.
    pub color: Option<String>,
    /// A character the format repeats to fill the cell (`*.`), and where in `text` it goes. The
    /// text is without it, as only what draws the cell knows how many fit.
    pub fill: Option<(usize, char)>,
}

impl Formatted {
    fn plain(text: String) -> Formatted {
        Formatted { text, color: None, fill: None }
    }

    /// Takes the [`FILL`] marks out of the text. Only a section's last repeat counts.
    fn with_fill(mut self, tokens: &[Token]) -> Formatted {
        let repeated = tokens.iter().rev().find_map(|t| if let Token::Fill(c) = t { Some(*c) } else { None });
        if let Some((c, (before, after))) = repeated.zip(self.text.rsplit_once(FILL)) {
            let before = before.replace(FILL, "");
            self.fill = Some((before.len(), c));
            self.text = before + after;
        }
        self
    }
}

/// Where a repeated character goes, while the text is put together. No file has this one in it.
const FILL: char = '\u{FFFF}';

struct CachedSections {
    sections: Vec<Vec<Token>>,
    single_has_at: bool,
}

thread_local! {
    static SECTION_CACHE: RefCell<HashMap<String, Rc<CachedSections>>> = RefCell::new(HashMap::new());
}

fn cached_sections(code: &str) -> Rc<CachedSections> {
    SECTION_CACHE.with(|cache| {
        if let Some(hit) = cache.borrow().get(code) {
            return hit.clone();
        }
        let raw = split_sections(code);
        let single_has_at = raw.len() == 1 && raw[0].contains('@');
        let sections: Vec<Vec<Token>> = raw.into_iter().map(|s| tokenize(&s)).collect();
        let entry = Rc::new(CachedSections { sections, single_has_at });
        let mut map = cache.borrow_mut();
        if map.len() >= 512 {
            map.clear();
        }
        map.insert(code.to_string(), entry.clone());
        entry
    })
}

/// Shows `value` the way format `code` says.
pub fn format(value: &Value, code: &str, system: DateSystem) -> Formatted {
    let plain = Formatted::plain;
    match value {
        Value::Empty => plain(String::new()),
        Value::Bool(b) => plain(if *b { "TRUE" } else { "FALSE" }.into()),
        Value::Error(e) => plain(e.to_string()),
        Value::Text(_) | Value::Rich(_) => {
            let text = value.display();
            let parsed = cached_sections(code);
            // The fourth section is for text, or a single section that has a place for it.
            let section = match parsed.sections.len() {
                4.. => Some(&parsed.sections[3]),
                // An `@` anywhere in the section, as before the cache (quoted ones included).
                1 if parsed.single_has_at => Some(&parsed.sections[0]),
                _ => None,
            };
            match section {
                Some(tokens) => render_text(tokens, &text).with_fill(tokens),
                None => plain(text),
            }
        }
        Value::Number(n) => format_number_with(*n, code, system),
    }
}

/// A format to show many values with, as [`format`] shows one, without a new string for those
/// that need none.
pub struct Reader<'a> {
    code: &'a str,
    system: DateSystem,
    general: bool,
    /// Whether text shows as it is.
    text: bool,
    /// The sections for a number over, under and at zero, when they're simple.
    fixed: [Option<Fixed>; 3],
    /// Whether a negative number gets a minus: a section of its own shows it without one.
    signed: bool,
}

/// A section that shows a number's digits with a set number of decimals: `0.00`, `#,##0`, `0%`,
/// `"$"#,##0.00`.
#[derive(Clone)]
struct Fixed {
    before: String,
    /// The fewest digits before the point.
    whole: usize,
    grouped: bool,
    point: bool,
    decimals: usize,
    after: String,
    /// What the number is multiplied by, for each `%`.
    percents: usize,
}

impl<'a> Reader<'a> {
    pub fn new(code: &'a str, system: DateSystem) -> Reader<'a> {
        let general = code.is_empty() || code.eq_ignore_ascii_case("General");
        let parsed = cached_sections(code);
        let sections = &parsed.sections;
        let simple = !general && !sections.iter().flatten().any(|t| matches!(t, Token::Condition(_)));
        let fixed = |i: usize| sections.get(i).filter(|_| simple).and_then(|s| Fixed::read(s));
        // As `number_section` picks them.
        let fixed = match sections.len() {
            1 => [fixed(0), fixed(0), fixed(0)],
            2 => [fixed(0), fixed(1), fixed(0)],
            _ => [fixed(0), fixed(1), fixed(2)],
        };
        Reader { code, system, general, text: sections.len() < 4 && !parsed.single_has_at, fixed, signed: sections.len() == 1 }
    }

    /// The digits of a number General shows as it is, and how many of them are decimals: a whole one
    /// of up to eleven digits, or one with few enough decimals that [`general`] rounds none away.
    fn short(&self, n: f64) -> Option<(u64, u32)> {
        let n = n.abs();
        if !self.general || n >= 1e11 {
            return None;
        }
        if n.trunc() == n {
            return Some((n as u64, 0));
        }
        // The number nearest to those digits is the one they were typed as.
        let typed = |factor: f64| {
            let digits = (n * factor + 0.5) as u64;
            (digits as f64 / factor == n).then_some(digits)
        };
        match n {
            1e-3..1e7 => {
                let two = typed(1e2).map(|digits| (digits, 2));
                two.or_else(|| typed(1e6).filter(|_| n < 1e3).map(|digits| (digits, 6)))
            }
            _ => None,
        }
    }

    fn fixed(&self, n: f64) -> Option<&Fixed> {
        self.fixed[if n > 0.0 { 0 } else { 1 + usize::from(n == 0.0) }].as_ref()
    }

    /// The text [`format`] gives, when that takes hardly any work: `value`'s own, or put in `out`.
    pub fn quick<'b>(&self, value: &'b Value, out: &'b mut String) -> Option<&'b str> {
        out.clear();
        match value {
            Value::Empty => {}
            Value::Text(t) if self.text => return Some(t),
            Value::Rich(runs) if self.text => out.extend(runs.iter().map(|r| r.text.as_str())),
            Value::Error(e) => return Some(e),
            Value::Bool(b) => return Some(if *b { "TRUE" } else { "FALSE" }),
            Value::Number(n) => {
                if let Some((digits, decimals)) = self.short(*n) {
                    push_short(digits, decimals, *n < 0.0, out);
                } else if !self.fixed(*n).is_some_and(|f| f.show(*n, self.signed, out)) {
                    return None;
                }
            }
            _ => return None,
        }
        Some(out)
    }

    /// The text [`format`] gives.
    pub fn show(&self, value: &Value) -> String {
        format(value, self.code, self.system).text
    }
}

impl Fixed {
    /// `None` for a section with more to it, which [`render_number`] shows.
    fn read(tokens: &[Token]) -> Option<Fixed> {
        let mut f = Fixed { before: String::new(), whole: 0, grouped: false, point: false, decimals: 0, after: String::new(), percents: 0 };
        let first = tokens.iter().position(|t| matches!(t, Token::Digit(_)))?;
        let digits = tokens[first..].iter().take_while(|t| matches!(t, Token::Digit(_) | Token::Comma)).count();
        for (i, t) in tokens[first..first + digits].iter().enumerate() {
            match t {
                Token::Digit('#') if f.whole == 0 => {}
                Token::Digit('0') => f.whole += 1,
                Token::Comma if i + 1 < digits && !matches!(tokens[first + i + 1], Token::Comma) => f.grouped = true,
                _ => return None,
            }
        }
        let mut rest = first + digits;
        if matches!(tokens.get(rest), Some(Token::Point)) {
            f.point = true;
            f.decimals = tokens[rest + 1..].iter().take_while(|t| matches!(t, Token::Digit('0'))).count();
            rest += 1 + f.decimals;
        }
        for (part, tokens) in [(&mut f.before, &tokens[..first]), (&mut f.after, &tokens[rest..])] {
            for t in tokens {
                match t {
                    // Grouping would take a digit in the text for the number's.
                    Token::Literal(l) if !l.contains(|c: char| c.is_ascii_digit()) => part.push_str(l),
                    Token::Percent => {
                        part.push('%');
                        f.percents += 1;
                    }
                    // Not in the text (`Formatted::with_fill`).
                    Token::Color(_) | Token::Fill(_) => {}
                    _ => return None,
                }
            }
        }
        (f.whole <= 20 && f.decimals <= 15).then_some(f)
    }

    /// Whether it could show `n`: one with too many digits to count exactly, it can't.
    fn show(&self, n: f64, signed: bool, out: &mut String) -> bool {
        let value = (0..self.percents).fold(n.abs(), |v, _| v * 100.0);
        let factor = 10u64.pow(self.decimals as u32);
        let scaled = value * factor as f64;
        if scaled.is_nan() || scaled >= (1u64 << 50) as f64 {
            return false;
        }
        // As `round_decimal`, whose result has exactly these digits.
        let scaled = scaled + scaled * f64::EPSILON;
        let below = scaled as u64;
        let digits = below + u64::from(scaled - below as f64 >= 0.5);
        // A value that rounds to zero shows no sign.
        if signed && n < 0.0 && digits > 0 {
            out.push('-');
        }
        out.push_str(&self.before);
        if self.decimals == 0 {
            push_digits(digits, self.whole, self.grouped, out);
        } else {
            push_digits(digits / factor, self.whole, self.grouped, out);
        }
        if self.point {
            out.push('.');
        }
        if self.decimals > 0 {
            push_digits(digits % factor, self.decimals, false, out);
        }
        out.push_str(&self.after);
        true
    }
}

/// `digits`, the last `decimals` of them after the point, without zeros at the end.
fn push_short(mut digits: u64, mut decimals: u32, negative: bool, out: &mut String) {
    let mut buf = [0u8; 32];
    let mut at = buf.len();
    let mut put = |b: u8| {
        at -= 1;
        buf[at] = b;
    };
    while decimals > 0 && digits.is_multiple_of(10) {
        digits /= 10;
        decimals -= 1;
    }
    for _ in 0..decimals {
        put(b'0' + (digits % 10) as u8);
        digits /= 10;
    }
    if decimals > 0 {
        put(b'.');
    }
    loop {
        put(b'0' + (digits % 10) as u8);
        digits /= 10;
        if digits == 0 {
            break;
        }
    }
    if negative {
        put(b'-');
    }
    out.push_str(std::str::from_utf8(&buf[at..]).expect("digits are ASCII"));
}

/// `n` in at least `least` digits, up to 20 (a 0 has none when that's 0), with a comma between
/// thousands if `grouped`.
fn push_digits(mut n: u64, least: usize, grouped: bool, out: &mut String) {
    let mut buf = [0u8; 32];
    let mut at = buf.len();
    let mut count = 0;
    while n > 0 || count < least {
        if grouped && count > 0 && count.is_multiple_of(3) {
            at -= 1;
            buf[at] = b',';
        }
        at -= 1;
        buf[at] = b'0' + (n % 10) as u8;
        n /= 10;
        count += 1;
    }
    out.push_str(std::str::from_utf8(&buf[at..]).expect("digits are ASCII"));
}

/// Whether a format shows numbers as dates or times.
pub fn is_date_format(code: &str) -> bool {
    cached_sections(code).sections.first().is_some_and(|s| s.iter().any(|t| matches!(t, Token::Date(_) | Token::Elapsed(..))))
}

pub fn has_calendar_date(code: &str, n: f64) -> bool {
    let cached = cached_sections(code);
    let (tokens, _) = number_section(&cached.sections, n);
    !tokens.iter().any(|t| matches!(t, Token::General))
        && tokens.iter().enumerate().any(|(i, t)| match date_field(t) {
            Some('d' | 'y' | 'g' | 'e') => true,
            // `aaa`, a weekday, and not the start of `am/pm`.
            Some('a') => matches!(t, Token::Date(d) if d.starts_with("aaa")),
            Some('m') => !is_minute(tokens, i),
            _ => false,
        })
}

fn format_number_with(n: f64, code: &str, system: DateSystem) -> Formatted {
    if !n.is_finite() {
        return Formatted::plain("#NUM!".into());
    }
    if code.is_empty() || code.eq_ignore_ascii_case("General") {
        return Formatted::plain(general(n));
    }
    let parsed = cached_sections(code);
    let (tokens, value) = number_section(&parsed.sections, n);
    let mut out = if tokens.iter().any(|t| matches!(t, Token::General)) {
        render_general(tokens, value)
    } else if tokens.iter().any(|t| matches!(t, Token::Text)) && !tokens.iter().any(|t| matches!(t, Token::Digit(_))) {
        // A text-only section (`@`) on a number shows the number itself.
        render_text(tokens, &general(value))
    } else if tokens.iter().any(|t| matches!(t, Token::Date(_) | Token::Elapsed(..))) {
        render_date(tokens, value, system)
    } else {
        render_number(tokens, value)
    };
    if let Some(Token::Color(c)) = tokens.iter().find(|t| matches!(t, Token::Color(_))) {
        out.color = Some(c.clone());
    }
    out.with_fill(tokens)
}

fn number_section(parsed: &[Vec<Token>], n: f64) -> (&[Token], f64) {
    let conditions: Vec<Option<Condition>> =
        parsed.iter().map(|t| t.iter().find_map(|t| if let Token::Condition(c) = t { Some(*c) } else { None })).collect();
    // Which section, and whether it shows the sign itself.
    let (index, abs) = if conditions.iter().any(Option::is_some) {
        let section = |n: f64| {
            conditions.iter().take(parsed.len().min(3)).position(|c| c.is_some_and(|c| c.holds(n))).unwrap_or_else(|| {
                // Without a match, the first section without a condition, else the last one.
                conditions.iter().position(Option::is_none).unwrap_or(parsed.len() - 1)
            })
        };
        let i = section(n);
        // A section shows the minus of its number unless it has one of its own, or parentheses, and
        // no positive number gets it, as in `[<0]\-0.00;[>0]\+0.00`. Sections only change at a
        // condition's number, so trying the numbers around each one tries them all.
        let positive = || {
            let edges = conditions.iter().flatten().flat_map(|c| [c.value.next_down(), c.value, c.value.next_up()]);
            edges.chain([f64::MIN_POSITIVE, f64::MAX]).any(|p| p > 0.0 && section(p) == i)
        };
        (i, n < 0.0 && writes_minus(&parsed[i.min(parsed.len() - 1)]) && !positive())
    } else {
        match (parsed.len(), n) {
            (1, _) => (0, false),
            (_, n) if n > 0.0 => (0, false),
            (_, n) if n < 0.0 => (1, true),
            (2, _) => (0, false),
            _ => (2, false),
        }
    };
    (&parsed[index.min(parsed.len() - 1)], if abs { -n } else { n })
}

/// Whether a section marks its number as negative itself: a minus or an opening parenthesis before
/// its digits. A hyphen in a word isn't one, and a date has no sign to replace.
fn writes_minus(section: &[Token]) -> bool {
    if section.iter().any(|t| matches!(t, Token::Date(_) | Token::Elapsed(..))) {
        return false;
    }
    let before = section.iter().take_while(|t| !matches!(t, Token::Digit(_) | Token::Point | Token::General | Token::Text));
    before.filter_map(|t| if let Token::Literal(l) = t { Some(l) } else { None }).any(|l| {
        let mut previous = ' ';
        l.chars().any(|c| !std::mem::replace(&mut previous, c).is_alphanumeric() && matches!(c, '-' | '\u{2212}' | '('))
    })
}

/// A number with an exponent and at most `decimals` decimals, as General shows one that's too
/// wide for its cell: `-1.7E+07`.
pub fn exponent(n: f64, decimals: usize) -> String {
    let s = format!("{n:.decimals$e}");
    let (digits, power) = s.split_once('e').unwrap_or((&s, "0"));
    let digits = if digits.contains('.') { digits.trim_end_matches('0').trim_end_matches('.') } else { digits };
    let (sign, power) = power.strip_prefix('-').map_or(('+', power), |p| ('-', p));
    format!("{digits}E{sign}{power:0>2}")
}

/// General: whole numbers as they are, others to ten significant digits, and an exponent
/// when the number won't fit in eleven characters, as Excel's General does.
pub fn general(n: f64) -> String {
    if !n.is_finite() {
        return "#NUM!".into();
    }
    if n == 0.0 {
        return "0".into();
    }
    let abs = n.abs();
    // Nine decimals fit; a small number that needs more is written with an exponent instead.
    let fits = abs >= 1e-4 || format!("{abs:.12}").trim_end_matches('0').len() <= 11;
    if (1e-9..1e11).contains(&abs) && fits {
        let digits_before = (abs.log10().floor() as i32 + 1).max(1);
        let decimals = (10 - digits_before).clamp(0, 10) as usize;
        let s = format!("{:.*}", decimals, n);
        let s = if s.contains('.') { s.trim_end_matches('0').trim_end_matches('.').to_string() } else { s };
        if s != "0" && s != "-0" {
            return s;
        }
    }
    exponent(n, 5)
}

// ---- format codes ----

#[derive(Copy, Clone, Debug, PartialEq)]
struct Condition {
    op: &'static str,
    value: f64,
}

impl Condition {
    fn holds(&self, n: f64) -> bool {
        match self.op {
            ">=" => n >= self.value,
            "<=" => n <= self.value,
            "<>" => n != self.value,
            ">" => n > self.value,
            "<" => n < self.value,
            _ => n == self.value,
        }
    }
}

#[derive(Clone)]
enum Token {
    General,
    Literal(String),
    /// `*x`: x, as many times as fills the cell.
    Fill(char),
    /// `0`, `#` or `?`.
    Digit(char),
    Point,
    Comma,
    Percent,
    /// `E+` or `E-` (or lowercase), then the exponent's digits as following `Digit`s.
    Exponent(bool),
    Slash,
    Text,
    Color(String),
    Condition(Condition),
    /// y, m, d, h, s, AM/PM, A/P parts, as written (`yyyy`, `mmm`, `AM/PM`…).
    Date(String),
    /// `[h]`, `[mm]`, `[ss]`: hours, minutes or seconds in all, not of the day.
    Elapsed(char, usize),
    /// `.0`, `.00` after seconds.
    SubSecond(usize),
    /// `[$-419]`: the language of month and day names, and whether a month is said as with a day.
    Language(&'static Names, bool),
}

/// Splits a code into its sections at `;`, outside quotes, brackets and escapes.
fn split_sections(code: &str) -> Vec<String> {
    let mut sections = vec![String::new()];
    let mut chars = code.chars();
    let mut quoted = false;
    let mut bracket = false;
    while let Some(c) = chars.next() {
        let cur = sections.last_mut().unwrap();
        match c {
            '"' => quoted = !quoted,
            '[' if !quoted => bracket = true,
            ']' if !quoted => bracket = false,
            '\\' if !quoted => {
                cur.push(c);
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
                continue;
            }
            ';' if !quoted && !bracket => {
                sections.push(String::new());
                continue;
            }
            _ => {}
        }
        cur.push(c);
    }
    sections
}

const COLORS: [&str; 8] = ["black", "blue", "cyan", "green", "magenta", "red", "white", "yellow"];

fn tokenize(section: &str) -> Vec<Token> {
    let mut out = Vec::new();
    let mut i = 0;
    let bytes = section.as_bytes();
    let lit = |out: &mut Vec<Token>, s: &str| match out.last_mut() {
        Some(Token::Literal(l)) => l.push_str(s),
        _ => out.push(Token::Literal(s.to_string())),
    };
    let mut seen_exponent = false;
    let mut language: Option<&'static Names> = None;
    while i < section.len() {
        let rest = &section[i..];
        let b = bytes[i];
        if rest.len() >= 7 && rest.is_char_boundary(7) && rest[..7].eq_ignore_ascii_case("general") {
            out.push(Token::General);
            i += 7;
            continue;
        }
        match b {
            b'"' => {
                let start = i + 1;
                let end = section[start..].find('"').map(|p| start + p).unwrap_or(section.len());
                lit(&mut out, &section[start..end]);
                i = (end + 1).min(section.len());
                continue;
            }
            b'\\' => {
                i += 1;
                if let Some(ch) = section[i..].chars().next() {
                    let mut buf = [0u8; 4];
                    lit(&mut out, ch.encode_utf8(&mut buf));
                    i += ch.len_utf8();
                }
                continue;
            }
            // `_x` leaves room as wide as x; a space is near enough.
            b'_' => {
                lit(&mut out, " ");
                i += 1;
                if let Some(ch) = section[i..].chars().next() {
                    i += ch.len_utf8();
                }
                continue;
            }
            b'*' => {
                i += 1;
                if let Some(ch) = section[i..].chars().next() {
                    out.push(Token::Fill(ch));
                    i += ch.len_utf8();
                }
                continue;
            }
            b'[' => {
                let start = i + 1;
                let end = section[start..].find(']').map(|p| start + p).unwrap_or(section.len());
                let inside = &section[start..end];
                let low = inside.to_ascii_lowercase();
                if COLORS.contains(&low.as_str()) || low.starts_with("color") {
                    out.push(Token::Color(low));
                } else if let Some(cond) = parse_condition(inside) {
                    out.push(Token::Condition(cond));
                } else if !low.is_empty() && low.chars().all(|c| c == 'h') {
                    out.push(Token::Elapsed('h', low.len()));
                } else if !low.is_empty() && low.chars().all(|c| c == 'm') {
                    out.push(Token::Elapsed('m', low.len()));
                } else if !low.is_empty() && low.chars().all(|c| c == 's') {
                    out.push(Token::Elapsed('s', low.len()));
                } else if let Some(currency) = inside.strip_prefix('$') {
                    // [$€-407]: a currency symbol and a locale; the symbol shows.
                    let (symbol, locale) = currency.split_once('-').unwrap_or((currency, ""));
                    lit(&mut out, symbol);
                    if let Some((names, with_day)) = names::find(locale) {
                        language = Some(names);
                        out.push(Token::Language(names, with_day));
                    }
                }
                i = (end + 1).min(section.len());
                continue;
            }
            b'0' | b'#' | b'?' => {
                out.push(Token::Digit(b as char));
                i += 1;
                continue;
            }
            b'.' => {
                // Right after seconds, a dot starts fractions of a second.
                let zeros = section[i + 1..].bytes().take_while(|&c| c == b'0').count();
                if zeros > 0
                    && matches!(out.iter().rev().find(|t| !matches!(t, Token::Literal(_))), Some(Token::Date(d)) if d.starts_with('s'))
                {
                    out.push(Token::SubSecond(zeros));
                    i += 1 + zeros;
                } else {
                    out.push(Token::Point);
                    i += 1;
                }
                continue;
            }
            b',' => {
                out.push(Token::Comma);
                i += 1;
                continue;
            }
            b'%' => {
                out.push(Token::Percent);
                i += 1;
                continue;
            }
            b'@' => {
                out.push(Token::Text);
                i += 1;
                continue;
            }
            b'/' if out.iter().any(|t| matches!(t, Token::Digit(_))) && !out.iter().any(|t| matches!(t, Token::Date(_))) => {
                out.push(Token::Slash);
                i += 1;
                continue;
            }
            b'E' | b'e'
                if !seen_exponent && matches!(bytes.get(i + 1), Some(b'+' | b'-')) && out.iter().any(|t| matches!(t, Token::Digit(_))) =>
            {
                out.push(Token::Exponent(bytes[i + 1] == b'+'));
                seen_exponent = true;
                i += 2;
                continue;
            }
            _ => {}
        }
        if rest.len() >= 5 && rest.is_char_boundary(5) && rest[..5].eq_ignore_ascii_case("am/pm") {
            out.push(Token::Date("AM/PM".into()));
            i += 5;
            continue;
        }
        if rest.len() >= 3 && rest.is_char_boundary(3) && rest[..3].eq_ignore_ascii_case("a/p") {
            out.push(Token::Date(if b == b'a' { "a/p" } else { "A/P" }.into()));
            i += 3;
            continue;
        }
        if matches!(b, b'y' | b'Y' | b'm' | b'M' | b'd' | b'D' | b'h' | b'H' | b's' | b'S') {
            let n = section[i..].bytes().take_while(|x| x.eq_ignore_ascii_case(&b)).count();
            let ch = (b as char).to_ascii_lowercase();
            let mut s = String::with_capacity(n);
            for _ in 0..n {
                s.push(ch);
            }
            out.push(Token::Date(s));
            i += n;
            continue;
        }
        // `aaaa` is a day's name in East Asian formats, and `ggge` the era and its year in Japanese.
        let run = section[i..].bytes().take_while(|x| x.eq_ignore_ascii_case(&b)).count();
        let own = |n: &&Names| match b.to_ascii_lowercase() {
            b'a' => n.has_a_days() && run >= 3,
            b'g' | b'e' => n.has_eras(),
            _ => false,
        };
        if language.as_ref().is_some_and(own) {
            out.push(Token::Date(section[i..i + run].to_ascii_lowercase()));
            i += run;
            continue;
        }
        // Characters Excel shows as they are without quotes.
        let ch = rest.chars().next().unwrap();
        let mut buf = [0u8; 4];
        lit(&mut out, ch.encode_utf8(&mut buf));
        i += ch.len_utf8();
    }
    out
}

fn parse_condition(s: &str) -> Option<Condition> {
    let s = s.trim();
    let op = [">=", "<=", "<>", ">", "<", "="].into_iter().find(|op| s.starts_with(op))?;
    let value: f64 = s[op.len()..].trim().parse().ok()?;
    value.is_finite().then_some(Condition { op, value })
}

// ---- rendering ----

fn render_text(tokens: &[Token], text: &str) -> Formatted {
    let mut out = String::new();
    let mut color = None;
    for t in tokens {
        match t {
            Token::Text => out.push_str(text),
            Token::Literal(l) => out.push_str(l),
            Token::Fill(_) => out.push(FILL),
            Token::Color(c) => color = Some(c.clone()),
            _ => {}
        }
    }
    Formatted { text: out, color, fill: None }
}

/// `General` with text around it: `General" units"`.
fn render_general(tokens: &[Token], n: f64) -> Formatted {
    let mut out = String::from(if n < 0.0 { "-" } else { "" });
    for t in tokens {
        match t {
            Token::General => out.push_str(&general(n.abs())),
            Token::Literal(l) => out.push_str(l),
            Token::Fill(_) => out.push(FILL),
            _ => {}
        }
    }
    Formatted::plain(out)
}

fn render_number(tokens: &[Token], n: f64) -> Formatted {
    let mut value = n.abs();
    for t in tokens {
        if matches!(t, Token::Percent) {
            value *= 100.0;
        }
    }
    if !value.is_finite() {
        return Formatted::plain("#NUM!".into());
    }
    let split = tokens.iter().position(|t| matches!(t, Token::Point | Token::Exponent(_) | Token::Slash)).unwrap_or(tokens.len());
    if tokens.iter().any(|t| matches!(t, Token::Slash)) {
        return Formatted::plain(render_fraction(tokens, value, n < 0.0));
    }
    let int_tokens = &tokens[..split];
    let is_digit = |t: Option<&Token>| matches!(t, Some(Token::Digit(_)));
    // Commas right after the last digit (of the integer or the decimals) divide by a thousand
    // each; a comma between integer digits groups thousands.
    let before_exponent = tokens.iter().position(|t| matches!(t, Token::Exponent(_))).unwrap_or(tokens.len());
    if let Some(last) = tokens[..before_exponent].iter().rposition(|t| matches!(t, Token::Digit(_))) {
        let mut j = last + 1;
        while matches!(tokens.get(j), Some(Token::Comma)) {
            value /= 1000.0;
            j += 1;
        }
    }
    let last_digit = int_tokens.iter().rposition(|t| matches!(t, Token::Digit(_)));
    let grouping = last_digit.is_some_and(|last| {
        (1..last).any(|i| matches!(int_tokens[i], Token::Comma) && is_digit(int_tokens.get(i - 1)) && is_digit(int_tokens.get(i + 1)))
    });
    let exponent = tokens.iter().position(|t| matches!(t, Token::Exponent(_)));
    let decimal_tokens: &[Token] = match tokens.get(split) {
        Some(Token::Point) => {
            let end = exponent.unwrap_or(tokens.len());
            &tokens[split + 1..end]
        }
        _ => &[],
    };
    let decimals = decimal_tokens.iter().filter(|t| matches!(t, Token::Digit(_))).count();
    let int_places = int_tokens.iter().filter(|t| matches!(t, Token::Digit(_))).count();

    // Scientific: the exponent is a multiple of the integer digits (##0.0E+0 is engineering).
    let mut exp = 0i32;
    if exponent.is_some() && value != 0.0 {
        let step = int_places.max(1) as i32;
        exp = (value.log10().floor() as i32).div_euclid(step) * step;
        // Scale subnormal/extreme exponents in two steps so `10f64.powi(exp)` never underflows to 0.
        if exp < -300 {
            value = (value * 1e150) / 10f64.powi(exp + 150);
        } else if exp > 300 {
            value = (value / 1e150) / 10f64.powi(exp - 150);
        } else {
            value /= 10f64.powi(exp);
        }
        if !value.is_finite() {
            return Formatted::plain("#NUM!".into());
        }
        // Rounding can carry the mantissa up a place: 9.996 as 0.00E+00 is 1.00E+01.
        let threshold = 10f64.powi(step.min(308));
        if format!("{:.*}", decimals, round_decimal(value, decimals)).parse::<f64>().unwrap_or(value) >= threshold {
            exp = exp.saturating_add(step);
            value /= threshold;
        }
    }
    let rounded = format!("{:.*}", decimals, round_decimal(value, decimals));
    let (int_part, dec_part) = rounded.split_once('.').unwrap_or((&rounded, ""));
    // A value that rounds to zero shows no sign.
    let negative = n < 0.0 && rounded.bytes().any(|b| (b'1'..=b'9').contains(&b));

    // Integer digits fill the placeholders from the right; extra ones go on the first.
    let digits: Vec<char> = if int_part == "0" { Vec::new() } else { int_part.chars().collect() };
    let offset = digits.len() as isize - int_places as isize;
    let mut int_out = String::new();
    let mut place = 0isize;
    for t in int_tokens {
        match t {
            Token::Digit(p) => {
                let at = place + offset;
                if place == 0 && offset > 0 {
                    int_out.extend(&digits[..=offset as usize]);
                } else if at >= 0 {
                    int_out.push(digits[at as usize]);
                } else {
                    match p {
                        '0' => int_out.push('0'),
                        '?' => int_out.push(' '),
                        _ => {}
                    }
                }
                place += 1;
            }
            Token::Literal(l) => int_out.push_str(l),
            Token::Fill(_) => int_out.push(FILL),
            Token::Percent => int_out.push('%'),
            _ => {}
        }
    }
    // A format with digits only after the point still shows the number's whole part; one with
    // no digits at all shows only its text.
    if int_places == 0 && decimals > 0 && !digits.is_empty() {
        int_out.insert_str(0, int_part);
    }
    if grouping {
        int_out = group_thousands(&int_out);
    }
    let mut out = String::new();
    if negative {
        out.push('-');
    }
    out.push_str(&int_out);

    if matches!(tokens.get(split), Some(Token::Point)) {
        out.push('.');
        let dec: Vec<char> = dec_part.chars().collect();
        // Trailing zeros under # are dropped and under ? become spaces, back to a 0 or a digit.
        let places: Vec<char> = decimal_tokens.iter().filter_map(|t| if let Token::Digit(p) = t { Some(*p) } else { None }).collect();
        let mut keep = places.len().min(dec.len());
        while keep > 0 && places[keep - 1] != '0' && dec[keep - 1] == '0' {
            keep -= 1;
        }
        let mut d = 0;
        for t in decimal_tokens {
            match t {
                Token::Digit(p) => {
                    if d < keep {
                        out.push(dec[d]);
                    } else if *p == '?' {
                        out.push(' ');
                    }
                    d += 1;
                }
                Token::Literal(l) => out.push_str(l),
                Token::Fill(_) => out.push(FILL),
                Token::Percent => out.push('%'),
                _ => {}
            }
        }
    }
    if let Some(e) = exponent {
        let Token::Exponent(plus) = tokens[e] else { unreachable!() };
        let width = tokens[e + 1..].iter().filter(|t| matches!(t, Token::Digit(_))).count().max(1);
        out.push('E');
        if exp < 0 {
            out.push('-');
        } else if plus {
            out.push('+');
        }
        out.push_str(&format!("{:0width$}", exp.abs()));
        for t in &tokens[e + 1..] {
            match t {
                Token::Literal(l) => out.push_str(l),
                Token::Fill(_) => out.push(FILL),
                Token::Percent => out.push('%'),
                _ => {}
            }
        }
    }
    Formatted::plain(out)
}

/// Round decimal ties away from zero, tolerating the representation error in values such
/// as 1.005. The correction is at most one floating-point rounding unit.
fn round_decimal(value: f64, decimals: usize) -> f64 {
    let factor = 10f64.powi(decimals.min(309) as i32);
    let scaled = value * factor;
    if !scaled.is_finite() || factor == 0.0 || scaled.abs() >= (1u64 << 52) as f64 {
        return value;
    }
    let rounded = (scaled.abs() + scaled.abs() * f64::EPSILON).round().copysign(value);
    rounded / factor
}

fn group_thousands(s: &str) -> String {
    // Group the run of digits, leaving literals around it alone.
    let start = s.find(|c: char| c.is_ascii_digit());
    let Some(start) = start else { return s.to_string() };
    let end = s[start..].find(|c: char| !c.is_ascii_digit()).map(|e| start + e).unwrap_or(s.len());
    let digits = &s[start..end];
    let mut grouped = String::new();
    for (i, c) in digits.chars().enumerate() {
        if i > 0 && (digits.len() - i).is_multiple_of(3) {
            grouped.push(',');
        }
        grouped.push(c);
    }
    format!("{}{}{}", &s[..start], grouped, &s[end..])
}

/// `# ?/?`, `# ??/??`, `?/8`: a whole part (if the code has one) and the nearest fraction with
/// that many denominator digits, or that denominator.
fn render_fraction(tokens: &[Token], value: f64, negative: bool) -> String {
    let slash = tokens.iter().position(|t| matches!(t, Token::Slash)).unwrap();
    let digit = |t: &Token| matches!(t, Token::Digit(_));
    // A whole part is a digit group, then text (the space), then the numerator's digits.
    let numerator =
        tokens[..slash].iter().rposition(digit).map_or(0, |last| tokens[..last].iter().rposition(|t| !digit(t)).map_or(0, |i| i + 1));
    let whole_end = tokens[..numerator].iter().rposition(digit).map(|i| i + 1);
    let whole_part = whole_end.is_some();
    // The denominator's places, or the number written there. Text can follow right after it.
    let mut denominator = String::new();
    let mut after = String::new();
    let mut rest = slash + 1;
    while let Some(t) = tokens.get(rest) {
        match t {
            Token::Digit(c) => denominator.push(*c),
            Token::Literal(l) => {
                let own =
                    if denominator.bytes().all(|b| b.is_ascii_digit()) { l.bytes().take_while(u8::is_ascii_digit).count() } else { 0 };
                denominator.push_str(&l[..own]);
                if own < l.len() {
                    after.push_str(&l[own..]);
                    rest += 1;
                    break;
                }
            }
            _ => break,
        }
        rest += 1;
    }
    let text = |tokens: &[Token]| {
        let mut out = String::new();
        for t in tokens {
            match t {
                Token::Literal(l) => out.push_str(l),
                Token::Fill(_) => out.push(FILL),
                Token::Percent => out.push('%'),
                _ => {}
            }
        }
        out
    };
    after += &text(&tokens[rest..]);
    let fixed = if denominator.chars().all(|c| c.is_ascii_digit()) { denominator.parse::<u64>().ok().filter(|d| *d > 0) } else { None };
    let places = denominator.chars().filter(|c| matches!(c, '0' | '?' | '#')).count();
    let max_den = 10u64.checked_pow(places.max(1).try_into().unwrap_or(u32::MAX)).unwrap_or(u64::MAX).saturating_sub(1);
    let (whole, frac) = if whole_part { (value.trunc(), value.fract()) } else { (0.0, value) };
    let (num, den) = match fixed {
        Some(d) => ((frac * d as f64).round() as u64, d),
        None => best_fraction(frac, max_den),
    };
    let (mut whole, mut num) = (whole as u64, num);
    if num == den && whole_part {
        whole = whole.saturating_add(1);
        num = 0;
    }
    let sign = if negative { "-" } else { "" };
    let first = tokens.iter().position(digit).unwrap_or(slash);
    let before = text(&tokens[..first]);
    let shown = match whole_end {
        Some(_) if num == 0 => whole.to_string(),
        Some(end) if whole > 0 => format!("{whole}{}{num}/{den}", text(&tokens[end..numerator])),
        _ => format!("{num}/{den}"),
    };
    format!("{sign}{before}{shown}{after}")
}

/// The fraction nearest `x` (0–1) with a denominator no bigger than `max`, by continued fractions.
fn best_fraction(x: f64, max: u64) -> (u64, u64) {
    let max = max.max(1);
    let (mut p0, mut q0, mut p1, mut q1) = (0u64, 1u64, 1u64, 0u64);
    let mut remaining = x;
    for _ in 0..128 {
        let a = remaining.floor();
        if !a.is_finite() || a >= u64::MAX as f64 {
            break;
        }
        let a = a as u64;
        let Some(q2) = a.checked_mul(q1).and_then(|q| q.checked_add(q0)).filter(|q| *q <= max) else {
            break;
        };
        let Some(p2) = a.checked_mul(p1).and_then(|p| p.checked_add(p0)) else {
            break;
        };
        (p0, q0, p1, q1) = (p1, q1, p2, q2);
        if (x - p1 as f64 / q1 as f64).abs() <= f64::EPSILON * x.abs().max(1.0) {
            return (p1, q1);
        }
        let tail = remaining - a as f64;
        if tail == 0.0 {
            return (p1, q1);
        }
        remaining = 1.0 / tail;
    }
    if q1 == 0 {
        return (x.round() as u64, 1);
    }
    let k = (max - q0) / q1;
    let bound = k.checked_mul(p1).and_then(|p| p.checked_add(p0)).zip(k.checked_mul(q1).and_then(|q| q.checked_add(q0)));
    match bound {
        Some((p, q)) if q > 0 && (x - p as f64 / q as f64).abs() < (x - p1 as f64 / q1 as f64).abs() => (p, q),
        _ => (p1, q1),
    }
}

const MONTHS: [&str; 12] =
    ["January", "February", "March", "April", "May", "June", "July", "August", "September", "October", "November", "December"];
const DAYS: [&str; 7] = ["Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday", "Sunday"];

fn date_field(token: &Token) -> Option<char> {
    if let Token::Date(field) = token {
        field.chars().next()
    } else {
        None
    }
}

// An `m` means minutes right after hours or right before seconds.
fn is_minute(tokens: &[Token], i: usize) -> bool {
    let prev = tokens[..i].iter().rev().find_map(date_field);
    let next = tokens[i + 1..].iter().find_map(date_field);
    prev == Some('h') || next == Some('s') || prev.is_none() && tokens[..i].iter().any(|t| matches!(t, Token::Elapsed('h', _)))
}

fn render_date(tokens: &[Token], n: f64, system: DateSystem) -> Formatted {
    if !n.is_finite() || n < 0.0 || from_serial(n, system).is_none() {
        // Excel fills the cell with #### for a date it can't show.
        return Formatted::plain("#".repeat(8));
    }
    let twelve = tokens.iter().any(|t| matches!(t, Token::Date(d) if d == "AM/PM" || d.eq_ignore_ascii_case("a/p")));
    let has_sub = tokens.iter().any(|t| matches!(t, Token::SubSecond(_)));
    let frac_digits = tokens.iter().filter_map(|t| if let Token::SubSecond(d) = t { Some((*d).min(3)) } else { None }).max().unwrap_or(0);
    // Round the serial ONCE to the format's fractional-second precision before splitting into
    // date and time fields so e.g. 1.9946s under `mm:ss.00` rounds once to `00:01.99` (not twice
    // via ms -> 1.995 -> 00:02.00) while 1.9951s carries cleanly to `00:02.00`.
    let ticks_per_sec = 10u64.pow(frac_digits as u32);
    let ticks_per_day = 86_400 * ticks_per_sec;
    let whole_days = n.floor();
    let frac_day = (n - whole_days).clamp(0.0, 1.0);
    let total_ticks = (frac_day * ticks_per_day as f64).round() as u64;
    let day_carry = total_ticks / ticks_per_day;
    let day_ticks = total_ticks % ticks_per_day;
    let sub_ticks = day_ticks % ticks_per_sec;
    let day_secs = (day_ticks / ticks_per_sec) as u32;
    let Some(mut dt) = from_serial(whole_days + day_carry as f64, system) else {
        return Formatted::plain("#".repeat(8));
    };
    dt.hour = day_secs / 3600;
    dt.minute = (day_secs / 60) % 60;
    dt.second = day_secs % 60;
    dt.milli = (sub_ticks * (1000 / ticks_per_sec)) as u32;
    let language = tokens.iter().find_map(|t| if let Token::Language(n, with_day) = t { Some((*n, *with_day)) } else { None });
    let has_day = tokens.iter().any(|t| matches!(t, Token::Date(d) if matches!(d.as_str(), "d" | "dd")));
    let month = |short: bool| match language {
        Some((names, with_day)) => names.month(dt.month, short, with_day || has_day),
        None => &MONTHS[dt.month as usize - 1][..if short { 3 } else { MONTHS[dt.month as usize - 1].len() }],
    };
    let day = |short: bool| match language {
        Some((names, _)) => names.day(dt.weekday(), short),
        None => &DAYS[dt.weekday() as usize - 1][..if short { 3 } else { DAYS[dt.weekday() as usize - 1].len() }],
    };
    let era = names::era(dt.year, dt.month, dt.day);
    let mut out = String::new();
    for (i, t) in tokens.iter().enumerate() {
        match t {
            Token::Literal(l) => out.push_str(l),
            Token::Fill(_) => out.push(FILL),
            Token::Date(d) => match d.as_str() {
                "AM/PM" => out.push_str(if dt.hour < 12 { "AM" } else { "PM" }),
                "a/p" => out.push(if dt.hour < 12 { 'a' } else { 'p' }),
                "A/P" => out.push(if dt.hour < 12 { 'A' } else { 'P' }),
                d if d.starts_with('y') => {
                    if d.len() <= 2 {
                        out.push_str(&format!("{:02}", dt.year.rem_euclid(100)));
                    } else {
                        out.push_str(&format!("{:04}", dt.year));
                    }
                }
                d if d.starts_with('m') && is_minute(tokens, i) => out.push_str(&pad(dt.minute, d.len())),
                d if d.starts_with('m') => match d.len() {
                    1 | 2 => out.push_str(&pad(dt.month, d.len())),
                    3 => out.push_str(month(true)),
                    5 => out.extend(month(false).chars().next()),
                    _ => out.push_str(month(false)),
                },
                d if d.starts_with('d') => match d.len() {
                    1 | 2 => out.push_str(&pad(dt.day, d.len())),
                    3 => out.push_str(day(true)),
                    _ => out.push_str(day(false)),
                },
                d if d.starts_with("aaa") => out.push_str(day(d.len() == 3)),
                d if d.starts_with('g') => match d.len() {
                    1 => out.push_str(era.0),
                    2 => out.extend(era.1.chars().next()),
                    _ => out.push_str(era.1),
                },
                d if d.starts_with('e') => out.push_str(&pad(era.2 as u32, d.len())),
                d if d.starts_with('h') => {
                    let h = if twelve { (dt.hour + 11) % 12 + 1 } else { dt.hour };
                    out.push_str(&pad(h, d.len()));
                }
                d if d.starts_with('s') => out.push_str(&pad(dt.second, d.len())),
                other => out.push_str(other),
            },
            Token::Elapsed(unit, width) => {
                let total_seconds = if has_sub {
                    ((n * ticks_per_day as f64).round() as i64).div_euclid(ticks_per_sec as i64)
                } else {
                    (n * 86_400.0).round() as i64
                };
                let v = match unit {
                    'h' => total_seconds.div_euclid(3600),
                    'm' => total_seconds.div_euclid(60),
                    _ => total_seconds,
                };
                out.push_str(&format!("{:0w$}", v, w = *width));
            }
            Token::SubSecond(digits) => {
                let d = (*digits).min(3);
                out.push('.');
                let val = dt.milli / 10u32.pow(3 - d as u32);
                out.push_str(&format!("{:0w$}", val, w = d));
                for _ in d..*digits {
                    out.push('0');
                }
            }
            Token::Digit(c) => out.push(*c),
            Token::Point => out.push('.'),
            Token::Comma => out.push(','),
            Token::Percent => out.push('%'),
            _ => {}
        }
    }
    Formatted::plain(out)
}

fn pad(v: u32, width: usize) -> String {
    if width >= 2 {
        format!("{v:02}")
    } else {
        v.to_string()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn f(n: f64, code: &str) -> String {
        format(&Value::Number(n), code, DateSystem::From1900).text
    }

    #[test]
    fn numbers() {
        assert_eq!(f(1234.567, "0"), "1235");
        assert_eq!(f(1234.567, "0.00"), "1234.57");
        assert_eq!(f(1234.567, "#,##0"), "1,235");
        assert_eq!(f(1234567.891, "#,##0.00"), "1,234,567.89");
        assert_eq!(f(0.5, "0%"), "50%");
        assert_eq!(f(0.1234, "0.00%"), "12.34%");
        assert_eq!(f(-1234.5, "#,##0.00"), "-1,234.50");
        assert_eq!(f(0.5, "#.##"), ".5");
        assert_eq!(f(12.0, "#.##"), "12.");
        assert_eq!(f(1.5, "0.0#"), "1.5");
        assert_eq!(f(1.567, "0.0#"), "1.57");
        assert_eq!(f(5.0, "000"), "005");
        assert_eq!(f(1234567.0, "#,##0,"), "1,235");
        assert_eq!(f(1234567890.0, "0.0,,"), "1234.6");
        assert_eq!(f(2125551234.0, "(000) 000-0000"), "(212) 555-1234");
    }

    #[test]
    fn one_minus_sign_in_sections_with_conditions() {
        // A central bank's rate changes: the section for cuts has a minus of its own.
        let rate = r"[<0]\-0.00;[>0]\+0.00;General";
        assert_eq!((f(-0.5, rate), f(0.25, rate), f(0.0, rate)), ("-0.50".into(), "+0.25".into(), "0".into()));
        let both = r#"[<=-1000]\-0.0,"K";[>=1000]0.0,"K";0"#;
        assert_eq!((f(-1500.0, both), f(1500.0, both), f(-3.0, both)), ("-1.5K".into(), "1.5K".into(), "-3".into()));
        // The last section takes small numbers of either sign, so it can't leave the minus out.
        assert_eq!(f(-3.0, r#"[>=1000000]0.0,,"M";[>=1000]0.0,"K";0"#), "-3");
        assert_eq!(f(-3.0, r#"[=1]0" day";0" days""#), "-3 days");
        assert_eq!(f(-3.0, "[<1000]0;0.0,"), "-3");
        // Parentheses are a sign too, where only negative numbers get them.
        assert_eq!(f(-3.0, "[>=0]0;(0)"), "(3)");
        // A section that says nothing of the sign keeps it, so -3 never reads as 3.
        for code in ["[Red][<0]0.00;0.00", "[>=0]0.00;[Red]0.00", "[>5]0.0;0.00;0.000", "[<0]0.00;[>0]0.00;0"] {
            assert_eq!(f(-3.0, code), "-3.00", "{code}");
        }
        assert_eq!(f(-3.0, r#"[<0]"below-par "0;0"#), "-below-par 3");
        // A fraction leaves out what the section writes before it, its minus too.
        assert_eq!(f(-1.5, r"[<0]\-# ?/?;# ?/?"), "-1 1/2");
        // Nor is a day before 1900 one after it.
        assert_eq!(f(-3.0, "[<0]yyyy-mm-dd;yyyy-mm-dd"), "########");
        assert_eq!(f(-3.0, r"[>=0]yyyy-mm-dd;\-yyyy-mm-dd"), "########");
    }

    #[test]
    fn general() {
        for (n, shown) in [
            (1.5e-9, "1.5E-09"),
            (-1.5e-9, "-1.5E-09"),
            (1e-9, "0.000000001"),
            (0.000012, "0.000012"),
            (0.0000123456, "1.23456E-05"),
            (0.000123456789, "0.000123457"),
        ] {
            assert_eq!(super::general(n), shown);
        }
        assert_eq!(f(0.1 + 0.2, "General"), "0.3");
        assert_eq!(f(1234567.0, "General"), "1234567");
        assert_eq!(f(1.0 / 3.0, "General"), "0.333333333");
        assert_eq!(f(123456789012.0, "General"), "1.23457E+11");
        assert_eq!(f(0.0000000001, "General"), "1E-10");
        assert_eq!(f(-42.5, "General"), "-42.5");
    }

    #[test]
    fn dates_and_times() {
        assert_eq!(f(45000.0, "m/d/yyyy"), "3/15/2023");
        assert_eq!(f(45000.0, "d-mmm-yy"), "15-Mar-23");
        assert_eq!(f(45000.0, "dddd, mmmm d, yyyy"), "Wednesday, March 15, 2023");
        assert_eq!(f(45000.0, "mmmmm"), "M");
        assert_eq!(f(0.5, "h:mm AM/PM"), "12:00 PM");
        assert_eq!(f(0.25, "h:mm:ss AM/PM"), "6:00:00 AM");
        assert_eq!(f(45000.75, "yyyy-mm-dd hh:mm"), "2023-03-15 18:00");
        assert_eq!(f(1.5, "[h]:mm:ss"), "36:00:00");
        assert_eq!(f(0.0001, "mm:ss.0"), "00:08.6");
        assert_eq!(f(0.5, "h:mm a/p"), "12:00 p");
        assert!(is_date_format("d-mmm-yy"));
        assert!(is_date_format("[h]:mm"));
        assert!(!is_date_format("0.00"));
        assert!(!is_date_format("\"day\" 0"));
    }
}
