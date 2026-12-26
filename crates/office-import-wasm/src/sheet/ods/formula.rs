//! OpenFormula, which OpenDocument writes formulas in, as Excel's: `of:=SUM([.A1:.B2];1)` is
//! `SUM(A1:B2,1)`. A formula with anything Excel doesn't have is left out, and its value stays.

use std::cell::RefCell;
use std::collections::HashMap;

use super::super::book::{Column, COLS, LONGEST_FORMULA, ROWS};
use super::super::formula::{arguments, function, prefix, quoted};
use super::super::write::fits;

/// The most other workbooks, and sheets of one, to link to.
const MOST_OTHERS: usize = 500;
/// How deep brackets may go.
const DEEPEST: usize = 64;

/// What formulas can refer to.
#[derive(Default)]
pub struct Names {
    /// This workbook's sheets, by their name in the old file, and that in the new.
    pub sheets: HashMap<String, String>,
    /// Defined names, in lower case, and each one's name in the new file.
    pub defined: HashMap<String, String>,
    /// Other workbooks: their address and sheets, added as formulas name them.
    pub others: RefCell<Vec<(String, Vec<String>)>>,
}

/// One end of a reference.
#[derive(Clone, Default)]
struct End {
    file: Option<String>,
    sheet: Option<String>,
    col: Option<(u32, bool)>,
    row: Option<(u32, bool)>,
}

/// A bracket that's open: where its argument starts in the output, and what's known of it.
struct Open {
    /// Where the function's name starts, if it's one.
    function: Option<(usize, String)>,
    from: usize,
    count: usize,
    /// The argument is a list of areas, which needs brackets of its own.
    union: bool,
    empty: bool,
}

pub struct Translator<'a> {
    pub names: &'a Names,
    /// How far relative references move: rows and columns.
    pub shift: (i64, i64),
}

impl Translator<'_> {
    /// A cell's formula, with the prefix that says what it's written in.
    pub fn formula(&self, text: &str) -> Option<String> {
        let (space, rest) = match text.split_once('=') {
            Some((space, rest)) if space.is_empty() || space.ends_with(':') => (space, rest),
            _ => ("", text),
        };
        // Excel's own, kept by a program that didn't read it.
        if space == "msoxl:" {
            return self.translate(rest, true, false);
        }
        if !matches!(space, "" | "of:" | "oooc:") {
            return None;
        }
        // Some write it twice.
        self.translate(rest.trim_start_matches('='), false, space == "oooc:")
    }

    /// `excels` for a formula in Excel's own way, and `old` for OpenOffice's before OpenFormula.
    pub fn translate(&self, text: &str, excels: bool, old: bool) -> Option<String> {
        let mut out = String::with_capacity(text.len());
        let mut open: Vec<Open> = Vec::new();
        let mut union = false;
        let mut rest = text;
        while let Some(c) = rest.chars().next() {
            if out.len() > LONGEST_FORMULA * 3 {
                return None;
            }
            let next = &rest[c.len_utf8()..];
            if !matches!(c, ')' | ';' | ',') && !c.is_whitespace() {
                if let Some(o) = open.last_mut() {
                    o.empty = false;
                }
            }
            rest = match c {
                _ if c.is_whitespace() => next,
                '"' => {
                    let (text, after) = string(next, '"')?;
                    out.push_str(&quoted(&text));
                    after
                }
                '[' if !excels => {
                    let end = closing(next)?;
                    out.push_str(&self.reference(&next[..end])?);
                    &next[end + 1..]
                }
                '{' => {
                    let end = next.find('}').filter(|e| !next[..*e].contains('"')).or_else(|| array_end(next))?;
                    out.push_str(&array(&next[..end], excels)?);
                    &next[end + 1..]
                }
                '(' => {
                    out.push('(');
                    open.push(Open { function: None, from: out.len(), count: 1, union: false, empty: true });
                    next
                }
                ')' => {
                    let o = open.pop()?;
                    if let Some((at, name)) = o.function {
                        end_argument(&mut out, o.from, o.union);
                        let count = if o.count == 1 && o.empty { 0 } else { o.count };
                        out.push(')');
                        finish_function(&mut out, at, &name, count, old)?;
                    } else {
                        out.push(')');
                    }
                    next
                }
                ';' | ',' if (c == ';') != excels => {
                    let o = open.last_mut()?;
                    o.function.as_ref()?;
                    end_argument(&mut out, o.from, o.union);
                    out.push(',');
                    (o.from, o.count, o.union, o.empty) = (out.len(), o.count + 1, false, false);
                    next
                }
                '~' | ',' => {
                    out.push(',');
                    match open.last_mut() {
                        Some(o) => o.union = true,
                        None => union = true,
                    }
                    next
                }
                '!' => {
                    out.push(' ');
                    next
                }
                '+' | '-' | '*' | '/' | '^' | '&' | '=' | '<' | '>' | '%' | ':' => {
                    out.push(c);
                    next
                }
                '#' => {
                    const ERRORS: [&str; 7] = ["#N/A", "#DIV/0!", "#VALUE!", "#REF!", "#NAME?", "#NUM!", "#NULL!"];
                    let error = ERRORS.iter().find(|e| rest.starts_with(**e))?;
                    out.push_str(error);
                    &rest[error.len()..]
                }
                '0'..='9' | '.' => {
                    let len = number_length(rest);
                    let value: f64 = rest[..len].parse().ok().filter(|v: &f64| v.is_finite())?;
                    super::super::write::number(&mut out, value);
                    &rest[len..]
                }
                '$' if next.starts_with("$'") => {
                    let (name, after) = string(&next[2..], '\'')?;
                    out.push_str(self.names.defined.get(&name.to_lowercase())?);
                    after
                }
                _ if excels => self.excels_word(rest, &mut out, &mut open)?,
                _ if c.is_alphabetic() || c == '_' => {
                    let len = rest.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.' | '?'))).unwrap_or(rest.len());
                    let (word, after) = rest.split_at(len);
                    if after.trim_start().starts_with('(') {
                        start_function(word, &mut out, &mut open)?;
                        &after.trim_start()[1..]
                    } else {
                        match word.to_ascii_uppercase().as_str() {
                            "TRUE" | "FALSE" => out.push_str(&word.to_ascii_uppercase()),
                            _ => out.push_str(self.names.defined.get(&word.to_lowercase())?),
                        }
                        after
                    }
                }
                _ => return None,
            };
            if open.len() > DEEPEST {
                return None;
            }
        }
        if !open.is_empty() || out.is_empty() || !fits(&out, LONGEST_FORMULA) || !finished(&out) {
            return None;
        }
        Some(if union { format!("({out})") } else { out })
    }

    /// A name, function or reference in a formula that's Excel's already.
    fn excels_word<'t>(&self, rest: &'t str, out: &mut String, open: &mut Vec<Open>) -> Option<&'t str> {
        if let Some(quoted) = rest.strip_prefix('\'') {
            let (sheet, after) = string(quoted, '\'')?;
            out.push_str(&prefix(None, self.names.sheets.get(&sheet)?, None));
            return after.strip_prefix('!');
        }
        let len = rest.find(|c: char| !(c.is_alphanumeric() || matches!(c, '_' | '.' | '?' | '$' | '\\'))).unwrap_or(rest.len());
        let (word, after) = rest.split_at(len);
        if word.is_empty() {
            return None;
        }
        if let Some(after) = after.strip_prefix('(') {
            start_function(word, out, open)?;
            return Some(after);
        }
        if let Some(after) = after.strip_prefix('!') {
            out.push_str(&prefix(None, self.names.sheets.get(word)?, None));
            return Some(after);
        }
        let place = word.replace('$', "").to_ascii_uppercase();
        let letters = place.bytes().take_while(u8::is_ascii_uppercase).count();
        let is_place = letters <= 3 && place[letters..].bytes().all(|b| b.is_ascii_digit());
        if is_place || matches!(place.as_str(), "TRUE" | "FALSE") {
            out.push_str(&word.to_ascii_uppercase());
        } else {
            out.push_str(self.names.defined.get(&word.to_lowercase())?);
        }
        Some(after)
    }

    /// What's in square brackets: `.A1`, `$Sheet2.A1:.B2`, `'file:///a.ods'#$Sheet1.A1`.
    pub fn reference(&self, text: &str) -> Option<String> {
        let ends = split_ends(text);
        let first = self.end(ends.0)?;
        let last = match ends.1 {
            Some(text) => Some(self.end(text)?),
            None => None,
        };
        // Excel's ranges name their sheets at the start, and have one file.
        if last.as_ref().is_some_and(|l| l.sheet.is_some() && (first.sheet.is_none() || l.file.is_some() && l.file != first.file)) {
            return None;
        }
        let sheet = |e: &End| match (&e.file, &e.sheet) {
            (Some(file), Some(sheet)) => Some(Some((Some(self.other(file, sheet)?), sheet.clone()))),
            (None, Some(sheet)) => Some(Some((None, self.names.sheets.get(sheet)?.clone()))),
            _ => Some(None),
        };
        let mut out = String::new();
        if text.contains("#REF!") {
            return Some("#REF!".into());
        }
        if let Some((book, name)) = sheet(&first)? {
            let other = match &last {
                Some(l) => sheet(l)?.map(|s| s.1),
                None => None,
            };
            out = prefix(book, &name, other.as_deref());
        }
        let whole = |e: &End| e.col.is_none() || e.row.is_none();
        match &last {
            None if whole(&first) => return None,
            None => out.push_str(&place(&first)),
            Some(last) => {
                let (mut a, mut b) = (first, last.clone());
                // Every row or every column of the sheet.
                if matches!((a.row, b.row), (Some((0, _)), Some((n, _))) if n == ROWS - 1) {
                    (a.row, b.row) = (None, None);
                } else if matches!((a.col, b.col), (Some((0, _)), Some((n, _))) if n == COLS - 1) {
                    (a.col, b.col) = (None, None);
                }
                if a.col.is_some() != b.col.is_some() || a.row.is_some() != b.row.is_some() {
                    return None;
                }
                out.push_str(&place(&a));
                out.push(':');
                out.push_str(&place(&b));
            }
        }
        Some(out)
    }

    fn other(&self, file: &str, sheet: &str) -> Option<usize> {
        let mut others = self.names.others.borrow_mut();
        let at = others.iter().position(|o| o.0 == file).unwrap_or(others.len());
        if at == others.len() {
            if at >= MOST_OTHERS {
                return None;
            }
            others.push((file.to_string(), Vec::new()));
        }
        if !others[at].1.iter().any(|s| s == sheet) {
            others[at].1.push(sheet.to_string());
        }
        (at < MOST_OTHERS && others[at].1.len() <= MOST_OTHERS).then_some(at + 1)
    }

    fn end(&self, text: &str) -> Option<End> {
        let mut out = End::default();
        let mut rest = text;
        if text.contains("#REF!") {
            return Some(out);
        }
        // Another file's address comes first.
        if let Some(quote) = rest.strip_prefix('\'') {
            let (name, after) = string(quote, '\'')?;
            if let Some(after) = after.strip_prefix('#') {
                out.file = Some(name);
                rest = after;
            }
        }
        let named = rest.strip_prefix('$').unwrap_or(rest);
        let place = if let Some(quote) = named.strip_prefix('\'') {
            let (name, after) = string(quote, '\'')?;
            out.sheet = Some(name);
            after.strip_prefix('.')?
        } else {
            let (sheet, place) = named.rsplit_once('.').unwrap_or(("", rest));
            if !sheet.is_empty() {
                out.sheet = Some(sheet.to_string());
            }
            place
        };
        let bytes = place.as_bytes();
        let mut at = 0;
        let stays = |at: &mut usize| {
            let yes = bytes.get(*at) == Some(&b'$');
            *at += yes as usize;
            yes
        };
        let fixed = stays(&mut at);
        let from = at;
        while bytes.get(at).is_some_and(u8::is_ascii_alphabetic) {
            at += 1;
        }
        let mut row_fixed = fixed;
        if at > from {
            let n =
                bytes[from..at].iter().fold(0u32, |n, b| n.saturating_mul(26).saturating_add((b.to_ascii_uppercase() - b'A') as u32 + 1));
            out.col = Some((self.moved(n - 1, fixed, self.shift.1, COLS)?, fixed));
            row_fixed = stays(&mut at);
        }
        if at < bytes.len() {
            let n: u32 = place[at..].parse().ok()?;
            out.row = Some((self.moved(n.checked_sub(1)?, row_fixed, self.shift.0, ROWS)?, row_fixed));
        }
        (out.col.is_some() || out.row.is_some()).then_some(out)
    }

    fn moved(&self, n: u32, fixed: bool, by: i64, size: u32) -> Option<u32> {
        if n >= size {
            return None;
        }
        Some(if fixed { n } else { (n as i64 + by).rem_euclid(size as i64) as u32 })
    }
}

fn place(e: &End) -> String {
    let mark = |fixed: bool| if fixed { "$" } else { "" };
    let mut out = String::new();
    if let Some((col, fixed)) = e.col {
        out = format!("{}{}", mark(fixed), Column(col));
    }
    if let Some((row, fixed)) = e.row {
        out.push_str(&format!("{}{}", mark(fixed), row + 1));
    }
    out
}

/// The two ends of an area, at the colon that isn't in a name.
pub fn split_ends(text: &str) -> (&str, Option<&str>) {
    let mut inside = false;
    for (at, c) in text.char_indices() {
        match c {
            '\'' => inside = !inside,
            ':' if !inside => return (&text[..at], Some(&text[at + 1..])),
            _ => {}
        }
    }
    (text, None)
}

/// Where a reference's bracket closes, past names in quotes.
fn closing(text: &str) -> Option<usize> {
    let mut inside = false;
    text.char_indices()
        .find(|(_, c)| {
            inside ^= *c == '\'';
            *c == ']' && !inside
        })
        .map(|f| f.0)
}

/// Text up to its closing quote, which is doubled where it's part of it, and what follows.
fn string(text: &str, quote: char) -> Option<(String, &str)> {
    let mut out = String::new();
    let mut chars = text.char_indices().peekable();
    while let Some((at, c)) = chars.next() {
        if c != quote {
            out.push(c);
        } else if chars.peek().is_some_and(|n| n.1 == quote) {
            out.push(quote);
            chars.next();
        } else {
            return Some((out, &text[at + 1..]));
        }
    }
    None
}

fn number_length(text: &str) -> usize {
    let b = text.as_bytes();
    let mut at = b.iter().take_while(|c| c.is_ascii_digit() || **c == b'.').count();
    if matches!(b.get(at), Some(b'e' | b'E')) {
        let sign = matches!(b.get(at + 1), Some(b'+' | b'-')) as usize;
        let digits = b[at + 1 + sign..].iter().take_while(|c| c.is_ascii_digit()).count();
        if digits > 0 {
            at += 1 + sign + digits;
        }
    }
    at
}

fn array_end(text: &str) -> Option<usize> {
    let mut inside = false;
    text.char_indices()
        .find(|(_, c)| {
            inside ^= *c == '"';
            *c == '}' && !inside
        })
        .map(|f| f.0)
}

/// The inside of `{1;2|3;4}`, whose rows Excel ends with semicolons.
fn array(text: &str, excels: bool) -> Option<String> {
    let mut out = String::from("{");
    let mut rest = text;
    let mut waiting = true;
    while let Some(c) = rest.chars().next() {
        let next = &rest[c.len_utf8()..];
        rest = match c {
            _ if c.is_whitespace() => next,
            '"' => {
                let (text, after) = string(next, '"')?;
                out.push_str(&quoted(&text));
                waiting = false;
                after
            }
            ';' | ',' if excels => {
                out.push(c);
                waiting = true;
                next
            }
            ';' | '|' => {
                out.push(if c == ';' { ',' } else { ';' });
                waiting = true;
                next
            }
            '-' | '+' => {
                out.push(c);
                next
            }
            '0'..='9' | '.' => {
                let len = number_length(rest);
                let value: f64 = rest[..len].parse().ok()?;
                super::super::write::number(&mut out, value);
                waiting = false;
                &rest[len..]
            }
            _ => {
                let word = ["TRUE()", "FALSE()", "TRUE", "FALSE", "#N/A", "#DIV/0!", "#VALUE!", "#REF!", "#NAME?", "#NUM!"]
                    .into_iter()
                    .find(|w| rest.get(..w.len()).is_some_and(|r| r.eq_ignore_ascii_case(w)))?;
                out.push_str(word.trim_end_matches("()"));
                waiting = false;
                &rest[word.len()..]
            }
        };
    }
    // Excel has no empty places in these.
    (!waiting && !out.contains(",,") && !out.contains("{,")).then(|| out + "}")
}

/// Whether nothing is missing after the last sign.
fn finished(out: &str) -> bool {
    !out.ends_with(['+', '-', '*', '/', '^', '&', '=', '<', '>', ':', ' ', ','])
}

fn end_argument(out: &mut String, from: usize, union: bool) {
    if union {
        out.insert(from, '(');
        out.push(')');
    }
}

fn start_function(word: &str, out: &mut String, open: &mut Vec<Open>) -> Option<()> {
    let at = out.len();
    out.push('(');
    open.push(Open { function: Some((at, word.to_ascii_uppercase())), from: out.len(), count: 1, union: false, empty: true });
    Some(())
}

/// Puts a function's name before its brackets, now that it's known how many arguments it has.
fn finish_function(out: &mut String, at: usize, name: &str, count: usize, old: bool) -> Option<()> {
    let bare = name.strip_prefix("COM.MICROSOFT.").unwrap_or(name);
    let renamed = match bare {
        // Functions of Excel's that have another way of counting now.
        "LEGACY.CHIDIST" => "CHIDIST",
        "LEGACY.CHIINV" => "CHIINV",
        "LEGACY.CHITEST" => "CHITEST",
        "LEGACY.FDIST" => "FDIST",
        "LEGACY.FINV" => "FINV",
        "LEGACY.NORMSDIST" => "NORMSDIST",
        "LEGACY.NORMSINV" => "NORMSINV",
        "LEGACY.TDIST" => "TDIST",
        // They add up from the start unless they're told not to, and Excel's have to be told.
        "FDIST" | "CHISQDIST" if !old && bare == name && count == if bare == "FDIST" { 3 } else { 2 } => {
            out.insert_str(out.len() - 1, ",TRUE");
            out.insert_str(at, if bare == "FDIST" { "_xlfn.F.DIST" } else { "_xlfn.CHISQ.DIST" });
            return Some(());
        }
        "FDIST" if !old && bare == name => "F.DIST",
        "FINV" if !old && bare == name => "F.INV",
        "CHISQDIST" => "CHISQ.DIST",
        "CHISQINV" => "CHISQ.INV",
        "LOGNORMDIST" if count == 4 => "LOGNORM.DIST",
        "B" => "BINOM.DIST.RANGE",
        "FORMULA" => "FORMULATEXT",
        "SKEWP" => "SKEW.P",
        "ERRORTYPE" => "ERROR.TYPE",
        "EFFECTIVE" => "EFFECT",
        // Below zero, what the third argument says is the other way round in Excel.
        "CEILING" | "FLOOR" if bare == name && count == 3 => return None,
        // These need no step here.
        "CEILING" | "FLOOR" if bare == name && count == 1 => {
            if bare == "CEILING" {
                "CEILING.MATH"
            } else {
                "FLOOR.MATH"
            }
        }
        "ROUND" | "ROUNDUP" | "ROUNDDOWN" if count == 1 => {
            out.insert_str(out.len() - 1, ",0");
            out.insert_str(at, bare);
            return Some(());
        }
        _ => bare,
    };
    let name = function(renamed)?;
    if !arguments(&name, count) {
        return None;
    }
    out.insert_str(at, &name);
    Some(())
}
