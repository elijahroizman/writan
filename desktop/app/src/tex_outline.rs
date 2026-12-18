// The document's structure for the sidebar, \part to \paragraph with their
// lines, and which engine compiles it, as main's plugins/latex/outline.ts.

use std::ops::Range;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Heading {
    pub level: usize,
    pub title: String,
    /// 1-based.
    pub line: u32,
}

const LEVELS: [&str; 6] = [
    "part",
    "chapter",
    "section",
    "subsection",
    "subsubsection",
    "paragraph",
];

pub const ENGINES: [(&str, &str); 3] = [
    ("pdflatex", "pdfLaTeX"),
    ("xelatex", "XeLaTeX"),
    ("lualatex", "LuaLaTeX"),
];

pub fn engine_label(id: &str) -> &str {
    ENGINES
        .iter()
        .find(|(e, _)| *e == id)
        .map_or(id, |(_, label)| label)
}

pub fn outline(text: &str) -> Vec<Heading> {
    let mut headings = vec![];
    for (i, line) in text.split('\n').enumerate() {
        let line = without_comment(line);
        let mut at = 0;
        while let Some(found) = line[at..].find('\\') {
            let start = at + found;
            match heading_at(line, start) {
                Some((level, open)) => {
                    if let Some(title) = balanced(line, open) {
                        headings.push(Heading {
                            level,
                            title: tidy(title),
                            line: i as u32 + 1,
                        });
                    }
                    at = open;
                }
                None => at = start + 1,
            }
        }
    }
    headings
}

fn skip_space(s: &str, i: usize) -> usize {
    i + s[i..].len() - s[i..].trim_start().len()
}

/// `\section*[short]{` at `start`: the level and where the title begins.
fn heading_at(line: &str, start: usize) -> Option<(usize, usize)> {
    let name_end = start
        + 1
        + line[start + 1..]
            .bytes()
            .take_while(u8::is_ascii_alphabetic)
            .count();
    let level = LEVELS
        .iter()
        .position(|l| *l == &line[start + 1..name_end])?;
    let mut i = name_end;
    if line[i..].starts_with('*') {
        i += 1;
    }
    i = skip_space(line, i);
    if line[i..].starts_with('[') {
        i += line[i..].find(']')? + 1;
    }
    i = skip_space(line, i);
    line[i..].starts_with('{').then_some((level, i + 1))
}

/// A line up to its first unescaped %.
fn without_comment(line: &str) -> &str {
    let b = line.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'%' => return &line[..i],
            _ => {}
        }
        i += 1;
    }
    line
}

/// The text up to the brace that closes the one just before `start`, if it's on this line.
fn balanced(line: &str, start: usize) -> Option<&str> {
    let b = line.as_bytes();
    let mut depth = 1;
    let mut i = start;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 1,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(&line[start..i]);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// Replaces each `\name{plain}` with what `keep` makes of its argument, left to right.
fn commands(text: &str, names: &[&str], keep: bool) -> String {
    let mut out = String::with_capacity(text.len());
    let mut at = 0;
    while let Some(found) = text[at..].find('\\') {
        let start = at + found;
        let name_end = start
            + 1
            + text[start + 1..]
                .bytes()
                .take_while(u8::is_ascii_alphabetic)
                .count();
        let matched = names
            .contains(&&text[start + 1..name_end])
            .then(|| skip_space(text, name_end))
            .filter(|&open| text[open..].starts_with('{'))
            .and_then(|open| {
                let close = open + 1 + text[open + 1..].find(['{', '}'])?;
                text[close..].starts_with('}').then_some((open + 1, close))
            });
        match matched {
            Some((a, b)) => {
                out.push_str(&text[at..start]);
                if keep {
                    out.push_str(&text[a..b]);
                }
                at = b + 1;
            }
            _ => {
                out.push_str(&text[at..start + 1]);
                at = start + 1;
            }
        }
    }
    out.push_str(&text[at..]);
    out
}

/// Readable text from a title's markup: `\emph{x}` is x, `~` a space, math as written.
fn tidy(title: &str) -> String {
    let t = commands(
        title,
        &[
            "emph",
            "textbf",
            "textit",
            "texttt",
            "textsc",
            "underline",
            "mbox",
        ],
        true,
    );
    let t = commands(&t, &["label", "index", "footnote"], false).replace('~', " ");
    let mut out = String::with_capacity(t.len());
    let mut chars = t.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\\'
            && let Some(&next) = chars.peek()
            && "&%$#_{}".contains(next)
        {
            out.push(next);
            chars.next();
        } else {
            out.push(c)
        }
    }
    let out = out.split_whitespace().collect::<Vec<_>>().join(" ");
    if out.is_empty() {
        "Untitled".into()
    } else {
        out
    }
}

/// `% !TEX program = xelatex`, which TeXShop and VS Code read too: whether a
/// line is one, and the engine it names.
fn magic(line: &str) -> Option<Option<String>> {
    let lower = line.to_ascii_lowercase();
    let rest = lower
        .trim_start()
        .strip_prefix('%')?
        .trim_start()
        .strip_prefix('!')?
        .trim_start()
        .strip_prefix("tex")
        .filter(|r| r.starts_with(char::is_whitespace))?
        .trim_start();
    let rest = rest.strip_prefix("ts-").unwrap_or(rest);
    let rest = rest
        .strip_prefix("program")?
        .trim_start()
        .strip_prefix('=')?;
    let word: String = rest
        .trim_start()
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric() || *c == '_')
        .collect();
    Some((!word.is_empty()).then_some(word))
}

/// The engine the magic comment names, lowercased.
pub fn magic_engine(text: &str) -> Option<String> {
    text.split('\n').take(30).find_map(|l| magic(l).flatten())
}

/// The engine a document without a magic comment needs: fontspec and friends want XeLaTeX.
pub fn guess_engine(text: &str) -> &'static str {
    const NEEDS_XETEX: [&str; 4] = ["fontspec", "unicode-math", "polyglossia", "xeCJK"];
    let word = |c: char| c.is_ascii_alphanumeric() || c == '_';
    for (i, _) in text.match_indices("\\usepackage") {
        let mut rest = &text[i + "\\usepackage".len()..];
        if rest.starts_with('[') {
            match rest.find(']') {
                Some(close) => rest = &rest[close + 1..],
                None => continue,
            }
        }
        let Some(rest) = rest.strip_prefix('{') else {
            continue;
        };
        let names = &rest[..rest.find('}').unwrap_or(rest.len())];
        for name in NEEDS_XETEX {
            for (j, _) in names.match_indices(name) {
                let before = names[..j].chars().next_back();
                let after = names[j + name.len()..].chars().next();
                if !before.is_some_and(word) && !after.is_some_and(word) {
                    return "xelatex";
                }
            }
        }
    }
    "pdflatex"
}

/// The engine a compile uses: the magic comment's, when Writan knows it, or the guess.
pub fn engine_for(text: &str) -> String {
    match magic_engine(text) {
        Some(e) if ENGINES.iter().any(|(id, _)| *id == e) => e,
        _ => guess_engine(text).to_owned(),
    }
}

/// The engine the menu shows as picked: "" for Automatic.
pub fn picked_engine(text: &str) -> &'static str {
    let magic = magic_engine(text);
    ENGINES
        .iter()
        .find(|(id, _)| Some(*id) == magic.as_deref())
        .map_or("", |(id, _)| id)
}

/// The edit that picks an engine: the magic comment rewritten, removed with its
/// line break for Automatic (""), or added at the top.
pub fn engine_edit(text: &str, id: &str) -> Option<(Range<usize>, String)> {
    let mut offset = 0;
    for line in text.split('\n').take(30) {
        let start = offset;
        offset += line.len() + 1;
        if magic(line).is_some() {
            let range = start..start + line.len();
            return Some(if id.is_empty() {
                (range.start..(range.end + 1).min(text.len()), String::new())
            } else {
                (range, format!("% !TEX program = {id}"))
            });
        }
    }
    (!id.is_empty()).then(|| (0..0, format!("% !TEX program = {id}\n")))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn outline_reads_sections_like_main() {
        let text = "\\documentclass{book}\n\\part{One}\n% \\section{Hidden}\n\\chapter*[Short]{The \\emph{long}~title\\label{c}}\n\\section{A \\& B} \\subsection{Two}\n\\subparagraph{No}\n\\sectionx{No}\n\\paragraph{} 50\\% % \\section{x}\n";
        let h = outline(text);
        let got: Vec<_> = h
            .iter()
            .map(|h| (h.level, h.title.as_str(), h.line))
            .collect();
        assert_eq!(
            got,
            vec![
                (0, "One", 2),
                (1, "The long title", 4),
                (2, "A & B", 5),
                (3, "Two", 5),
                (5, "Untitled", 8),
            ]
        );
        // An unclosed title on its line is skipped.
        assert!(outline("\\section{Open\n}").is_empty());
        // Nested markup is tidied once, as main's single pass.
        assert_eq!(tidy("\\emph{\\textbf{x}}"), "\\emph{x}");
        assert_eq!(tidy("\\emphasis{x}"), "\\emphasis{x}");
    }

    #[test]
    fn engines_follow_the_magic_comment_and_the_preamble() {
        assert_eq!(guess_engine("\\usepackage{amsmath}"), "pdflatex");
        assert_eq!(
            guess_engine("\\usepackage[no-math]{amsmath, fontspec}"),
            "xelatex"
        );
        assert_eq!(guess_engine("\\usepackage{unicode-mathx}"), "pdflatex");
        assert_eq!(guess_engine("\\usepackage{xeCJK"), "xelatex");
        let magic = "%  !TeX TS-program = LuaLaTeX\n\\documentclass{article}";
        assert_eq!(magic_engine(magic).as_deref(), Some("lualatex"));
        assert_eq!(engine_for(magic), "lualatex");
        assert_eq!(picked_engine(magic), "lualatex");
        assert_eq!(engine_for("% !TEX program = context\n"), "pdflatex");
        assert_eq!(picked_engine("% !TEX program = context\n"), "");
        // Picking writes, rewrites and removes the comment.
        let apply = |text: &str, id: &str| {
            let mut t = text.to_owned();
            if let Some((r, s)) = engine_edit(text, id) {
                t.replace_range(r, &s);
            }
            t
        };
        let plain = "\\documentclass{article}\n";
        let xe = apply(plain, "xelatex");
        assert_eq!(xe, "% !TEX program = xelatex\n\\documentclass{article}\n");
        assert_eq!(
            apply(&xe, "lualatex"),
            "% !TEX program = lualatex\n\\documentclass{article}\n"
        );
        assert_eq!(apply(&xe, ""), plain);
        assert_eq!(apply(plain, ""), plain);
        assert_eq!(apply("% !TEX program = xelatex", ""), "");
        // Only the first 30 lines count.
        let late = format!("{}% !TEX program = xelatex\n", "\n".repeat(30));
        assert_eq!(magic_engine(&late), None);
    }
}
