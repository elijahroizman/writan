// Errors and warnings from a TeX log, as main's plugins/latex/log.ts. TeX runs
// with -file-line-error, so an error in a file reads `path:line: message`;
// warnings say `on input line N`. The services set max_print_line so a
// message isn't wrapped over several lines.

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Severity {
    Error,
    Warning,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub severity: Severity,
    pub message: String,
    /// 1-based line in the document, when the problem is in the document itself.
    pub line: Option<u32>,
    /// Another file (an \input chapter, a package) the problem is in.
    pub file: Option<String>,
}

impl Problem {
    pub fn error(message: impl Into<String>) -> Self {
        Self {
            severity: Severity::Error,
            message: message.into(),
            line: None,
            file: None,
        }
    }
}

const EXTENSIONS: [&str; 10] = [
    "tex", "sty", "cls", "bib", "ltx", "dtx", "def", "cfg", "clo", "fd",
];

/// `path:line: message`, with the shortest path that ends in a TeX extension.
fn file_line(text: &str) -> Option<(&str, u32, &str)> {
    for (i, _) in text.match_indices(':') {
        let path = &text[..i];
        let Some((stem, ext)) = path.rsplit_once('.') else {
            continue;
        };
        if stem.is_empty() || !EXTENSIONS.contains(&ext) {
            continue;
        }
        let rest = &text[i + 1..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            continue;
        }
        let Some(message) = rest[digits..].strip_prefix(": ") else {
            continue;
        };
        let Ok(line) = rest[..digits].parse() else {
            continue;
        };
        return Some((path, line, message));
    }
    None
}

fn is_word(c: char) -> bool {
    c.is_ascii_alphanumeric() || c == '_' || c == '-'
}

/// `LaTeX warning: …`, `Package name warning: …`, `Class name warning: …` and
/// `pdfTeX warning: …`, in any case.
fn warning(text: &str) -> Option<&str> {
    let lower = text.to_ascii_lowercase();
    for lead in ["latex warning: ", "pdftex warning: "] {
        if lower.starts_with(lead) {
            return Some(&text[lead.len()..]);
        }
    }
    for lead in ["package ", "class "] {
        if !lower.starts_with(lead) {
            continue;
        }
        let rest = &text[lead.len()..];
        let name = rest.chars().take_while(|c| is_word(*c)).count();
        if name == 0 {
            continue;
        }
        let tail = &rest[name..];
        if tail.len() >= 10 && tail[..10].eq_ignore_ascii_case(" warning: ") {
            return Some(&tail[10..]);
        }
    }
    None
}

/// A package warning carries on over lines that start with `(package) `.
fn continuation(text: &str) -> Option<&str> {
    let rest = text.strip_prefix('(')?;
    let name = rest.chars().take_while(|c| is_word(*c)).count();
    let tail = rest[name..].strip_prefix(')')?;
    (name > 0 && tail.starts_with(char::is_whitespace)).then(|| tail.trim_start())
}

/// The first `on input line N` with an optional period, and the message without it.
fn input_line(message: &str) -> (Option<u32>, String) {
    const LEAD: &str = "on input line ";
    for (i, _) in message.match_indices(LEAD) {
        let rest = &message[i + LEAD.len()..];
        let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
        if digits == 0 {
            continue;
        }
        let mut end = i + LEAD.len() + digits;
        if message[end..].starts_with('.') {
            end += 1;
        }
        let line = rest[..digits].parse().ok();
        return (line, format!("{}{}", &message[..i], &message[end..]));
    }
    (None, message.to_owned())
}

fn noise(message: &str) -> bool {
    let m = message.trim_start();
    m.starts_with("Emergency stop")
        || m.starts_with("==> Fatal error")
        || m.starts_with("Job aborted")
}

/// `l.12 text`: the line number and what TeX shows of it.
fn shown(line: &str) -> Option<(u32, &str)> {
    let rest = line.strip_prefix("l.")?;
    let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
    let n = rest[..digits].parse().ok()?;
    Some((n, &rest[digits..]))
}

/// "Undefined control sequence" says which: TeX shows the offending text on the next line.
fn with_detail(message: &str, lines: &[&str], i: usize) -> String {
    if message.contains("Undefined control sequence")
        && let Some((_, text)) = lines.get(i + 1).and_then(|l| shown(l))
        && let Some(text) = text.strip_prefix(' ')
    {
        let text = text.trim_end();
        let tail = text
            .bytes()
            .rev()
            .take_while(|b| b.is_ascii_alphabetic() || *b == b'@')
            .count();
        let start = text.len() - tail;
        if tail > 0 && text[..start].ends_with('\\') {
            return format!(
                "{}: {}",
                message.strip_suffix('.').unwrap_or(message),
                &text[start - 1..]
            );
        }
    }
    message.to_owned()
}

/// Without -file-line-error's prefix (a fatal error), TeX still prints `l.12 …` after it.
fn error_line(lines: &[&str], i: usize) -> Option<u32> {
    lines
        .iter()
        .take((i + 12).min(lines.len()))
        .skip(i + 1)
        .find_map(|l| shown(l).map(|(n, _)| n))
}

fn normalize(path: &str) -> String {
    let p = path.replace('\\', "/");
    p.strip_prefix("./").map(str::to_owned).unwrap_or(p)
}
fn basename(path: &str) -> String {
    normalize(path)
        .rsplit('/')
        .next()
        .unwrap_or(path)
        .to_owned()
}
fn same_path(a: &str, b: &str) -> bool {
    normalize(a) == normalize(b) || (basename(a) == basename(b) && !normalize(a).contains('/'))
}

/// `file` is the path TeX compiled: errors in it are the document's own.
/// Errors come first, then warnings, each in the order TeX met them.
pub fn parse_log(log: &str, file: &str) -> Vec<Problem> {
    let mut problems: Vec<Problem> = vec![];
    let mut seen = std::collections::HashSet::new();
    let mut add = |p: Problem| {
        if noise(&p.message) {
            return;
        }
        let key = (p.severity, p.line, p.file.clone(), p.message.clone());
        if seen.insert(key) {
            problems.push(p);
        }
    };
    let lines: Vec<&str> = log
        .split('\n')
        .map(|l| l.strip_suffix('\r').unwrap_or(l))
        .collect();
    for (i, text) in lines.iter().enumerate() {
        if let Some((path, line, message)) = file_line(text) {
            let own = same_path(path, file);
            add(Problem {
                severity: Severity::Error,
                message: with_detail(message, &lines, i),
                line: own.then_some(line),
                file: (!own).then(|| basename(path)),
            });
            continue;
        }
        if text.contains("no legal \\end found") {
            add(Problem::error("The document stops before \\end{document}."));
            continue;
        }
        if let Some(message) = text.strip_prefix("! ") {
            add(Problem {
                severity: Severity::Error,
                message: with_detail(message, &lines, i),
                line: error_line(&lines, i),
                file: None,
            });
            continue;
        }
        if let Some(first) = warning(text) {
            let mut message = first.to_owned();
            for next in &lines[i + 1..] {
                let Some(more) = continuation(next) else {
                    break;
                };
                message.push(' ');
                message.push_str(more);
            }
            let (line, message) = input_line(&message);
            add(Problem {
                severity: Severity::Warning,
                message: message.split_whitespace().collect::<Vec<_>>().join(" "),
                line,
                file: None,
            });
        }
    }
    let (mut errors, warnings): (Vec<_>, Vec<_>) = problems
        .into_iter()
        .partition(|p| p.severity == Severity::Error);
    errors.extend(warnings);
    errors
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(message: &str, line: Option<u32>, file: Option<&str>, severity: Severity) -> Problem {
        Problem {
            severity,
            message: message.into(),
            line,
            file: file.map(str::to_owned),
        }
    }

    #[test]
    fn reads_errors_and_warnings_like_main() {
        let log = "\
This is pdfTeX
./doc.tex:7: Undefined control sequence.
l.7 Hello \\foo

chapters/intro.tex:3: Missing $ inserted.
LaTeX Warning: Reference `x' on page 1 undefined on input line 12.
Package hyperref Warning: Token not allowed in a PDF string
(hyperref)                removing `math shift' on input line 20.
! Emergency stop.
! LaTeX Error: File `missing.sty' not found.

Type X to quit or <RETURN> to proceed,
l.4 \\usepackage
                {missing}^^M
LaTeX Warning: Reference `x' on page 1 undefined on input line 12.
";
        let problems = parse_log(log, "/tmp/build/doc.tex");
        assert_eq!(
            problems,
            vec![
                at(
                    "Undefined control sequence: \\foo",
                    Some(7),
                    None,
                    Severity::Error
                ),
                at(
                    "Missing $ inserted.",
                    None,
                    Some("intro.tex"),
                    Severity::Error
                ),
                at(
                    "LaTeX Error: File `missing.sty' not found.",
                    Some(4),
                    None,
                    Severity::Error
                ),
                at(
                    "Reference `x' on page 1 undefined",
                    Some(12),
                    None,
                    Severity::Warning
                ),
                at(
                    "Token not allowed in a PDF string removing `math shift'",
                    Some(20),
                    None,
                    Severity::Warning
                ),
            ]
        );
    }

    #[test]
    fn a_missing_end_and_windows_paths() {
        let log =
            "*** (job aborted, no legal \\end found)\r\nC:\\Users\\me\\doc.tex:2: Something.\r\n";
        let problems = parse_log(log, "C:/Users/me/doc.tex");
        assert_eq!(
            problems[0].message,
            "The document stops before \\end{document}."
        );
        assert_eq!(problems[1].line, Some(2));
        // The shortest path that ends in a TeX extension, as main's lazy pattern.
        assert_eq!(
            file_line("a.tex:1: b.tex:2: c"),
            Some(("a.tex", 1, "b.tex:2: c"))
        );
        assert_eq!(file_line(".tex:1: x"), None);
        assert!(warning("Class article Warning: x").is_some());
        assert!(warning("Package  Warning: x").is_none());
    }
}
