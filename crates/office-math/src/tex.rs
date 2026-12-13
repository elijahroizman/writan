//! Reads TeX math (LaTeX with amsmath and the packages MathJax offered) into the math tree.
//!
//! It is a small TeX: input becomes tokens, user macros (`\newcommand`, `\def`) expand into more
//! tokens, and the parser builds atoms with their scripts, fractions, fences and environments.
//! A command it doesn't know shows in red as written, as MathJax's `noundefined` did.

use std::collections::HashMap;

use crate::node::*;
use crate::omml::{is_large_op, operator_class};
use crate::symbols;

#[derive(Copy, Clone, Debug, PartialEq)]
enum Tok<'a> {
    /// A control sequence, without its backslash.
    Cs(&'a str),
    Char(char),
    Open,
    Close,
    Sup,
    Sub,
    Amp,
    /// `#1` … `#9` in a macro body.
    Param(u8),
    /// A space, kept only where text mode needs it.
    Space,
}

/// Reads `src` as TeX math, shown on its own line when `display`.
pub fn parse(src: &str, display: bool) -> Result<Math, String> {
    let mut p = Parser::new(src);
    let mut tag = None;
    let root = p.top(&mut tag)?;
    Ok(Math { root, display, tag })
}

fn tokenize(src: &str) -> Vec<Tok<'_>> {
    let bytes = src.as_bytes();
    let mut out = Vec::with_capacity(bytes.len() / 2 + 8);
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        match b {
            b'\\' => {
                i += 1;
                if i >= bytes.len() {
                    out.push(Tok::Cs(""));
                    continue;
                }
                if bytes[i].is_ascii_alphabetic() {
                    let start = i;
                    while i < bytes.len() && bytes[i].is_ascii_alphabetic() {
                        i += 1;
                    }
                    out.push(Tok::Cs(&src[start..i]));
                    // Spaces after a control word end it.
                    while i < bytes.len() {
                        if bytes[i].is_ascii_whitespace() {
                            i += 1;
                        } else if bytes[i] >= 0x80 {
                            let ch = src[i..].chars().next().unwrap();
                            if !ch.is_whitespace() {
                                break;
                            }
                            i += ch.len_utf8();
                        } else {
                            break;
                        }
                    }
                } else {
                    let ch = src[i..].chars().next().unwrap();
                    let end = i + ch.len_utf8();
                    out.push(Tok::Cs(&src[i..end]));
                    i = end;
                }
            }
            b'{' => {
                out.push(Tok::Open);
                i += 1;
            }
            b'}' => {
                out.push(Tok::Close);
                i += 1;
            }
            b'^' => {
                out.push(Tok::Sup);
                i += 1;
            }
            b'_' => {
                out.push(Tok::Sub);
                i += 1;
            }
            b'&' => {
                out.push(Tok::Amp);
                i += 1;
            }
            b'#' if i + 1 < bytes.len() && bytes[i + 1].is_ascii_digit() => {
                out.push(Tok::Param(bytes[i + 1] - b'0'));
                i += 2;
            }
            b'%' => {
                i += 1;
                while i < bytes.len() && bytes[i] != b'\n' {
                    i += 1;
                }
            }
            b' ' | b'\t' | b'\n' | b'\r' => {
                i += 1;
                while i < bytes.len() && bytes[i].is_ascii_whitespace() {
                    i += 1;
                }
                out.push(Tok::Space);
            }
            b if b < 0x80 => {
                out.push(Tok::Char(b as char));
                i += 1;
            }
            _ => {
                let ch = src[i..].chars().next().unwrap();
                i += ch.len_utf8();
                if ch.is_whitespace() {
                    while i < bytes.len() {
                        let n = src[i..].chars().next().unwrap();
                        if !n.is_whitespace() {
                            break;
                        }
                        i += n.len_utf8();
                    }
                    out.push(Tok::Space);
                } else {
                    out.push(Tok::Char(ch));
                }
            }
        }
    }
    out
}

#[derive(Clone)]
struct Macro<'a> {
    args: u8,
    default: Option<Vec<Tok<'a>>>,
    body: Vec<Tok<'a>>,
}

/// What ends a list being read.
#[derive(Copy, Clone, PartialEq)]
enum Stop {
    /// The end of input.
    Eof,
    /// A closing brace.
    Group,
    /// `\right` (not read).
    Right,
    /// A cell's end: `&`, `\\` or `\end` (not read).
    Cell,
    /// `]`, for an optional argument read as math.
    Bracket,
}

/// Font and style switches in force, which a group's end restores.
#[derive(Clone, Copy, Default)]
struct State {
    variant: Option<Variant>,
}

/// A row in a table, as it's read.
#[derive(Default)]
struct RowRead {
    cells: Vec<Node>,
    tag: Option<Node>,
    gap: f64,
    line_above: Line,
}

struct Parser<'a> {
    /// Tokens still to read, last first.
    toks: Vec<Tok<'a>>,
    macros: HashMap<&'a str, Macro<'a>>,
    envs: HashMap<String, (u8, Vec<Tok<'a>>, Vec<Tok<'a>>)>,
    colors: HashMap<String, u32>,
    state: State,
    expansions: usize,
    /// How deeply lists are nested (groups, arguments, macros read as arguments).
    depth: usize,
    /// `\tag` seen in the list being read, for the row or equation holding it.
    tag: Option<Node>,
}

const MAX_EXPANSIONS: usize = 10_000;
/// Deeper than this is an error rather than a stack overflow (`\def\x{\sqrt\x}\sqrt\x`). Each level
/// costs about 10 KB of stack in a release build; real equations nest a few levels.
const MAX_DEPTH: usize = 50;

impl<'a> Parser<'a> {
    fn new(src: &'a str) -> Parser<'a> {
        let mut toks = tokenize(src);
        toks.reverse();
        Parser {
            toks,
            macros: HashMap::new(),
            envs: HashMap::new(),
            colors: HashMap::new(),
            state: State::default(),
            expansions: 0,
            depth: 0,
            tag: None,
        }
    }

    // ---- reading tokens ----

    fn peek(&self) -> Option<Tok<'a>> {
        self.toks.last().copied()
    }

    fn next(&mut self) -> Option<Tok<'a>> {
        self.toks.pop()
    }

    fn push_front(&mut self, toks: &[Tok<'a>]) {
        self.toks.extend(toks.iter().rev().copied());
    }

    fn skip_spaces(&mut self) {
        while self.peek() == Some(Tok::Space) {
            self.toks.pop();
        }
    }

    fn peek_nonspace(&mut self) -> Option<Tok<'a>> {
        self.skip_spaces();
        self.peek()
    }

    fn is_char(&mut self, c: char) -> bool {
        self.peek_nonspace() == Some(Tok::Char(c))
    }

    /// A macro argument as tokens: a braced group without its braces, or one token.
    fn arg_toks(&mut self) -> Result<Vec<Tok<'a>>, String> {
        self.skip_spaces();
        match self.next() {
            Some(Tok::Open) => self.group_toks(),
            Some(t) => Ok(vec![t]),
            None => Err("Missing argument".into()),
        }
    }

    /// Tokens up to the matching closing brace (the opening one already read).
    fn group_toks(&mut self) -> Result<Vec<Tok<'a>>, String> {
        let mut depth = 0;
        let mut out = Vec::new();
        loop {
            match self.next() {
                None => return Err("Missing close brace".into()),
                Some(Tok::Open) => {
                    depth += 1;
                    out.push(Tok::Open);
                }
                Some(Tok::Close) if depth == 0 => return Ok(out),
                Some(Tok::Close) => {
                    depth -= 1;
                    out.push(Tok::Close);
                }
                Some(t) => out.push(t),
            }
        }
    }

    /// An optional `[...]` argument as tokens.
    fn opt_toks(&mut self) -> Option<Vec<Tok<'a>>> {
        if !self.is_char('[') {
            return None;
        }
        self.next();
        let mut depth = 0;
        let mut out = Vec::new();
        loop {
            match self.next()? {
                Tok::Open => {
                    depth += 1;
                    out.push(Tok::Open);
                }
                Tok::Close => {
                    depth -= 1;
                    out.push(Tok::Close);
                }
                Tok::Char(']') if depth == 0 => return Some(out),
                t => out.push(t),
            }
        }
    }

    /// An argument as plain text: `{red}` → "red".
    fn arg_text(&mut self) -> Result<String, String> {
        Ok(toks_text(&self.arg_toks()?))
    }

    fn opt_text(&mut self) -> Option<String> {
        self.opt_toks().map(|t| toks_text(&t))
    }

    /// Reads tokens as math in a group of their own.
    fn sub_parse(&mut self, toks: Vec<Tok<'a>>) -> Result<Node, String> {
        let saved = std::mem::take(&mut self.toks);
        let saved_tag = self.tag.take();
        self.toks = toks;
        self.toks.reverse();
        let state = self.state;
        let r = self.list(Stop::Eof);
        self.state = state;
        self.toks = saved;
        self.tag = saved_tag;
        r.map(group_node)
    }

    /// Parses synthesized TeX source (`\ce`, `\pu`, `empheq`) with the current state and depth.
    fn parse_nested(&mut self, src: &str) -> Result<Node, String> {
        let mut sub = Parser::new(src);
        sub.state = self.state;
        sub.expansions = self.expansions;
        sub.depth = self.depth;
        if !self.colors.is_empty() {
            sub.colors = self.colors.clone();
        }
        let mut tag = None;
        let r = sub.top(&mut tag);
        self.expansions = sub.expansions;
        if self.tag.is_none() {
            self.tag = tag;
        }
        r
    }

    /// A user macro at the head of the input, read as a whole argument: in `\frac\foo2` the
    /// macro's expansion is the numerator, as in TeX.
    fn macro_arg(&mut self) -> Result<Option<Node>, String> {
        self.skip_spaces();
        let Some(Tok::Cs(cs)) = self.peek() else { return Ok(None) };
        let Some(m) = self.macros.get(cs).cloned() else { return Ok(None) };
        self.next();
        let body = self.expansion(&m)?;
        self.sub_parse(body).map(Some)
    }

    /// A math argument: a group or one token's atom.
    fn arg(&mut self) -> Result<Node, String> {
        if let Some(n) = self.macro_arg()? {
            return Ok(n);
        }
        match self.peek() {
            Some(Tok::Open) => {
                self.next();
                let state = self.state;
                let r = self.list(Stop::Group);
                self.state = state;
                r.map(group_node)
            }
            None => Err("Missing argument".into()),
            // One token: `\frac12` is a half.
            Some(Tok::Char(c)) if c.is_ascii_digit() => {
                self.next();
                Ok(self.digit(c))
            }
            _ => Ok(self.atom()?.unwrap_or_else(Node::empty)),
        }
    }

    /// One digit, in the alphabet in force (`\mathbf{\sqrt2}`).
    fn digit(&self, c: char) -> Node {
        let v = match self.state.variant {
            Some(Variant::Italic) | None => Variant::Normal,
            Some(v) => v,
        };
        Node::Tok(Token::new(c.to_string(), TokKind::Number, v, Class::Ord))
    }

    fn opt_arg(&mut self) -> Result<Option<Node>, String> {
        match self.opt_toks() {
            Some(t) => Ok(Some(self.sub_parse(t)?)),
            None => Ok(None),
        }
    }

    // ---- lists ----

    fn top(&mut self, tag: &mut Option<Node>) -> Result<Node, String> {
        let rows = self.rows(Stop::Eof)?;
        *tag = self.tag.take();
        if rows.len() == 1 && rows[0].cells.len() <= 1 {
            let mut r = rows.into_iter().next().unwrap();
            if r.tag.is_some() {
                *tag = r.tag.take();
            }
            return Ok(r.cells.pop().unwrap_or_else(Node::empty));
        }
        // `\\` outside an environment breaks the equation into centred lines.
        Ok(make_table(rows, TableKind::Gather, vec![ColAlign::Center], Vec::new(), None, None))
    }

    /// Reads atoms until `stop`, building scripts, infix fractions and style switches.
    fn list(&mut self, stop: Stop) -> Result<Vec<Node>, String> {
        if self.depth >= MAX_DEPTH {
            return Err("Too deeply nested.".into());
        }
        self.depth += 1;
        let r = self.list_in(stop);
        self.depth -= 1;
        r
    }

    fn list_in(&mut self, stop: Stop) -> Result<Vec<Node>, String> {
        let mut out: Vec<Node> = Vec::new();
        let mut infix: Option<(Vec<Node>, &'static str, Option<f64>)> = None;
        loop {
            self.skip_spaces();
            match self.peek() {
                None => {
                    if stop == Stop::Group {
                        return Err("Missing close brace".into());
                    }
                    break;
                }
                Some(Tok::Close) => {
                    if stop == Stop::Group {
                        self.next();
                        break;
                    }
                    if stop == Stop::Eof {
                        return Err("Extra close brace or missing open brace".into());
                    }
                    break;
                }
                Some(Tok::Amp) if stop == Stop::Cell => break,
                Some(Tok::Amp) => {
                    self.next();
                    return Err("Misplaced &".into());
                }
                Some(Tok::Char(']')) if stop == Stop::Bracket => {
                    self.next();
                    break;
                }
                Some(Tok::Cs(cs)) => match cs {
                    "\\" | "cr" | "newline" | "end" if stop == Stop::Cell => break,
                    "right" if stop == Stop::Right => break,
                    "over" | "atop" | "choose" | "above" | "brace" | "brack" => {
                        self.next();
                        let rule = if cs == "above" {
                            Some(self.dimen()?)
                        } else if cs == "over" {
                            None
                        } else {
                            Some(0.0)
                        };
                        infix = Some((
                            std::mem::take(&mut out),
                            match cs {
                                "choose" => "()",
                                "brace" => "{}",
                                "brack" => "[]",
                                _ => "",
                            },
                            rule,
                        ));
                        continue;
                    }
                    "displaystyle" | "textstyle" | "scriptstyle" | "scriptscriptstyle" => {
                        self.next();
                        let style = match cs {
                            "displaystyle" => MathStyle::Display,
                            "textstyle" => MathStyle::Text,
                            "scriptstyle" => MathStyle::Script,
                            _ => MathStyle::ScriptScript,
                        };
                        let rest = self.list(stop)?;
                        out.push(Node::Style { style: Some(style), color: None, scale: None, body: Box::new(Node::row(rest)) });
                        break;
                    }
                    "tiny" | "Tiny" | "scriptsize" | "footnotesize" | "small" | "normalsize" | "large" | "Large" | "LARGE" | "huge"
                    | "Huge" => {
                        self.next();
                        let scale = match cs {
                            "tiny" | "Tiny" => 0.5,
                            "scriptsize" => 0.7,
                            "footnotesize" => 0.8,
                            "small" => 0.9,
                            "normalsize" => 1.0,
                            "large" => 1.2,
                            "Large" => 1.44,
                            "LARGE" => 1.73,
                            "huge" => 2.07,
                            _ => 2.49,
                        };
                        let rest = self.list(stop)?;
                        out.push(Node::Style { style: None, color: None, scale: Some(scale), body: Box::new(Node::row(rest)) });
                        break;
                    }
                    "color" => {
                        self.next();
                        let color = self.color_arg()?;
                        let rest = self.list(stop)?;
                        out.push(Node::Style { style: None, color, scale: None, body: Box::new(Node::row(rest)) });
                        break;
                    }
                    "rm" | "rmfamily" | "it" | "itshape" | "bf" | "bfseries" | "sf" | "sffamily" | "tt" | "ttfamily" | "cal" | "mit"
                    | "frak" | "Bbb" | "bold" | "upshape" | "mdseries" => {
                        self.next();
                        self.state.variant = Some(match cs {
                            "rm" | "rmfamily" | "upshape" | "mdseries" => Variant::Normal,
                            "it" | "itshape" | "mit" => Variant::Italic,
                            "bf" | "bfseries" | "bold" => Variant::Bold,
                            "sf" | "sffamily" => Variant::SansSerif,
                            "tt" | "ttfamily" => Variant::Monospace,
                            "cal" => Variant::Script,
                            "frak" => Variant::Fraktur,
                            _ => Variant::DoubleStruck,
                        });
                        continue;
                    }
                    _ => {}
                },
                _ => {}
            }
            if let Some(n) = self.atom()? {
                let n = self.scripts(n)?;
                out.push(n);
            }
        }
        if let Some((num, fences, rule)) = infix {
            let mut f = fences.chars();
            return Ok(vec![Node::Frac {
                num: Box::new(Node::row(num)),
                den: Box::new(Node::row(out)),
                rule,
                style: None,
                open: f.next(),
                close: f.next(),
            }]);
        }
        Ok(out)
    }

    /// Reads rows and cells until `\end` (not read) or the end of input.
    fn rows(&mut self, outer: Stop) -> Result<Vec<RowRead>, String> {
        let mut rows = Vec::new();
        let mut row = RowRead::default();
        loop {
            self.skip_spaces();
            if let Some(Tok::Cs(cs)) = self.peek() {
                if cs == "hline" || cs == "hdashline" || cs == "midrule" || cs == "toprule" || cs == "bottomrule" {
                    let dashed = cs == "hdashline";
                    self.next();
                    row.line_above = if dashed { Line::Dashed } else { Line::Solid };
                    continue;
                }
            }
            let cell = self.list(Stop::Cell)?;
            if let Some(t) = self.tag.take() {
                row.tag = Some(t);
            }
            row.cells.push(Node::row(cell));
            match self.peek() {
                Some(Tok::Amp) => {
                    self.next();
                }
                Some(Tok::Cs("\\" | "cr" | "newline")) => {
                    self.next();
                    // `\\[4pt]` adds space under the row.
                    if self.peek() == Some(Tok::Char('[')) {
                        if let Some(t) = self.opt_toks() {
                            row.gap = parse_dimen(&toks_text(&t)).unwrap_or(0.0);
                        }
                    }
                    rows.push(std::mem::take(&mut row));
                }
                Some(Tok::Cs("end")) => break,
                None if outer == Stop::Eof => break,
                None => return Err("Missing \\end".into()),
                _ => break,
            }
        }
        // A trailing `\\` leaves an empty last row; drop it but keep a line under it.
        if row.cells.iter().all(Node::is_empty) && !rows.is_empty() {
            if row.line_above != Line::None {
                rows.push(RowRead { line_above: row.line_above, ..RowRead::default() });
            }
        } else {
            rows.push(row);
        }
        Ok(rows)
    }

    /// Scripts, primes and `\limits` after an atom.
    fn scripts(&mut self, base: Node) -> Result<Node, String> {
        let mut base = base;
        let mut sub: Option<Node> = None;
        let mut sup: Option<Node> = None;
        let mut limits = Limits::Auto;
        let mut primes = String::new();
        loop {
            self.skip_spaces();
            match self.peek() {
                Some(Tok::Sup) => {
                    self.next();
                    if sup.is_some() {
                        return Err("Double exponent: use braces to clarify".into());
                    }
                    let s = self.script_arg()?;
                    sup = Some(if primes.is_empty() { s } else { Node::Row(vec![prime_tok(&std::mem::take(&mut primes)), s]) });
                }
                Some(Tok::Sub) => {
                    self.next();
                    if sub.is_some() {
                        return Err("Double subscripts: use braces to clarify".into());
                    }
                    sub = Some(self.script_arg()?);
                }
                Some(Tok::Char('\'')) => {
                    self.next();
                    primes.push('\'');
                }
                Some(Tok::Cs(cs @ ("limits" | "nolimits" | "displaylimits"))) => {
                    limits = match cs {
                        "limits" => Limits::Limits,
                        "nolimits" => Limits::NoLimits,
                        _ => Limits::Auto,
                    };
                    self.next();
                }
                _ => break,
            }
        }
        if !primes.is_empty() {
            let p = prime_tok(&primes);
            sup = Some(match sup {
                Some(s) => Node::Row(vec![p, s]),
                None => p,
            });
        }
        if sub.is_none() && sup.is_none() {
            if limits != Limits::Auto {
                if let Node::Class { limits: l, .. } = &mut base {
                    *l = limits == Limits::Limits;
                }
            }
            return Ok(base);
        }
        Ok(Node::Scripts { base: Box::new(base), sub: sub.map(Box::new), sup: sup.map(Box::new), limits })
    }

    fn script_arg(&mut self) -> Result<Node, String> {
        // A script takes one token after expanding, as TeX's `^` does: `x^\foo` with \foo
        // `ab` raises only the a.
        loop {
            self.skip_spaces();
            let Some(Tok::Cs(cs)) = self.peek() else { break };
            let Some(m) = self.macros.get(cs).cloned() else { break };
            self.next();
            self.expand(&m)?;
        }
        match self.peek() {
            Some(Tok::Open) => self.arg(),
            Some(Tok::Cs(_)) => {
                // `x^\alpha`, `x^\frac12`: one command and its arguments.
                Ok(self.atom()?.unwrap_or_else(Node::empty))
            }
            Some(Tok::Char(c)) if c.is_ascii_digit() => {
                // `x^23` takes one digit, as TeX does.
                self.next();
                Ok(self.digit(c))
            }
            None => Err("Missing script".into()),
            _ => Ok(self.atom()?.unwrap_or_else(Node::empty)),
        }
    }

    // ---- atoms ----

    fn atom(&mut self) -> Result<Option<Node>, String> {
        self.skip_spaces();
        let Some(t) = self.next() else { return Ok(None) };
        match t {
            Tok::Open => {
                let state = self.state;
                let r = self.list(Stop::Group)?;
                self.state = state;
                Ok(Some(group_node(r)))
            }
            Tok::Close => Err("Extra close brace".into()),
            Tok::Sup | Tok::Sub => {
                // A script with no base attaches to an empty one.
                self.toks.push(t);
                Ok(Some(Node::empty()))
            }
            Tok::Amp => Err("Misplaced &".into()),
            Tok::Param(_) => Err("Misplaced #".into()),
            Tok::Space => Ok(None),
            Tok::Char(c) => Ok(Some(self.char_atom(c))),
            Tok::Cs(cs) => self.command(cs),
        }
    }

    fn variant_for(&self, default: Variant) -> Variant {
        self.state.variant.unwrap_or(default)
    }

    fn char_atom(&mut self, c: char) -> Node {
        if c.is_ascii_digit() || (c == '.' && matches!(self.peek(), Some(Tok::Char(d)) if d.is_ascii_digit())) {
            let mut s = c.to_string();
            while let Some(Tok::Char(d)) = self.peek() {
                let more_digits = matches!(self.toks.get(self.toks.len().wrapping_sub(2)), Some(Tok::Char(e)) if e.is_ascii_digit());
                if d.is_ascii_digit() || (d == '.' && more_digits && !s.contains('.')) {
                    s.push(d);
                    self.next();
                } else {
                    break;
                }
            }
            let v = match self.state.variant {
                Some(Variant::Italic) | None => Variant::Normal,
                Some(v) => v,
            };
            return Node::Tok(Token::new(s, TokKind::Number, v, Class::Ord));
        }
        if c.is_alphabetic() {
            let default = if is_upright_greek_capital(c) { Variant::Normal } else { Variant::Italic };
            let v = self.variant_for(default);
            // Upright letters in a row read as one name (`\mathrm{d}x`, `\mathrm{max}`).
            if v != Variant::Italic && c.is_ascii_alphabetic() {
                let mut s = c.to_string();
                while let Some(Tok::Char(d)) = self.peek() {
                    if d.is_ascii_alphabetic() {
                        s.push(d);
                        self.next();
                    } else {
                        break;
                    }
                }
                return Node::Tok(Token::new(s, TokKind::Ident, v, Class::Ord));
            }
            return Node::Tok(Token::new(c.to_string(), TokKind::Ident, v, Class::Ord));
        }
        match c {
            '~' => Node::Space(0.33),
            '-' => Node::Tok(Token::op("\u{2212}", Class::Bin)),
            '*' => Node::Tok(Token::op("\u{2217}", Class::Bin)),
            '+' => Node::Tok(Token::op("+", Class::Bin)),
            '=' | '<' | '>' | ':' => Node::Tok(Token::op(c.to_string(), Class::Rel)),
            ',' | ';' => Node::Tok(Token::op(c.to_string(), Class::Punct)),
            '(' | '[' => Node::Tok(Token::op(c.to_string(), Class::Open)),
            ')' | ']' | '!' | '?' => Node::Tok(Token::op(c.to_string(), Class::Close)),
            '/' | '.' | '|' | '@' | '"' | '`' => Node::Tok(Token::op(c.to_string(), Class::Ord)),
            '\'' => prime_tok("'"),
            c => {
                let class = operator_class(c);
                Node::Tok(Token { large: is_large_op(c), ..Token::op(c.to_string(), class) })
            }
        }
    }

    fn command(&mut self, cs: &str) -> Result<Option<Node>, String> {
        if let Some(m) = self.macros.get(cs).cloned() {
            self.expand(&m)?;
            return Ok(None);
        }
        if let Some(n) = self.builtin(cs)? {
            return Ok(n);
        }
        if let Some(s) = symbols::symbol(cs) {
            let text = s.ch.to_string();
            if s.letter {
                let default = if s.ch.is_lowercase() || !is_upright_greek_capital(s.ch) { Variant::Italic } else { Variant::Normal };
                let v = match self.state.variant {
                    Some(Variant::Bold) if s.ch.is_lowercase() => Variant::Bold,
                    Some(v) => v,
                    None => default,
                };
                return Ok(Some(Node::Tok(Token::new(text, TokKind::Ident, v, s.class))));
            }
            let mut t = Token::op(text, s.class);
            t.large = s.large;
            if s.class == Class::Ord && !s.large {
                t.kind = TokKind::Ident;
            }
            return Ok(Some(Node::Tok(t)));
        }
        if let Some((name, limits)) = symbols::named_operator(cs) {
            return Ok(Some(named_op(name, limits)));
        }
        if let Some(a) = symbols::accent(cs) {
            let base = self.arg()?;
            return Ok(Some(Node::Accent { base: Box::new(base), accent: a.ch, over: a.over, stretchy: a.stretchy }));
        }
        Ok(Some(Node::Error(format!("\\{cs}"))))
    }

    fn expand(&mut self, m: &Macro<'a>) -> Result<(), String> {
        let body = self.expansion(m)?;
        self.push_front(&body);
        Ok(())
    }

    /// A macro's body with its arguments (read from the input) put in.
    fn expansion(&mut self, m: &Macro<'a>) -> Result<Vec<Tok<'a>>, String> {
        self.expansions += 1;
        if self.expansions > MAX_EXPANSIONS {
            return Err("Too many macro substitutions: is a macro defined in terms of itself?".into());
        }
        let mut args: Vec<Vec<Tok<'a>>> = Vec::new();
        for i in 0..m.args {
            if i == 0 {
                if let Some(d) = &m.default {
                    args.push(self.opt_toks().unwrap_or_else(|| d.clone()));
                    continue;
                }
            }
            args.push(self.arg_toks()?);
        }
        let mut body = Vec::with_capacity(m.body.len());
        for &t in &m.body {
            match t {
                Tok::Param(n) if (n as usize) >= 1 && (n as usize) <= args.len() => body.extend_from_slice(&args[n as usize - 1]),
                t => body.push(t),
            }
        }
        Ok(body)
    }

    // ---- commands ----

    /// `None` for a command it doesn't know; `Some(None)` for one that draws nothing.
    fn builtin(&mut self, cs: &str) -> Result<Option<Option<Node>>, String> {
        let n = match cs {
            // Fractions.
            "frac" | "dfrac" | "tfrac" | "cfrac" => {
                if cs == "cfrac" {
                    self.opt_toks();
                }
                let num = self.arg()?;
                let den = self.arg()?;
                let style = match cs {
                    "dfrac" | "cfrac" => Some(MathStyle::Display),
                    "tfrac" => Some(MathStyle::Text),
                    _ => None,
                };
                Node::Frac { num: Box::new(num), den: Box::new(den), rule: None, style, open: None, close: None }
            }
            "binom" | "dbinom" | "tbinom" => {
                let num = self.arg()?;
                let den = self.arg()?;
                let style = match cs {
                    "dbinom" => Some(MathStyle::Display),
                    "tbinom" => Some(MathStyle::Text),
                    _ => None,
                };
                Node::Frac { num: Box::new(num), den: Box::new(den), rule: Some(0.0), style, open: Some('('), close: Some(')') }
            }
            "genfrac" => {
                let open = symbols::delimiter(&self.arg_delim_name()?).flatten();
                let close = symbols::delimiter(&self.arg_delim_name()?).flatten();
                let thick = self.arg_text()?;
                let style = self.arg_text()?;
                let num = self.arg()?;
                let den = self.arg()?;
                let rule = if thick.trim().is_empty() { None } else { parse_dimen(&thick) };
                let style = match style.trim() {
                    "0" => Some(MathStyle::Display),
                    "1" => Some(MathStyle::Text),
                    "2" => Some(MathStyle::Script),
                    "3" => Some(MathStyle::ScriptScript),
                    _ => None,
                };
                Node::Frac { num: Box::new(num), den: Box::new(den), rule, style, open, close }
            }
            "sqrt" => {
                let index = self.opt_arg()?;
                let body = self.arg()?;
                Node::Root { body: Box::new(body), index: index.map(Box::new) }
            }
            "root" => {
                let mut idx = Vec::new();
                while let Some(t) = self.next() {
                    if t == Tok::Cs("of") {
                        break;
                    }
                    idx.push(t);
                }
                let index = self.sub_parse(idx)?;
                let body = self.arg()?;
                Node::Root { body: Box::new(body), index: Some(Box::new(index)) }
            }
            // Bars, stacks and arrows.
            "overline" | "underline" => Node::Bar { base: Box::new(self.arg()?), over: cs == "overline" },
            "overset" | "underset" | "stackrel" => {
                let top = self.arg()?;
                let base = self.arg()?;
                let (under, over) = if cs == "underset" { (Some(top), None) } else { (None, Some(top)) };
                let n = Node::UnderOver { base: Box::new(base), under: under.map(Box::new), over: over.map(Box::new) };
                if cs == "stackrel" {
                    Node::Class { class: Class::Rel, body: Box::new(n), limits: false }
                } else {
                    n
                }
            }
            "underbrace" | "overbrace" | "underbracket" | "overbracket" | "underparen" | "overparen" => {
                let a = symbols::accent(cs).ok_or("accent")?;
                let base = self.arg()?;
                let n = Node::Accent { base: Box::new(base), accent: a.ch, over: a.over, stretchy: true };
                // Their labels go above or below, as limits do.
                let n = self.scripts(n)?;
                match n {
                    Node::Scripts { base, sub, sup, .. } => Node::Class {
                        class: Class::Op,
                        body: Box::new(Node::Scripts { base, sub, sup, limits: Limits::Limits }),
                        limits: false,
                    },
                    n => Node::Class { class: Class::Op, body: Box::new(n), limits: false },
                }
            }
            "xrightarrow"
            | "xleftarrow"
            | "xleftrightarrow"
            | "xRightarrow"
            | "xLeftarrow"
            | "xLeftrightarrow"
            | "xhookleftarrow"
            | "xhookrightarrow"
            | "xmapsto"
            | "xrightharpoonup"
            | "xrightharpoondown"
            | "xleftharpoonup"
            | "xleftharpoondown"
            | "xrightleftharpoons"
            | "xleftrightharpoons"
            | "xtwoheadrightarrow"
            | "xtwoheadleftarrow"
            | "xlongequal"
            | "xtofrom"
            | "xLongleftrightarrow"
            | "xlongrightarrow"
            | "xlongleftarrow"
            | "xrightequilibrium"
            | "xleftequilibrium" => {
                let arrow = match cs {
                    "xrightarrow" | "xlongrightarrow" => '\u{2192}',
                    "xleftarrow" | "xlongleftarrow" => '\u{2190}',
                    "xleftrightarrow" => '\u{2194}',
                    "xRightarrow" => '\u{21D2}',
                    "xLeftarrow" => '\u{21D0}',
                    "xLeftrightarrow" | "xLongleftrightarrow" => '\u{21D4}',
                    "xhookleftarrow" => '\u{21A9}',
                    "xhookrightarrow" => '\u{21AA}',
                    "xmapsto" => '\u{21A6}',
                    "xrightharpoonup" => '\u{21C0}',
                    "xrightharpoondown" => '\u{21C1}',
                    "xleftharpoonup" => '\u{21BC}',
                    "xleftharpoondown" => '\u{21BD}',
                    "xrightleftharpoons" | "xrightequilibrium" => '\u{21CC}',
                    "xleftrightharpoons" | "xleftequilibrium" => '\u{21CB}',
                    "xtwoheadrightarrow" => '\u{21A0}',
                    "xtwoheadleftarrow" => '\u{219E}',
                    "xlongequal" => '=',
                    _ => '\u{21C4}',
                };
                let under = self.opt_arg()?;
                let over = self.arg()?;
                Node::XArrow {
                    arrow,
                    over: (!over.is_empty()).then(|| Box::new(over)),
                    under: under.filter(|u| !u.is_empty()).map(Box::new),
                }
            }
            // Fences.
            "left" => return self.left().map(|n| Some(Some(n))),
            "right" => return Err("Extra \\right".into()),
            "middle" => {
                // Size 0 marks it for \left to make a part of; alone it shows at \big's size.
                let d = self.delim()?;
                Node::BigDelim { delim: d.unwrap_or('|'), size: 0, class: Class::Rel }
            }
            "big" | "Big" | "bigg" | "Bigg" | "bigl" | "Bigl" | "biggl" | "Biggl" | "bigr" | "Bigr" | "biggr" | "Biggr" | "bigm"
            | "Bigm" | "biggm" | "Biggm" => {
                let size = match cs.trim_end_matches(['l', 'r', 'm']) {
                    "big" => 1,
                    "Big" => 2,
                    "bigg" => 3,
                    _ => 4,
                };
                let d = self.delim()?;
                let class = match cs.chars().last() {
                    Some('l') => Class::Open,
                    Some('r') => Class::Close,
                    Some('m') => Class::Rel,
                    _ => Class::Ord,
                };
                match d {
                    Some(delim) => Node::BigDelim { delim, size, class },
                    None => Node::Space(0.12),
                }
            }
            // Text.
            "text" | "textrm" | "textnormal" | "textup" | "textmd" | "mbox" | "hbox" | "textit" | "textsl" | "emph" | "textbf"
            | "textsf" | "texttt" | "fbox" => {
                let variant = match cs {
                    "textit" | "textsl" | "emph" => Variant::Italic,
                    "textbf" => Variant::Bold,
                    "textsf" => Variant::SansSerif,
                    "texttt" => Variant::Monospace,
                    _ => Variant::Normal,
                };
                let toks = self.arg_toks()?;
                let body = self.text_mode(toks, variant)?;
                if cs == "fbox" {
                    Node::Enclose {
                        body: Box::new(body),
                        notations: vec![Notation::Box],
                        color: None,
                        background: None,
                        pad: 0.3,
                        label: None,
                    }
                } else {
                    body
                }
            }
            "verb" => {
                // `\verb|...|`: everything up to the next copy of the first character.
                let delim = match self.next() {
                    Some(Tok::Char(c)) => Tok::Char(c),
                    _ => return Err("Missing \\verb delimiter".into()),
                };
                let mut body = Vec::new();
                loop {
                    match self.next() {
                        None => return Err("Missing \\verb end".into()),
                        Some(t) if t == delim => break,
                        Some(t) => body.push(t),
                    }
                }
                Node::Tok(Token::text(toks_text(&body), Variant::Monospace))
            }
            // Alphabets.
            "mathrm" | "mathup" | "mathit" | "mathbf" | "mathsf" | "mathtt" | "mathcal" | "mathscr" | "mathbb" | "mathfrak"
            | "mathnormal" | "boldsymbol" | "bm" | "pmb" | "mathbfit" | "mathbfcal" | "mathbfscr" | "mathbffrak" | "mathsfbf"
            | "mathsfit" | "mathbfsf" | "mathbfsfit" | "Bbb" | "mathds" => {
                let v = match cs {
                    "mathrm" | "mathup" => Variant::Normal,
                    "mathit" | "mathnormal" => Variant::Italic,
                    "mathbf" => Variant::Bold,
                    "mathsf" => Variant::SansSerif,
                    "mathtt" => Variant::Monospace,
                    "mathcal" | "mathscr" => Variant::Script,
                    "mathbb" | "Bbb" | "mathds" => Variant::DoubleStruck,
                    "mathfrak" => Variant::Fraktur,
                    "mathbfcal" | "mathbfscr" => Variant::BoldScript,
                    "mathbffrak" => Variant::BoldFraktur,
                    "mathsfbf" | "mathbfsf" => Variant::SansBold,
                    "mathsfit" => Variant::SansItalic,
                    "mathbfsfit" => Variant::SansBoldItalic,
                    _ => Variant::BoldItalic,
                };
                let state = self.state;
                self.state.variant = Some(v);
                let r = self.arg();
                self.state = state;
                r?
            }
            "operatorname" | "operatornamewithlimits" => {
                let star = self.star();
                let state = self.state;
                self.state.variant = Some(Variant::Normal);
                let r = self.arg();
                self.state = state;
                let body = r?;
                Node::Class { class: Class::Op, body: Box::new(body), limits: star || cs == "operatornamewithlimits" }
            }
            "DeclareMathOperator" => {
                let star = self.star();
                let name = self.arg_toks()?;
                let body = self.arg_toks()?;
                if let Some(&Tok::Cs(n)) = name.first() {
                    let mut def = vec![Tok::Cs("operatorname")];
                    if star {
                        def.push(Tok::Char('*'));
                    }
                    def.push(Tok::Open);
                    def.extend(body);
                    def.push(Tok::Close);
                    self.macros.insert(n, Macro { args: 0, default: None, body: def });
                }
                Node::empty()
            }
            "mathop" | "mathbin" | "mathrel" | "mathord" | "mathopen" | "mathclose" | "mathpunct" | "mathinner" => {
                let class = match cs {
                    "mathop" => Class::Op,
                    "mathbin" => Class::Bin,
                    "mathrel" => Class::Rel,
                    "mathopen" => Class::Open,
                    "mathclose" => Class::Close,
                    "mathpunct" => Class::Punct,
                    "mathinner" => Class::Inner,
                    _ => Class::Ord,
                };
                let body = self.arg()?;
                Node::Class { class, body: Box::new(body), limits: class == Class::Op }
            }
            // Colour and boxes.
            "textcolor" => {
                let color = self.color_arg()?;
                let body = self.arg()?;
                Node::Style { style: None, color, scale: None, body: Box::new(body) }
            }
            "colorbox" => {
                let bg = self.color_arg()?;
                let toks = self.arg_toks()?;
                let body = self.text_mode(toks, Variant::Normal)?;
                Node::Enclose { body: Box::new(body), notations: Vec::new(), color: None, background: bg, pad: 0.3, label: None }
            }
            "fcolorbox" => {
                let line = self.color_arg()?;
                let bg = self.color_arg()?;
                let toks = self.arg_toks()?;
                let body = self.text_mode(toks, Variant::Normal)?;
                Node::Enclose { body: Box::new(body), notations: vec![Notation::Box], color: line, background: bg, pad: 0.3, label: None }
            }
            "definecolor" => {
                let name = self.arg_text()?;
                let model = self.arg_text()?;
                let spec = self.arg_text()?;
                if let Some(c) = parse_color_model(&model, &spec) {
                    self.colors.insert(name.trim().to_string(), c);
                }
                Node::empty()
            }
            "boxed" => Node::Enclose {
                body: Box::new(self.arg()?),
                notations: vec![Notation::Box],
                color: None,
                background: None,
                pad: 0.3,
                label: None,
            },
            "bbox" => {
                let opts = self.opt_text().unwrap_or_default();
                let body = self.arg()?;
                let mut background = None;
                let mut pad = 0.0;
                let mut border = None;
                for o in opts.split(',') {
                    let o = o.trim();
                    if let Some(d) = parse_dimen(o) {
                        pad = d;
                    } else if let Some(b) = o.strip_prefix("border:") {
                        border = Some(css_color(b.split_whitespace().last().unwrap_or("black")).unwrap_or(0));
                    } else if !o.is_empty() && !o.contains(':') {
                        background = self.named_color(o);
                    }
                }
                let notations = if border.is_some() { vec![Notation::Box] } else { Vec::new() };
                Node::Enclose { body: Box::new(body), notations, color: border, background, pad, label: None }
            }
            "enclose" => {
                let kinds = self.arg_text()?;
                let attrs = self.opt_text().unwrap_or_default();
                let body = self.arg()?;
                let mut notations = Vec::new();
                for k in kinds.split([',', ' ']) {
                    notations.push(match k.trim() {
                        "box" => Notation::Box,
                        "roundedbox" => Notation::RoundedBox,
                        "circle" => Notation::Circle,
                        "top" => Notation::Top,
                        "bottom" => Notation::Bottom,
                        "left" | "actuarial" => Notation::Left,
                        "right" => Notation::Right,
                        "updiagonalstrike" => Notation::UpStrike,
                        "downdiagonalstrike" => Notation::DownStrike,
                        "horizontalstrike" => Notation::HorizontalStrike,
                        "verticalstrike" => Notation::VerticalStrike,
                        "updiagonalarrow" => Notation::UpArrow,
                        "madruwb" => Notation::Bottom,
                        "longdiv" => Notation::Top,
                        "radical" => Notation::Left,
                        _ => continue,
                    });
                    if k.trim() == "actuarial" {
                        notations.push(Notation::Top);
                    }
                }
                let color = attrs.split(',').find_map(|a| a.trim().strip_prefix("mathcolor=").and_then(|c| css_color(c.trim_matches('"'))));
                let background =
                    attrs.split(',').find_map(|a| a.trim().strip_prefix("mathbackground=").and_then(|c| css_color(c.trim_matches('"'))));
                Node::Enclose { body: Box::new(body), notations, color, background, pad: 0.2, label: None }
            }
            "cancel" | "bcancel" | "xcancel" => {
                let notations = match cs {
                    "cancel" => vec![Notation::UpStrike],
                    "bcancel" => vec![Notation::DownStrike],
                    _ => vec![Notation::UpStrike, Notation::DownStrike],
                };
                Node::Enclose { body: Box::new(self.arg()?), notations, color: None, background: None, pad: 0.0, label: None }
            }
            "cancelto" => {
                let label = self.arg()?;
                let body = self.arg()?;
                Node::Enclose {
                    body: Box::new(body),
                    notations: vec![Notation::UpArrow],
                    color: None,
                    background: None,
                    pad: 0.0,
                    label: Some(Box::new(label)),
                }
            }
            "phantom" | "hphantom" | "vphantom" => {
                Node::Phantom { body: Box::new(self.arg()?), width: cs != "vphantom", height: cs != "hphantom" }
            }
            "mathstrut" => Node::Phantom { body: Box::new(Node::Tok(Token::op("(", Class::Open))), width: false, height: true },
            "strut" => Node::Phantom { body: Box::new(Node::Tok(Token::op("(", Class::Open))), width: false, height: true },
            "smash" => {
                let o = self.opt_text().unwrap_or_default();
                let body = self.arg()?;
                Node::Smash { body: Box::new(body), top: o.is_empty() || o.contains('t'), bottom: o.is_empty() || o.contains('b') }
            }
            "llap" | "mathllap" | "rlap" | "mathrlap" | "clap" | "mathclap" => {
                let align = match cs {
                    "llap" | "mathllap" => ColAlign::Left,
                    "rlap" | "mathrlap" => ColAlign::Right,
                    _ => ColAlign::Center,
                };
                let body = if cs.starts_with("math") {
                    self.arg()?
                } else {
                    let t = self.arg_toks()?;
                    self.text_mode(t, Variant::Normal)?
                };
                Node::Lap { body: Box::new(body), align }
            }
            "raisebox" => {
                let by = parse_dimen(&self.arg_text()?).unwrap_or(0.0);
                let toks = self.arg_toks()?;
                let body = self.text_mode(toks, Variant::Normal)?;
                Node::Raise { body: Box::new(body), by }
            }
            "raise" | "lower" => {
                let by = self.dimen()?;
                let body = self.arg()?;
                Node::Raise { body: Box::new(body), by: if cs == "lower" { -by } else { by } }
            }
            // Spaces.
            "," | "thinspace" => Node::Space(3.0 / 18.0),
            ":" | ">" | "medspace" => Node::Space(4.0 / 18.0),
            ";" | "thickspace" => Node::Space(5.0 / 18.0),
            "!" | "negthinspace" => Node::Space(-3.0 / 18.0),
            "negmedspace" => Node::Space(-4.0 / 18.0),
            "negthickspace" => Node::Space(-5.0 / 18.0),
            " " | "space" | "nobreakspace" => Node::Space(0.33),
            "enspace" | "enskip" => Node::Space(0.5),
            "quad" => Node::Space(1.0),
            "qquad" => Node::Space(2.0),
            "hspace" | "hskip" | "kern" | "mkern" | "mskip" | "mspace" => {
                if cs == "hspace" {
                    self.star();
                }
                let d = if cs.starts_with('h') && cs != "hskip" || cs == "mspace" {
                    parse_dimen(&self.arg_text()?).unwrap_or(0.0)
                } else {
                    self.dimen()?
                };
                Node::Space(d)
            }
            "hfill" | "hfil" => Node::Space(1.0),
            "nobreak" | "allowbreak" | "break" | "displaybreak" | "label" | "nonumber" | "notag" | "relax" | "protect" | "noindent"
            | "limits" | "nolimits" | "displaylimits" | "unskip" | "ignorespaces" => {
                if cs == "label" {
                    self.arg_toks()?;
                }
                if cs == "displaybreak" {
                    self.opt_toks();
                }
                return Ok(Some(None));
            }
            "tag" => {
                // `\tag*` drops the parentheses in LaTeX; here every tag has them.
                self.star();
                let toks = self.arg_toks()?;
                self.tag = Some(self.text_mode(toks, Variant::Normal)?);
                return Ok(Some(None));
            }
            "ref" | "eqref" => {
                let label = self.arg_text()?;
                let t = Node::Tok(Token::text(format!("({label})"), Variant::Normal));
                if cs == "ref" {
                    Node::Tok(Token::text(label, Variant::Normal))
                } else {
                    t
                }
            }
            // Macros.
            "newcommand" | "renewcommand" | "providecommand" | "DeclareRobustCommand" => {
                self.star();
                let name = self.arg_toks()?;
                let args = self.opt_text().and_then(|s| s.trim().parse::<u8>().ok()).unwrap_or(0).min(9);
                let default = self.opt_toks();
                let body = self.arg_toks()?;
                if let Some(Tok::Cs(n)) = name.into_iter().find(|t| matches!(t, Tok::Cs(_))) {
                    if !(cs == "providecommand" && self.macros.contains_key(&n)) {
                        self.macros.insert(n, Macro { args, default, body });
                    }
                }
                return Ok(Some(None));
            }
            "def" | "gdef" | "edef" | "xdef" => {
                let name = match self.next() {
                    Some(Tok::Cs(n)) => n,
                    _ => return Err("\\def needs a control sequence".into()),
                };
                let mut args = 0;
                while let Some(Tok::Param(n)) = self.peek() {
                    args = args.max(n);
                    self.next();
                }
                let body = match self.next() {
                    Some(Tok::Open) => self.group_toks()?,
                    _ => return Err("\\def needs a body".into()),
                };
                self.macros.insert(name, Macro { args, default: None, body });
                return Ok(Some(None));
            }
            "let" => {
                let name = match self.next() {
                    Some(Tok::Cs(n)) => n,
                    _ => return Err("\\let needs a control sequence".into()),
                };
                self.skip_spaces();
                if self.peek() == Some(Tok::Char('=')) {
                    self.next();
                }
                self.skip_spaces();
                let target = self.next().ok_or("\\let needs a target")?;
                let body = match target {
                    Tok::Cs(t) => self.macros.get(t).map(|m| m.body.clone()).unwrap_or_else(|| vec![target]),
                    _ => vec![target],
                };
                self.macros.insert(name, Macro { args: 0, default: None, body });
                return Ok(Some(None));
            }
            "newenvironment" | "renewenvironment" => {
                let name = self.arg_text()?;
                let args = self.opt_text().and_then(|s| s.trim().parse::<u8>().ok()).unwrap_or(0).min(9);
                let begin = self.arg_toks()?;
                let end = self.arg_toks()?;
                self.envs.insert(name, (args, begin, end));
                return Ok(Some(None));
            }
            "begin" => return self.environment().map(|n| Some(Some(n))),
            "end" => return Err("Extra \\end".into()),
            // Negation.
            "not" => {
                let next = self.atom()?.unwrap_or_else(Node::empty);
                negate(next)
            }
            "centernot" => {
                let next = self.arg()?;
                let class = next.class();
                Node::Class {
                    class,
                    body: Box::new(Node::Row(vec![
                        next,
                        Node::Lap { body: Box::new(Node::Tok(Token::op("/", Class::Ord))), align: ColAlign::Left },
                    ])),
                    limits: false,
                }
            }
            // Packages.
            "bra" | "ket" | "braket" | "Bra" | "Ket" | "Braket" | "set" | "Set" => {
                let body = self.arg()?;
                let (open, close) = match cs {
                    "bra" | "Bra" => ('⟨', '|'),
                    "ket" | "Ket" => ('|', '⟩'),
                    "braket" | "Braket" => ('⟨', '⟩'),
                    _ => ('{', '}'),
                };
                let big = cs.starts_with(char::is_uppercase);
                // `|` inside \braket and \set separates parts at the fence's size.
                let parts = if matches!(cs, "braket" | "Braket" | "set" | "Set") { split_bars(body) } else { vec![body] };
                if big {
                    let seps = vec!['|'; parts.len().saturating_sub(1)];
                    Node::Fenced { open: Some(open), close: Some(close), parts, seps }
                } else {
                    let mut v = vec![Node::Tok(Token::op(open.to_string(), Class::Open))];
                    let n = parts.len();
                    for (i, p) in parts.into_iter().enumerate() {
                        v.push(p);
                        if i + 1 < n {
                            v.push(Node::Tok(Token::op("|", Class::Rel)));
                        }
                    }
                    v.push(Node::Tok(Token::op(close.to_string(), Class::Close)));
                    Node::Class { class: Class::Inner, body: Box::new(Node::Row(v)), limits: false }
                }
            }
            "substack" => {
                let toks = self.arg_toks()?;
                let saved = std::mem::take(&mut self.toks);
                self.toks = toks;
                self.toks.reverse();
                let rows = self.rows(Stop::Eof);
                self.toks = saved;
                let rows = rows?;
                let mut t = make_table(rows, TableKind::Small, vec![ColAlign::Center], Vec::new(), None, None);
                if let Node::Table { row_gap, .. } = &mut t {
                    *row_gap = -0.2;
                }
                t
            }
            "sideset" => {
                let left = self.arg()?;
                let right = self.arg()?;
                let base = self.arg()?;
                let (lsub, lsup) = scripts_of(left);
                let (rsub, rsup) = scripts_of(right);
                let inner = if rsub.is_some() || rsup.is_some() {
                    Node::Scripts { base: Box::new(base), sub: rsub.map(Box::new), sup: rsup.map(Box::new), limits: Limits::NoLimits }
                } else {
                    base
                };
                let n = Node::PreScripts { base: Box::new(inner), sub: lsub.map(Box::new), sup: lsup.map(Box::new) };
                let n = Node::Class { class: Class::Op, body: Box::new(n), limits: true };
                self.scripts(n)?
            }
            "prescript" => {
                let sup = self.arg()?;
                let sub = self.arg()?;
                let base = self.arg()?;
                Node::PreScripts {
                    base: Box::new(base),
                    sub: (!sub.is_empty()).then(|| Box::new(sub)),
                    sup: (!sup.is_empty()).then(|| Box::new(sup)),
                }
            }
            "unicode" => {
                let code = self.arg_text()?;
                let code = code.trim();
                let n = if let Some(h) = code.strip_prefix("x").or_else(|| code.strip_prefix("0x")).or_else(|| code.strip_prefix('#')) {
                    u32::from_str_radix(h, 16).ok()
                } else {
                    code.parse::<u32>().ok()
                };
                let c = n.and_then(char::from_u32).ok_or("Invalid \\unicode code point")?;
                Node::Tok(Token::op(c.to_string(), Class::Ord))
            }
            "ce" | "pu" => {
                let src = toks_raw(&self.arg_toks()?);
                let tex = if cs == "ce" { crate::mhchem::ce(&src) } else { crate::mhchem::pu(&src) };
                self.parse_nested(&tex)?
            }
            "href" | "class" | "cssId" | "style" => {
                self.arg_toks()?;
                self.arg()?
            }
            "toggle" => {
                // Shows the first of the toggled items.
                let first = self.arg()?;
                loop {
                    match self.next() {
                        None => break,
                        Some(Tok::Cs("endtoggle")) => break,
                        _ => {}
                    }
                }
                first
            }
            "mathtip" | "texttip" => {
                let body = self.arg()?;
                self.arg_toks()?;
                body
            }
            "mod" | "bmod" | "pmod" | "pod" => {
                let m = Node::Tok(Token::new("mod", TokKind::Ident, Variant::Normal, Class::Ord));
                match cs {
                    "bmod" => Node::Class { class: Class::Bin, body: Box::new(m), limits: false },
                    "mod" => {
                        let x = self.arg()?;
                        Node::Row(vec![Node::Space(1.0), m, Node::Space(6.0 / 18.0), x])
                    }
                    _ => {
                        let x = self.arg()?;
                        let inner = if cs == "pmod" { Node::Row(vec![m, Node::Space(6.0 / 18.0), x]) } else { x };
                        Node::Row(vec![
                            Node::Space(1.0),
                            Node::Tok(Token::op("(", Class::Open)),
                            inner,
                            Node::Tok(Token::op(")", Class::Close)),
                        ])
                    }
                }
            }
            "dots" | "dotsb" | "dotsm" | "dotsi" | "dotso" | "dotsc" => {
                let ch = if matches!(cs, "dotsb" | "dotsm" | "dotsi") { '⋯' } else { '…' };
                Node::Tok(Token::op(ch.to_string(), Class::Inner))
            }
            "S" | "P" | "dag" | "ddag" | "$" | "%" | "&" | "#" | "_" | "{" | "}" => {
                let ch = match cs {
                    "S" => '§',
                    "P" => '¶',
                    "dag" => '†',
                    "ddag" => '‡',
                    "{" => '{',
                    "}" => '}',
                    c => c.chars().next().unwrap_or(' '),
                };
                let class = match ch {
                    '{' => Class::Open,
                    '}' => Class::Close,
                    _ => Class::Ord,
                };
                Node::Tok(Token::op(ch.to_string(), class))
            }
            "|" => Node::Tok(Token::op("\u{2016}", Class::Ord)),
            "iff" | "implies" | "impliedby" => {
                let arrow = match cs {
                    "iff" => "\u{27FA}",
                    "implies" => "\u{27F9}",
                    _ => "\u{27F8}",
                };
                Node::Row(vec![Node::Space(5.0 / 18.0), Node::Tok(Token::op(arrow, Class::Rel)), Node::Space(5.0 / 18.0)])
            }
            "/" => Node::empty(),
            "hline" | "hdashline" => Node::empty(),
            // colortbl's cell colours are read and not drawn.
            "rowcolor" | "columncolor" | "cellcolor" => {
                self.opt_toks();
                self.arg_toks()?;
                return Ok(Some(None));
            }
            "endtoggle" => return Ok(Some(None)),
            _ => return Ok(None),
        };
        Ok(Some(Some(n)))
    }

    fn star(&mut self) -> bool {
        if self.peek() == Some(Tok::Char('*')) {
            self.next();
            true
        } else {
            false
        }
    }

    /// A delimiter after `\left`, `\big` and the like.
    fn delim(&mut self) -> Result<Option<char>, String> {
        self.skip_spaces();
        let mut buf = [0u8; 4];
        let name: &str = match self.next() {
            Some(Tok::Char(c)) => c.encode_utf8(&mut buf),
            // `\|` is the double bar; a bare `|` the single one.
            Some(Tok::Cs("|")) => "\\|",
            Some(Tok::Cs(c)) => c,
            Some(Tok::Open) => {
                let t = self.group_toks()?;
                match t.first().copied() {
                    Some(Tok::Char(c)) => c.encode_utf8(&mut buf),
                    Some(Tok::Cs(c)) => c,
                    _ => ".",
                }
            }
            _ => return Err("Missing delimiter".into()),
        };
        symbols::delimiter(name).ok_or_else(|| format!("Missing or unrecognized delimiter for \\left or \\right: {name}"))
    }

    fn arg_delim_name(&mut self) -> Result<String, String> {
        let t = self.arg_toks()?;
        Ok(match t.into_iter().find(|t| *t != Tok::Space) {
            Some(Tok::Char(c)) => c.to_string(),
            Some(Tok::Cs(c)) => c.to_string(),
            _ => ".".into(),
        })
    }

    fn left(&mut self) -> Result<Node, String> {
        let open = self.delim()?;
        let body = self.list(Stop::Right)?;
        match self.next() {
            Some(Tok::Cs("right")) => {}
            _ => return Err("Missing \\right".into()),
        }
        let close = self.delim()?;
        // Each \middle ends a part; it grows with the fences.
        let mut parts = Vec::new();
        let mut seps = Vec::new();
        let mut cur = Vec::new();
        for n in body {
            match n {
                Node::BigDelim { delim, size: 0, .. } => {
                    parts.push(Node::row(std::mem::take(&mut cur)));
                    seps.push(delim);
                }
                n => cur.push(n),
            }
        }
        parts.push(Node::row(cur));
        Ok(Node::Fenced { open, close, parts, seps })
    }

    // ---- environments ----

    fn environment(&mut self) -> Result<Node, String> {
        let name = self.arg_text()?;
        let name = name.trim().to_string();
        if let Some((args, begin, end)) = self.envs.get(&name).cloned() {
            let mut a = Vec::new();
            for _ in 0..args {
                a.push(self.arg_toks()?);
            }
            let subst = |body: &[Tok<'a>]| -> Vec<Tok<'a>> {
                let mut out = Vec::new();
                for &t in body {
                    match t {
                        Tok::Param(n) if (n as usize) >= 1 && (n as usize) <= a.len() => out.extend_from_slice(&a[n as usize - 1]),
                        t => out.push(t),
                    }
                }
                out
            };
            // Gather the body up to the matching \end{name} and read begin + body + end.
            let mut body = Vec::new();
            let mut depth = 0;
            loop {
                match self.next() {
                    None => return Err(format!("Missing \\end{{{name}}}")),
                    Some(Tok::Cs("begin")) => {
                        depth += 1;
                        body.push(Tok::Cs("begin"));
                    }
                    Some(Tok::Cs("end")) => {
                        if depth == 0 {
                            self.arg_toks()?;
                            break;
                        }
                        depth -= 1;
                        body.push(Tok::Cs("end"));
                    }
                    Some(t) => body.push(t),
                }
            }
            let mut all = subst(&begin);
            all.extend(body);
            all.extend(subst(&end));
            return self.sub_parse(all);
        }
        let base = name.trim_end_matches('*');
        let starred = name.ends_with('*');
        // mathtools' starred matrices take a column alignment: matrix*[r].
        let star_align = if starred && base.ends_with("matrix") { self.opt_text() } else { None };
        let spec = match base {
            "array" | "subarray" | "darray" => {
                self.opt_toks();
                Some(self.arg_text()?)
            }
            "alignat" | "alignedat" | "xalignat" | "xxalignat" => {
                self.arg_toks()?;
                None
            }
            "aligned" | "gathered" | "split" | "multlined" => {
                self.opt_toks();
                None
            }
            "empheq" => {
                self.opt_toks();
                let inner = self.arg_text()?;
                let toks = self.until_end(&name)?;
                let wrapped = format!("\\begin{{{inner}}}{}\\end{{{inner}}}", toks_raw(&toks));
                return self.parse_nested(&wrapped);
            }
            "numcases" | "subnumcases" => {
                let left = self.arg()?;
                let rows = self.env_rows(&name)?;
                let t = make_table(rows, TableKind::Cases, vec![ColAlign::Left], Vec::new(), Some('{'), None);
                return Ok(Node::Row(vec![left, t]));
            }
            _ => None,
        };
        let rows = self.env_rows(&name)?;
        let a = |s: &str| -> Vec<ColAlign> {
            s.chars()
                .map(|c| {
                    if c == 'l' {
                        ColAlign::Left
                    } else if c == 'r' {
                        ColAlign::Right
                    } else {
                        ColAlign::Center
                    }
                })
                .collect()
        };
        let star_cols = star_align.as_deref().map(a).unwrap_or_else(|| vec![ColAlign::Center]);
        let (kind, align, open, close) = match base {
            "matrix" => (TableKind::Matrix, star_cols, None, None),
            "pmatrix" => (TableKind::Matrix, star_cols, Some('('), Some(')')),
            "bmatrix" => (TableKind::Matrix, star_cols, Some('['), Some(']')),
            "Bmatrix" => (TableKind::Matrix, star_cols, Some('{'), Some('}')),
            "vmatrix" => (TableKind::Matrix, star_cols, Some('|'), Some('|')),
            "Vmatrix" => (TableKind::Matrix, star_cols, Some('‖'), Some('‖')),
            "smallmatrix" => (TableKind::Small, star_cols, None, None),
            "psmallmatrix" => (TableKind::Small, star_cols, Some('('), Some(')')),
            "bsmallmatrix" => (TableKind::Small, star_cols, Some('['), Some(']')),
            "Bsmallmatrix" => (TableKind::Small, star_cols, Some('{'), Some('}')),
            "vsmallmatrix" => (TableKind::Small, star_cols, Some('|'), Some('|')),
            "Vsmallmatrix" => (TableKind::Small, star_cols, Some('‖'), Some('‖')),
            "cases" | "dcases" => {
                (if base == "dcases" { TableKind::Align } else { TableKind::Cases }, vec![ColAlign::Left], Some('{'), None)
            }
            "rcases" | "drcases" => (TableKind::Cases, vec![ColAlign::Left], None, Some('}')),
            "array" | "subarray" | "darray" => {
                let (cols, col_lines) = parse_colspec(spec.as_deref().unwrap_or("c"));
                let kind = if base == "subarray" { TableKind::Small } else { TableKind::Matrix };
                return Ok(make_table(rows, kind, cols, col_lines, None, None));
            }
            "align" | "aligned" | "alignat" | "alignedat" | "flalign" | "split" | "eqnarray" | "xalignat" | "xxalignat" => {
                (TableKind::Align, Vec::new(), None, None)
            }
            "gather" | "gathered" | "multline" | "multlined" | "equation" | "displaymath" | "math" => {
                (TableKind::Gather, vec![ColAlign::Center], None, None)
            }
            "CD" => return Ok(self.cd(rows)),
            _ => return Err(format!("Unknown environment '{name}'")),
        };
        let mut t = make_table(rows, kind, align, Vec::new(), open, close);
        if base == "dcases" {
            if let Node::Table { kind, .. } = &mut t {
                *kind = TableKind::Cases;
            }
        }
        // `equation` with one line reads as that line.
        if matches!(base, "equation" | "displaymath" | "math") {
            if let Node::Table { mut rows, mut tags, .. } = t {
                if rows.len() == 1 && rows[0].len() == 1 {
                    if let Some(Some(tag)) = tags.first_mut().map(Option::take) {
                        self.tag = Some(tag);
                    }
                    return Ok(rows.pop().unwrap().pop().unwrap());
                }
                return Ok(Node::Table {
                    rows,
                    kind,
                    align: Vec::new(),
                    col_lines: Vec::new(),
                    row_lines: Vec::new(),
                    tags,
                    open,
                    close,
                    row_gap: 0.0,
                });
            }
        }
        Ok(t)
    }

    /// Rows of an environment, through its `\end{name}`.
    fn env_rows(&mut self, name: &str) -> Result<Vec<RowRead>, String> {
        let state = self.state;
        let rows = self.rows(Stop::Cell);
        self.state = state;
        let rows = rows?;
        match self.next() {
            Some(Tok::Cs("end")) => {
                let n = self.arg_text()?;
                if n.trim() != name {
                    return Err(format!("\\begin{{{name}}} ended with \\end{{{}}}", n.trim()));
                }
                Ok(rows)
            }
            _ => Err(format!("Missing \\end{{{name}}}")),
        }
    }

    /// The tokens up to `\end{name}`, which is read.
    fn until_end(&mut self, name: &str) -> Result<Vec<Tok<'a>>, String> {
        let mut out = Vec::new();
        let mut depth = 0;
        loop {
            match self.next() {
                None => return Err(format!("Missing \\end{{{name}}}")),
                Some(Tok::Cs("begin")) => {
                    depth += 1;
                    out.push(Tok::Cs("begin"));
                }
                Some(Tok::Cs("end")) => {
                    if depth == 0 {
                        self.arg_toks()?;
                        return Ok(out);
                    }
                    depth -= 1;
                    out.push(Tok::Cs("end"));
                }
                Some(t) => out.push(t),
            }
        }
    }

    /// amscd's commutative diagrams: `@>a>b>` arrows between objects in a grid.
    fn cd(&mut self, rows: Vec<RowRead>) -> Node {
        // Each row was read as one cell; re-split it at `@` arrows.
        let mut grid: Vec<Vec<Node>> = Vec::new();
        for r in rows {
            let mut out_row = Vec::new();
            for cell in r.cells {
                let items = match cell {
                    Node::Row(v) => v,
                    n => vec![n],
                };
                let mut cur = Vec::new();
                let mut it = items.into_iter().peekable();
                while let Some(n) = it.next() {
                    if let Node::Tok(t) = &n {
                        if t.text == "@" {
                            let Some(Node::Tok(kind)) = it.next() else { continue };
                            let end = kind.text.clone();
                            // Vertical arrows stand under objects, with an empty column for the
                            // horizontal arrows between; horizontal ones stand between objects.
                            let vertical = matches!(end.as_str(), "V" | "A" | "|" | ".");
                            if !vertical || !cur.is_empty() {
                                out_row.push(Node::row(std::mem::take(&mut cur)));
                            }
                            let arrow = if matches!(end.as_str(), "=" | "|" | ".") {
                                cd_arrow(&end, None, None)
                            } else {
                                let mut labels = vec![Vec::new(), Vec::new()];
                                let mut which = 0;
                                for m in it.by_ref() {
                                    if matches!(&m, Node::Tok(t) if t.text == end) {
                                        which += 1;
                                        if which == 2 {
                                            break;
                                        }
                                        continue;
                                    }
                                    labels[which].push(m);
                                }
                                let b = labels.pop().map(Node::row);
                                let a = labels.pop().map(Node::row);
                                cd_arrow(&end, a, b)
                            };
                            out_row.push(arrow);
                            if vertical {
                                out_row.push(Node::empty());
                            }
                            continue;
                        }
                    }
                    cur.push(n);
                }
                if !cur.is_empty() {
                    out_row.push(Node::row(cur));
                } else if out_row.last().is_some_and(Node::is_empty) {
                    out_row.pop();
                }
            }
            grid.push(out_row);
        }
        let rows = grid.into_iter().map(|cells| RowRead { cells, ..RowRead::default() }).collect();
        make_table(rows, TableKind::Diagram, vec![ColAlign::Center], Vec::new(), None, None)
    }

    // ---- text mode ----

    /// Reads `\text{...}`'s argument: characters as they are, text symbols and accents, and math
    /// between dollar signs.
    fn text_mode(&mut self, toks: Vec<Tok<'a>>, variant: Variant) -> Result<Node, String> {
        let mut out: Vec<Node> = Vec::new();
        let mut buf = String::new();
        let flush = |buf: &mut String, out: &mut Vec<Node>, v: Variant| {
            if !buf.is_empty() {
                out.push(Node::Tok(Token::text(std::mem::take(buf), v)));
            }
        };
        let mut i = 0;
        while i < toks.len() {
            let t = toks[i];
            i += 1;
            match t {
                Tok::Char('$') => {
                    flush(&mut buf, &mut out, variant);
                    let start = i;
                    while i < toks.len() && toks[i] != Tok::Char('$') {
                        i += 1;
                    }
                    let inner = toks[start..i].to_vec();
                    i += 1;
                    out.push(self.sub_parse(inner)?);
                }
                Tok::Char('~') => buf.push('\u{a0}'),
                Tok::Char(c) => buf.push(c),
                Tok::Space => buf.push(' '),
                Tok::Open | Tok::Close => {}
                Tok::Sup => buf.push('^'),
                Tok::Sub => buf.push('_'),
                Tok::Amp => buf.push('&'),
                Tok::Param(n) => buf.push_str(&format!("#{n}")),
                Tok::Cs(cs) => {
                    if let Some(s) = symbols::text_symbol(cs) {
                        buf.push_str(s);
                    } else if let Some(mark) = symbols::text_accent(cs) {
                        // The next character or group, with the mark after its first letter.
                        let mut base = String::new();
                        match toks.get(i).copied() {
                            Some(Tok::Open) => {
                                i += 1;
                                while i < toks.len() && toks[i] != Tok::Close {
                                    if let Tok::Char(c) = toks[i] {
                                        base.push(c);
                                    }
                                    i += 1;
                                }
                                i += 1;
                            }
                            Some(Tok::Char(c)) => {
                                base.push(c);
                                i += 1;
                            }
                            _ => {}
                        }
                        let mut chars = base.chars();
                        if let Some(first) = chars.next() {
                            buf.push(first);
                        }
                        buf.push(mark);
                        buf.extend(chars);
                    } else {
                        match cs {
                            "textbf" | "textit" | "emph" | "textsf" | "texttt" | "textrm" | "textnormal" | "text" | "textup" | "mbox" => {
                                flush(&mut buf, &mut out, variant);
                                // Find this command's group.
                                if toks.get(i) == Some(&Tok::Open) {
                                    let mut depth = 0;
                                    let start = i + 1;
                                    let mut j = i;
                                    while j < toks.len() {
                                        match toks[j] {
                                            Tok::Open => depth += 1,
                                            Tok::Close => {
                                                depth -= 1;
                                                if depth == 0 {
                                                    break;
                                                }
                                            }
                                            _ => {}
                                        }
                                        j += 1;
                                    }
                                    let inner = toks[start..j.min(toks.len())].to_vec();
                                    i = j + 1;
                                    let v = match cs {
                                        "textbf" => Variant::Bold,
                                        "textit" | "emph" => Variant::Italic,
                                        "textsf" => Variant::SansSerif,
                                        "texttt" => Variant::Monospace,
                                        _ => variant,
                                    };
                                    out.push(self.text_mode(inner, v)?);
                                }
                            }
                            " " | "," | "quad" | "qquad" | ";" | ":" | "enspace" => {
                                flush(&mut buf, &mut out, variant);
                                out.push(Node::Space(match cs {
                                    "quad" => 1.0,
                                    "qquad" => 2.0,
                                    "," => 3.0 / 18.0,
                                    ";" | ":" => 5.0 / 18.0,
                                    "enspace" => 0.5,
                                    _ => 0.33,
                                }));
                            }
                            "\\" | "newline" => buf.push(' '),
                            "color" | "textcolor" => {
                                flush(&mut buf, &mut out, variant);
                                // Read the colour and the rest as math-mode style changes would.
                                let rest: Vec<Tok<'a>> = toks[i..].to_vec();
                                let saved = std::mem::replace(&mut self.toks, rest.into_iter().rev().collect());
                                let color = self.color_arg();
                                let remaining: Vec<Tok<'a>> = std::mem::replace(&mut self.toks, saved).into_iter().rev().collect();
                                let color = color?;
                                let body = self.text_mode(remaining, variant)?;
                                out.push(Node::Style { style: None, color, scale: None, body: Box::new(body) });
                                i = toks.len();
                            }
                            _ => {
                                // A math command inside text (`\text{\alpha}` draws the letter).
                                flush(&mut buf, &mut out, variant);
                                out.push(self.sub_parse(vec![Tok::Cs(cs)])?);
                            }
                        }
                    }
                }
            }
        }
        flush(&mut buf, &mut out, variant);
        Ok(Node::row(out))
    }

    // ---- colours and lengths ----

    fn color_arg(&mut self) -> Result<Option<u32>, String> {
        let model = self.opt_text();
        let spec = self.arg_text()?;
        Ok(match model {
            Some(m) => parse_color_model(&m, &spec),
            None => self.named_color(spec.trim()),
        })
    }

    fn named_color(&self, name: &str) -> Option<u32> {
        // xcolor's mixing: `red!30` is 30% red on white, `red!30!blue` on blue.
        let mut parts = name.split('!');
        let first = parts.next()?.trim();
        let mut c = self.colors.get(first).copied().or_else(|| css_color(first))?;
        while let Some(pct) = parts.next() {
            let p = pct.trim().parse::<f64>().ok()? / 100.0;
            let other = match parts.next() {
                Some(n) => self.colors.get(n.trim()).copied().or_else(|| css_color(n.trim()))?,
                None => 0xFFFFFF,
            };
            c = mix(c, other, p);
        }
        Some(c)
    }

    /// A TeX length after a command (`\kern 3pt`, `\mkern-2mu`), in ems.
    fn dimen(&mut self) -> Result<f64, String> {
        self.skip_spaces();
        if self.peek() == Some(Tok::Open) {
            return Ok(parse_dimen(&self.arg_text()?).unwrap_or(0.0));
        }
        let mut s = String::new();
        while let Some(Tok::Char(c)) = self.peek() {
            if c.is_ascii_digit() || c == '.' || c == '-' || c == '+' || c == ',' {
                s.push(c);
                self.next();
            } else {
                break;
            }
        }
        self.skip_spaces();
        for _ in 0..2 {
            if let Some(Tok::Char(c)) = self.peek() {
                if c.is_ascii_alphabetic() {
                    s.push(c);
                    self.next();
                }
            }
        }
        if s.len() < 3 {
            // A unit given as a control word: `\kern1em` tokenizes `em` as letters already.
            if self.peek() == Some(Tok::Cs("fill")) {
                self.next();
                return Ok(1.0);
            }
        }
        parse_dimen(&s).ok_or_else(|| format!("Missing dimension: {s}"))
    }
}

// ---- helpers ----

/// A group's atoms as one node. A group of one operator is an ordinary atom, as in TeX: `{+}`.
fn group_node(mut v: Vec<Node>) -> Node {
    if v.len() == 1 {
        let n = v.pop().unwrap();
        return match &n {
            Node::Tok(t) if t.class != Class::Ord && t.class != Class::Op => {
                Node::Class { class: Class::Ord, body: Box::new(n), limits: false }
            }
            _ => n,
        };
    }
    Node::Row(v)
}

fn named_op(name: &str, limits: bool) -> Node {
    // \liminf is written "lim inf".
    let body = Node::Tok(Token::new(name.replace(' ', "\u{2006}"), TokKind::Ident, Variant::Normal, Class::Op));
    Node::Class { class: Class::Op, body: Box::new(body), limits }
}

fn prime_tok(primes: &str) -> Node {
    let ch = match primes.chars().count() {
        1 => "\u{2032}",
        2 => "\u{2033}",
        3 => "\u{2034}",
        _ => "\u{2057}",
    };
    Node::Tok(Token::op(ch, Class::Ord))
}

/// Greek capitals are upright in TeX math; other letters lean.
fn is_upright_greek_capital(c: char) -> bool {
    ('\u{0391}'..='\u{03A9}').contains(&c)
}

/// `\not` before a relation: its negated form if Unicode has one, else a slash through it.
fn negate(n: Node) -> Node {
    if let Node::Tok(t) = &n {
        let negated = match t.text.as_str() {
            "=" => Some('≠'),
            "<" => Some('≮'),
            ">" => Some('≯'),
            "≤" => Some('≰'),
            "≥" => Some('≱'),
            "∈" => Some('∉'),
            "∋" => Some('∌'),
            "⊂" => Some('⊄'),
            "⊃" => Some('⊅'),
            "⊆" => Some('⊈'),
            "⊇" => Some('⊉'),
            "∼" => Some('≁'),
            "≃" => Some('≄'),
            "≅" => Some('≇'),
            "≈" => Some('≉'),
            "≡" => Some('≢'),
            "∣" | "|" => Some('∤'),
            "∥" => Some('∦'),
            "≺" => Some('⊀'),
            "≻" => Some('⊁'),
            "∃" => Some('∄'),
            "⊢" => Some('⊬'),
            "⊨" => Some('⊭'),
            "←" => Some('↚'),
            "→" => Some('↛'),
            "↔" => Some('↮'),
            "⇐" => Some('⇍'),
            "⇒" => Some('⇏'),
            "⇔" => Some('⇎'),
            _ => None,
        };
        if let Some(c) = negated {
            return Node::Tok(Token { text: c.to_string(), ..t.clone() });
        }
        let mut t = t.clone();
        t.text.push('\u{0338}');
        return Node::Tok(t);
    }
    let class = n.class();
    Node::Class {
        class,
        body: Box::new(Node::Row(vec![Node::Lap { body: Box::new(Node::Tok(Token::op("/", Class::Ord))), align: ColAlign::Right }, n])),
        limits: false,
    }
}

/// Splits `\braket{a | b}` at its bars.
fn split_bars(body: Node) -> Vec<Node> {
    let items = match body {
        Node::Row(v) => v,
        n => vec![n],
    };
    let mut parts = vec![Vec::new()];
    for n in items {
        if matches!(&n, Node::Tok(t) if t.text == "|" || t.text == "\u{2016}") {
            parts.push(Vec::new());
        } else {
            parts.last_mut().unwrap().push(n);
        }
    }
    parts.into_iter().map(Node::row).collect()
}

/// The sub- and superscript of `\sideset`'s `{_a^b}`.
fn scripts_of(n: Node) -> (Option<Node>, Option<Node>) {
    match n {
        Node::Scripts { sub, sup, .. } => (sub.map(|b| *b), sup.map(|b| *b)),
        Node::Row(v) if v.len() == 1 => scripts_of(v.into_iter().next().unwrap()),
        _ => (None, None),
    }
}

fn cd_arrow(kind: &str, above: Option<Node>, below: Option<Node>) -> Node {
    let some = |n: Option<Node>| n.filter(|n| !n.is_empty()).map(Box::new);
    match kind {
        ">" => Node::XArrow { arrow: '→', over: some(above), under: some(below) },
        "<" => Node::XArrow { arrow: '←', over: some(above), under: some(below) },
        "=" => Node::XArrow { arrow: '=', over: None, under: None },
        "." => Node::empty(),
        v => {
            let arrow = match v {
                "V" | "v" => "↓",
                "A" => "↑",
                _ => "‖",
            };
            let mut row = Vec::new();
            if let Some(a) = some(above) {
                row.push(Node::Lap {
                    body: Box::new(Node::Style { style: Some(MathStyle::Script), color: None, scale: None, body: a }),
                    align: ColAlign::Left,
                });
            }
            row.push(Node::BigDelim { delim: arrow.chars().next().unwrap(), size: 2, class: Class::Ord });
            if let Some(b) = some(below) {
                row.push(Node::Lap {
                    body: Box::new(Node::Style { style: Some(MathStyle::Script), color: None, scale: None, body: b }),
                    align: ColAlign::Right,
                });
            }
            Node::Row(row)
        }
    }
}

fn make_table(
    rows: Vec<RowRead>,
    kind: TableKind,
    align: Vec<ColAlign>,
    col_lines: Vec<Line>,
    open: Option<char>,
    close: Option<char>,
) -> Node {
    let mut row_lines = Vec::new();
    let mut tags = Vec::new();
    let mut cells = Vec::new();
    let mut gap: f64 = 0.0;
    let n = rows.len();
    for (i, r) in rows.into_iter().enumerate() {
        row_lines.push(r.line_above);
        // A row holding only a line under the table.
        if i + 1 == n && i > 0 && r.cells.is_empty() {
            break;
        }
        tags.push(r.tag);
        cells.push(r.cells);
        gap = gap.max(r.gap);
    }
    if row_lines.iter().all(|l| *l == Line::None) {
        row_lines.clear();
    }
    Node::Table { rows: cells, kind, align, col_lines, row_lines, tags, open, close, row_gap: gap }
}

/// An array's column spec: `{c|cc}`, `{@{}l*{3}{c}}`.
fn parse_colspec(spec: &str) -> (Vec<ColAlign>, Vec<Line>) {
    let mut aligns = Vec::new();
    let mut lines = vec![Line::None];
    let chars: Vec<char> = spec.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        match c {
            'l' | 'c' | 'r' | 'p' | 'm' | 'b' | 'X' => {
                aligns.push(match c {
                    'l' | 'p' | 'm' | 'b' | 'X' => ColAlign::Left,
                    'r' => ColAlign::Right,
                    _ => ColAlign::Center,
                });
                lines.push(Line::None);
                if matches!(c, 'p' | 'm' | 'b') {
                    skip_braced(&chars, &mut i);
                }
            }
            '|' => *lines.last_mut().unwrap() = Line::Solid,
            ':' => *lines.last_mut().unwrap() = Line::Dashed,
            '@' | '!' | '>' | '<' => skip_braced(&chars, &mut i),
            '*' => {
                let n = braced(&chars, &mut i).trim().parse::<usize>().unwrap_or(1).min(100);
                let inner = braced(&chars, &mut i);
                // The repeated spec's lines; none at all when it has no `|`.
                let (a, l) = parse_colspec(&inner.repeat(n));
                let line = |k: usize| l.get(k).copied().unwrap_or_default();
                for (k, al) in a.into_iter().enumerate() {
                    if line(k) != Line::None {
                        *lines.last_mut().unwrap() = line(k);
                    }
                    aligns.push(al);
                    lines.push(line(k + 1));
                }
            }
            _ => {}
        }
    }
    if aligns.is_empty() {
        aligns.push(ColAlign::Center);
    }
    if lines.iter().all(|l| *l == Line::None) {
        lines.clear();
    }
    (aligns, lines)
}

fn braced(chars: &[char], i: &mut usize) -> String {
    while *i < chars.len() && chars[*i].is_whitespace() {
        *i += 1;
    }
    if *i >= chars.len() || chars[*i] != '{' {
        return chars
            .get(*i)
            .map(|c| {
                *i += 1;
                c.to_string()
            })
            .unwrap_or_default();
    }
    *i += 1;
    let start = *i;
    let mut depth = 0;
    while *i < chars.len() {
        match chars[*i] {
            '{' => depth += 1,
            '}' if depth == 0 => break,
            '}' => depth -= 1,
            _ => {}
        }
        *i += 1;
    }
    let s: String = chars[start..*i].iter().collect();
    *i += 1;
    s
}

fn skip_braced(chars: &[char], i: &mut usize) {
    braced(chars, i);
}

fn toks_text(toks: &[Tok<'_>]) -> String {
    let mut s = String::new();
    for &t in toks {
        match t {
            Tok::Char(c) => s.push(c),
            Tok::Space => s.push(' '),
            Tok::Cs(c) => {
                s.push('\\');
                s.push_str(c);
            }
            Tok::Open => s.push('{'),
            Tok::Close => s.push('}'),
            Tok::Sup => s.push('^'),
            Tok::Sub => s.push('_'),
            Tok::Amp => s.push('&'),
            Tok::Param(n) => {
                s.push('#');
                s.push((b'0' + n) as char);
            }
        }
    }
    s.trim().to_string()
}

/// Tokens back to source, keeping a space after control words: for handing to mhchem.
fn toks_raw(toks: &[Tok<'_>]) -> String {
    let mut s = String::new();
    for &t in toks {
        match t {
            Tok::Cs(c) => {
                s.push('\\');
                s.push_str(c);
                if c.bytes().all(|b| b.is_ascii_alphabetic()) {
                    s.push(' ');
                }
            }
            Tok::Char(c) => s.push(c),
            Tok::Space => s.push(' '),
            Tok::Open => s.push('{'),
            Tok::Close => s.push('}'),
            Tok::Sup => s.push('^'),
            Tok::Sub => s.push('_'),
            Tok::Amp => s.push('&'),
            Tok::Param(n) => {
                s.push('#');
                s.push((b'0' + n) as char);
            }
        }
    }
    s
}

/// A length in ems: `3pt`, `-0.5em`, `2mu`, `1.5ex`.
pub(crate) fn parse_dimen(s: &str) -> Option<f64> {
    let s = s.trim().replace(',', ".");
    let split = s.find(|c: char| c.is_ascii_alphabetic()).unwrap_or(s.len());
    let (n, unit) = s.split_at(split);
    let n: f64 = n.trim().parse().ok()?;
    let per_em = match unit.trim() {
        "em" | "" => 1.0,
        "ex" => 0.43,
        "pt" => 0.1,
        "bp" => 0.1004,
        "pc" => 1.2,
        "mm" => 0.2845,
        "cm" => 2.845,
        "in" => 7.227,
        "px" => 0.075,
        "mu" => 1.0 / 18.0,
        "sp" => 0.1 / 65536.0,
        _ => return None,
    };
    Some(n * per_em)
}

fn mix(a: u32, b: u32, p: f64) -> u32 {
    let ch = |s: u32| -> u32 {
        let (x, y) = (((a >> s) & 0xFF) as f64, ((b >> s) & 0xFF) as f64);
        ((x * p + y * (1.0 - p)).round().clamp(0.0, 255.0) as u32) << s
    };
    ch(16) | ch(8) | ch(0)
}

fn parse_color_model(model: &str, spec: &str) -> Option<u32> {
    let nums: Vec<f64> = spec.split([',', ' ']).filter(|s| !s.trim().is_empty()).filter_map(|s| s.trim().parse().ok()).collect();
    let byte = |v: f64| (v.clamp(0.0, 1.0) * 255.0).round() as u32;
    match model.trim() {
        "HTML" | "html" => u32::from_str_radix(spec.trim().trim_start_matches('#'), 16).ok(),
        "rgb" if nums.len() == 3 => Some(byte(nums[0]) << 16 | byte(nums[1]) << 8 | byte(nums[2])),
        "RGB" if nums.len() == 3 => {
            Some((nums[0].clamp(0.0, 255.0) as u32) << 16 | (nums[1].clamp(0.0, 255.0) as u32) << 8 | nums[2].clamp(0.0, 255.0) as u32)
        }
        "gray" if nums.len() == 1 => {
            let g = byte(nums[0]);
            Some(g << 16 | g << 8 | g)
        }
        "cmyk" if nums.len() == 4 => {
            let k = 1.0 - nums[3];
            Some(byte((1.0 - nums[0]) * k) << 16 | byte((1.0 - nums[1]) * k) << 8 | byte((1.0 - nums[2]) * k))
        }
        "named" => css_color(spec.trim()),
        _ => None,
    }
}

/// xcolor's base and dvips names, and CSS colours: `red`, `ForestGreen`, `#1E40AF`.
pub(crate) fn css_color(name: &str) -> Option<u32> {
    let name = name.trim();
    if let Some(h) = name.strip_prefix('#') {
        return match h.len() {
            6 => u32::from_str_radix(h, 16).ok(),
            3 => {
                let v = u32::from_str_radix(h, 16).ok()?;
                let (r, g, b) = ((v >> 8) & 0xF, (v >> 4) & 0xF, v & 0xF);
                Some(((r * 17) << 16) | ((g * 17) << 8) | (b * 17))
            }
            _ => None,
        };
    }
    const COLORS: &[(&str, u32)] = &[
        ("Apricot", 0xFBB982),
        ("Aquamarine", 0x00B5BE),
        ("Bittersweet", 0xC04F17),
        ("Black", 0x000000),
        ("Blue", 0x2E3092),
        ("BlueGreen", 0x00B3B8),
        ("BlueViolet", 0x473992),
        ("BrickRed", 0xB6321C),
        ("Brown", 0x792500),
        ("BurntOrange", 0xF7921D),
        ("CadetBlue", 0x74729A),
        ("CarnationPink", 0xF282B4),
        ("Cerise", 0xEC008C),
        ("Cerulean", 0x00A2E3),
        ("CornflowerBlue", 0x41B0E4),
        ("Cyan", 0x00AEEF),
        ("Dandelion", 0xFDBC42),
        ("DarkOrchid", 0xA4538A),
        ("Emerald", 0x00A99D),
        ("ForestGreen", 0x009B55),
        ("Fuchsia", 0x8C368C),
        ("Goldenrod", 0xDAA520),
        ("Gray", 0x949698),
        ("Green", 0x00A64F),
        ("GreenYellow", 0xDFE674),
        ("JungleGreen", 0x00A99A),
        ("Lavender", 0xF49EC4),
        ("LimeGreen", 0x8DC73E),
        ("Magenta", 0xEC008C),
        ("Mahogany", 0xA9341F),
        ("Maroon", 0x800000),
        ("Melon", 0xF89E7B),
        ("MidnightBlue", 0x006795),
        ("Mulberry", 0xA93C93),
        ("Navy", 0x000080),
        ("NavyBlue", 0x006EB8),
        ("OliveGreen", 0x3C8031),
        ("Orange", 0xF58137),
        ("Orchid", 0xAF72B0),
        ("Peach", 0xF7965A),
        ("Periwinkle", 0x7977B8),
        ("PineGreen", 0x008B72),
        ("Plum", 0x92268F),
        ("ProcessBlue", 0x00B0F0),
        ("Purple", 0x99479B),
        ("RawSienna", 0x974006),
        ("Red", 0xED1B23),
        ("RedOrange", 0xF26035),
        ("RedViolet", 0xA1246B),
        ("Rhodamine", 0xEF559F),
        ("RoyalBlue", 0x0071BC),
        ("RoyalPurple", 0x613F99),
        ("RubineRed", 0xED017D),
        ("Salmon", 0xF69289),
        ("SeaGreen", 0x3FBC9D),
        ("Sepia", 0x671800),
        ("SkyBlue", 0x46C5DD),
        ("SpringGreen", 0xC6DC67),
        ("Tan", 0xDA9D76),
        ("TealBlue", 0x00AEB3),
        ("Thistle", 0xD883B7),
        ("Turquoise", 0x00B4CE),
        ("Violet", 0x58429B),
        ("VioletRed", 0xEF58A0),
        ("White", 0xFFFFFF),
        ("WildStrawberry", 0xEE2967),
        ("Yellow", 0xFFF200),
        ("YellowGreen", 0x98CC70),
        ("YellowOrange", 0xFAA21A),
        ("black", 0x000000),
        ("blue", 0x0000FF),
        ("brown", 0xBF8040),
        ("cyan", 0x00FFFF),
        ("darkgray", 0x404040),
        ("darkgrey", 0x404040),
        ("gold", 0xDAA520),
        ("gray", 0x808080),
        ("green", 0x00FF00),
        ("grey", 0x808080),
        ("lightgray", 0xBFBFBF),
        ("lightgrey", 0xBFBFBF),
        ("lime", 0xBFFF00),
        ("magenta", 0xFF00FF),
        ("maroon", 0x800000),
        ("navy", 0x000080),
        ("olive", 0x808000),
        ("orange", 0xFF8000),
        ("pink", 0xFFBFBF),
        ("purple", 0xBF0040),
        ("red", 0xFF0000),
        ("silver", 0xC0C0C0),
        ("teal", 0x008080),
        ("violet", 0x800080),
        ("white", 0xFFFFFF),
        ("yellow", 0xFFFF00),
    ];
    COLORS.binary_search_by(|&(k, _)| k.cmp(name)).ok().map(|i| COLORS[i].1)
}
