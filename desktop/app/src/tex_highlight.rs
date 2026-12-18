// LaTeX colors in the source editor, as main's plugins/latex/editor.ts: the
// tokens of CodeMirror's stex mode with main's highlight style. The whole
// document is read again after each edit; a line's tokens depend on the lines
// before it, as in stex, until a blank line resets the state.

use gpui::{Context, FontStyle, HighlightStyle, SharedString, Window, rgb};
use gpui_base::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, Rope,
};
use std::ops::Range;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Token {
    Tag,
    Keyword,
    Bracket,
    Comment,
    String,
    Atom,
    Number,
    MathName,
    Error,
}

impl Token {
    fn style(self) -> HighlightStyle {
        let color = |hex: u32| HighlightStyle {
            color: Some(rgb(hex).into()),
            ..Default::default()
        };
        match self {
            Self::Tag => color(0x61afef),
            Self::Keyword => color(0xc678dd),
            Self::Bracket => color(0x8b8b93),
            Self::Comment => HighlightStyle {
                font_style: Some(FontStyle::Italic),
                ..color(0xa8a8ae)
            },
            Self::String => color(0x98c379),
            Self::Atom | Self::Number => color(0xd19a66),
            Self::MathName => color(0xe5c07b),
            Self::Error => color(0xe5484d),
        }
    }
}

/// A command whose braced arguments stex colors: one style per bracket.
struct Plugin {
    styles: &'static [Option<Token>],
    bracket: usize,
}

impl Plugin {
    fn new(name: &str) -> Self {
        const ATOM: &[Option<Token>] = &[Some(Token::Atom)];
        let styles: &'static [Option<Token>] = match name {
            "importmodule" => &[Some(Token::String), None],
            "documentclass" => &[None, Some(Token::Atom)],
            "usepackage" | "begin" | "end" | "label" | "ref" | "eqref" | "cite" | "bibitem"
            | "Bibitem" | "RBibitem" => ATOM,
            _ => &[],
        };
        Self { styles, bracket: 0 }
    }
    fn style(&self) -> Option<Token> {
        self.bracket
            .checked_sub(1)
            .and_then(|i| self.styles.get(i).copied().flatten())
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Normal,
    Params,
    Math(&'static str),
}

fn command_char(c: char) -> bool {
    c.is_ascii_alphabetic() || c == '@' || ('\u{c0}'..='\u{1fff}').contains(&c) || c >= '\u{2060}'
}

fn word_char(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_'
}

/// The tokens of `text`, in order, with byte ranges.
pub fn tokens(text: &str) -> Vec<(Range<usize>, Token)> {
    let mut out: Vec<(Range<usize>, Token)> = vec![];
    let mut mode = Mode::Normal;
    let mut stack: Vec<Plugin> = vec![];
    let mut offset = 0;
    for line in text.split('\n') {
        let base = offset;
        offset += line.len() + 1;
        if line.trim().is_empty() {
            mode = Mode::Normal;
            stack.clear();
            continue;
        }
        let mut i = 0;
        while i < line.len() {
            let rest = &line[i..];
            let (len, token) = match mode {
                Mode::Params => {
                    let c = rest.chars().next().unwrap_or(' ');
                    if c == '{' || c == '[' {
                        if let Some(p) = stack.last_mut() {
                            p.bracket += 1;
                        }
                        mode = Mode::Normal;
                        (1, Some(Token::Bracket))
                    } else if c == ' ' || c == '\t' || c == '\r' {
                        (1, None)
                    } else {
                        mode = Mode::Normal;
                        stack.pop();
                        continue;
                    }
                }
                Mode::Normal => normal(rest, &mut mode, &mut stack),
                Mode::Math(end) => math(rest, end, &mut mode),
            };
            if let Some(token) = token
                && len > 0
            {
                let range = base + i..base + i + len;
                match out.last_mut() {
                    Some((r, t)) if *t == token && r.end == range.start => r.end = range.end,
                    _ => out.push((range, token)),
                }
            }
            i += len.max(1);
            while !line.is_char_boundary(i) {
                i += 1;
            }
        }
    }
    out
}

fn normal(rest: &str, mode: &mut Mode, stack: &mut Vec<Plugin>) -> (usize, Option<Token>) {
    let mut chars = rest.chars();
    let c = chars.next().unwrap_or(' ');
    let next = chars.next();
    if c == '\\' {
        let name: usize = rest[1..]
            .chars()
            .take_while(|c| command_char(*c))
            .map(char::len_utf8)
            .sum();
        if name > 0 {
            stack.push(Plugin::new(&rest[1..1 + name]));
            *mode = Mode::Params;
            return (1 + name, Some(Token::Tag));
        }
        match next {
            Some('$' | '&' | '%' | '#' | '{' | '}' | '_' | ',' | ';' | '!' | '/' | '\\') => {
                return (2, Some(Token::Tag));
            }
            Some('[') => {
                *mode = Mode::Math("\\]");
                return (2, Some(Token::Keyword));
            }
            Some('(') => {
                *mode = Mode::Math("\\)");
                return (2, Some(Token::Keyword));
            }
            _ => {}
        }
    }
    if rest.starts_with("$$") {
        *mode = Mode::Math("$$");
        return (2, Some(Token::Keyword));
    }
    if c == '$' {
        *mode = Mode::Math("$");
        return (1, Some(Token::Keyword));
    }
    match c {
        '%' => (rest.len(), Some(Token::Comment)),
        '}' | ']' => {
            if stack.is_empty() {
                (1, Some(Token::Error))
            } else {
                *mode = Mode::Params;
                (1, Some(Token::Bracket))
            }
        }
        '{' | '[' => {
            stack.push(Plugin::new(""));
            (1, Some(Token::Bracket))
        }
        _ if c.is_ascii_digit() => {
            let len = rest
                .chars()
                .take_while(|c| word_char(*c) || *c == '.' || *c == '%')
                .count();
            (len, Some(Token::Atom))
        }
        _ => {
            let len = c.len_utf8()
                + rest[c.len_utf8()..]
                    .chars()
                    .take_while(|c| word_char(*c) || *c == '-')
                    .map(char::len_utf8)
                    .sum::<usize>();
            let style = stack
                .iter()
                .rev()
                .find(|p| !p.styles.is_empty())
                .and_then(Plugin::style);
            (len, style)
        }
    }
}

fn math(rest: &str, end: &'static str, mode: &mut Mode) -> (usize, Option<Token>) {
    let c = rest.chars().next().unwrap_or(' ');
    if c.is_whitespace() {
        return (rest.len() - rest.trim_start().len(), None);
    }
    if rest.starts_with(end) {
        *mode = Mode::Normal;
        return (end.len(), Some(Token::Keyword));
    }
    let letters = |s: &str| s.bytes().take_while(u8::is_ascii_alphabetic).count();
    if c == '\\' {
        let name = rest[1..]
            .bytes()
            .take_while(|b| b.is_ascii_alphabetic() || *b == b'@')
            .count();
        if name > 0 {
            return (1 + name, Some(Token::Tag));
        }
        if rest[1..].starts_with(['$', '&', '%', '#', '{', '}', '_', ',', ';', '!', '/']) {
            return (2, Some(Token::Tag));
        }
    }
    let n = letters(rest);
    if n > 0 {
        return (n, Some(Token::MathName));
    }
    match c {
        '^' | '_' | '&' => (1, Some(Token::Tag)),
        '+' | '-' | '<' | '>' | '|' | '=' | ',' | '/' | '@' | '!' | '*' | ':' | ';' | '\''
        | '"' | '`' | '~' | '#' | '?' => (1, None),
        '{' | '}' | '[' | ']' | '(' | ')' => (1, Some(Token::Bracket)),
        '%' => (rest.len(), Some(Token::Comment)),
        _ if c.is_ascii_digit() || c == '.' => {
            let digits = |s: &str| s.bytes().take_while(u8::is_ascii_digit).count();
            let a = digits(rest);
            let len = if rest[a..].starts_with('.') {
                a + 1 + digits(&rest[a + 1..])
            } else {
                a
            };
            if len == 1 && c == '.' {
                (1, Some(Token::Error))
            } else {
                (len, Some(Token::Number))
            }
        }
        _ => (c.len_utf8(), Some(Token::Error)),
    }
}

/// The editor's hook: tokens for the whole text, kept until the next edit.
#[derive(Default)]
pub struct TexHighlighter {
    tokens: Vec<(Range<usize>, Token)>,
}

impl InputHighlighter for TexHighlighter {
    fn language(&self) -> SharedString {
        "latex".into()
    }
    fn update(
        &mut self,
        _edit: Option<InputEdit>,
        text: &Rope,
        _folding: bool,
        _window: &mut Window,
        _cx: &mut Context<EditorState>,
    ) {
        self.tokens = tokens(&text.to_string());
    }
    fn update_batch(
        &mut self,
        edits: &[(InputEdit, Rope)],
        _folding: bool,
        _window: &mut Window,
        _cx: &mut Context<EditorState>,
    ) {
        if let Some((_, text)) = edits.last() {
            self.tokens = tokens(&text.to_string());
        }
    }
    fn styles(
        &self,
        range: &Range<usize>,
        _resolver: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let mut out = vec![];
        let mut at = range.start;
        let first = self.tokens.partition_point(|(r, _)| r.end <= range.start);
        for (r, token) in &self.tokens[first..] {
            if r.start >= range.end {
                break;
            }
            let start = r.start.max(range.start);
            let end = r.end.min(range.end);
            if start > at {
                out.push((at..start, HighlightStyle::default()));
            }
            out.push((start..end, token.style()));
            at = end;
        }
        if at < range.end {
            out.push((at..range.end, HighlightStyle::default()));
        }
        out
    }
    fn fold_ranges(&self, _text: &Rope) -> Vec<FoldRange> {
        vec![]
    }
}

#[cfg(test)]
mod tests {
    use super::{Token::*, tokens};

    fn named(text: &str) -> Vec<(&str, super::Token)> {
        tokens(text)
            .into_iter()
            .map(|(r, t)| (&text[r], t))
            .collect()
    }

    #[test]
    fn colors_follow_stex() {
        assert_eq!(
            named("\\begin{itemize} % note\n\\item $x^2 + 1$ 12pt \\\\ }"),
            vec![
                ("\\begin", Tag),
                ("{", Bracket),
                ("itemize", Atom),
                ("}", Bracket),
                ("% note", Comment),
                ("\\item", Tag),
                ("$", Keyword),
                ("x", MathName),
                ("^", Tag),
                ("2", Number),
                ("1", Number),
                ("$", Keyword),
                // stex reads a space and the word after it as one plain token.
                ("\\\\", Tag),
                ("}", Error),
            ]
        );
        // A blank line ends unclosed math, as stex's blankLine.
        assert_eq!(
            named("$a\n\nb")
                .into_iter()
                .map(|(_, t)| t)
                .collect::<Vec<_>>(),
            vec![Keyword, MathName]
        );
        assert_eq!(
            named("\\documentclass[12pt]{article}"),
            vec![
                ("\\documentclass", Tag),
                ("[", Bracket),
                ("12pt", Atom),
                // Neighbors with one color merge into one run.
                ("]{", Bracket),
                ("article", Atom),
                ("}", Bracket),
            ]
        );
        // Every byte offset falls on a character boundary.
        for (r, _) in tokens("é\\é{ü} $ü€$ 1ä") {
            assert!("é\\é{ü} $ü€$ 1ä".get(r).is_some());
        }
    }
}
