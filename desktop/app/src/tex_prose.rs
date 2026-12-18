// Which parts of LaTeX source are prose, for spelling, as main's
// plugins/latex/prose.ts: commands, comments, math, and arguments that name
// things (labels, files, packages, colors, lengths) become spaces, so byte
// offsets still match the source.

use gpui::{App, SharedString};
use std::ops::Range;

/// Commands whose bracketed arguments, and this many braced ones, aren't prose.
fn name_args(name: &str) -> Option<usize> {
    Some(match name {
        "label" | "ref" | "eqref" | "pageref" | "autoref" | "nameref" | "cref" | "Cref"
        | "vref" | "cite" | "citep" | "citet" | "citealp" | "citeauthor" | "citeyear"
        | "parencite" | "textcite" | "autocite" | "footcite" | "nocite" | "bibitem"
        | "documentclass" | "usepackage" | "RequirePackage" | "input" | "include"
        | "includeonly" | "includegraphics" | "includepdf" | "graphicspath" | "bibliography"
        | "bibliographystyle" | "addbibresource" | "url" | "href" | "hypersetup" | "color"
        | "textcolor" | "colorbox" | "pagecolor" | "hspace" | "vspace" | "newlength"
        | "stepcounter" | "refstepcounter" | "newcounter" | "newcommand" | "renewcommand"
        | "providecommand" | "newenvironment" | "renewenvironment" | "newtheorem"
        | "theoremstyle" | "pagestyle" | "thispagestyle" | "pagenumbering" | "geometry"
        | "captionsetup" | "lstset" | "setstretch" | "setmainfont" | "setsansfont"
        | "setmonofont" | "selectlanguage" | "foreignlanguage" | "usetikzlibrary" | "tikzset"
        | "raisebox" | "scalebox" | "rotatebox" | "parbox" | "lstinputlisting" => 1,
        "hyperref" => 0,
        "fcolorbox"
        | "setlength"
        | "addtolength"
        | "settowidth"
        | "setcounter"
        | "addtocounter"
        | "DeclareMathOperator"
        | "fontsize"
        | "multicolumn"
        | "multirow"
        | "rule"
        | "resizebox"
        | "inputminted"
        | "mintinline" => 2,
        "definecolor" => 3,
        _ => return None,
    })
}

/// Environments whose content isn't prose: math, code and drawings.
const SKIP_ENVS: [&str; 27] = [
    "equation",
    "equation*",
    "align",
    "align*",
    "alignat",
    "alignat*",
    "flalign",
    "flalign*",
    "gather",
    "gather*",
    "multline",
    "multline*",
    "eqnarray",
    "eqnarray*",
    "displaymath",
    "math",
    "verbatim",
    "verbatim*",
    "Verbatim",
    "lstlisting",
    "minted",
    "comment",
    "alltt",
    "tikzpicture",
    "pgfpicture",
    "filecontents",
    "filecontents*",
];

/// Of those, the ones TeX reads as written, where `%` starts no comment.
const VERBATIM_ENVS: [&str; 9] = [
    "verbatim",
    "verbatim*",
    "Verbatim",
    "lstlisting",
    "minted",
    "comment",
    "alltt",
    "filecontents",
    "filecontents*",
];

/// Environments with braced arguments after their name that aren't prose.
fn env_args(env: &str) -> usize {
    match env {
        "tabular" | "array" | "longtable" | "minipage" | "multicols" | "thebibliography" => 1,
        "tabular*" | "tabularx" | "tabulary" | "wrapfigure" => 2,
        _ => 0,
    }
}

struct Scan<'a> {
    text: &'a str,
    b: &'a [u8],
    n: usize,
}

impl Scan<'_> {
    /// After spaces and at most one line break, as TeX reads between a command and its arguments.
    fn skip_space(&self, mut j: usize) -> usize {
        let mut line = false;
        while j < self.n {
            match self.b[j] {
                b' ' | b'\t' | b'\r' => j += 1,
                b'\n' if !line => {
                    line = true;
                    j += 1
                }
                _ => break,
            }
        }
        j
    }
    /// The end of the comment starting at `j`, at its line break.
    fn comment(&self, j: usize) -> usize {
        self.text[j..].find('\n').map_or(self.n, |i| j + i)
    }
    /// After spaces, line breaks and comments.
    fn skip_gap(&self, j: usize) -> usize {
        let mut s = self.skip_space(j);
        while s < self.n && self.b[s] == b'%' {
            s = self.skip_space(self.comment(s));
        }
        s
    }
    /// The end of the group opening at `j`, past its closing bracket.
    fn group(&self, j: usize, open: u8, close: u8, comments: bool) -> usize {
        let mut depth = 0;
        let mut k = j;
        while k < self.n {
            let c = self.b[k];
            if c == b'\\' {
                k += 1;
            } else if c == b'%' && comments {
                k = self.comment(k);
            } else if c == open {
                depth += 1;
            } else if c == close {
                depth -= 1;
                if depth == 0 {
                    return k + 1;
                }
            }
            k += 1;
        }
        self.n
    }
    /// Past any bracketed arguments and the first `braces` braced ones.
    fn args(&self, mut j: usize, mut braces: usize, comments: bool) -> usize {
        loop {
            let s = self.skip_gap(j);
            if s < self.n && self.b[s] == b'[' {
                j = self.group(s, b'[', b']', true);
            } else if braces > 0 && s < self.n && self.b[s] == b'{' {
                j = self.group(s, b'{', b'}', comments);
                braces -= 1;
            } else {
                return j;
            }
        }
    }
    /// Past the math that ends with `close`.
    fn math_end(&self, j: usize, close: &str) -> usize {
        let mut k = j;
        while k < self.n {
            if self.text[k..].starts_with(close) {
                return k + close.len();
            }
            match self.b[k] {
                b'\\' => k += 1,
                b'%' => k = self.comment(k),
                _ => {}
            }
            k += 1;
        }
        self.n
    }
    fn char_len(&self, i: usize) -> usize {
        self.text[i..].chars().next().map_or(1, char::len_utf8)
    }
}

/// The byte ranges of `text` that aren't prose.
pub fn masks(text: &str) -> Vec<Range<usize>> {
    let s = Scan {
        text,
        b: text.as_bytes(),
        n: text.len(),
    };
    let mut out = vec![];
    let mut i = 0;
    while i < s.n {
        match s.b[i] {
            b'%' => {
                let end = s.comment(i);
                out.push(i..end);
                i = end;
            }
            b'$' => {
                let display = s.b.get(i + 1) == Some(&b'$');
                let end = if display {
                    s.math_end(i + 2, "$$")
                } else {
                    s.math_end(i + 1, "$")
                };
                out.push(i..end);
                i = end;
            }
            b'\\' => {
                let name_len = s.b[i + 1..]
                    .iter()
                    .take_while(|c| c.is_ascii_alphabetic() || **c == b'@')
                    .count();
                let end = if name_len == 0 {
                    // \( and \[ open math; any other backslash and the character after it are a symbol.
                    match s.b.get(i + 1) {
                        Some(b'(') => s.math_end(i + 2, "\\)"),
                        Some(b'[') => s.math_end(i + 2, "\\]"),
                        Some(_) => i + 1 + s.char_len(i + 1),
                        None => s.n,
                    }
                } else {
                    let name = &text[i + 1..i + 1 + name_len];
                    let mut end = i + 1 + name_len;
                    if s.b.get(end) == Some(&b'*') {
                        end += 1;
                    }
                    let verb = matches!(name, "verb" | "lstinline");
                    if verb
                        && end < s.n
                        && let Some(delim) = text[end..].chars().next()
                        && !matches!(delim, '[' | '{')
                        && !delim.is_whitespace()
                    {
                        // \verb|code|: up to the same character again.
                        let after = end + delim.len_utf8();
                        end = text[after..]
                            .find(delim)
                            .map_or(s.n, |k| after + k + delim.len_utf8());
                    } else if name == "begin" || name == "end" {
                        let open = s.skip_gap(end);
                        if open < s.n && s.b[open] == b'{' {
                            end = s.group(open, b'{', b'}', true);
                            let env = text
                                .get(open + 1..end.saturating_sub(1).max(open + 1))
                                .unwrap_or_default()
                                .trim();
                            if name == "begin" && VERBATIM_ENVS.contains(&env) {
                                let close = format!("\\end{{{env}}}");
                                end = text[end..]
                                    .find(&close)
                                    .map_or(s.n, |k| end + k + env.len() + 6);
                            } else if name == "begin" && SKIP_ENVS.contains(&env) {
                                // Math: up to its \end, where comments are still comments.
                                end = s.math_end(end, &format!("\\end{{{env}}}"));
                            } else if name == "begin" {
                                end = s.args(end, env_args(env), true);
                            }
                        }
                    } else if let Some(braces) = name_args(name) {
                        end = s.args(end, braces, !matches!(name, "url" | "href"));
                    }
                    end
                };
                let end = end.min(s.n);
                out.push(i..end);
                i = end;
            }
            _ => i += 1,
        }
    }
    out
}

/// `text` with everything that isn't prose turned into spaces, byte for byte.
pub fn prose(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    for r in masks(text) {
        if r.start < at {
            continue;
        }
        out.push_str(&text[at..r.start]);
        out.extend(std::iter::repeat_n(' ', r.end - r.start));
        at = r.end;
    }
    out.push_str(&text[at..]);
    out
}

/// Writan's spell checker on the prose of a LaTeX source.
#[derive(Default)]
pub struct TexSpelling(crate::slides_spelling::FieldSpelling);

impl gpui_component::input::SpellChecker for TexSpelling {
    fn misspelled_words(&self, text: &str, cx: &App) -> Vec<Range<usize>> {
        self.0.misspelled_words(&prose(text), cx)
    }
    fn guesses(&self, word: &str, cx: &App) -> Vec<SharedString> {
        self.0.guesses(word, cx)
    }
    fn learn(&self, word: &str, cx: &mut App) {
        self.0.learn(word, cx)
    }
}

#[cfg(test)]
mod tests {
    use super::prose;

    fn words(src: &str) -> String {
        prose(src).split_whitespace().collect::<Vec<_>>().join(" ")
    }

    // The cases main's tests/properties/frontend.test.mjs checks.
    #[test]
    fn spelling_sees_prose_not_commands_math_comments_or_names() {
        for (src, want) in [
            (r"Some \textbf{bold} text.", "Some {bold} text."),
            (
                r"Area $\pi r^2$ and $$x$$ and \(y\) and \[z\] end",
                "Area and and and end",
            ),
            (
                r"See \ref{fig:plot} and \cite[p.~3]{knuth84}. % a commnet",
                "See and .",
            ),
            (
                r"\usepackage[utf8]{inputenc}\documentclass[12pt]{article}",
                "",
            ),
            (r"\begin{figure}[htbp] Caption \end{figure}", "Caption"),
            (r"\begin{tabular}{lcr} cell \end{tabular}", "cell"),
            (
                r"\begin{equation} E = mc^2 \text{wrd} \end{equation} after",
                "after",
            ),
            (
                r"\begin{verbatim} codee \end{verbatim} \verb|xyzz| done",
                "done",
            ),
            (
                r"\href{http://exmaple.com}{a link} \textcolor{red}{word}",
                "{a link} {word}",
            ),
            (r"A \$5 price \% off", "A 5 price off"),
            (r"line \\[2pt] next", "line [2pt] next"),
            ("\\cite % why\n{knuth84} after", "after"),
            ("$x % a $ sign\n+ y$ prose", "prose"),
            (
                "\\begin % note\n{equation} x \\end{equation} after",
                "after",
            ),
            (
                "\\begin{equation} x % \\end{equation}\n y \\end{equation} after",
                "after",
            ),
            (r"\begin{verbatim} 50% off \end{verbatim} after", "after"),
            (
                r"\url{https://a.test/a%20b} after \href{https://a.test/%41}{Link text} end",
                "after {Link text} end",
            ),
            ("text $x + y and more", "text"),
        ] {
            assert_eq!(words(src), want, "{src}");
        }
    }

    #[test]
    fn spelling_keeps_every_offset() {
        for src in [
            "ab \\${}[]%\n()*@verbgin",
            "é \\verbé x é \\é",
            "\\begin{",
            "\\",
            "$$",
            "\\verb",
            "\\begin{verbatim}",
        ] {
            let out = prose(src);
            assert_eq!(out.len(), src.len(), "{src:?}");
            for (a, b) in src.char_indices().zip(out.char_indices()) {
                assert!(b.1 == ' ' || a == b, "{src:?}");
            }
        }
    }
}
