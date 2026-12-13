//! mhchem's `\ce{...}` and `\pu{...}`, rewritten as plain TeX math that the TeX parser reads.
//!
//! This is a subset of mhchem, not its full state machine. It covers formulas, charges,
//! oxidation states, isotopes, states of matter, coefficients, bonds, hydrate dots, reaction
//! arrows with text over and under them, precipitate and gas arrows, `{text}` and `$math$`.
//! Anything it does not know is set upright in `\mathrm{...}`.

/// Turns the argument of `\ce{...}` into TeX math: `H2O` becomes `\mathrm{H}_{2}\mathrm{O}` and
/// `A -> B` becomes `\mathrm{A} \longrightarrow \mathrm{B}`.
pub fn ce(src: &str) -> String {
    let mut parts: Vec<(Part, String)> = Vec::new();
    let mut rest = src.trim_start();
    while !rest.is_empty() {
        let (part, len) = match arrow(rest) {
            Some((tex, len)) => ((Part::Operator, tex), len),
            None => {
                let len = word_len(rest);
                (word(&rest[..len]), len)
            }
        };
        parts.push(part);
        rest = rest[len..].trim_start();
    }
    let mut out = String::new();
    for (i, (part, tex)) in parts.iter().enumerate() {
        if i > 0 {
            let after_coefficient = parts[i - 1].0 == Part::Coefficient && *part != Part::Operator;
            out.push_str(if after_coefficient { "\\," } else { " " });
        }
        out.push_str(tex);
    }
    out
}

/// Turns the argument of `\pu{...}` into TeX math: `123 kJ/mol` becomes `123~\mathrm{kJ/mol}`.
/// Numbers stay upright, `1.2e3` becomes `1.2\cdot 10^{3}`, units go in `\mathrm` with their
/// powers outside it, and the units are spaced with `\,`.
pub fn pu(src: &str) -> String {
    let words: Vec<&str> = src.split_whitespace().collect();
    let n = words.iter().take_while(|w| is_number(w)).count();
    let number = words[..n].iter().map(|w| number(w)).collect::<Vec<_>>().join(" ");
    let units = words[n..].iter().map(|w| unit(w)).collect::<Vec<_>>().join("\\,");
    match (number.is_empty(), units.is_empty()) {
        (false, false) => format!("{number}~{units}"),
        (true, _) => units,
        (false, true) => number,
    }
}

#[derive(Copy, Clone, PartialEq)]
enum Part {
    /// A number or `$math$` in front of a formula: a thin space follows it.
    Coefficient,
    Formula,
    /// `+`, an arrow, `\downarrow`: spaced by its own class.
    Operator,
}

/// Reaction arrows, longest first: what mhchem writes, the plain arrow, and the arrow that takes
/// text over and under it.
const ARROWS: &[(&str, &str, &str)] = &[
    ("<=>>", "\\rightleftharpoons", "\\xrightleftharpoons"),
    ("<<=>", "\\rightleftharpoons", "\\xrightleftharpoons"),
    ("<-->", "\\rightleftarrows", "\\xtofrom"),
    ("<=>", "\\rightleftharpoons", "\\xrightleftharpoons"),
    ("<->", "\\longleftrightarrow", "\\xleftrightarrow"),
    ("->", "\\longrightarrow", "\\xrightarrow"),
    ("<-", "\\longleftarrow", "\\xleftarrow"),
];

/// An arrow at the start of `s`, with its `[above][below]` text, and the bytes it takes.
fn arrow(s: &str) -> Option<(String, usize)> {
    let &(mark, plain, extensible) = ARROWS.iter().find(|a| s.starts_with(a.0))?;
    let mut len = mark.len();
    let above = bracket(&s[len..]).inspect(|a| len += a.len() + 2);
    let below = above.and(bracket(&s[len..])).inspect(|b| len += b.len() + 2);
    let tex = match (above, below) {
        (None, _) => plain.to_string(),
        (Some(a), None) => format!("{extensible}{{{}}}", ce(a)),
        (Some(a), Some(b)) => format!("{extensible}[{}]{{{}}}", ce(b), ce(a)),
    };
    Some((tex, len))
}

/// The text inside a `[...]` at the start of `s`.
fn bracket(s: &str) -> Option<&str> {
    s.strip_prefix('[')?;
    let end = closing(s.as_bytes(), b'[', b']')?;
    Some(&s[1..end])
}

/// The index of the bracket that closes the one at `s[0]`.
fn closing(s: &[u8], open: u8, close: u8) -> Option<usize> {
    let mut depth = 0;
    for (i, &b) in s.iter().enumerate() {
        if b == open {
            depth += 1;
        } else if b == close {
            depth -= 1;
            if depth == 0 {
                return Some(i);
            }
        }
    }
    None
}

/// The length of the word at the start of `s`: up to a space or an arrow outside brackets and `$`.
fn word_len(s: &str) -> usize {
    let mut depth = 0usize;
    let mut math = false;
    for (i, c) in s.char_indices() {
        match c {
            '$' => math = !math,
            '(' | '[' | '{' if !math => depth += 1,
            ')' | ']' | '}' if !math => depth = depth.saturating_sub(1),
            _ if math || depth > 0 => {}
            c if c.is_whitespace() => return i,
            _ if i > 0 && ARROWS.iter().any(|a| s[i..].starts_with(a.0)) => return i,
            _ => {}
        }
    }
    s.len()
}

fn word(w: &str) -> (Part, String) {
    match w {
        "+" | "-" | "=" => (Part::Operator, w.to_string()),
        "v" => (Part::Operator, "\\downarrow".to_string()),
        "^" => (Part::Operator, "\\uparrow".to_string()),
        _ => Formula::new(w).run(),
    }
}

/// Reads one word of a `\ce` argument: no spaces outside brackets, braces and `$`.
struct Formula {
    cs: Vec<char>,
    i: usize,
    out: String,
    /// The last thing written was an element, a group or a subscript: digits after it are
    /// subscripts and `+` or `-` is a charge.
    after_unit: bool,
}

impl Formula {
    fn new(w: &str) -> Formula {
        Formula { cs: w.chars().collect(), i: 0, out: String::new(), after_unit: false }
    }

    fn peek(&self, ahead: usize) -> Option<char> {
        self.cs.get(self.i + ahead).copied()
    }

    fn run(mut self) -> (Part, String) {
        let mut start = true;
        while let Some(c) = self.peek(0) {
            if start {
                start = false;
                if self.coefficient() {
                    if self.peek(0).is_none() {
                        return (Part::Coefficient, self.out);
                    }
                    self.out.push_str("\\,");
                    continue;
                }
                if self.isotope() {
                    continue;
                }
            }
            match c {
                c if c.is_alphabetic() => {
                    let name = self.take_while(char::is_alphabetic);
                    self.out.push_str(&format!("\\mathrm{{{name}}}"));
                    self.after_unit = true;
                }
                c if c.is_ascii_digit() => {
                    let digits = self.take_while(|c| c.is_ascii_digit());
                    if self.after_unit {
                        self.out.push_str(&format!("_{{{digits}}}"));
                    } else {
                        self.out.push_str(&digits);
                    }
                }
                '+' if self.after_unit => self.charge('+'),
                '-' if self.after_unit && !matches!(self.peek(1), Some(c) if c.is_uppercase() || c == '(' || c == '[') => self.charge('-'),
                '-' | '=' | '#' => {
                    self.i += 1;
                    self.out.push_str(match c {
                        '-' => "{-}",
                        '=' => "{=}",
                        _ => "{\\equiv}",
                    });
                    self.after_unit = false;
                }
                '^' | '_' => match self.script() {
                    Some(tex) => self.out.push_str(&tex),
                    None => {
                        self.i += 1;
                        self.out.push_str(if c == '^' { " \\uparrow" } else { "\\_" });
                    }
                },
                '(' | '[' => self.group(c),
                '{' => self.text(),
                '$' => self.math(),
                '*' | '.' | '·' => {
                    self.i += 1;
                    self.out.push_str("\\cdot ");
                    self.after_unit = false;
                    start = true;
                }
                '\\' => self.command(),
                _ => {
                    self.i += 1;
                    self.out.push_str(&upright(c));
                    self.after_unit = matches!(c, ')' | ']');
                }
            }
        }
        (Part::Formula, self.out)
    }

    fn take_while(&mut self, f: impl Fn(char) -> bool) -> String {
        let start = self.i;
        while self.peek(0).is_some_and(&f) {
            self.i += 1;
        }
        self.cs[start..self.i].iter().collect()
    }

    /// The text up to the `close` that matches the `open` at the cursor, moving past both.
    fn take_group(&mut self, open: char, close: char) -> Option<String> {
        let mut depth = 0;
        for j in self.i..self.cs.len() {
            if j > self.i && self.cs[j] == close {
                depth -= 1;
                if depth == 0 {
                    let text = self.cs[self.i + 1..j].iter().collect();
                    self.i = j + 1;
                    return Some(text);
                }
            } else if self.cs[j] == open {
                depth += 1;
            }
        }
        None
    }

    /// A leading number (`2`, `0.5`, `1/2`) or `$math$`.
    fn coefficient(&mut self) -> bool {
        match self.peek(0) {
            Some('$') => {
                self.math();
                true
            }
            Some(c) if c.is_ascii_digit() => {
                let mut n = self.take_while(|c| c.is_ascii_digit());
                if matches!(self.peek(0), Some('.' | ',')) && self.peek(1).is_some_and(|c| c.is_ascii_digit()) {
                    n.push_str(if self.peek(0) == Some(',') { "{,}" } else { "." });
                    self.i += 1;
                    n.push_str(&self.take_while(|c| c.is_ascii_digit()));
                }
                if self.peek(0) == Some('/') && self.peek(1).is_some_and(|c| c.is_ascii_digit()) {
                    self.i += 1;
                    let den = self.take_while(|c| c.is_ascii_digit());
                    n = format!("\\frac{{{n}}}{{{den}}}");
                }
                self.out.push_str(&n);
                true
            }
            _ => false,
        }
    }

    /// Mass and atomic numbers before an element: `^{227}_{90}Th`.
    fn isotope(&mut self) -> bool {
        let start = self.i;
        let mut scripts = String::new();
        while matches!(self.peek(0), Some('^' | '_')) {
            match self.script() {
                Some(tex) => scripts.push_str(&tex),
                None => break,
            }
        }
        if scripts.is_empty() || !self.peek(0).is_some_and(char::is_alphabetic) {
            self.i = start;
            return false;
        }
        self.out.push_str("{}");
        self.out.push_str(&scripts);
        true
    }

    /// `^` or `_` and what it raises or lowers: `{...}`, a number with its sign (`2-`), or one
    /// letter. An oxidation state in Roman numerals is set upright.
    fn script(&mut self) -> Option<String> {
        let start = self.i;
        let mark = self.cs[self.i];
        self.i += 1;
        let text = match self.peek(0) {
            Some('{') => self.take_group('{', '}')?,
            _ => {
                let mut t = self.take_while(|c| c.is_ascii_digit());
                t.push_str(&self.take_while(|c| c == '+' || c == '-'));
                if t.is_empty() && self.peek(0).is_some_and(char::is_alphanumeric) {
                    t.push(self.cs[self.i]);
                    self.i += 1;
                }
                t
            }
        };
        if text.is_empty() {
            self.i = start;
            return None;
        }
        self.after_unit = true;
        let roman = text.chars().all(|c| "IVXLCDM".contains(c));
        Some(if roman { format!("{mark}{{\\mathrm{{{text}}}}}") } else { format!("{mark}{{{text}}}") })
    }

    /// A charge written straight after a formula: `Na+`, `Cl-`.
    fn charge(&mut self, sign: char) {
        let signs = self.take_while(|c| c == sign);
        self.out.push_str(&format!("^{{{signs}}}"));
    }

    /// `(...)` or `[...]`. Parentheses around lowercase letters are a state: `(aq)`.
    fn group(&mut self, open: char) {
        let close = if open == '(' { ')' } else { ']' };
        let Some(inner) = self.take_group(open, close) else {
            self.i += 1;
            self.out.push(open);
            return;
        };
        if open == '(' && !inner.is_empty() && inner.chars().all(|c| c.is_ascii_lowercase()) {
            self.out.push_str(&format!("\\mathrm{{({inner})}}"));
        } else {
            let (_, tex) = Formula::new(&inner).run();
            self.out.push_str(&format!("{open}{tex}{close}"));
        }
        self.after_unit = true;
    }

    /// `{text}`, set as `\\text{text}`.
    fn text(&mut self) {
        match self.take_group('{', '}') {
            Some(text) => self.out.push_str(&format!("\\text{{{text}}}")),
            None => {
                self.i += 1;
                self.out.push_str("\\{");
            }
        }
        self.after_unit = true;
    }

    /// `$math$`, passed through as a group.
    fn math(&mut self) {
        match self.take_group('$', '$') {
            Some(tex) => self.out.push_str(&format!("{{{tex}}}")),
            None => {
                self.i += 1;
                self.out.push_str("\\$");
            }
        }
        self.after_unit = true;
    }

    /// A TeX command and the `{...}` arguments right after it, passed through.
    fn command(&mut self) {
        self.i += 1;
        let mut name = self.take_while(|c| c.is_ascii_alphabetic());
        if name.is_empty() {
            name.extend(self.peek(0));
            self.i += usize::from(!name.is_empty());
        }
        self.out.push('\\');
        self.out.push_str(&name);
        let mut args = false;
        while self.peek(0) == Some('{') {
            match self.take_group('{', '}') {
                Some(arg) => self.out.push_str(&format!("{{{arg}}}")),
                None => break,
            }
            args = true;
        }
        if !args && name.chars().all(|c| c.is_ascii_alphabetic()) {
            self.out.push(' ');
        }
        self.after_unit = true;
    }
}

/// An unknown character, upright, with TeX's special characters escaped.
fn upright(c: char) -> String {
    match c {
        ')' | ']' | '+' | ',' | ';' | ':' | '/' | '\'' => c.to_string(),
        '&' | '%' | '}' => format!("\\mathrm{{\\{c}}}"),
        _ => format!("\\mathrm{{{c}}}"),
    }
}

fn is_number(w: &str) -> bool {
    let mut chars = w.chars();
    match chars.next() {
        Some(c) if c.is_ascii_digit() => true,
        Some('+' | '-' | '.' | '±') => w == "+-" || w == "±" || chars.any(|c| c.is_ascii_digit()),
        _ => false,
    }
}

/// A number with `±` (`+-`), a decimal comma and an exponent (`1.2e-3`).
fn number(w: &str) -> String {
    w.replace('±', "+-").split("+-").map(scientific).collect::<Vec<_>>().join("\\pm ")
}

fn scientific(n: &str) -> String {
    let decimal = |s: &str| s.replace(',', "{,}");
    let exponent = n.find(['e', 'E']).filter(|&k| {
        let e = n[k + 1..].trim_start_matches(['+', '-']);
        k > 0 && !e.is_empty() && e.chars().all(|c| c.is_ascii_digit())
    });
    match exponent {
        Some(k) => format!("{}\\cdot 10^{{{}}}", decimal(&n[..k]), &n[k + 1..]),
        None => decimal(n),
    }
}

/// One unit word: `kJ/mol` becomes `\mathrm{kJ/mol}`, `mol-1` becomes `\mathrm{mol}^{-1}` and
/// `kg*m` becomes `\mathrm{kg}\cdot \mathrm{m}`.
fn unit(w: &str) -> String {
    let cs: Vec<char> = w.chars().collect();
    let mut out = String::new();
    let mut name = String::new();
    let flush = |out: &mut String, name: &mut String| {
        if !name.is_empty() {
            out.push_str(&format!("\\mathrm{{{}}}", name.replace('%', "\\%")));
            name.clear();
        }
    };
    let mut i = 0;
    while i < cs.len() {
        let c = cs[i];
        if c == '^' || (!name.is_empty() && (c.is_ascii_digit() || c == '-' || c == '+')) {
            i += usize::from(c == '^');
            let start = i;
            if cs.get(i) == Some(&'{') {
                while i < cs.len() && cs[i] != '}' {
                    i += 1;
                }
                i = (i + 1).min(cs.len());
            } else {
                i += usize::from(matches!(cs.get(i), Some('-' | '+')));
                while cs.get(i).is_some_and(|c| c.is_ascii_digit()) {
                    i += 1;
                }
            }
            let power: String = cs[start..i].iter().filter(|&&c| c != '{' && c != '}').collect();
            flush(&mut out, &mut name);
            out.push_str(&format!("^{{{power}}}"));
            continue;
        }
        match c {
            '*' | '.' | '·' => {
                flush(&mut out, &mut name);
                out.push_str("\\cdot ");
            }
            '/' if name.is_empty() => out.push('/'),
            _ => name.push(c),
        }
        i += 1;
    }
    flush(&mut out, &mut name);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formulas() {
        let cases = [
            ("H2O", r"\mathrm{H}_{2}\mathrm{O}"),
            ("CO3^2-", r"\mathrm{CO}_{3}^{2-}"),
            ("Fe^{3+}", r"\mathrm{Fe}^{3+}"),
            ("Fe3+", r"\mathrm{Fe}_{3}^{+}"),
            ("Fe^{II}", r"\mathrm{Fe}^{\mathrm{II}}"),
            ("Mn^{VII}O4-", r"\mathrm{Mn}^{\mathrm{VII}}\mathrm{O}_{4}^{-}"),
            ("^{227}_{90}Th", r"{}^{227}_{90}\mathrm{Th}"),
            ("^14C", r"{}^{14}\mathrm{C}"),
            ("e-", r"\mathrm{e}^{-}"),
            ("Ca(OH)2", r"\mathrm{Ca}(\mathrm{OH})_{2}"),
            ("(NH4)2S", r"(\mathrm{NH}_{4})_{2}\mathrm{S}"),
            ("[Cu(NH3)4]^2+", r"[\mathrm{Cu}(\mathrm{NH}_{3})_{4}]^{2+}"),
            ("C_nH_{2n+2}", r"\mathrm{C}_{n}\mathrm{H}_{2n+2}"),
            ("H2O(l)", r"\mathrm{H}_{2}\mathrm{O}\mathrm{(l)}"),
            ("C=O", r"\mathrm{C}{=}\mathrm{O}"),
            ("HC#CH", r"\mathrm{HC}{\equiv}\mathrm{CH}"),
            ("CH3-CH3", r"\mathrm{CH}_{3}{-}\mathrm{CH}_{3}"),
            ("CuSO4*5H2O", r"\mathrm{CuSO}_{4}\cdot 5\,\mathrm{H}_{2}\mathrm{O}"),
            ("CuSO4.5H2O", r"\mathrm{CuSO}_{4}\cdot 5\,\mathrm{H}_{2}\mathrm{O}"),
            ("KCr(SO4)2*12H2O", r"\mathrm{KCr}(\mathrm{SO}_{4})_{2}\cdot 12\,\mathrm{H}_{2}\mathrm{O}"),
            ("1/2O2", r"\frac{1}{2}\,\mathrm{O}_{2}"),
            ("0.5H2O", r"0.5\,\mathrm{H}_{2}\mathrm{O}"),
            ("$x$ H2O", r"{x}\,\mathrm{H}_{2}\mathrm{O}"),
            ("\\alpha-Fe", r"\alpha {-}\mathrm{Fe}"),
            ("?", r"\mathrm{?}"),
            ("", ""),
        ];
        for (src, tex) in cases {
            assert_eq!(ce(src), tex, "\\ce{{{src}}}");
        }
    }

    #[test]
    fn reactions() {
        let cases = [
            ("2H2 + O2 -> 2H2O", r"2\,\mathrm{H}_{2} + \mathrm{O}_{2} \longrightarrow 2\,\mathrm{H}_{2}\mathrm{O}"),
            (
                "CH4 + 2 O2 -> CO2 + 2 H2O",
                r"\mathrm{CH}_{4} + 2\,\mathrm{O}_{2} \longrightarrow \mathrm{CO}_{2} + 2\,\mathrm{H}_{2}\mathrm{O}",
            ),
            ("Na+ + Cl- -> NaCl(s)", r"\mathrm{Na}^{+} + \mathrm{Cl}^{-} \longrightarrow \mathrm{NaCl}\mathrm{(s)}"),
            ("Ag+ + Cl- -> AgCl v", r"\mathrm{Ag}^{+} + \mathrm{Cl}^{-} \longrightarrow \mathrm{AgCl} \downarrow"),
            ("CaCO3 -> CaO + CO2 ^", r"\mathrm{CaCO}_{3} \longrightarrow \mathrm{CaO} + \mathrm{CO}_{2} \uparrow"),
            ("A <- B", r"\mathrm{A} \longleftarrow \mathrm{B}"),
            ("A <-> B", r"\mathrm{A} \longleftrightarrow \mathrm{B}"),
            ("A <=> B", r"\mathrm{A} \rightleftharpoons \mathrm{B}"),
            ("A <=>> B", r"\mathrm{A} \rightleftharpoons \mathrm{B}"),
            ("A<->B", r"\mathrm{A} \longleftrightarrow \mathrm{B}"),
            ("A ->[H2O] B", r"\mathrm{A} \xrightarrow{\mathrm{H}_{2}\mathrm{O}} \mathrm{B}"),
            ("A ->[H2O][{heat}] B", r"\mathrm{A} \xrightarrow[\text{heat}]{\mathrm{H}_{2}\mathrm{O}} \mathrm{B}"),
            ("Hg^2+ ->[I-] HgI2", r"\mathrm{Hg}^{2+} \xrightarrow{\mathrm{I}^{-}} \mathrm{HgI}_{2}"),
            (
                "Zn^2+ <=>[+ 2OH-][+ 2H+] Zn(OH)2 v",
                r"\mathrm{Zn}^{2+} \xrightleftharpoons[+ 2\,\mathrm{H}^{+}]{+ 2\,\mathrm{OH}^{-}} \mathrm{Zn}(\mathrm{OH})_{2} \downarrow",
            ),
            ("{Gluconic Acid} + H2O2", r"\text{Gluconic Acid} + \mathrm{H}_{2}\mathrm{O}_{2}"),
            (
                "NH4+ + OH- <=> NH3 + H2O",
                r"\mathrm{NH}_{4}^{+} + \mathrm{OH}^{-} \rightleftharpoons \mathrm{NH}_{3} + \mathrm{H}_{2}\mathrm{O}",
            ),
        ];
        for (src, tex) in cases {
            assert_eq!(ce(src), tex, "\\ce{{{src}}}");
        }
    }

    #[test]
    fn units() {
        let cases = [
            ("123 kJ/mol", r"123~\mathrm{kJ/mol}"),
            ("123 kJ mol-1", r"123~\mathrm{kJ}\,\mathrm{mol}^{-1}"),
            ("8.314 J K-1 mol-1", r"8.314~\mathrm{J}\,\mathrm{K}^{-1}\,\mathrm{mol}^{-1}"),
            ("1.2e3 kJ", r"1.2\cdot 10^{3}~\mathrm{kJ}"),
            ("1.23e-4 mol/L", r"1.23\cdot 10^{-4}~\mathrm{mol/L}"),
            ("-5 °C", r"-5~\mathrm{°C}"),
            ("10 m/s^2", r"10~\mathrm{m/s}^{2}"),
            ("0,5 g", r"0{,}5~\mathrm{g}"),
            ("3+-0.1 m", r"3\pm 0.1~\mathrm{m}"),
            ("5 kg*m", r"5~\mathrm{kg}\cdot \mathrm{m}"),
            ("kJ mol-1", r"\mathrm{kJ}\,\mathrm{mol}^{-1}"),
            ("42", "42"),
        ];
        for (src, tex) in cases {
            assert_eq!(pu(src), tex, "\\pu{{{src}}}");
        }
    }
}
