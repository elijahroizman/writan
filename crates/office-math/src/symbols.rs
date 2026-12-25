//! TeX control words that stand for a character: math symbols, named operators, accents,
//! delimiters and text-mode symbols. Names, characters and classes follow the MathJax packages
//! Writan used to load: base, ams, gensymb, upgreek, mathtools, textcomp and textmacros.
//!
//! Each table is sorted by name and searched with a binary search. A unit test checks the order and
//! that no name appears twice. The big ones are text files, a line for each name with tabs between,
//! which are searched as they are. Word loads those with the code that reads them, and not with the
//! rest of its engine (`scripts/engine.mjs`).

use std::cmp::Ordering;

use crate::node::Class;

/// A math-mode control word that stands for one character: `\alpha` is ('α', Ord), `\le` is
/// ('≤', Rel), `\sum` is ('∑', Op, large).
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Symbol {
    pub ch: char,
    pub class: Class,
    /// A large operator (∑, ∫, ⋃): drawn bigger in display style.
    pub large: bool,
    /// A letter TeX treats as a variable: Greek, ℓ, ℏ, ı and ȷ. TeX sets lowercase Greek, ı and ȷ
    /// in italic and capital Greek upright, unless the name starts with `var`.
    pub letter: bool,
}

/// Looks up a math symbol by its name without the backslash. Control symbols drop the backslash
/// too: `\{` is `"{"` and `\|` is `"|"`.
pub fn symbol(name: &str) -> Option<Symbol> {
    let (ch, kind) = find_line(SYMBOLS, name)?.split_once('\t')?;
    let class = match kind {
        "op" | "large" => Class::Op,
        "bin" => Class::Bin,
        "rel" => Class::Rel,
        "open" => Class::Open,
        "close" => Class::Close,
        "punct" => Class::Punct,
        "inner" => Class::Inner,
        _ => Class::Ord,
    };
    Some(Symbol { ch: ch.chars().next()?, class, large: kind == "large", letter: kind == "letter" })
}

/// A named operator written upright: `\sin` is ("sin", false), `\lim` is ("lim", true). The flag
/// says whether its limits go above and below in display style. `\varliminf`, `\varlimsup`,
/// `\varinjlim` and `\varprojlim` come back as plain "lim": the bar or arrow under or over it is
/// the parser's to add.
pub fn named_operator(name: &str) -> Option<(&'static str, bool)> {
    find(NAMED_OPERATORS, name)
}

/// An accent drawn over or under its base.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Accent {
    pub ch: char,
    pub over: bool,
    /// Grows to the base's width: `\widehat`, `\overbrace`, `\overrightarrow`.
    pub stretchy: bool,
}

/// Looks up an accent command (`\hat`, `\widehat`, `\overbrace`, `\underbrace` ...) by name.
/// `\overline` and `\underline` are not accents: they are `Node::Bar`.
pub fn accent(name: &str) -> Option<Accent> {
    find(ACCENTS, name)
}

/// What a delimiter after `\left`, `\right`, `\middle` or `\big` draws. `name` is a control word
/// without its backslash (`"langle"`, `"{"` for `\{`) or a single character (`"("`, `"|"`, `"⌈"`).
/// `\|` is passed with its backslash, `"\\|"`, because a bare `"|"` is the single bar. `.` is the
/// empty delimiter, `Some(None)`; `<` and `>` are angle brackets.
pub fn delimiter(name: &str) -> Option<Option<char>> {
    let mut chars = name.chars();
    match (chars.next(), chars.next()) {
        (Some('.'), None) => Some(None),
        (Some('<'), None) => Some(Some('⟨')),
        (Some('>'), None) => Some(Some('⟩')),
        (Some(c), None) if "()[]/|".contains(c) || DELIMITERS.iter().any(|&(_, d)| d == c) => Some(Some(c)),
        _ => find(DELIMITERS, name).map(Some),
    }
}

/// Looks up a text-mode control word used inside `\text{...}` (`\textdegree`, `\ss`, `\%` ...)
/// by its name without the backslash.
pub fn text_symbol(name: &str) -> Option<&'static str> {
    find_line(TEXT_SYMBOLS, name)
}

/// The combining character a text-mode accent puts on the next letter: `\'e` is e + U+0301.
pub fn text_accent(name: &str) -> Option<char> {
    Some(match name {
        "'" => '\u{301}',
        "`" => '\u{300}',
        "^" => '\u{302}',
        "\"" => '\u{308}',
        "~" => '\u{303}',
        "=" => '\u{304}',
        "." => '\u{307}',
        "u" => '\u{306}',
        "v" => '\u{30C}',
        "H" => '\u{30B}',
        "r" => '\u{30A}',
        "c" => '\u{327}',
        "k" => '\u{328}',
        "d" => '\u{323}',
        "b" => '\u{331}',
        "t" => '\u{361}',
        _ => return None,
    })
}

/// Every math-mode control word: its character, and its class or `large` or `letter` (see [`Symbol`]).
const SYMBOLS: &str = include_str!("symbols.dat");

/// Text-mode symbols: textcomp, textmacros, gensymb and the LaTeX letters and escapes. textcomp's
/// old-style figures are left out: they need a font variant, not a character.
const TEXT_SYMBOLS: &str = include_str!("text_symbols.dat");

/// What follows `name` and a tab on its line of `table`, whose lines are sorted by name.
pub(crate) fn find_line(table: &'static str, name: &str) -> Option<&'static str> {
    let bytes = table.as_bytes();
    let (mut low, mut high) = (0, table.len());
    while low < high {
        let middle = (low + high) / 2;
        let start = bytes[..middle].iter().rposition(|b| *b == b'\n').map_or(0, |i| i + 1);
        let end = bytes[middle..].iter().position(|b| *b == b'\n').map_or(table.len(), |i| middle + i);
        let (key, rest) = table[start..end].split_once('\t')?;
        match key.cmp(name) {
            Ordering::Less => low = end + 1,
            Ordering::Greater => high = start,
            // A checkout on Windows can have the other line endings.
            Ordering::Equal => return Some(rest.trim_end_matches('\r')),
        }
    }
    None
}

fn find<T: Copy>(table: &[(&str, T)], name: &str) -> Option<T> {
    table.binary_search_by(|&(n, _)| n.cmp(name)).ok().map(|i| table[i].1)
}

// Named operators: base `NamedFn` (limits beside) and `NamedOp` (limits above and below), and the
// ams additions. The space inside "lim inf" is a thin space, U+2009.
const NAMED_OPERATORS: &[(&str, (&str, bool))] = &[
    ("Pr", ("Pr", true)),
    ("arccos", ("arccos", false)),
    ("arcsin", ("arcsin", false)),
    ("arctan", ("arctan", false)),
    ("arg", ("arg", false)),
    ("cos", ("cos", false)),
    ("cosh", ("cosh", false)),
    ("cot", ("cot", false)),
    ("coth", ("coth", false)),
    ("csc", ("csc", false)),
    ("deg", ("deg", false)),
    ("det", ("det", true)),
    ("dim", ("dim", false)),
    ("exp", ("exp", false)),
    ("gcd", ("gcd", true)),
    ("hom", ("hom", false)),
    ("inf", ("inf", true)),
    ("injlim", ("inj\u{2009}lim", true)),
    ("ker", ("ker", false)),
    ("lg", ("lg", false)),
    ("lim", ("lim", true)),
    ("liminf", ("lim\u{2009}inf", true)),
    ("limsup", ("lim\u{2009}sup", true)),
    ("ln", ("ln", false)),
    ("log", ("log", false)),
    ("max", ("max", true)),
    ("min", ("min", true)),
    ("projlim", ("proj\u{2009}lim", true)),
    ("sec", ("sec", false)),
    ("sin", ("sin", false)),
    ("sinh", ("sinh", false)),
    ("sup", ("sup", true)),
    ("tan", ("tan", false)),
    ("tanh", ("tanh", false)),
    ("varinjlim", ("lim", true)),
    ("varliminf", ("lim", true)),
    ("varlimsup", ("lim", true)),
    ("varprojlim", ("lim", true)),
];

const fn over(ch: char, stretchy: bool) -> Accent {
    Accent { ch, over: true, stretchy }
}
const fn under(ch: char, stretchy: bool) -> Accent {
    Accent { ch, over: false, stretchy }
}

// Accents use the spacing forms the font draws over a base, except `\vec` and the triple and
// quadruple dots, which only exist as combining characters.
const ACCENTS: &[(&str, Accent)] = &[
    ("acute", over('´', false)),
    ("bar", over('¯', false)),
    ("breve", over('˘', false)),
    ("check", over('ˇ', false)),
    ("ddddot", over('\u{20DC}', false)),
    ("dddot", over('\u{20DB}', false)),
    ("ddot", over('¨', false)),
    ("dot", over('˙', false)),
    ("grave", over('`', false)),
    ("hat", over('ˆ', false)),
    ("mathring", over('˚', false)),
    ("overbrace", over('⏞', true)),
    ("overbracket", over('⎴', true)),
    ("overleftarrow", over('←', true)),
    ("overleftrightarrow", over('↔', true)),
    ("overparen", over('⏜', true)),
    ("overrightarrow", over('→', true)),
    ("tilde", over('˜', false)),
    ("underbrace", under('⏟', true)),
    ("underbracket", under('⎵', true)),
    ("underleftarrow", under('←', true)),
    ("underleftrightarrow", under('↔', true)),
    ("underparen", under('⏝', true)),
    ("underrightarrow", under('→', true)),
    ("utilde", under('˜', true)),
    ("vec", over('\u{20D7}', false)),
    ("widecheck", over('ˇ', true)),
    ("widehat", over('ˆ', true)),
    ("widetilde", over('˜', true)),
];

// Delimiter names. Single characters are handled in `delimiter`.
const DELIMITERS: &[(&str, char)] = &[
    ("Arrowvert", '‖'),
    ("Downarrow", '⇓'),
    ("Uparrow", '⇑'),
    ("Updownarrow", '⇕'),
    ("Vert", '‖'),
    ("\\|", '‖'),
    ("arrowvert", '⏐'),
    ("backslash", '\\'),
    ("bracevert", '⎪'),
    ("downarrow", '↓'),
    ("gt", '⟩'),
    ("lVert", '‖'),
    ("langle", '⟨'),
    ("lbrace", '{'),
    ("lbrack", '['),
    ("lceil", '⌈'),
    ("lfloor", '⌊'),
    ("lgroup", '⟮'),
    ("llbracket", '⟦'),
    ("llcorner", '⌞'),
    ("lmoustache", '⎰'),
    ("lparen", '('),
    ("lrcorner", '⌟'),
    ("lt", '⟨'),
    ("lvert", '|'),
    ("rVert", '‖'),
    ("rangle", '⟩'),
    ("rbrace", '}'),
    ("rbrack", ']'),
    ("rceil", '⌉'),
    ("rfloor", '⌋'),
    ("rgroup", '⟯'),
    ("rmoustache", '⎱'),
    ("rparen", ')'),
    ("rrbracket", '⟧'),
    ("rvert", '|'),
    ("ulcorner", '⌜'),
    ("uparrow", '↑'),
    ("updownarrow", '↕'),
    ("urcorner", '⌝'),
    ("vert", '|'),
    ("{", '{'),
    ("}", '}'),
];

#[cfg(test)]
mod tests {
    use super::*;

    const fn sym(ch: char, class: Class) -> Symbol {
        Symbol { ch, class, large: false, letter: false }
    }
    const fn letter(ch: char) -> Symbol {
        Symbol { ch, class: Class::Ord, large: false, letter: true }
    }
    const fn large(ch: char) -> Symbol {
        Symbol { ch, class: Class::Op, large: true, letter: false }
    }
    const fn ord(ch: char) -> Symbol {
        sym(ch, Class::Ord)
    }
    const fn rel(ch: char) -> Symbol {
        sym(ch, Class::Rel)
    }
    const fn open(ch: char) -> Symbol {
        sym(ch, Class::Open)
    }
    const fn close(ch: char) -> Symbol {
        sym(ch, Class::Close)
    }

    fn assert_sorted<T>(table: &[(&str, T)]) {
        for pair in table.windows(2) {
            assert!(pair[0].0 < pair[1].0, "{:?} must come before {:?}", pair[0].0, pair[1].0);
        }
    }

    #[test]
    fn tables_are_sorted_without_duplicates() {
        assert_sorted(NAMED_OPERATORS);
        assert_sorted(ACCENTS);
        assert_sorted(DELIMITERS);
        for table in [SYMBOLS, TEXT_SYMBOLS, include_str!("colors.dat")] {
            let lines: Vec<_> = table.lines().map(|l| l.split_once('\t').unwrap()).collect();
            assert_sorted(&lines);
            for (name, rest) in lines {
                assert_eq!(find_line(table, name), Some(rest));
            }
        }
        for line in SYMBOLS.lines() {
            let kind = line.rsplit('\t').next().unwrap();
            assert!(["ord", "op", "bin", "rel", "open", "close", "punct", "inner", "large", "letter"].contains(&kind), "{line:?}");
        }
    }

}
