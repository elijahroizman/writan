// Suggestions while typing LaTeX, as main's plugins/latex/complete.ts: `\`
// lists the commands, `\begin{` and `\end{` the environments, `\ref{` and the
// other reference commands the document's labels, and `\cite{` its
// \bibitems. Picking a command with arguments puts the cursor in the first;
// Tab moves to the next. Tab or Enter picks.

use crate::tex_commands::{COMMANDS, ENVIRONMENTS};
use gpui::{App, Context, Task, Window};
use gpui_base::input::{CompletionProvider, EditorState, InputEdit, Rope, RopeExt};
use lsp_types::{
    CompletionContext, CompletionItem, CompletionResponse, CompletionTextEdit, Position, TextEdit,
};
use std::{cell::RefCell, collections::HashSet, rc::Rc, sync::LazyLock};

pub struct Command {
    pub name: &'static str,
    pub args: &'static str,
}
pub struct Environment {
    pub name: &'static str,
    /// Typed straight after \begin{name}, like a table's column letters.
    pub after: &'static str,
    /// Between \begin and \end; `@` is where the cursor lands.
    pub body: String,
}

pub static LATEX_COMMANDS: LazyLock<Vec<Command>> = LazyLock::new(|| {
    COMMANDS
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| match l.split_once('|') {
            Some((name, args)) => Command {
                name: name.trim(),
                args,
            },
            None => Command {
                name: l.trim(),
                args: "",
            },
        })
        .collect()
});

pub static LATEX_ENVIRONMENTS: LazyLock<Vec<Environment>> = LazyLock::new(|| {
    ENVIRONMENTS
        .lines()
        .filter(|l| !l.trim().is_empty())
        .map(|l| {
            let mut parts = l.splitn(3, '|');
            let name = parts.next().unwrap_or_default();
            let after = parts.next().unwrap_or_default();
            let body = parts.next().unwrap_or_default();
            // A literal `\n` not followed by a lowercase letter is a line break.
            let mut out = String::new();
            let mut rest = body;
            while let Some(i) = rest.find("\\n") {
                let next = rest[i + 2..].chars().next();
                out.push_str(&rest[..i]);
                if next.is_some_and(|c| c.is_ascii_lowercase()) {
                    out.push_str("\\n");
                } else {
                    out.push('\n');
                }
                rest = &rest[i + 2..];
            }
            out.push_str(rest);
            Environment {
                name,
                after,
                body: out,
            }
        })
        .collect()
});

/// Commands people reach for most come first when nothing narrows the list.
const COMMON: [&str; 15] = [
    "\\begin",
    "\\section",
    "\\subsection",
    "\\textbf",
    "\\textit",
    "\\emph",
    "\\item",
    "\\frac",
    "\\label",
    "\\ref",
    "\\cite",
    "\\usepackage",
    "\\includegraphics",
    "\\caption",
    "\\documentclass",
];

/// What a pick inserts and where the cursor goes, in bytes from its start.
#[derive(Clone, Debug, PartialEq)]
pub struct Pick {
    pub label: String,
    pub insert: String,
    /// Places to type, in order: the cursor goes to the first.
    pub fields: Vec<usize>,
    /// `\begin` opens the environment list once it's in.
    pub reopen: bool,
    boost: bool,
}

fn command_option(c: &Command) -> Pick {
    let label = format!("{}{}", c.name, c.args.replace("<>", ""));
    if c.name == "\\begin" {
        return Pick {
            label,
            insert: "\\begin{}".into(),
            fields: vec![7],
            reopen: true,
            boost: true,
        };
    }
    let mut insert = c.name.to_owned();
    let mut fields = vec![];
    let mut rest = c.args;
    while !rest.is_empty() {
        if let Some(r) = rest.strip_prefix("{}") {
            fields.push(insert.len() + 1);
            insert.push_str("{}");
            rest = r;
        } else if let Some(r) = rest.strip_prefix("<>") {
            fields.push(insert.len());
            rest = r;
        } else {
            let c = rest.chars().next().unwrap_or_default();
            insert.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    Pick {
        label,
        insert,
        fields,
        reopen: false,
        boost: COMMON.contains(&c.name),
    }
}

fn environment_option(e: &Environment, closing: bool, indent: &str) -> Pick {
    if closing {
        return Pick {
            label: e.name.into(),
            insert: format!("{}}}", e.name),
            fields: vec![e.name.len() + 1],
            reopen: false,
            boost: false,
        };
    }
    let inner = format!("{indent}  ");
    let mut body = e
        .body
        .split('\n')
        .map(|l| format!("{inner}{l}"))
        .collect::<Vec<_>>()
        .join("\n");
    let cursor = match body.find('@') {
        Some(at) => {
            body.remove(at);
            at
        }
        None => inner.len(),
    };
    let head = format!("{}}}{}\n", e.name, e.after);
    Pick {
        label: e.name.into(),
        fields: vec![head.len() + cursor],
        insert: format!("{head}{body}\n{indent}\\end{{{}}}", e.name),
        reopen: false,
        boost: false,
    }
}

static COMMAND_OPTIONS: LazyLock<Vec<Pick>> =
    LazyLock::new(|| LATEX_COMMANDS.iter().map(command_option).collect());
static KNOWN: LazyLock<HashSet<&'static str>> =
    LazyLock::new(|| LATEX_COMMANDS.iter().map(|c| c.name).collect());

fn plain(label: String) -> Pick {
    Pick {
        insert: label.clone(),
        fields: vec![],
        label,
        reopen: false,
        boost: false,
    }
}

/// The argument of each `\label{…}` or `\bibitem[…]{…}` in the text, once each.
fn arguments(text: &str, command: &str, optional: bool) -> Vec<Pick> {
    let mut seen = HashSet::new();
    let mut out = vec![];
    for (i, _) in text.match_indices(command) {
        let mut rest = &text[i + command.len()..];
        if optional
            && rest.starts_with('[')
            && let Some(close) = rest.find(']')
        {
            rest = &rest[close + 1..];
        }
        let Some(rest) = rest.strip_prefix('{') else {
            continue;
        };
        let Some(end) = rest.find('}') else {
            continue;
        };
        let name = &rest[..end];
        // Main reads these line by line, so a name never spans lines.
        if !name.is_empty() && !name.contains('\n') && seen.insert(name) {
            out.push(plain(name.to_owned()));
        }
    }
    out
}

/// Commands the document defines itself (\newcommand, \def, \DeclareMathOperator).
fn own_commands(text: &str) -> Vec<Pick> {
    const DEFINERS: [&str; 6] = [
        "newcommand",
        "renewcommand",
        "providecommand",
        "DeclareMathOperator",
        "def",
        "let",
    ];
    let mut seen = HashSet::new();
    let mut out = vec![];
    for (i, _) in text.match_indices('\\') {
        let rest = &text[i + 1..];
        let Some(definer) = DEFINERS.iter().find(|d| rest.starts_with(*d)) else {
            continue;
        };
        let mut rest = &rest[definer.len()..];
        if *definer != "def" && *definer != "let" {
            rest = rest.strip_prefix('*').unwrap_or(rest);
        }
        let rest = rest.trim_start();
        let rest = rest.strip_prefix('{').unwrap_or(rest).trim_start();
        let Some(name) = rest.strip_prefix('\\') else {
            continue;
        };
        let len = name
            .bytes()
            .take_while(|b| b.is_ascii_alphabetic() || *b == b'@')
            .count();
        if len == 0 {
            continue;
        }
        let name = &rest[..len + 1];
        if !KNOWN.contains(name) && seen.insert(name) {
            out.push(plain(name.to_owned()));
        }
    }
    out
}

/// Whether `%` starts a comment before the cursor: one after an even number of backslashes.
fn in_comment(before: &str) -> bool {
    let b = before.as_bytes();
    b.iter().enumerate().any(|(i, c)| {
        *c == b'%' && b[..i].iter().rev().take_while(|c| **c == b'\\').count() % 2 == 0
    })
}

/// `\name{` or `\name[…]…{` at the end of `before`, for one of `names`: the
/// text after the brace.
fn argument_of<'a>(before: &'a str, names: &[&str], optional: bool) -> Option<&'a str> {
    let open = before.rfind('{')?;
    let typed = &before[open + 1..];
    let mut head = &before[..open];
    if optional {
        while head.ends_with(']') {
            head = &head[..head.rfind('[')?];
        }
    }
    names
        .iter()
        .any(|n| head.strip_suffix(*n).is_some_and(|h| h.ends_with('\\')))
        .then_some(typed)
}

const LABELS: [&str; 8] = [
    "ref", "eqref", "pageref", "autoref", "nameref", "cref", "Cref", "vref",
];
const CITES: [&str; 7] = [
    "cite",
    "citep",
    "citet",
    "parencite",
    "textcite",
    "autocite",
    "nocite",
];

/// What the text before the cursor on its line asks for, and how many bytes
/// back from the cursor the replaced text starts.
#[derive(Debug, PartialEq)]
enum Ask {
    Environment { back: usize, closing: bool },
    Label(usize),
    Cite(usize),
    Command(usize),
}

fn ask(before: &str) -> Option<Ask> {
    if in_comment(before) {
        return None;
    }
    let env_typed = before
        .bytes()
        .rev()
        .take_while(|b| b.is_ascii_alphabetic() || *b == b'*')
        .count();
    let head = &before[..before.len() - env_typed];
    for (lead, closing) in [("\\begin{", false), ("\\end{", true)] {
        if head.ends_with(lead) {
            return Some(Ask::Environment {
                back: env_typed,
                closing,
            });
        }
    }
    if let Some(typed) = argument_of(before, &LABELS, false)
        && !typed.contains(['}'])
        && !typed.contains(char::is_whitespace)
    {
        return Some(Ask::Label(typed.len()));
    }
    if let Some(typed) = argument_of(before, &CITES, true)
        && !typed.contains('}')
    {
        let last = typed.rsplit(',').next().unwrap_or(typed);
        let key = last.trim_start();
        if !key.contains(char::is_whitespace) {
            return Some(Ask::Cite(key.len()));
        }
    }
    let star = usize::from(before.ends_with('*'));
    let name = before[..before.len() - star]
        .bytes()
        .rev()
        .take_while(|b| b.is_ascii_alphabetic() || *b == b'@')
        .count();
    let start = before.len() - star - name;
    if start == 0 || before.as_bytes()[start - 1] != b'\\' {
        return None;
    }
    // `\\` is a line break, not the start of a command.
    let slashes = before.as_bytes()[..start]
        .iter()
        .rev()
        .take_while(|b| **b == b'\\')
        .count();
    (slashes % 2 == 1).then_some(Ask::Command(before.len() - start + 1))
}

/// What to offer for the text before the cursor on its line: where the
/// replaced text starts, in bytes back from the cursor, and the options.
pub fn complete(text: &str, offset: usize) -> Option<(usize, Vec<Pick>)> {
    let line_start = text[..offset].rfind('\n').map_or(0, |i| i + 1);
    let before = &text[line_start..offset];
    match ask(before)? {
        Ask::Environment { back, closing } => {
            let line = &text[line_start..];
            let indent = &line[..line.len() - line.trim_start().len()];
            let indent = &indent[..indent.find('\n').unwrap_or(indent.len())];
            Some((
                back,
                LATEX_ENVIRONMENTS
                    .iter()
                    .map(|e| environment_option(e, closing, indent))
                    .collect(),
            ))
        }
        Ask::Label(back) => {
            let labels = arguments(text, "\\label", false);
            (!labels.is_empty()).then_some((back, labels))
        }
        Ask::Cite(back) => {
            let cites = arguments(text, "\\bibitem", true);
            (!cites.is_empty()).then_some((back, cites))
        }
        Ask::Command(back) => {
            let mut options = COMMAND_OPTIONS.clone();
            options.extend(own_commands(text));
            Some((back, options))
        }
    }
}

/// The options that match what's typed, best first, as CodeMirror ranks them:
/// a prefix, then one in any case, then text inside, then the letters in order.
pub fn rank(typed: &str, options: Vec<Pick>) -> Vec<Pick> {
    let lower = typed.to_lowercase();
    let score = |label: &str| -> Option<u8> {
        if label.starts_with(typed) {
            return Some(4);
        }
        let l = label.to_lowercase();
        if l.starts_with(&lower) {
            Some(3)
        } else if l.contains(&lower) {
            Some(2)
        } else {
            let mut chars = l.chars();
            lower.chars().all(|c| chars.any(|d| d == c)).then_some(1)
        }
    };
    let mut scored: Vec<_> = options
        .into_iter()
        .filter_map(|o| Some((score(&o.label)?, o)))
        .collect();
    scored.sort_by(|(a, x), (b, y)| {
        b.cmp(a)
            .then(y.boost.cmp(&x.boost))
            .then_with(|| x.label.cmp(&y.label))
    });
    scored.into_iter().map(|(_, o)| o).collect()
}

/// Line and character, as the editor reads a completion's range.
fn position(text: &str, offset: usize) -> Position {
    let before = &text[..offset];
    let line = before.bytes().filter(|b| *b == b'\n').count();
    let start = before.rfind('\n').map_or(0, |i| i + 1);
    Position::new(line as u32, before[start..].chars().count() as u32)
}

/// Fields of a picked command still to visit with Tab, in bytes from the start
/// of the text.
#[derive(Default)]
pub struct Snippet {
    fields: Vec<usize>,
}

#[derive(Default)]
pub struct Completion {
    /// What the last list offered, to know a pick when it lands.
    offered: RefCell<Vec<Pick>>,
    /// The text after the last edit. The editor asks whether to suggest
    /// before it reports the edit, so this is the text the typing went into.
    text: RefCell<Rope>,
    pub snippet: RefCell<Snippet>,
}

impl Completion {
    pub fn new(text: Rope) -> Self {
        Self {
            text: RefCell::new(text),
            ..Default::default()
        }
    }
    /// After an edit: a pick puts the cursor in its first field; typing moves the fields along.
    pub fn edited(
        &self,
        edits: &[(InputEdit, Rope)],
        state: &mut EditorState,
        w: &mut Window,
        cx: &mut Context<EditorState>,
    ) {
        for (edit, _) in edits {
            let mut snippet = self.snippet.borrow_mut();
            let delta = edit.new_end_byte as isize - edit.old_end_byte as isize;
            for f in &mut snippet.fields {
                if *f > edit.start_byte {
                    *f = if *f >= edit.old_end_byte {
                        (*f as isize + delta) as usize
                    } else {
                        edit.new_end_byte
                    };
                }
            }
        }
        let Some((edit, text)) = edits.last() else {
            return;
        };
        *self.text.borrow_mut() = text.clone();
        if edit.new_end_byte <= edit.start_byte + 1 {
            return;
        }
        let inserted = text.slice(edit.start_byte..edit.new_end_byte).to_string();
        let picked = self
            .offered
            .borrow()
            .iter()
            .find(|o| o.insert == inserted)
            .cloned();
        let Some(picked) = picked else {
            return;
        };
        self.offered.borrow_mut().clear();
        let start = edit.start_byte;
        let mut fields: Vec<usize> = picked.fields.iter().map(|f| start + f).collect();
        let Some(first) = fields.first().copied() else {
            return;
        };
        fields.remove(0);
        self.snippet.borrow_mut().fields = fields;
        state.set_selected_range(first..first, cx);
        if picked.reopen {
            state.show_completions(w, cx);
        }
    }

    /// Tab in a picked command: the next field, if there's one.
    pub fn next_field(&self, state: &mut EditorState, cx: &mut Context<EditorState>) -> bool {
        let mut snippet = self.snippet.borrow_mut();
        let cursor = state.cursor();
        let len = state.text().len();
        snippet.fields.retain(|f| *f >= cursor && *f <= len);
        if snippet.fields.is_empty() {
            return false;
        }
        let next = snippet.fields.remove(0);
        state.set_selected_range(next..next, cx);
        true
    }
}

pub struct Provider(pub Rc<Completion>);

impl CompletionProvider for Provider {
    fn completions(
        &self,
        text: &Rope,
        offset: usize,
        _trigger: CompletionContext,
        _window: &mut Window,
        _cx: &mut App,
    ) -> Task<anyhow::Result<CompletionResponse>> {
        let source = text.to_string();
        let Some((back, options)) = source
            .is_char_boundary(offset)
            .then(|| complete(&source, offset))
            .flatten()
        else {
            self.0.offered.borrow_mut().clear();
            return Task::ready(Ok(CompletionResponse::Array(vec![])));
        };
        let from = offset - back;
        // A closing brace already there (from \begin{}) is replaced, not doubled.
        let env = source[..from].ends_with('{');
        let to = if env && source[offset..].starts_with('}') {
            offset + 1
        } else {
            offset
        };
        let typed = &source[from..offset];
        let options = rank(typed, options);
        let range = lsp_types::Range::new(position(&source, from), position(&source, to));
        let items = options
            .iter()
            .map(|o| CompletionItem {
                label: o.label.clone(),
                // The menu marks this many bytes of the label as the match.
                filter_text: Some(
                    if o.label.starts_with(typed) {
                        typed
                    } else {
                        ""
                    }
                    .to_owned(),
                ),
                text_edit: Some(CompletionTextEdit::Edit(TextEdit::new(
                    range,
                    o.insert.clone(),
                ))),
                ..Default::default()
            })
            .collect();
        *self.0.offered.borrow_mut() = options;
        Task::ready(Ok(CompletionResponse::Array(items)))
    }

    /// Typing asks for suggestions only where main's would show some, so
    /// plain prose doesn't redraw the editor for an empty list each keystroke.
    fn is_completion_trigger(&self, offset: usize, new_text: &str, _cx: &mut App) -> bool {
        let text = self.0.text.borrow();
        if offset > text.len() {
            return true;
        }
        let start = text.line_start_offset(text.offset_to_point(offset).row);
        let before = format!("{}{new_text}", text.slice(start..offset));
        ask(&before).is_some()
    }
}

#[cfg(test)]
fn apply(text: &str, from: usize, to: usize, o: &Pick) -> (String, std::ops::Range<usize>) {
    let mut t = text.to_owned();
    t.replace_range(from..to, &o.insert);
    let at = from + o.fields.first().copied().unwrap_or(o.insert.len());
    (t, at..at)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn pick(text: &str, label: &str) -> (String, std::ops::Range<usize>) {
        let offset = text.find('|').unwrap();
        let text = text.replace('|', "");
        let (back, options) = complete(&text, offset).expect("options");
        let from = offset - back;
        let options = rank(&text[from..offset], options);
        let o = options
            .iter()
            .find(|o| o.label == label)
            .unwrap_or_else(|| panic!("{label} not offered"));
        let to = if text[..from].ends_with('{') && text[offset..].starts_with('}') {
            offset + 1
        } else {
            offset
        };
        apply(&text, from, to, o)
    }

    #[test]
    fn commands_and_environments_like_main() {
        assert_eq!(LATEX_COMMANDS.len(), 404);
        assert!(LATEX_ENVIRONMENTS.len() > 30);
        let (t, at) = pick("x \\fr|", "\\frac{}{}");
        assert_eq!((t.as_str(), at.start), ("x \\frac{}{}", 8));
        let (t, at) = pick("\\beg|", "\\begin{}");
        assert_eq!((t.as_str(), at.start), ("\\begin{}", 7));
        let (t, at) = pick("  \\begin{ite|}", "itemize");
        assert_eq!(t, "  \\begin{itemize}\n    \\item \n  \\end{itemize}");
        assert_eq!(&t[at.start..], "\n  \\end{itemize}");
        let (t, _) = pick("\\begin{figure}\n\\end{fig|}", "figure");
        assert_eq!(t, "\\begin{figure}\n\\end{figure}");
        let (t, at) = pick("\\begin{|}", "table");
        assert!(t.starts_with("\\begin{table}[htbp]\n  \\centering\n  \\caption{}"));
        assert_eq!(&t[at.start - 9..at.start], "\\caption{");
        // Common commands lead an unnarrowed list; then the alphabet.
        let (_, options) = complete("\\", 1).unwrap();
        let ranked = rank("\\", options);
        assert_eq!(ranked[0].label, "\\begin{}");
        assert!(ranked[..15].iter().all(|o| o.boost));
        // The document's own commands, labels and citations.
        let doc = "\\newcommand{\\vect}[1]{x}\\def\\half{1}\\label{eq:a}\\label{eq:a}\\bibitem[K]{knuth}\n";
        let own: Vec<_> = own_commands(doc).into_iter().map(|o| o.label).collect();
        assert_eq!(own, ["\\vect", "\\half"]);
        let text = format!("{doc}\\ref{{eq");
        let (back, labels) = complete(&text, text.len()).unwrap();
        assert_eq!(
            (back, labels.len(), labels[0].label.as_str()),
            (2, 1, "eq:a")
        );
        let text = format!("{doc}\\cite[p. 2]{{a, kn");
        let (back, cites) = complete(&text, text.len()).unwrap();
        assert_eq!((back, cites[0].label.as_str()), (2, "knuth"));
        // Nothing in a comment or after a line break.
        assert!(complete("% \\fr", 5).is_none());
        assert!(complete("50\\% \\fr", 8).is_some());
        assert!(complete("a\\\\fr", 5).is_none());
        assert!(complete("no labels \\ref{", 15).is_none());
        // Typing asks only where a list would show.
        assert_eq!(ask("plain prose"), None);
        assert_eq!(ask("\\se"), Some(Ask::Command(3)));
        assert_eq!(ask("\\cite[p]{a,b"), Some(Ask::Cite(1)));
        assert!(ask("\\begin{it").is_some() && ask("% \\se").is_none());
    }
}
