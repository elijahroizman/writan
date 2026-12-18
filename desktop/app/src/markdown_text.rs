// What main's markdown-it does to Markdown that gpui-base's parser doesn't:
// typographic quotes and dashes, `\(…\)` and `\[…\]` math, heading slugs for
// `#links`, the outline, YAML front matter, and the prose that spelling
// checks. The preview parses a rewritten copy of the source. `OffsetMap`
// converts offsets between the copy and the source, so task boxes, the
// outline and scroll sync still point at the editor's text.
use std::ops::Range;

/// Sorted edits from the source to the text the preview parses.
#[derive(Default, Clone, Debug)]
pub struct OffsetMap {
    /// (source start, source end, rendered start, rendered end) of each edit.
    edits: Vec<(usize, usize, usize, usize)>,
}

impl OffsetMap {
    /// The rendered offset of a source offset. Inside an edit, its start.
    pub fn to_rendered(&self, at: usize) -> usize {
        let i = self.edits.partition_point(|e| e.0 <= at);
        match i.checked_sub(1).map(|i| self.edits[i]) {
            None => at,
            Some((_, s1, r0, _)) if at < s1 => r0,
            Some((_, s1, _, r1)) => r1 + (at - s1),
        }
    }
    /// The source offset of a rendered offset. Inside an edit, its start.
    pub fn to_source(&self, at: usize) -> usize {
        let i = self.edits.partition_point(|e| e.2 <= at);
        match i.checked_sub(1).map(|i| self.edits[i]) {
            None => at,
            Some((s0, _, _, r1)) if at < r1 => s0,
            Some((_, s1, _, r1)) => s1 + (at - r1),
        }
    }
    pub fn range_to_source(&self, r: Range<usize>) -> Range<usize> {
        let start = self.to_source(r.start);
        // An end inside an edit takes the edit's end.
        let i = self.edits.partition_point(|e| e.2 < r.end);
        let end = match i.checked_sub(1).map(|i| self.edits[i]) {
            Some((_, s1, _, r1)) if r.end <= r1 => s1,
            _ => self.to_source(r.end),
        };
        start..end.max(start)
    }
}

fn is_punct(c: char) -> bool {
    c.is_ascii_punctuation() || (!c.is_alphanumeric() && !c.is_whitespace() && c as u32 > 0x7f)
}

/// The lines of `text` with their start offsets, without line endings.
fn lines(text: &str) -> impl Iterator<Item = (usize, &str)> {
    let mut at = 0;
    text.split_inclusive('\n').map(move |line| {
        let start = at;
        at += line.len();
        (start, line.strip_suffix('\n').unwrap_or(line))
    })
}

fn indent(line: &str) -> usize {
    let mut n = 0;
    for c in line.chars() {
        match c {
            ' ' => n += 1,
            '\t' => n += 4 - n % 4,
            _ => break,
        }
    }
    n
}

/// A fence that opens a code block: its character and length.
fn fence(line: &str) -> Option<(char, usize)> {
    if indent(line) > 3 {
        return None;
    }
    let t = line.trim_start();
    let c = t.chars().next().filter(|c| *c == '`' || *c == '~')?;
    let n = t.chars().take_while(|x| *x == c).count();
    (n >= 3 && !(c == '`' && t[n..].contains('`'))).then_some((c, n))
}

fn closes(line: &str, (c, n): (char, usize)) -> bool {
    let t = line.trim();
    indent(line) <= 3 && t.len() >= n && t.chars().all(|x| x == c)
}

/// The length of the front matter block, `---` to `---` or `...`, if any.
pub fn front_matter(text: &str) -> Option<usize> {
    let mut it = lines(text);
    let (_, first) = it.next()?;
    if first.trim_end() != "---" {
        return None;
    }
    for (start, line) in it {
        let t = line.trim_end();
        if t == "---" || t == "..." {
            return Some((start + line.len() + 1).min(text.len()));
        }
    }
    None
}

/// What a line is, for the scanners below.
#[derive(Clone, Copy, PartialEq)]
enum Block {
    /// Prose: paragraphs, headings, lists, quotes, tables.
    Text,
    /// Code, front matter, math blocks and raw HTML: left as written.
    Verbatim,
    Blank,
}

/// Each line's start, text and kind.
fn classify(text: &str) -> Vec<(usize, &str, Block)> {
    let matter = front_matter(text).unwrap_or(0);
    let mut out: Vec<(usize, &str, Block)> = Vec::new();
    let mut fenced: Option<(char, usize)> = None;
    let mut math = false;
    let mut html = false;
    let mut comment = false;
    // Indented code: four spaces after a blank line, unless a list item or
    // its indented text came before, which the indent continues.
    let mut code = false;
    let mut in_list = false;
    for (start, line) in lines(text) {
        let t = line.trim();
        let prev = out.last().map_or(Block::Blank, |l| l.2);
        let kind = if start < matter {
            Block::Verbatim
        } else if let Some(f) = fenced {
            if closes(line, f) {
                fenced = None;
            }
            Block::Verbatim
        } else if math {
            math = !(t.ends_with("$$") || t.ends_with("\\]"));
            Block::Verbatim
        } else if comment {
            comment = !t.contains("-->");
            Block::Verbatim
        } else if html && !t.is_empty() {
            Block::Verbatim
        } else if t.is_empty() {
            html = false;
            Block::Blank
        } else if indent(line) >= 4 && (code || (prev == Block::Blank && !in_list)) {
            code = true;
            Block::Verbatim
        } else if let Some(f) = fence(line) {
            fenced = Some(f);
            Block::Verbatim
        } else if indent(line) <= 3 && (t == "$$" || t == "\\[") {
            math = true;
            Block::Verbatim
        } else if indent(line) <= 3 && t.starts_with("<!--") {
            comment = !t.contains("-->");
            Block::Verbatim
        } else if indent(line) <= 3 && html_block_start(t) {
            html = true;
            Block::Verbatim
        } else {
            Block::Text
        };
        if kind == Block::Text {
            code = false;
            if list_marker(line).is_some() {
                in_list = true;
            } else if indent(line) < 2 && prev == Block::Blank {
                in_list = false;
            }
        } else if kind == Block::Verbatim && !code {
            in_list = false;
        }
        out.push((start, line, kind));
    }
    out
}

fn html_block_start(t: &str) -> bool {
    let Some(rest) = t.strip_prefix('<') else {
        return false;
    };
    let rest = rest.strip_prefix('/').unwrap_or(rest);
    let name: String = rest
        .chars()
        .take_while(|c| c.is_ascii_alphanumeric())
        .collect::<String>()
        .to_ascii_lowercase();
    const BLOCKS: &[&str] = &[
        "address",
        "article",
        "aside",
        "blockquote",
        "body",
        "center",
        "details",
        "dialog",
        "dd",
        "div",
        "dl",
        "dt",
        "fieldset",
        "figcaption",
        "figure",
        "footer",
        "form",
        "h1",
        "h2",
        "h3",
        "h4",
        "h5",
        "h6",
        "header",
        "hr",
        "html",
        "iframe",
        "li",
        "main",
        "nav",
        "ol",
        "p",
        "pre",
        "script",
        "section",
        "style",
        "summary",
        "table",
        "tbody",
        "td",
        "tfoot",
        "th",
        "thead",
        "tr",
        "ul",
    ];
    BLOCKS.contains(&name.as_str())
}

/// The width of a list marker and its space at the start of `line`.
fn list_marker(line: &str) -> Option<usize> {
    let lead = line.len() - line.trim_start().len();
    let t = &line[lead..];
    let digits = t.bytes().take_while(u8::is_ascii_digit).count();
    let n = if matches!(t.as_bytes().first(), Some(b'-' | b'*' | b'+')) {
        1
    } else if (1..=9).contains(&digits) && matches!(t.as_bytes().get(digits), Some(b'.' | b')')) {
        digits + 1
    } else {
        return None;
    };
    matches!(t.as_bytes().get(n), Some(b' ' | b'\t') | None).then_some(lead + n + 1)
}

/// Spans inside a line of prose that stay as written: code spans, link
/// addresses, autolinks, bare URLs, HTML tags and `$…$` math. Each is
/// (start, end, kind).
#[derive(Clone, Copy, PartialEq, Debug)]
enum Span {
    Code,
    Url,
    Html,
    Math,
}

fn spans(line: &str) -> Vec<(usize, usize, Span)> {
    let b = line.as_bytes();
    let mut out = Vec::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'\\' => i += 2,
            b'`' => {
                let n = b[i..].iter().take_while(|&&c| c == b'`').count();
                let ticks = &line[i..i + n];
                match line[i + n..].find(ticks) {
                    Some(j) => {
                        out.push((i, i + n + j + n, Span::Code));
                        i += n + j + n;
                    }
                    None => i += n,
                }
            }
            b']' if b.get(i + 1) == Some(&b'(') => {
                let mut depth = 0;
                let mut j = i + 1;
                while j < b.len() {
                    match b[j] {
                        b'(' => depth += 1,
                        b')' => {
                            depth -= 1;
                            if depth == 0 {
                                break;
                            }
                        }
                        _ => {}
                    }
                    j += 1;
                }
                out.push((i + 1, (j + 1).min(b.len()), Span::Url));
                i = j + 1;
            }
            b'<' => match line[i..].find('>') {
                Some(j)
                    if b.get(i + 1).is_some_and(|c| {
                        c.is_ascii_alphabetic() || matches!(c, b'/' | b'!' | b'?')
                    }) =>
                {
                    out.push((i, i + j + 1, Span::Html));
                    i += j + 1;
                }
                _ => i += 1,
            },
            b'$' => match inline_math(line, i) {
                Some(end) => {
                    out.push((i, end, Span::Math));
                    i = end;
                }
                None => i += 1,
            },
            b'h' | b'w' | b'H' | b'W'
                if (i == 0 || !b[i - 1].is_ascii_alphanumeric())
                    && ["http://", "https://", "www."].iter().any(|p| {
                        line.get(i..i + p.len())
                            .is_some_and(|s| s.eq_ignore_ascii_case(p))
                    }) =>
            {
                let end = line[i..]
                    .find(|c: char| c.is_whitespace() || c == '<')
                    .map_or(line.len(), |j| i + j);
                out.push((i, end, Span::Url));
                i = end;
            }
            _ => i += 1,
        }
    }
    out
}

/// `$…$` as main reads it: the opening `$` is followed by a non-space, and
/// the closing one follows a non-space and isn't followed by a digit, so
/// prices ("$5 and $10") stay text. Answers the end past the closing `$`.
pub fn inline_math(line: &str, start: usize) -> Option<usize> {
    let b = line.as_bytes();
    if b.get(start) != Some(&b'$') || b.get(start + 1) == Some(&b'$') {
        return None;
    }
    if !b.get(start + 1).is_some_and(|c| !c.is_ascii_whitespace()) {
        return None;
    }
    let mut end = start + 1;
    loop {
        end += line[end..].find('$')?;
        let slashes = b[..end].iter().rev().take_while(|&&c| c == b'\\').count();
        if slashes % 2 == 0 {
            break;
        }
        end += 1;
    }
    if b[end - 1].is_ascii_whitespace() || b.get(end + 1).is_some_and(u8::is_ascii_digit) {
        return None;
    }
    Some(end + 1)
}

/// Where `<details>` blocks are: the tag's start, its summary's end and
/// text, and the closing tag.
fn details(
    text: &str,
    blocks: &[(usize, &str, Block)],
) -> Vec<(usize, usize, String, Range<usize>)> {
    let mut out = Vec::new();
    for &(start, line, kind) in blocks {
        let t = line.trim_start();
        if kind != Block::Verbatim || !t.to_ascii_lowercase().starts_with("<details") {
            continue;
        }
        let at = start + (line.len() - t.len());
        let lower = text[at..].to_ascii_lowercase();
        let Some(open_end) = lower.find('>') else {
            continue;
        };
        // The matching close, past any nested details.
        let mut depth = 0;
        let mut i = open_end;
        let close = loop {
            let next_open = lower[i..].find("<details");
            let Some(next_close) = lower[i..].find("</details>") else {
                break None;
            };
            match next_open {
                Some(o) if o < next_close => {
                    depth += 1;
                    i += o + 8;
                }
                _ if depth > 0 => {
                    depth -= 1;
                    i += next_close + 10;
                }
                _ => break Some(at + i + next_close..at + i + next_close + 10),
            }
        };
        let Some(close) = close else { continue };
        let inner = &lower[open_end + 1..close.start - at];
        let lead = inner.len() - inner.trim_start().len();
        let (summary_end, summary) = if inner.trim_start().starts_with("<summary") {
            let s0 = open_end + 1 + lead;
            match (lower[s0..].find('>'), lower[s0..].find("</summary>")) {
                (Some(g), Some(e)) if g < e => {
                    (at + s0 + e + 10, plain(&text[at + s0 + g + 1..at + s0 + e]))
                }
                _ => (at + open_end + 1, "Details".to_owned()),
            }
        } else {
            (at + open_end + 1, "Details".to_owned())
        };
        out.push((at, summary_end, summary, close));
    }
    out
}

/// The text the preview parses, and how its offsets map to the source.
/// `open` holds the `<details>` blocks shown open, by where they start.
pub fn render_source(text: &str, open: &std::collections::HashSet<usize>) -> (String, OffsetMap) {
    let mut edits: Vec<(usize, usize, std::borrow::Cow<'static, str>)> = Vec::new();
    let mut quotes = Quotes::default();
    let blocks = classify(text);
    // `<details>` folds as a browser shows it: its summary with a triangle,
    // which a click opens. The summary becomes a link the preview catches.
    for (at, summary_end, summary, close) in details(text, &blocks) {
        let id = format!("#writan-details-{at}");
        if open.contains(&at) {
            edits.push((at, summary_end, format!("[▾ {summary}]({id})\n\n").into()));
            edits.push((close.start, close.end, "".into()));
        } else {
            edits.push((at, close.end, format!("[▸ {summary}]({id})").into()));
        }
    }
    let mut bracket = false;
    for (n, &(start, line, kind)) in blocks.iter().enumerate() {
        if kind != Block::Text {
            quotes.clear();
            // `\[` and `\]` on lines of their own fence display math, as `$$` does.
            let t = line.trim();
            let lead = line.len() - line.trim_start().len();
            if kind == Block::Verbatim && lead <= 3 && t == "\\[" && !bracket {
                edits.push((start + lead, start + lead + 2, "$$".into()));
                bracket = true;
            } else if bracket && t.ends_with("\\]") {
                let end = start + line.trim_end().len();
                edits.push((end - 2, end, "$$".into()));
                bracket = false;
            }
            continue;
        }
        let t = line.trim_start();
        let lead = line.len() - t.len();
        // `\[ … \]` on lines of their own is display math, as `$$` is.
        if lead <= 3 && t.starts_with("\\[") {
            edits.push((start + lead, start + lead + 2, "$$".into()));
        }
        if t.trim_end().ends_with("\\]")
            && (t.starts_with("\\[")
                || blocks[..n]
                    .iter()
                    .rev()
                    .take_while(|b| b.2 == Block::Text)
                    .any(|b| b.1.trim_start().starts_with("\\[")))
        {
            let end = start + line.trim_end().len();
            edits.push((end - 2, end, "$$".into()));
        }
        // A reference definition is an address, not prose. Rules, setext
        // underlines and table delimiter rows are syntax.
        let syntax = t.trim_end();
        if t.starts_with('[') && t.contains("]:")
            || syntax.chars().all(|c| "-=*_ \t".contains(c))
            || syntax.contains('|') && syntax.chars().all(|c| "|:- \t".contains(c))
        {
            continue;
        }
        let skip = spans(line);
        let mut i = 0;
        let b = line.as_bytes();
        let mut skipping = skip.iter().peekable();
        while i < b.len() {
            if let Some(&&(s, e, _)) = skipping.peek()
                && i >= s
            {
                i = i.max(e);
                skipping.next();
                continue;
            }
            let rest = &line[i..];
            let at = start + i;
            let prev = line[..i].chars().next_back();
            match b[i] {
                b'\\' => {
                    if rest.starts_with("\\(")
                        && let Some(j) = rest[2..].find("\\)")
                    {
                        let inner = &rest[2..2 + j];
                        let lead = inner.len() - inner.trim_start().len();
                        let tail = inner.len() - inner.trim_end().len();
                        if !inner.trim().is_empty() {
                            edits.push((at, at + 2 + lead, "$".into()));
                            let close = at + 2 + j;
                            edits.push((close - tail, close + 2, "$".into()));
                        }
                        i += 2 + j + 2;
                        continue;
                    }
                    i += 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
                    continue;
                }
                b'.' if rest.starts_with("...") => {
                    edits.push((at, at + 3, "…".into()));
                    i += 3;
                    continue;
                }
                b'-' if rest.starts_with("---")
                    && prev != Some('-')
                    && !rest[3..].starts_with('-') =>
                {
                    edits.push((at, at + 3, "—".into()));
                    i += 3;
                    continue;
                }
                b'-' if rest.starts_with("--")
                    && prev != Some('-')
                    && !rest[2..].starts_with('-') =>
                {
                    let next = rest[2..].chars().next();
                    let spaced = prev.is_none_or(char::is_whitespace)
                        && next.is_none_or(char::is_whitespace);
                    let joined = prev.is_some_and(|c| !c.is_whitespace())
                        && next.is_none_or(|c| !c.is_whitespace());
                    if spaced || joined {
                        edits.push((at, at + 2, "–".into()));
                    }
                    i += 2;
                    continue;
                }
                b'+' if rest.starts_with("+-") => {
                    edits.push((at, at + 2, "±".into()));
                    i += 2;
                    continue;
                }
                b'(' => {
                    let lower = rest.get(..4).or(rest.get(..3)).map(str::to_ascii_lowercase);
                    let sym = match lower.as_deref() {
                        Some(s) if s.starts_with("(c)") => Some(("©", 3)),
                        Some(s) if s.starts_with("(r)") => Some(("®", 3)),
                        Some("(tm)") => Some(("™", 4)),
                        _ => None,
                    };
                    if let Some((s, n)) = sym {
                        edits.push((at, at + n, s.into()));
                        i += n;
                        continue;
                    }
                }
                b'"' | b'\'' => {
                    let next = rest[1..].chars().next();
                    quotes.quote(at, b[i], prev, next, &mut edits);
                }
                _ => {}
            }
            i += rest.chars().next().map_or(1, char::len_utf8);
        }
        // A paragraph ends at a blank line; quotes pair within one.
        if blocks.get(n + 1).is_none_or(|b| b.2 != Block::Text) {
            quotes.clear();
        }
    }
    edits.sort_by_key(|e| e.0);
    edits.dedup_by_key(|e| e.0);
    let mut out = String::with_capacity(text.len() + edits.len() * 2);
    let mut map = OffsetMap::default();
    let mut at = 0;
    for (s, e, with) in edits {
        if s < at {
            continue;
        }
        out.push_str(&text[at..s]);
        let r0 = out.len();
        out.push_str(&with);
        map.edits.push((s, e, r0, out.len()));
        at = e;
    }
    out.push_str(&text[at..]);
    (out, map)
}

/// markdown-it's smartquotes: a quote opens or closes by what is around it,
/// and becomes curly only once it pairs. A lone `'` in a word is an apostrophe.
#[derive(Default)]
struct Quotes {
    open: Vec<(usize, u8)>,
}

impl Quotes {
    fn clear(&mut self) {
        self.open.clear()
    }
    fn quote(
        &mut self,
        at: usize,
        q: u8,
        last: Option<char>,
        next: Option<char>,
        edits: &mut Vec<(usize, usize, std::borrow::Cow<'static, str>)>,
    ) {
        let last_ws = last.is_none_or(char::is_whitespace);
        let next_ws = next.is_none_or(char::is_whitespace);
        let last_p = last.is_some_and(is_punct);
        let next_p = next.is_some_and(is_punct);
        let mut open = !next_ws && (!next_p || last_ws || last_p);
        let mut close = !last_ws && (!last_p || next_ws || next_p);
        // 5" is inches, not a quote.
        if q == b'"' && last.is_some_and(|c| c.is_ascii_digit()) {
            open = false;
            close = false;
        }
        if open && close {
            open = last_p;
            close = next_p;
        }
        let single = q == b'\'';
        if close && let Some(i) = self.open.iter().rposition(|o| o.1 == q) {
            let (start, _) = self.open[i];
            self.open.truncate(i);
            let (l, r) = if single {
                ("‘", "’")
            } else {
                ("“", "”")
            };
            edits.push((start, start + 1, l.into()));
            edits.push((at, at + 1, r.into()));
        } else if open {
            self.open.push((at, q));
        } else if single {
            edits.push((at, at + 1, "’".into()));
        }
    }
}

/// A heading for the outline: where its line starts, its level, its text
/// without markup, and the slug `#links` use.
#[derive(Clone, Debug, PartialEq)]
pub struct Heading {
    pub offset: usize,
    /// Where its text starts, past the markers.
    pub body: usize,
    pub level: usize,
    pub text: String,
    pub slug: String,
}

/// main's slugify: lower case, letters, digits, spaces and hyphens only,
/// spaces as hyphens. Repeats get -1, -2, as markdown-it-anchor does.
pub fn slugify(s: &str) -> String {
    s.trim()
        .to_lowercase()
        .chars()
        .filter(|c| c.is_alphanumeric() || c.is_whitespace() || *c == '-')
        .collect::<String>()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join("-")
}

/// Inline Markdown as plain text, as main's outline reads heading text.
pub fn plain(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut skip = spans(s).into_iter().peekable();
    let mut i = 0;
    let b = s.as_bytes();
    while i < s.len() {
        if let Some(&(st, e, kind)) = skip.peek()
            && i >= st
        {
            match kind {
                Span::Code | Span::Math => {
                    out.push_str(s[st..e].trim_matches(['`', '$']).trim());
                }
                Span::Url if b[st] != b'(' => out.push_str(&s[st..e]),
                _ => {}
            }
            i = i.max(e);
            skip.next();
            continue;
        }
        match b[i] {
            b'\\' if i + 1 < s.len() => {
                i += 1;
                let c = s[i..].chars().next().unwrap_or(' ');
                out.push(c);
                i += c.len_utf8();
                continue;
            }
            b'*' | b'_' | b'~' | b'[' | b']' => {}
            b'!' if b.get(i + 1) == Some(&b'[') => {}
            _ => {
                let c = s[i..].chars().next().unwrap_or(' ');
                out.push(c);
                i += c.len_utf8();
                continue;
            }
        }
        i += 1;
    }
    out.trim().to_owned()
}

/// The document's headings, ATX and setext, outside code and front matter.
pub fn headings(text: &str) -> Vec<Heading> {
    let blocks = classify(text);
    let mut out: Vec<Heading> = Vec::new();
    let mut seen = std::collections::HashMap::<String, usize>::new();
    let mut push = |offset: usize, body: usize, level: usize, raw: &str| {
        let text = plain(&render_source(raw, &Default::default()).0);
        let base = slugify(&text);
        let n = seen.entry(base.clone()).or_default();
        let slug = if *n == 0 { base } else { format!("{base}-{n}") };
        *n += 1;
        out.push(Heading {
            offset,
            body,
            level,
            text,
            slug,
        });
    };
    for (n, &(start, line, kind)) in blocks.iter().enumerate() {
        if kind != Block::Text || indent(line) > 3 {
            continue;
        }
        // Headings inside a quote count, as markdown-it lists them.
        let mut t = line.trim_start();
        while let Some(rest) = t.strip_prefix('>') {
            t = rest.trim_start();
        }
        let level = t.bytes().take_while(|&c| c == b'#').count();
        if (1..=6).contains(&level) && (t.len() == level || t[level..].starts_with([' ', '\t'])) {
            let body = t[level..].trim();
            // A closing run of #s isn't part of the title.
            let body = match body.trim_end_matches('#') {
                rest if rest.ends_with([' ', '\t']) || rest.is_empty() => rest.trim_end(),
                _ => body,
            };
            let at = start + (body.as_ptr() as usize - line.as_ptr() as usize);
            push(start, at, level, body);
            continue;
        }
        // Setext: a paragraph line over === or ---.
        if let Some(&(_, next, Block::Text)) = blocks.get(n + 1) {
            let u = next.trim();
            // A paragraph line above would make this its last line.
            let prev_text = n > 0 && blocks[n - 1].2 == Block::Text && {
                let p = blocks[n - 1].1.trim_start();
                !p.starts_with('#') && !p.trim().bytes().all(|c| c == b'=' || c == b'-')
            };
            if indent(next) <= 3
                && !u.is_empty()
                && !prev_text
                && list_marker(line).is_none()
                && (u.bytes().all(|c| c == b'=') || u.bytes().all(|c| c == b'-'))
            {
                let at = start + indent(line).min(line.len() - line.trim_start().len());
                push(
                    start,
                    at,
                    if u.starts_with('=') { 1 } else { 2 },
                    line.trim(),
                );
            }
        }
    }
    out
}

/// The text spelling checks: code, addresses, HTML and math blanked out byte
/// for byte, so offsets stay the same. Main leaves the same out (markdownProse).
pub fn prose(text: &str) -> String {
    let mut out = text.as_bytes().to_vec();
    let blank = |out: &mut Vec<u8>, r: Range<usize>| {
        for c in &mut out[r] {
            if *c != b'\n' {
                *c = b' ';
            }
        }
    };
    for (start, line, kind) in classify(text) {
        if kind == Block::Verbatim {
            blank(&mut out, start..start + line.len());
            continue;
        }
        let t = line.trim_start();
        if t.starts_with('[') && t.contains("]:") {
            blank(&mut out, start..start + line.len());
            continue;
        }
        for (s, e, _) in spans(line) {
            blank(&mut out, start + s..start + e);
        }
    }
    // Only ASCII spaces replaced whole bytes of multi-byte characters.
    String::from_utf8(out).unwrap_or_else(|e| {
        String::from_utf8_lossy(e.as_bytes())
            .chars()
            .map(|c| if c == '\u{fffd}' { ' ' } else { c })
            .collect()
    })
}

/// A YAML value in front matter: the subset Agent Skills, Jekyll and
/// Obsidian notes use.
#[derive(Clone, Debug, PartialEq)]
pub enum Yaml {
    Text(String),
    Bool(bool),
    Null,
    List(Vec<Yaml>),
    Map(Vec<(String, Yaml)>),
}

fn scalar(s: &str) -> Yaml {
    let s = s.trim();
    let unquoted = |q: char| s.len() >= 2 && s.starts_with(q) && s.ends_with(q);
    if unquoted('"') || unquoted('\'') {
        return Yaml::Text(s[1..s.len() - 1].replace("\\n", "\n").replace("''", "'"));
    }
    match s {
        "" | "~" | "null" | "Null" | "NULL" => Yaml::Null,
        "true" | "True" | "TRUE" | "yes" | "Yes" => Yaml::Bool(true),
        "false" | "False" | "FALSE" | "no" | "No" => Yaml::Bool(false),
        _ if s.starts_with('[') && s.ends_with(']') => Yaml::List(
            s[1..s.len() - 1]
                .split(',')
                .map(str::trim)
                .filter(|x| !x.is_empty())
                .map(scalar)
                .collect(),
        ),
        _ => Yaml::Text(s.to_owned()),
    }
}

fn without_comment(line: &str) -> &str {
    let mut quote = None;
    for (i, c) in line.char_indices() {
        match (c, quote) {
            ('"' | '\'', None) => quote = Some(c),
            (q, Some(open)) if q == open => quote = None,
            ('#', None) if i == 0 || line[..i].ends_with([' ', '\t']) => return &line[..i],
            _ => {}
        }
    }
    line
}

/// Parses front matter's body into key and value pairs, or `None` when it
/// isn't a map, which main then shows as Markdown.
pub fn yaml(body: &str) -> Option<Vec<(String, Yaml)>> {
    let lines: Vec<(usize, &str)> = body
        .lines()
        .map(without_comment)
        .filter(|l| !l.trim().is_empty())
        .map(|l| (indent(l), l.trim()))
        .collect();
    let (map, used) = parse_map(&lines, 0, lines.first()?.0)?;
    (used == lines.len()).then_some(map)
}

fn parse_map(
    lines: &[(usize, &str)],
    from: usize,
    level: usize,
) -> Option<(Vec<(String, Yaml)>, usize)> {
    let mut map = Vec::new();
    let mut i = from;
    while i < lines.len() && lines[i].0 == level {
        let (key, rest) = lines[i].1.split_once(':')?;
        if key.starts_with("- ") || key.contains(' ') && !key.starts_with(['"', '\'']) {
            return None;
        }
        let key = key.trim().trim_matches(['"', '\'']).to_owned();
        i += 1;
        let rest = rest.trim();
        let value = if !rest.is_empty() && rest != "|" && rest != ">" {
            scalar(rest)
        } else if rest == "|" || rest == ">" {
            let mut text = Vec::new();
            while i < lines.len() && lines[i].0 > level {
                text.push(lines[i].1);
                i += 1;
            }
            Yaml::Text(text.join(if rest == "|" { "\n" } else { " " }))
        } else if i < lines.len() && lines[i].0 >= level && lines[i].1.starts_with('-') {
            let at = lines[i].0;
            let mut list = Vec::new();
            while i < lines.len() && lines[i].0 == at && lines[i].1.starts_with('-') {
                let item = lines[i].1[1..].trim();
                i += 1;
                if let Some((k, v)) = item.split_once(": ").filter(|(k, _)| !k.contains(' ')) {
                    let mut entry = vec![(k.to_owned(), scalar(v))];
                    if i < lines.len() && lines[i].0 > at {
                        let (more, used) = parse_map(lines, i, lines[i].0)?;
                        entry.extend(more);
                        i = used;
                    }
                    list.push(Yaml::Map(entry));
                } else {
                    list.push(scalar(item));
                }
            }
            Yaml::List(list)
        } else if i < lines.len() && lines[i].0 > level {
            let (inner, used) = parse_map(lines, i, lines[i].0)?;
            i = used;
            Yaml::Map(inner)
        } else {
            Yaml::Null
        };
        map.push((key, value));
    }
    Some((map, i))
}

/// A front matter key as main shows it: `last_updated` reads "Last updated".
pub fn humanize(key: &str) -> String {
    let mut out = String::new();
    let mut prev = ' ';
    for c in key.chars() {
        if c == '-' || c == '_' {
            out.push(' ');
        } else {
            if c.is_uppercase() && prev.is_lowercase() {
                out.push(' ');
            }
            out.push(c);
        }
        prev = c;
    }
    let mut chars = out.chars();
    chars
        .next()
        .map(|c| c.to_uppercase().chain(chars).collect())
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn rendered(s: &str) -> String {
        render_source(s, &Default::default()).0
    }

    #[test]
    fn a_link_check_never_cuts_a_character() {
        // "w" then the start of a three-byte quote: "www." would end inside it.
        assert!(spans("who”").is_empty());
        assert_eq!(spans("see www.x.org").len(), 1);
    }

    #[test]
    fn details_fold_until_opened() {
        let src = "<details><summary>More *info*</summary>\n\nHidden **x**.\n\n</details>\nAfter";
        assert_eq!(rendered(src), "[▸ More info](#writan-details-0)\nAfter");
        let (open, map) = render_source(src, &[0].into_iter().collect());
        assert_eq!(
            open,
            "[▾ More info](#writan-details-0)\n\n\n\nHidden **x**.\n\n\nAfter"
        );
        let hidden = src.find("Hidden").unwrap();
        assert_eq!(map.to_source(open.find("Hidden").unwrap()), hidden);
        // Nested details close at their own tags.
        let nested = "<details>\n<details><summary>In</summary>x</details>\n</details>";
        assert_eq!(rendered(nested), "[▸ Details](#writan-details-0)");
    }

    #[test]
    fn typographer_matches_markdown_it() {
        assert_eq!(
            rendered("\"Hi,\" she said -- it's 5\" wide... (c) 2024 --- done +- (TM)"),
            "“Hi,” she said – it’s 5\" wide… © 2024 — done ± ™"
        );
        assert_eq!(rendered("'single' and \"open"), "‘single’ and \"open");
        assert_eq!(
            rendered("## Quotes \"smart\" -- dashes --- and ... (c)"),
            "## Quotes “smart” – dashes — and … ©"
        );
        // Code, links, URLs and HTML stay as written.
        let code = "`a--b \"q\"` [x](http://a--b.org/\"c\") <a title=\"x--y\"> https://w.org/a--b";
        assert_eq!(rendered(code), code);
        assert_eq!(rendered("```\n\"a\" -- b\n```\n"), "```\n\"a\" -- b\n```\n");
        assert_eq!(
            rendered("---\ntitle: \"a\" -- b\n---\n"),
            "---\ntitle: \"a\" -- b\n---\n"
        );
        assert_eq!(rendered("a\\\"b"), "a\\\"b");
        for syntax in [
            "Title\n---\n",
            "a\n\n***\n",
            "| a | b |\n|---|--|\n| c | d |\n",
            "x\n\n- - -\n",
        ] {
            assert_eq!(rendered(syntax), syntax);
        }
    }

    #[test]
    fn paren_and_bracket_math_become_dollars() {
        assert_eq!(
            rendered("Also \\( a^2 \\) and \\(b\\)."),
            "Also $a^2$ and $b$."
        );
        assert_eq!(rendered("\\[\nx = 1\n\\]\n"), "$$\nx = 1\n$$\n");
        assert_eq!(rendered("\\[ x \\]"), "$$ x $$");
        assert_eq!(rendered("`\\(x\\)`"), "`\\(x\\)`");
    }

    #[test]
    fn offsets_map_both_ways() {
        let src = "\"a\" -- ok\n- [ ] task";
        let (out, map) = render_source(src, &Default::default());
        assert_eq!(out, "“a” – ok\n- [ ] task");
        let task = src.find("[ ]").unwrap();
        let r = out.find("[ ]").unwrap();
        assert_eq!(map.to_rendered(task), r);
        assert_eq!(map.to_source(r), task);
        assert_eq!(map.range_to_source(r..r + 3), task..task + 3);
        // Inside an edit, an offset maps to the edit's start.
        assert_eq!(map.to_source(1), 0);
        assert_eq!(map.range_to_source(0..3), 0..1);
    }

    #[test]
    fn prices_stay_text() {
        assert_eq!(inline_math("$5 and $10", 0), None);
        assert_eq!(inline_math("$x$ y", 0), Some(3));
        assert_eq!(inline_math("$ x$", 0), None);
        assert_eq!(inline_math("$a\\$b$", 0), Some(6));
    }

    #[test]
    fn headings_include_setext_and_skip_code() {
        let text = "---\ntitle: x\n---\nTitle\n=====\n\n```\n# not\n```\n## Two **bold** `c` ##\nSub\n---\n> # Quoted\n#nospace\n## Two bold c\n";
        let h = headings(text);
        let got: Vec<_> = h
            .iter()
            .map(|h| (h.level, h.text.as_str(), h.slug.as_str()))
            .collect();
        assert_eq!(
            got,
            [
                (1, "Title", "title"),
                (2, "Two bold c", "two-bold-c"),
                (2, "Sub", "sub"),
                (1, "Quoted", "quoted"),
                (2, "Two bold c", "two-bold-c-1"),
            ]
        );
        assert_eq!(&text[h[0].offset..h[0].offset + 5], "Title");
        assert_eq!(slugify("Über Straße — 2!"), "über-straße-2");
        assert_eq!(slugify("a - b"), "a---b");
    }

    #[test]
    fn prose_blanks_code_urls_and_html() {
        let text = "Teh `cdoe` [lnik](http://x.y/qq) <b>bold</b>\n```\nfoo\n```\nwrod";
        let p = prose(text);
        assert_eq!(p.len(), text.len());
        assert!(
            p.contains("Teh") && p.contains("lnik") && p.contains("bold") && p.contains("wrod")
        );
        assert!(
            !p.contains("cdoe") && !p.contains("x.y") && !p.contains("<b>") && !p.contains("foo")
        );
    }

    #[test]
    fn front_matter_reads_as_a_map() {
        let body = "name: pdf\ndescription: \"Fill forms\"\ntags: [a, b]\ndraft: true\nlist:\n  - one\n  - two\nnested:\n  key: value # note\n";
        let map = yaml(body).unwrap();
        assert_eq!(map[0], ("name".into(), Yaml::Text("pdf".into())));
        assert_eq!(
            map[2].1,
            Yaml::List(vec![Yaml::Text("a".into()), Yaml::Text("b".into())])
        );
        assert_eq!(map[3].1, Yaml::Bool(true));
        assert_eq!(
            map[4].1,
            Yaml::List(vec![Yaml::Text("one".into()), Yaml::Text("two".into())])
        );
        assert_eq!(
            map[5].1,
            Yaml::Map(vec![("key".into(), Yaml::Text("value".into()))])
        );
        assert!(yaml("- just\n- a list\n").is_none());
        assert_eq!(front_matter("---\na: 1\n---\nbody"), Some(13));
        assert_eq!(humanize("last_updatedAt"), "Last updated At");
    }
}
