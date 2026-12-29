//! Formulas: reading Excel's formula text into a tree, and moving a formula's relative
//! references the way copying it to another cell does (which is how shared formulas work).

use office_core::model::{CellRef, Range};

pub(crate) mod arrays;

/// One end of a reference. A whole column (`A:A`) has no row; a whole row (`1:1`) no column.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub struct RefPart {
    pub row: Option<u32>,
    pub col: Option<u32>,
    pub row_abs: bool,
    pub col_abs: bool,
}

/// A cell or a range, perhaps on another sheet.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Reference {
    pub sheet: Option<String>,
    pub start: RefPart,
    pub end: Option<RefPart>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum TableRows {
    All,
    Headers,
    Data,
    Totals,
    ThisRow,
}

#[derive(Clone, Debug, PartialEq, Eq, Default)]
pub struct TableReference {
    pub table: Option<String>,
    pub rows: Vec<TableRows>,
    pub first_column: Option<String>,
    pub last_column: Option<String>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Op {
    Add,
    Sub,
    Mul,
    Div,
    Pow,
    Concat,
    Range,
    Intersect,
    Union,
    Eq,
    Ne,
    Lt,
    Le,
    Gt,
    Ge,
}

#[derive(Clone, Debug, PartialEq)]
pub enum Expr {
    Number(f64),
    Text(String),
    Bool(bool),
    Error(String),
    Ref(Reference),
    Table(Box<TableReference>),
    /// A defined name, after its sheet's if that's written (`Data!Sales`).
    Name(Option<String>, String),
    Neg(Box<Expr>),
    Percent(Box<Expr>),
    Binary(Op, Box<Expr>, Box<Expr>),
    /// A function, by its name in capitals (`_xlfn.` prefixes dropped).
    Call(String, Vec<Expr>),
    /// `{1,2;3,4}`: rows of constants.
    Array(Vec<Vec<Expr>>),
    /// An argument left out: the second in `IF(A1,,0)`.
    Missing,
}

thread_local! {
    static EXPR_DROP: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

/// Clears [`EXPR_DROP`] if dropping a chain panics halfway through.
struct ExprDropWalk;
impl Drop for ExprDropWalk {
    fn drop(&mut self) {
        EXPR_DROP.with(|d| d.set(false));
    }
}

/// A long sum is a left-nested `Binary` chain. Derived drop walks that chain
/// with one call per term, which overflows a small stack, so the children are
/// taken out and dropped from a heap list.
impl Drop for Expr {
    fn drop(&mut self) {
        if EXPR_DROP.with(std::cell::Cell::get) || !expr_has_child(self) {
            return;
        }
        EXPR_DROP.with(|d| d.set(true));
        let _walk = ExprDropWalk;
        let mut stack = Vec::new();
        detach_expr(self, &mut stack);
        while let Some(mut child) = stack.pop() {
            detach_expr(&mut child, &mut stack);
        }
    }
}

fn expr_has_child(expr: &Expr) -> bool {
    match expr {
        Expr::Neg(_) | Expr::Percent(_) | Expr::Binary(_, _, _) => true,
        Expr::Call(_, args) => !args.is_empty(),
        Expr::Array(rows) => rows.iter().any(|row| !row.is_empty()),
        _ => false,
    }
}

fn detach_expr(expr: &mut Expr, stack: &mut Vec<Expr>) {
    match expr {
        Expr::Neg(inner) | Expr::Percent(inner) => stack.push(std::mem::replace(inner.as_mut(), Expr::Missing)),
        Expr::Binary(_, left, right) => {
            stack.push(std::mem::replace(left.as_mut(), Expr::Missing));
            stack.push(std::mem::replace(right.as_mut(), Expr::Missing));
        }
        Expr::Call(_, args) => stack.extend(std::mem::take(args)),
        Expr::Array(rows) => {
            for row in rows {
                stack.extend(std::mem::take(row));
            }
        }
        _ => {}
    }
}

#[derive(Clone, Debug, PartialEq)]
enum Tok {
    Number(f64),
    Text(String),
    Error(String),
    Ref(Reference),
    Table(Box<TableReference>),
    Ident(String),
    /// A sheet and a name on it.
    SheetName(String, String),
    Op(&'static str),
    Open,
    Close,
    Comma,
    Semi,
    Space,
    Colon,
    OpenBrace,
    CloseBrace,
    /// `A1#`, the range the array formula in A1 spills into.
    Hash,
    /// `@A1:A9`, the one value a formula from before dynamic arrays would take.
    At,
    /// `A1:.B9`: a range without the blank rows and columns at its start or end.
    Trimmed(Reference, Trim),
}

/// The ends of a range a dot beside its colon leaves the blanks out of.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
enum Trim {
    Start,
    End,
    Both,
}

impl Trim {
    /// The function Excel saves it as.
    fn function(self) -> &'static str {
        match self {
            Trim::Start => "_TRO_LEADING",
            Trim::End => "_TRO_TRAILING",
            Trim::Both => "_TRO_ALL",
        }
    }

    fn of(function: &str) -> Option<Trim> {
        [Trim::Start, Trim::End, Trim::Both].into_iter().find(|t| t.function() == function)
    }
}

/// The function that stands for calling what the first argument comes to with the others:
/// `LAMBDA(x,x+1)(5)`. No real function has a name with a space.
pub(crate) const APPLY: &str = "APPLY LAMBDA";

/// A typed formula with the brackets left open closed at its end, as Excel does on Enter.
pub fn close_brackets(src: &str) -> String {
    let (mut depth, mut quote) = (0usize, None);
    let mut chars = src.char_indices().peekable();
    while let Some((i, c)) = chars.next() {
        match (quote, c) {
            (Some(q), _) if c == q => quote = None,
            (Some(_), _) => {}
            (None, '"' | '\'') => quote = Some(c),
            (None, '[') => {
                if let Some(end) = bracket_end(src.as_bytes(), i) {
                    while chars.peek().is_some_and(|(j, _)| *j < end) {
                        chars.next();
                    }
                }
            }
            (None, '(') => depth += 1,
            (None, ')') => depth = depth.saturating_sub(1),
            _ => {}
        }
    }
    if quote.is_some() {
        return src.to_string();
    }
    format!("{src}{}", ")".repeat(depth))
}

/// Add Excel's future-function markers for new formulas without changing strings,
/// references, whitespace, or markers already present in imported files.
/// See MS-XLSX section 2.2.3, Functions.
pub fn file_text(src: &str) -> String {
    if !may_need_file_text(src) {
        return src.to_string();
    }
    let Ok(tokens) = lex(src) else { return src.to_string() };
    let local = local_names(&tokens);
    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    for (i, (tok, span)) in tokens.iter().enumerate() {
        let next = tokens.get(i + 1).map(|(t, _)| t);
        match tok {
            Tok::Ident(name) => {
                let called = next == Some(&Tok::Open);
                // Marked already. A name of one's own can start like that, but a dot can't be in it.
                let marked = name.contains('.') && name.get(..3).is_some_and(|start| start.eq_ignore_ascii_case("_xl"));
                let prefix = if marked {
                    None
                } else if local[i] == Local::Name {
                    Some("_xlpm.")
                } else if called {
                    crate::functions::find_ignoring_case(name).and_then(|f| f.prefix())
                } else if wants_function(&tokens, i) && names_function(name) {
                    // A function given to another: `BYROW(A1:B9,SUM)`.
                    Some("_xleta.")
                } else {
                    None
                };
                if let Some(prefix) = prefix {
                    edits.push((span.start..span.start, prefix.into()));
                }
            }
            Tok::Table(r) if local[i] == Local::Optional => {
                edits.push((span.clone(), format!("_xlop.{}", r.first_column.as_deref().unwrap_or_default())));
            }
            // `A1:B1#` is from A1 to the end of what B1 fills.
            Tok::Hash if matches!(i.checked_sub(1).map(|j| &tokens[j].0), Some(Tok::Ref(r)) if r.end.is_some()) => {
                let operand = tokens[i - 1].1.clone();
                let text = &src[operand.clone()];
                let sheet = text.rfind('!').map_or("", |at| &text[..=at]);
                let last = text.rfind(':').map_or(0, |at| at + 1);
                edits.push((operand.start + last..operand.end, format!("_xlfn.ANCHORARRAY({sheet}{})", text[last..].trim())));
                edits.push((span.clone(), String::new()));
            }
            Tok::Hash => {
                let start = operand_start(&tokens, i);
                // Before a marker on the same place: `_xlfn.ANCHORARRAY(_xlfn.TAKE(…))`.
                edits.insert(0, (start..start, "_xlfn.ANCHORARRAY(".into()));
                edits.push((span.clone(), ")".into()));
            }
            Tok::At => {
                let end = operand_end(&tokens, i + 1);
                edits.push((span.clone(), "_xlfn.SINGLE(".into()));
                edits.push((end..end, ")".into()));
            }
            Tok::Trimmed(_, trim) => {
                // Its sheet's name can have dots too.
                let text = &src[span.clone()];
                let (sheet, cells) = text.split_at(text.rfind('!').map_or(0, |at| at + 1));
                edits.push((span.clone(), format!("_xlfn.{}({sheet}{})", trim.function(), cells.replace('.', ""))));
            }
            _ => {}
        }
    }
    edited(src, edits)
}

/// Fast zero-allocation pre-check: returns `true` only if `src` contains an unprefixed
/// call-shaped occurrence of a function that [`file_text`] prefixes with `_xlfn.`, or an
/// operator it writes as a function.
pub fn may_need_file_text(src: &str) -> bool {
    let b = src.as_bytes();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'(' => {
                let mut end = i;
                while end > 0 && b[end - 1].is_ascii_whitespace() {
                    end -= 1;
                }
                let mut start = end;
                while start > 0 && (b[start - 1].is_ascii_alphanumeric() || matches!(b[start - 1], b'_' | b'.')) {
                    start -= 1;
                }
                let name = &src[start..end];
                if (name.len() >= 3 || name.eq_ignore_ascii_case("PY"))
                    && crate::functions::find_ignoring_case(name).is_some_and(|f| f.prefix().is_some())
                {
                    return true;
                }
            }
            b'@' => return true,
            // Not an error (`#REF!`), or a part of a table (`[#Totals]`).
            b'#' if i > 0 && (b[i - 1].is_ascii_alphanumeric() || !b[i - 1].is_ascii() || matches!(b[i - 1], b')' | b'_' | b'.')) => {
                return true
            }
            b':' if b.get(i + 1) == Some(&b'.') || i > 0 && b[i - 1] == b'.' => return true,
            _ => {}
        }
        i += 1;
    }
    false
}

/// Whether a formula has something about a table that only people write: `@` for the row it's in (`[@Amount]`), or a column
/// without its table (`[Amount]`). Excel gives `#REF!` for those in a file. See [`with_tables`].
pub(crate) fn leaves_out_table(src: &str) -> bool {
    let b = src.as_bytes();
    let mut i = 0;
    // The first has to be looked for in every formula of a workbook.
    while let Some(next) = b[i..].iter().position(|c| matches!(c, b'[' | b'"' | b'\'')) {
        let at = i + next;
        if b[at] != b'[' {
            i = quoted(b, at).min(b.len());
            continue;
        }
        let end = bracket_end(b, at).unwrap_or(b.len());
        let word = |c: Option<&u8>| c.is_some_and(|c| c.is_ascii_alphanumeric() || !c.is_ascii() || matches!(c, b'_' | b'.' | b'\\'));
        // Another workbook's number is in brackets too (`[1]Sheet1!A1`).
        let called = word(at.checked_sub(1).and_then(|j| b.get(j)));
        if b.get(at + 1) == Some(&b'@') || !called && !word(b.get(end)) && b.get(end) != Some(&b'!') {
            return true;
        }
        i = end;
    }
    false
}

/// A formula with what [`leaves_out_table`] finds as a file says it: `[@Amount]` is `Sales[[#This Row],[Amount]]`. `home` is the
/// table the formula is in.
pub(crate) fn with_tables(src: &str, home: Option<&str>) -> String {
    let Ok(tokens) = lex(src) else { return src.to_string() };
    let mut edits = Vec::new();
    for (tok, span) in &tokens {
        let Tok::Table(r) = tok else { continue };
        let Some(table) = r.table.as_deref().or(home) else { continue };
        let brackets = &src[span.start + r.table.as_ref().map_or(0, String::len)..span.end];
        let text = match brackets.strip_prefix("[@").and_then(|rest| rest.strip_suffix(']')).map(str::trim) {
            Some("") => format!("{table}[#This Row]"),
            Some(columns) if columns.starts_with('[') => format!("{table}[[#This Row],{columns}]"),
            Some(column) => format!("{table}[[#This Row],[{column}]]"),
            None if r.table.is_none() => format!("{table}{brackets}"),
            None => continue,
        };
        edits.push((span.clone(), text));
    }
    edited(src, edits)
}

/// The other way round, as Excel shows it: `Sales[[#This Row],[Amount]]` is `[@Amount]` in that table and `Sales[@Amount]` elsewhere.
pub(crate) fn with_at(src: &str, home: impl Fn(&str) -> bool) -> String {
    let Ok(tokens) = lex(src) else { return src.to_string() };
    let mut edits = Vec::new();
    for (tok, span) in &tokens {
        let Tok::Table(r) = tok else { continue };
        let Some(table) = r.table.as_deref().filter(|_| r.rows == [TableRows::ThisRow]) else { continue };
        let brackets = &src[span.start + table.len()..span.end];
        const ROW: &str = "[#This Row]";
        let at_row = |s: &str| s.get(..ROW.len()).is_some_and(|s| s.eq_ignore_ascii_case(ROW));
        let columns = if at_row(brackets) {
            ""
        } else {
            let Some(inside) = brackets.strip_prefix('[').and_then(|s| s.strip_suffix(']')).filter(|s| at_row(s)) else { continue };
            let Some(columns) = inside[ROW.len()..].trim_start().strip_prefix(',') else { continue };
            columns.trim()
        };
        let plain = |name: &&str| !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_');
        let columns = columns.strip_prefix('[').and_then(|c| c.strip_suffix(']')).filter(plain).unwrap_or(columns);
        let table = if home(table) { "" } else { table };
        edits.push((span.clone(), format!("{table}[@{columns}]")));
    }
    edited(src, edits)
}

/// The formula bar uses Excel's visible names; the model retains the file's text.
pub fn display_text(src: &str) -> String {
    // Every marker starts with this.
    if !src.as_bytes().windows(3).any(|w| w[0] == b'_' && w[1].eq_ignore_ascii_case(&b'x') && w[2].eq_ignore_ascii_case(&b'l')) {
        return src.to_string();
    }
    let Ok(tokens) = lex(src) else { return src.to_string() };
    let mut edits: Vec<(std::ops::Range<usize>, String)> = Vec::new();
    for (i, (tok, span)) in tokens.iter().enumerate() {
        let Tok::Ident(name) = tok else { continue };
        let upper = name.to_ascii_uppercase();
        if tokens.get(i + 1).map(|(t, _)| t) != Some(&Tok::Open) {
            if let Some(name) = upper.strip_prefix("_XLOP.").map(|_| &name[6..]) {
                edits.push((span.clone(), format!("[{name}]")));
            } else if let Some(prefix) = ["_XLPM.", "_XLETA."].into_iter().find(|p| upper.starts_with(p)) {
                edits.push((span.start..span.start + prefix.len(), String::new()));
            }
            continue;
        }
        let visible = plain_name(&upper);
        let close = call_end(&tokens, i + 1);
        // What Excel shows as an operator.
        if let (true, Some(close)) = (visible.len() < upper.len(), close) {
            let (open, close) = (tokens[i + 1].1.clone(), tokens[close].1.clone());
            let one = tokens.get(i + 3).is_some_and(|(_, s)| s.start == close.start);
            if visible == "ANCHORARRAY" && one {
                edits.push((span.start..open.end, String::new()));
                edits.push((close, "#".into()));
                continue;
            }
            // `@` takes only what's right after it.
            if visible == "SINGLE" && operand_end(&tokens, i + 2) == close.start {
                edits.push((span.start..open.end, "@".into()));
                edits.push((close, String::new()));
                continue;
            }
            let range = matches!(&tokens[i + 2].0, Tok::Ref(r) if r.end.is_some());
            if let (Some(trim), true) = (Trim::of(visible), one && range) {
                let inside = &src[open.end..close.start];
                let colon = match trim {
                    Trim::Start => ".:",
                    Trim::End => ":.",
                    Trim::Both => ".:.",
                };
                let at = inside.rfind(':').unwrap_or(0);
                edits.push((span.start..close.end, format!("{}{colon}{}", &inside[..at], &inside[at + 1..])));
                continue;
            }
        }
        if visible.len() != upper.len() {
            edits.push((span.start..span.start + upper.len() - visible.len(), String::new()));
        }
    }
    edited(src, edits)
}

/// A function's name without the markers a file has on it: `_XLFN._XLWS.SORT` is `SORT`.
fn plain_name(upper: &str) -> &str {
    ["_XLFN.", "_XLWS.", "_XLPM."].iter().fold(upper, |n, p| n.strip_prefix(p).unwrap_or(n))
}

/// `src` with each of `edits` made. They're in order, and none overlap.
fn edited(src: &str, mut edits: Vec<(std::ops::Range<usize>, String)>) -> String {
    // Two at one place go in the order they were made: an operand inside another starts with it.
    edits.sort_by_key(|(at, _)| (at.start, at.end));
    let mut out = String::with_capacity(src.len() + 16);
    let mut last = 0;
    for (at, text) in edits {
        // Inside one made already.
        if at.start < last {
            continue;
        }
        out.push_str(&src[last..at.start]);
        out.push_str(&text);
        last = at.end;
    }
    out.push_str(&src[last..]);
    out
}

type Tokens = [(Tok, std::ops::Range<usize>)];

/// Where the call whose bracket opens at token `open` closes.
fn call_end(tokens: &Tokens, open: usize) -> Option<usize> {
    let mut depth = 0usize;
    for (i, (tok, _)) in tokens.iter().enumerate().skip(open) {
        match tok {
            Tok::Open => depth += 1,
            Tok::Close => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

/// Where the text of the operand before token `end` starts: a reference, a name, or a call.
fn operand_start(tokens: &Tokens, end: usize) -> usize {
    let Some(mut i) = end.checked_sub(1) else { return 0 };
    if tokens[i].0 == Tok::Close {
        let mut depth = 0usize;
        loop {
            match tokens[i].0 {
                Tok::Close => depth += 1,
                Tok::Open => depth -= 1,
                _ => {}
            }
            if depth == 0 || i == 0 {
                break;
            }
            i -= 1;
        }
        if i > 0 && matches!(tokens[i - 1].0, Tok::Ident(_) | Tok::SheetName(..)) {
            i -= 1;
        }
    }
    tokens[i].1.start
}

/// Where the text of the operand at token `start` ends.
fn operand_end(tokens: &Tokens, start: usize) -> usize {
    let mut i = start;
    let Some((tok, span)) = tokens.get(i) else { return tokens.last().map_or(0, |t| t.1.end) };
    let opens = match tok {
        Tok::Open => Some(i),
        Tok::Ident(_) | Tok::SheetName(..) if tokens.get(i + 1).is_some_and(|t| t.0 == Tok::Open) => Some(i + 1),
        _ => None,
    };
    let mut end = span.end;
    if let Some(close) = opens.and_then(|open| call_end(tokens, open)) {
        i = close;
        end = tokens[close].1.end;
    }
    match tokens.get(i + 1) {
        Some((Tok::Hash, span)) => span.end,
        _ => end,
    }
}

/// Whether the token at `i` is a whole argument that should be a function, such as `BYROW`'s last.
/// Anywhere else, a name that's also a function's (`Rate`) is a defined one.
fn wants_function(tokens: &Tokens, i: usize) -> bool {
    if !matches!(tokens.get(i + 1), Some((Tok::Comma | Tok::Close, _))) || i == 0 || !matches!(tokens[i - 1].0, Tok::Open | Tok::Comma) {
        return false;
    }
    let mut depth = 0usize;
    for at in (0..i).rev() {
        match tokens[at].0 {
            Tok::Close => depth += 1,
            Tok::Open if depth > 0 => depth -= 1,
            Tok::Open => {
                let Some(Tok::Ident(name)) = at.checked_sub(1).map(|j| &tokens[j].0) else { return false };
                let upper = name.to_ascii_uppercase();
                return match plain_name(&upper) {
                    "MAP" => matches!(tokens[i + 1].0, Tok::Close),
                    // Several at once: `GROUPBY(A:A,B:B,HSTACK(SUM,COUNT))`.
                    "HSTACK" | "VSTACK" => {
                        let end = call_end(tokens, at).unwrap_or(i);
                        let whole = matches!(tokens.get(end + 1), Some((Tok::Comma | Tok::Close, _)));
                        whole && at > 1 && takes_function(tokens, at - 1)
                    }
                    _ => takes_function(tokens, i),
                };
            }
            _ => {}
        }
    }
    false
}

/// Whether the argument that starts at token `i` is one its call takes a function for.
fn takes_function(tokens: &Tokens, i: usize) -> bool {
    let (mut depth, mut arg) = (0usize, 0usize);
    for at in (0..i).rev() {
        match tokens[at].0 {
            Tok::Close => depth += 1,
            Tok::Comma if depth == 0 => arg += 1,
            Tok::Open if depth > 0 => depth -= 1,
            Tok::Open => {
                let Some(Tok::Ident(name)) = at.checked_sub(1).map(|j| &tokens[j].0) else { return false };
                return crate::functions::find_ignoring_case(plain_name(&name.to_ascii_uppercase())).is_some_and(|f| f.param(arg) == b'l');
            }
            _ => {}
        }
    }
    false
}

/// Whether a name on its own is a function's, to give to another function.
pub(crate) fn names_function(name: &str) -> bool {
    !name.eq_ignore_ascii_case("TRUE") && !name.eq_ignore_ascii_case("FALSE") && crate::functions::find_ignoring_case(name).is_some()
}

#[derive(Clone, Copy, PartialEq)]
enum Local {
    No,
    /// A name LET or LAMBDA gave a value, where it's named or used.
    Name,
    /// `[y]`, a parameter that can be left out, where it's named.
    Optional,
}

/// Which tokens are names LET and LAMBDA gave values.
fn local_names(tokens: &Tokens) -> Vec<Local> {
    struct Frame {
        is_let: bool,
        is_lambda: bool,
        args: usize,
        start: usize,
        names: Vec<String>,
    }
    let mut out = vec![Local::No; tokens.len()];
    let mut frames: Vec<Frame> = Vec::new();
    for (i, (tok, _)) in tokens.iter().enumerate() {
        match tok {
            Tok::Open => {
                let called = match i.checked_sub(1).map(|j| &tokens[j].0) {
                    Some(Tok::Ident(name)) => name.to_ascii_uppercase(),
                    _ => String::new(),
                };
                let name = plain_name(&called);
                frames.push(Frame { is_let: name == "LET", is_lambda: name == "LAMBDA", args: 0, start: i + 1, names: Vec::new() });
            }
            Tok::Close => {
                frames.pop();
            }
            Tok::Comma => {
                let Some(f) = frames.last_mut() else { continue };
                if f.start + 1 == i && (f.is_lambda || f.is_let && f.args % 2 == 0) {
                    match &tokens[f.start].0 {
                        Tok::Ident(name) => {
                            f.names.push(name.to_lowercase());
                            out[f.start] = Local::Name;
                        }
                        Tok::Table(r) if f.is_lambda && r.table.is_none() && r.rows.is_empty() && r.last_column.is_none() => {
                            f.names.push(r.first_column.as_deref().unwrap_or_default().to_lowercase());
                            out[f.start] = Local::Optional;
                        }
                        _ => {}
                    }
                }
                f.args += 1;
                f.start = i + 1;
            }
            Tok::Ident(name) => {
                let name = name.to_lowercase();
                if frames.iter().any(|f| f.names.contains(&name)) {
                    out[i] = Local::Name;
                }
            }
            _ => {}
        }
    }
    out
}

pub(crate) const ERRORS: [&str; 17] = [
    "#NULL!",
    "#DIV/0!",
    "#VALUE!",
    "#REF!",
    "#NAME?",
    "#NUM!",
    "#N/A",
    "#GETTING_DATA",
    "#SPILL!",
    "#CALC!",
    "#FIELD!",
    "#BLOCKED!",
    "#CONNECT!",
    "#BUSY!",
    "#UNKNOWN!",
    "#EXTERNAL!",
    "#PYTHON!",
];

pub(crate) fn bracket_end(src: &[u8], start: usize) -> Option<usize> {
    let mut i = start + 1;
    let mut depth = 1;
    while let Some(&b) = src.get(i) {
        match b {
            b'\'' if src.get(i + 1).is_some_and(|c| matches!(c, b'[' | b']' | b'#' | b'\'' | b'@')) => i += 1,
            b'[' => depth += 1,
            b']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i + 1);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

fn table_reference(src: &str, table: Option<String>) -> Result<(TableReference, usize), String> {
    fn item(src: &mut &str) -> Option<String> {
        let mut text = String::new();
        while let Some(c) = src.chars().next() {
            *src = &src[c.len_utf8()..];
            match c {
                ']' => return Some(text),
                '[' => return None,
                '\'' => {
                    let escaped = src.chars().next().filter(|c| matches!(c, '[' | ']' | '#' | '\'' | '@'))?;
                    // Preserve the escape until we distinguish keywords from column names.
                    text.push(c);
                    text.push(escaped);
                    *src = &src[escaped.len_utf8()..];
                }
                _ => text.push(c),
            }
        }
        None
    }

    fn parse(src: &str, table: Option<String>) -> Option<(TableReference, usize)> {
        let mut rest = src.strip_prefix('[')?;
        let mut reference = TableReference { table, ..TableReference::default() };
        if let Some(next) = rest.strip_prefix('@') {
            reference.rows.push(TableRows::ThisRow);
            rest = next;
        }
        let nested = rest.trim_start().starts_with('[');
        let mut end_column = false;
        loop {
            if nested {
                rest = rest.trim_start().strip_prefix('[')?;
            }
            let text = item(&mut rest)?;
            let rows = match text.to_ascii_lowercase().as_str() {
                "#all" => Some(TableRows::All),
                "#headers" => Some(TableRows::Headers),
                "#data" => Some(TableRows::Data),
                "#totals" => Some(TableRows::Totals),
                "#this row" => Some(TableRows::ThisRow),
                _ if text.starts_with('#') => return None,
                _ => None,
            };
            if let Some(rows) = rows {
                if end_column {
                    return None;
                }
                reference.rows.push(rows);
            } else if !text.is_empty() {
                let mut chars = text.chars();
                let name = std::iter::from_fn(|| chars.next().and_then(|c| if c == '\'' { chars.next() } else { Some(c) })).collect();
                let column = if end_column { &mut reference.last_column } else { &mut reference.first_column };
                if column.replace(name).is_some() {
                    return None;
                }
            } else if nested || (reference.table.is_none() && reference.rows.is_empty()) {
                return None;
            }
            if !nested {
                break;
            }
            rest = rest.trim_start();
            if let Some(next) = rest.strip_prefix(']') {
                rest = next;
                break;
            }
            if let Some(next) = rest.strip_prefix(':').filter(|_| reference.first_column.is_some() && !end_column) {
                rest = next;
                end_column = true;
            } else {
                rest = rest.strip_prefix(',')?;
                end_column = false;
            }
        }
        // An external workbook prefix such as [Book.xlsx]Sheet! is not a table.
        if rest.starts_with(|c: char| c.is_alphanumeric() || matches!(c, '\'' | '!' | '_' | '\\')) {
            return None;
        }
        Some((reference, src.len() - rest.len()))
    }

    parse(src, table).ok_or_else(|| "invalid structured reference".into())
}

/// Splits formula text into tokens with where each one is (so references can be rewritten in
/// place). Spaces between reference operands are intersection operators.
fn lex(src: &str) -> Result<Vec<(Tok, std::ops::Range<usize>)>, String> {
    let b = src.as_bytes();
    let mut out = Vec::with_capacity(src.len() / 3 + 2);
    let mut i = 0;
    while i < b.len() {
        let start = i;
        let c = src[i..].chars().next().unwrap();
        let tok = match c {
            '[' => {
                let (tok, len) = match other_workbook(src, i) {
                    Some(found) => found?,
                    None => table_reference(&src[i..], None).map(|(r, len)| (Tok::Table(Box::new(r)), len))?,
                };
                i += len;
                tok
            }
            ' ' | '\t' | '\n' | '\r' => {
                while b.get(i).is_some_and(u8::is_ascii_whitespace) {
                    i += 1;
                }
                Tok::Space
            }
            '"' => {
                let mut s = String::new();
                i += 1;
                loop {
                    match src[i..].find('"') {
                        Some(j) => {
                            s.push_str(&src[i..i + j]);
                            i += j + 1;
                            if b.get(i) == Some(&b'"') {
                                s.push('"');
                                i += 1;
                            } else {
                                break;
                            }
                        }
                        None => return Err("a string isn't closed".into()),
                    }
                }
                Tok::Text(s)
            }
            '#' if out.last().is_some_and(|(t, span): &(Tok, std::ops::Range<usize>)| {
                span.end == i && matches!(t, Tok::Ref(_) | Tok::Ident(_) | Tok::SheetName(..) | Tok::Table(_) | Tok::Close)
            }) =>
            {
                i += 1;
                Tok::Hash
            }
            '@' => {
                i += 1;
                Tok::At
            }
            '#' => {
                let tail = &src[i..];
                let e = ERRORS
                    .iter()
                    .find(|e| tail.len() >= e.len() && tail.is_char_boundary(e.len()) && tail[..e.len()].eq_ignore_ascii_case(e))
                    .ok_or("unknown error value")?;
                i += e.len();
                Tok::Error((*e).to_string())
            }
            '(' => {
                i += 1;
                Tok::Open
            }
            ')' => {
                i += 1;
                Tok::Close
            }
            ',' => {
                i += 1;
                Tok::Comma
            }
            ':' => {
                i += 1;
                Tok::Colon
            }
            ';' => {
                i += 1;
                Tok::Semi
            }
            '{' => {
                i += 1;
                Tok::OpenBrace
            }
            '}' => {
                i += 1;
                Tok::CloseBrace
            }
            '<' => {
                let op = match b.get(i + 1) {
                    Some(b'=') => {
                        i += 2;
                        "<="
                    }
                    Some(b'>') => {
                        i += 2;
                        "<>"
                    }
                    _ => {
                        i += 1;
                        "<"
                    }
                };
                Tok::Op(op)
            }
            '>' => {
                let op = if b.get(i + 1) == Some(&b'=') {
                    i += 2;
                    ">="
                } else {
                    i += 1;
                    ">"
                };
                Tok::Op(op)
            }
            '+' | '-' | '*' | '/' | '^' | '&' | '=' | '%' => {
                let op = match c {
                    '+' => "+",
                    '-' => "-",
                    '*' => "*",
                    '/' => "/",
                    '^' => "^",
                    '&' => "&",
                    '=' => "=",
                    _ => "%",
                };
                i += 1;
                Tok::Op(op)
            }
            '0'..='9' | '.' => {
                // Only probe for a whole-row range (1:3 or 1 : 3) when digits are followed by ':'.
                let is_row_range = c != '.' && {
                    let mut d = i;
                    while d < b.len() && b[d].is_ascii_digit() {
                        d += 1;
                    }
                    while d < b.len() && b[d].is_ascii_whitespace() {
                        d += 1;
                    }
                    b.get(d) == Some(&b':')
                };
                if let Some((r, trim, len)) = trimmed(src, i, None) {
                    i += len;
                    Tok::Trimmed(r, trim)
                } else if is_row_range {
                    if let Some((r, len)) = reference(src, i, None) {
                        i += len;
                        Tok::Ref(r)
                    } else {
                        let mut j = i;
                        while j < b.len() && (b[j].is_ascii_digit() || b[j] == b'.') {
                            j += 1;
                        }
                        let n = src[i..j].parse().map_err(|_| format!("not a number: {}", &src[i..j]))?;
                        i = j;
                        Tok::Number(n)
                    }
                } else {
                    let mut j = i;
                    while j < b.len() && (b[j].is_ascii_digit() || b[j] == b'.') {
                        j += 1;
                    }
                    if j < b.len() && (b[j] == b'e' || b[j] == b'E') {
                        let mut k = j + 1;
                        if k < b.len() && (b[k] == b'+' || b[k] == b'-') {
                            k += 1;
                        }
                        if k < b.len() && b[k].is_ascii_digit() {
                            while k < b.len() && b[k].is_ascii_digit() {
                                k += 1;
                            }
                            j = k;
                        }
                    }
                    let n = src[i..j].parse().map_err(|_| format!("not a number: {}", &src[i..j]))?;
                    i = j;
                    Tok::Number(n)
                }
            }
            '\'' => {
                // 'A sheet name'!A1
                let mut j = i + 1;
                let mut name = String::new();
                loop {
                    match b.get(j) {
                        Some(b'\'') if b.get(j + 1) == Some(&b'\'') => {
                            name.push('\'');
                            j += 2;
                        }
                        Some(b'\'') => break,
                        Some(_) => {
                            let ch = src[j..].chars().next().unwrap();
                            name.push(ch);
                            j += ch.len_utf8();
                        }
                        None => return Err("a sheet name isn't closed".into()),
                    }
                }
                if b.get(j + 1) != Some(&b'!') {
                    return Err("a quoted name that isn't a sheet".into());
                }
                // A reference to cells that were deleted: Excel writes `'Sheet 1'!#REF!`.
                if src[j + 2..].starts_with("#REF!") {
                    i = j + 2 + "#REF!".len();
                    Tok::Error("#REF!".into())
                } else {
                    let (tok, len) = on_sheet(src, j + 2, name)?;
                    i = j + 2 + len;
                    tok
                }
            }
            c if c == '$' || c == '_' || c == '\\' || c.is_alphabetic() => {
                let j = word_end(src, i);
                // Sheet prefixes take priority over cell-like names such as Q1.
                if b.get(j) == Some(&b'[') {
                    let (r, len) = table_reference(&src[j..], Some(src[i..j].to_string()))?;
                    i = j + len;
                    Tok::Table(Box::new(r))
                } else if b.get(j) == Some(&b'!') && src[j + 1..].starts_with("#REF!") {
                    i = j + 1 + "#REF!".len();
                    Tok::Error("#REF!".into())
                } else if b.get(j) == Some(&b'!') {
                    let (tok, len) = on_sheet(src, j + 1, src[i..j].to_string())?;
                    i = j + 1 + len;
                    tok
                } else if let Some((r, trim, len)) = trimmed(src, i, None) {
                    i += len;
                    Tok::Trimmed(r, trim)
                } else if let Some((r, len)) = reference(src, i, None) {
                    i += len;
                    Tok::Ref(r)
                } else {
                    let word = src[i..j].to_string();
                    i = j;
                    Tok::Ident(word)
                }
            }
            c => return Err(format!("unexpected {c:?}")),
        };
        if i <= start {
            return Err("tokenizer made no progress".into());
        }
        out.push((tok, start..i));
    }
    let len = out.len();
    let keep: Vec<bool> = (0..len)
        .map(|at| {
            if out[at].0 != Tok::Space {
                return true;
            }
            let before = at.checked_sub(1).and_then(|i| out.get(i)).map(|(t, _)| t);
            let after = out.get(at + 1).map(|(t, _)| t);
            matches!(before, Some(Tok::Ref(_) | Tok::Table(_) | Tok::Ident(_) | Tok::SheetName(..) | Tok::Close | Tok::Hash))
                && matches!(after, Some(Tok::Ref(_) | Tok::Table(_) | Tok::Ident(_) | Tok::SheetName(..) | Tok::Open))
                && !matches!((before, after), (Some(Tok::Ident(_)), Some(Tok::Open)))
        })
        .collect();
    if keep.iter().all(|&k| k) {
        return Ok(out);
    }
    let mut keep_it = keep.into_iter();
    out.retain(|_| keep_it.next().unwrap());
    Ok(out)
}

/// Where the word (a name, a function, a sheet or a reference) at `i` ends.
fn word_end(src: &str, i: usize) -> usize {
    let b = src.as_bytes();
    let mut j = i;
    while j < b.len() {
        let byte = b[j];
        if byte < 0x80 {
            if byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'.' | b'\\' | b'$') {
                j += 1;
            } else {
                break;
            }
        } else {
            let ch = src[j..].chars().next().unwrap();
            if ch.is_alphanumeric() {
                j += ch.len_utf8();
            } else {
                break;
            }
        }
    }
    j
}

/// What's in another workbook at `at` (`[1]Rates!$B$2`, `[1]!Rate`, `[1]!Sales[Amount]`), and how many bytes it takes. `None`
/// when the brackets there aren't a workbook's. Its sheet is `[1]Rates`, as in the quoted `'[1]Rates'!$B$2`.
fn other_workbook(src: &str, at: usize) -> Option<Result<(Tok, usize), String>> {
    let b = src.as_bytes();
    let book = bracket_end(b, at)?;
    let mut end = word_end(src, book);
    // `[1]Jan:Mar!A1`
    if end > book && b.get(end) == Some(&b':') {
        end = word_end(src, end + 1);
    }
    if b.get(end) != Some(&b'!') {
        return None;
    }
    let (sheet, inside) = (src[at..end].to_string(), end + 1);
    if src[inside..].starts_with("#REF!") {
        return Some(Ok((Tok::Error("#REF!".into()), inside + "#REF!".len() - at)));
    }
    let name = word_end(src, inside);
    let end = match b.get(name) {
        Some(b'[') if name > inside => bracket_end(b, name)?,
        // A function of that workbook's.
        Some(b'(') if name > inside => name,
        _ => return Some(on_sheet(src, inside, sheet).map(|(tok, len)| (tok, inside + len - at))),
    };
    Some(Ok((Tok::SheetName(sheet, src[inside..end].to_string()), end - at)))
}

/// What follows `sheet` and its `!` at `at`, cells or a name, and how many bytes it takes.
fn on_sheet(src: &str, at: usize, sheet: String) -> Result<(Tok, usize), String> {
    if let Some((r, trim, len)) = trimmed(src, at, Some(&sheet)) {
        return Ok((Tok::Trimmed(r, trim), len));
    }
    if let Some((r, len)) = reference(src, at, None) {
        return Ok((Tok::Ref(Reference { sheet: Some(sheet), ..r }), len));
    }
    let end = word_end(src, at);
    let name = &src[at..end];
    let starts = name.starts_with(|c: char| c == '_' || c == '\\' || c.is_alphabetic());
    // Not a function, a table's column or another sheet.
    if !starts || name.contains('$') || matches!(src.as_bytes().get(end), Some(b'(' | b'[' | b'!')) {
        return Err("no reference or name after the sheet name".into());
    }
    Ok((Tok::SheetName(sheet, name.to_string()), end - at))
}

/// One end of a reference (`$A$1`, `A`, `1`) at `i`, and how many bytes it takes.
pub(crate) fn ref_part(s: &[u8], mut i: usize) -> Option<(RefPart, usize)> {
    let start = i;
    let col_abs = s.get(i) == Some(&b'$');
    if col_abs {
        i += 1;
    }
    let cs = i;
    while i < s.len() && s[i].is_ascii_alphabetic() {
        i += 1;
    }
    let col = if i > cs && i - cs <= 3 {
        Some(s[cs..i].iter().fold(0u32, |n, c| n * 26 + (c.to_ascii_uppercase() - b'A' + 1) as u32) - 1)
    } else if i == cs {
        None
    } else {
        return None;
    };
    // In a whole row (`$2`), the only `$` is the row's.
    let row_abs = s.get(i) == Some(&b'$') || (col_abs && col.is_none());
    let ri = if s.get(i) == Some(&b'$') { i + 1 } else { i };
    let mut j = ri;
    while j < s.len() && s[j].is_ascii_digit() {
        j += 1;
    }
    let row = if j > ri { std::str::from_utf8(&s[ri..j]).ok()?.parse::<u32>().ok().filter(|r| *r >= 1).map(|r| r - 1) } else { None };
    if j > ri {
        i = j;
    } else if row_abs {
        return None;
    }
    if col.is_none() && row.is_none() || col.is_some_and(|c| c > 16_383) || row.is_some_and(|r| r > 1_048_575) {
        return None;
    }
    Some((RefPart { row, col, row_abs: row_abs && row.is_some(), col_abs: col_abs && col.is_some() }, i - start))
}

/// A reference at `at`: `A1`, `$A$1`, `A1:B2`, `A:C`, `1:3`. Not when it's a function's name
/// (`LOG10(`), or runs on into a longer name.
fn reference(src: &str, at: usize, sheet: Option<String>) -> Option<(Reference, usize)> {
    let s = src.as_bytes();
    let (first, n1) = ref_part(s, at)?;
    // Not a function (LOG10()), a sheet name (Q1!), or a prefix of a longer name.
    let ends_ref = |end| !src[end..].chars().next().is_some_and(|c| c.is_alphanumeric() || matches!(c, '(' | '!' | '_' | '.' | '\\' | '$'));
    let mut len = n1;
    let mut end = None;
    if let Some(tail) = src[at + len..].trim_start().strip_prefix(':') {
        let second_at = src.len() - tail.trim_start().len();
        if let Some((second, n2)) = ref_part(s, second_at).filter(|(_, n)| ends_ref(second_at + n)) {
            // Both ends must be the same kind: cells, whole columns or whole rows.
            let kind = |p: &RefPart| (p.row.is_some(), p.col.is_some());
            if kind(&first) == kind(&second) {
                end = Some(second);
                len = second_at - at + n2;
            }
        }
    }
    // Alone, a whole column or row isn't a reference (A is a name, 1 is a number).
    if end.is_none() && (first.row.is_none() || first.col.is_none()) {
        return None;
    }
    if !ends_ref(at + len) {
        return None;
    }
    Some((Reference { sheet, start: first, end }, len))
}

/// A range with a dot beside its colon at `at`: `A1:.B9`, `A.:.A`.
fn trimmed(src: &str, at: usize, sheet: Option<&str>) -> Option<(Reference, Trim, usize)> {
    let s = src.as_bytes();
    let (start, n1) = ref_part(s, at)?;
    let rest = &src[at + n1..];
    let (trim, colon) = [(".:.", Trim::Both), (".:", Trim::Start), (":.", Trim::End)]
        .into_iter()
        .find_map(|(mark, trim)| rest.starts_with(mark).then_some((trim, mark.len())))?;
    let second = at + n1 + colon;
    let (end, n2) = ref_part(s, second)?;
    let kind = |p: &RefPart| (p.row.is_some(), p.col.is_some());
    let more = src[second + n2..].starts_with(|c: char| c.is_alphanumeric() || matches!(c, '(' | '!' | '_' | '.'));
    (kind(&start) == kind(&end) && !more)
        .then(|| (Reference { sheet: sheet.map(str::to_string), start, end: Some(end) }, trim, second + n2 - at))
}

/// Parses formula text (without its `=`).
pub fn parse(src: &str) -> Result<Expr, String> {
    let toks = lex(src)?;
    Parser::new(&toks, None).parse()
}

/// How deep parentheses and unary prefixes may nest. A flat sum does not count:
/// its operators sit on a heap stack. This is above the evaluator's 128, so a
/// formula the evaluator can nest still parses. 160 keeps the recursive calls
/// on a WASM stack. A few thousand parentheses fit in Excel's 8,192 characters
/// and would overflow that stack.
const MAX_PARSE_DEPTH: usize = 160;

struct Parser<'a> {
    toks: &'a [(Tok, std::ops::Range<usize>)],
    range_spans: Option<&'a mut Vec<std::ops::Range<usize>>>,
    at: usize,
    union_allowed: bool,
    depth: usize,
}

impl<'a> Parser<'a> {
    fn new(toks: &'a [(Tok, std::ops::Range<usize>)], range_spans: Option<&'a mut Vec<std::ops::Range<usize>>>) -> Self {
        Self { toks, range_spans, at: 0, union_allowed: true, depth: 0 }
    }

    fn parse(mut self) -> Result<Expr, String> {
        let e = self.compare()?;
        if let Some(tok) = self.peek() {
            return Err(format!("unexpected {tok:?}"));
        }
        Ok(e)
    }

    fn peek(&self) -> Option<&Tok> {
        self.toks.get(self.at).map(|(t, _)| t)
    }

    fn op(&self, ops: &[&str]) -> Option<&'static str> {
        match self.peek() {
            Some(Tok::Op(o)) if ops.contains(o) => Some(*o),
            _ => None,
        }
    }

    fn enter(&mut self) -> Result<(), String> {
        self.depth += 1;
        if self.depth > MAX_PARSE_DEPTH {
            self.depth -= 1;
            Err("the formula is nested too deeply".into())
        } else {
            Ok(())
        }
    }

    fn compare(&mut self) -> Result<Expr, String> {
        self.enter()?;
        let e = self.infix();
        self.depth -= 1;
        e
    }

    /// Infix operators, left-associative, loosest tier first. The operator stack
    /// is on the heap, so a long sum does not grow the call stack. Parentheses
    /// come back through [`Parser::compare`].
    fn infix(&mut self) -> Result<Expr, String> {
        let first = self.operand()?;
        let Some((first_prec, first_op)) = self.infix_op() else {
            return Ok(first);
        };
        self.at += 1;
        let second = self.operand()?;
        let Some((next_prec, next_op)) = self.infix_op() else {
            return Ok(Expr::Binary(first_op, Box::new(first), Box::new(second)));
        };
        let mut values = vec![first, second];
        let mut ops: Vec<(u8, Op)> = vec![(first_prec, first_op)];
        let mut cur = Some((next_prec, next_op));
        while let Some((prec, op)) = cur {
            self.at += 1;
            while ops.last().is_some_and(|(p, _)| *p >= prec) {
                let (_, prev) = ops.pop().unwrap();
                let right = values.pop().unwrap();
                let left = values.pop().unwrap();
                values.push(Expr::Binary(prev, Box::new(left), Box::new(right)));
            }
            ops.push((prec, op));
            values.push(self.operand()?);
            cur = self.infix_op();
        }
        while let Some((_, op)) = ops.pop() {
            let right = values.pop().unwrap();
            let left = values.pop().unwrap();
            values.push(Expr::Binary(op, Box::new(left), Box::new(right)));
        }
        Ok(values.pop().unwrap())
    }

    fn infix_op(&self) -> Option<(u8, Op)> {
        let symbol = match self.peek() {
            Some(Tok::Op(symbol)) => *symbol,
            _ => return None,
        };
        Some(match symbol {
            "=" => (1, Op::Eq),
            "<>" => (1, Op::Ne),
            "<" => (1, Op::Lt),
            "<=" => (1, Op::Le),
            ">" => (1, Op::Gt),
            ">=" => (1, Op::Ge),
            "&" => (2, Op::Concat),
            "+" => (3, Op::Add),
            "-" => (3, Op::Sub),
            "*" => (4, Op::Mul),
            "/" => (4, Op::Div),
            "^" => (5, Op::Pow),
            _ => return None,
        })
    }

    fn operand(&mut self) -> Result<Expr, String> {
        let mut e = self.unary()?;
        while self.op(&["%"]).is_some() {
            self.at += 1;
            e = Expr::Percent(Box::new(e));
        }
        Ok(e)
    }

    /// Excel's minus binds tighter than ^: -2^2 is 4. Prefixes recurse. The
    /// reference operators below them stay in this frame.
    fn unary(&mut self) -> Result<Expr, String> {
        if let Some(o) = self.op(&["-", "+"]) {
            self.at += 1;
            self.enter()?;
            let e = self.unary();
            self.depth -= 1;
            return e.map(|e| if o == "-" { Expr::Neg(Box::new(e)) } else { e });
        }
        macro_rules! ranges {
            ($parser:ident) => {{
                let start = $parser.at;
                let mut e = $parser.primary()?;
                let end = $parser.at;
                while $parser.peek() == Some(&Tok::Colon) {
                    $parser.at += 1;
                    e = Expr::Binary(Op::Range, Box::new(e), Box::new($parser.primary()?));
                }
                if $parser.at != end {
                    $parser.record_range(start);
                }
                e
            }};
        }
        macro_rules! intersections {
            ($parser:ident) => {{
                let start = $parser.at;
                let mut e = ranges!($parser);
                let end = $parser.at;
                while $parser.peek() == Some(&Tok::Space) {
                    $parser.at += 1;
                    e = Expr::Binary(Op::Intersect, Box::new(e), Box::new(ranges!($parser)));
                }
                if $parser.at != end {
                    $parser.record_range(start);
                }
                e
            }};
        }
        let mut e = intersections!(self);
        while self.union_allowed && self.peek() == Some(&Tok::Comma) {
            self.at += 1;
            e = Expr::Binary(Op::Union, Box::new(e), Box::new(intersections!(self)));
        }
        Ok(e)
    }

    fn record_range(&mut self, start: usize) {
        if let Some(spans) = &mut self.range_spans {
            spans.push(start..self.at);
        }
    }

    fn primary(&mut self) -> Result<Expr, String> {
        if self.peek() == Some(&Tok::At) {
            self.at += 1;
            self.enter()?;
            let e = self.primary();
            self.depth -= 1;
            return e.map(|e| Expr::Call("SINGLE".into(), vec![e]));
        }
        let mut e = self.atom()?;
        loop {
            match self.peek() {
                Some(Tok::Hash) => {
                    self.at += 1;
                    let anchor = |r| Expr::Call("ANCHORARRAY".into(), vec![Expr::Ref(r)]);
                    let ends = match &e {
                        Expr::Ref(Reference { sheet, start, end: Some(end) }) => {
                            let one = |part: &RefPart| Reference { sheet: sheet.clone(), start: *part, end: None };
                            Some((one(start), one(end)))
                        }
                        _ => None,
                    };
                    e = match ends {
                        Some((start, end)) => Expr::Binary(Op::Range, Box::new(Expr::Ref(start)), Box::new(anchor(end))),
                        None => Expr::Call("ANCHORARRAY".into(), vec![e]),
                    };
                }
                // What was just worked out is a function, and this calls it.
                Some(Tok::Open) => {
                    self.at += 1;
                    let mut args = vec![e];
                    args.extend(self.arguments()?);
                    e = Expr::Call(APPLY.into(), args);
                }
                _ => return Ok(e),
            }
        }
    }

    /// A call's arguments, its bracket already open.
    fn arguments(&mut self) -> Result<Vec<Expr>, String> {
        let previous = self.union_allowed;
        self.union_allowed = false;
        let mut args = Vec::new();
        if self.peek() != Some(&Tok::Close) {
            loop {
                if matches!(self.peek(), Some(Tok::Comma | Tok::Close)) {
                    args.push(Expr::Missing);
                } else {
                    args.push(self.compare()?);
                }
                if self.peek() == Some(&Tok::Comma) {
                    self.at += 1;
                } else {
                    break;
                }
            }
        }
        self.expect(Tok::Close)?;
        self.union_allowed = previous;
        Ok(args)
    }

    fn atom(&mut self) -> Result<Expr, String> {
        let tok = self.peek().cloned().ok_or("the formula ends too soon")?;
        self.at += 1;
        Ok(match tok {
            Tok::Number(n) => Expr::Number(n),
            Tok::Text(s) => Expr::Text(s),
            Tok::Error(e) => Expr::Error(e),
            Tok::Ref(r) => Expr::Ref(r),
            Tok::Table(r) => Expr::Table(r),
            Tok::Open => {
                let previous = self.union_allowed;
                self.union_allowed = true;
                let e = self.compare()?;
                self.expect(Tok::Close)?;
                self.union_allowed = previous;
                e
            }
            Tok::OpenBrace => {
                let previous = self.union_allowed;
                self.union_allowed = false;
                let mut rows = vec![Vec::new()];
                loop {
                    rows.last_mut().unwrap().push(self.unary()?);
                    match self.peek() {
                        Some(Tok::Comma) => self.at += 1,
                        Some(Tok::Semi) => {
                            self.at += 1;
                            rows.push(Vec::new());
                        }
                        _ => break,
                    }
                }
                self.expect(Tok::CloseBrace)?;
                if rows.iter().any(|r| r.len() != rows[0].len()) {
                    return Err("ragged array".into());
                }
                self.union_allowed = previous;
                Expr::Array(rows)
            }
            Tok::Ident(name) => {
                if self.peek() == Some(&Tok::Open) {
                    self.at += 1;
                    let args = self.arguments()?;
                    // Newer functions are saved with a prefix older Excel ignores.
                    Expr::Call(plain_name(&name.to_ascii_uppercase()).to_string(), args)
                } else if name.eq_ignore_ascii_case("TRUE") {
                    Expr::Bool(true)
                } else if name.eq_ignore_ascii_case("FALSE") {
                    Expr::Bool(false)
                } else {
                    let marked = |mark: &str| name.get(..mark.len()).filter(|m| m.eq_ignore_ascii_case(mark)).map(|_| &name[mark.len()..]);
                    match (marked("_xlpm.").or_else(|| marked("_xleta.")), marked("_xlop.")) {
                        (Some(name), _) => Expr::Name(None, name.to_string()),
                        // `[y]`, as it's typed.
                        (_, Some(name)) => {
                            Expr::Table(Box::new(TableReference { first_column: Some(name.to_string()), ..Default::default() }))
                        }
                        _ => Expr::Name(None, name),
                    }
                }
            }
            Tok::Trimmed(r, trim) => Expr::Call(trim.function().into(), vec![Expr::Ref(r)]),
            Tok::SheetName(sheet, name) => Expr::Name(Some(sheet), name),
            t => return Err(format!("unexpected {t:?}")),
        })
    }

    fn expect(&mut self, t: Tok) -> Result<(), String> {
        if self.peek() == Some(&t) {
            self.at += 1;
            Ok(())
        } else {
            Err(format!("expected {t:?}"))
        }
    }
}

pub(crate) fn write_part(p: &RefPart) -> String {
    let mut s = String::new();
    if let Some(c) = p.col {
        if p.col_abs {
            s.push('$');
        }
        s.push_str(&CellRef::column_name(c));
    }
    if let Some(r) = p.row {
        if p.row_abs {
            s.push('$');
        }
        s.push_str(&(r + 1).to_string());
    }
    s
}

pub(crate) fn write_sheet(name: &str) -> String {
    format!("{}!", office_core::model::quote_sheet(name))
}

/// The source and destination of a cut within one workbook.
pub(crate) struct MovedRange<'a> {
    pub source: Range,
    pub from_sheet: &'a str,
    pub to: CellRef,
    pub to_sheet: &'a str,
}

impl MovedRange<'_> {
    /// Retarget references entirely inside the moved rectangle. References left behind still use
    /// their original sheet, even when the formula itself has moved to another sheet.
    pub fn rewrite(&self, src: &str, old_home: &str, new_home: &str) -> Option<String> {
        let tokens = lex(src).ok()?;
        // A moving reference stores whether to keep an explicit sheet qualifier.
        let mut moves: Vec<_> = tokens
            .iter()
            .map(|(t, _)| match t {
                Tok::Ref(r) if self.contains(r, old_home) => Some(r.sheet.is_some()),
                _ => None,
            })
            .collect();
        if tokens.iter().any(|(t, _)| matches!(t, Tok::Colon | Tok::Space)) {
            let mut groups = Vec::new();
            if Parser::new(&tokens, Some(&mut groups)).parse().is_ok() {
                // The parser records inner spans before outer ones. Decide each outer range once.
                let mut before = tokens.len();
                for group in groups.into_iter().rev() {
                    if group.end > before {
                        continue;
                    }
                    before = group.start;
                    let can_move = tokens[group.clone()].iter().zip(&moves[group.clone()]).all(|((t, _), m)| match t {
                        Tok::Ref(_) => m.is_some(),
                        Tok::Open | Tok::Close | Tok::Colon | Tok::Comma | Tok::Space => true,
                        _ => false,
                    });
                    let qualify = moves[group.clone()].contains(&Some(true));
                    moves[group].fill(can_move.then_some(qualify));
                }
            } else {
                moves.fill(None);
            }
        }
        let mut result = None;
        for ((t, span), movement) in tokens.into_iter().zip(moves).rev() {
            let Tok::Ref(r) = t else { continue };
            let name = r.sheet.as_deref().unwrap_or(old_home);
            let target = if movement.is_some() { self.to_sheet } else { name };
            if movement.is_none() && (r.sheet.is_some() || target.eq_ignore_ascii_case(new_home)) {
                continue;
            }
            let qualify = movement.unwrap_or(false) || !target.eq_ignore_ascii_case(new_home);
            let mut replacement = if qualify { write_sheet(target) } else { String::new() };
            if movement.is_some() {
                let translate = |p: RefPart| -> Option<RefPart> {
                    let row = match p.row {
                        Some(row) => {
                            let off = row.checked_sub(self.source.start.row)?;
                            let dst = self.to.row.checked_add(off)?;
                            (dst <= 1_048_575).then_some(dst)
                        }
                        None => None,
                    };
                    let col = match p.col {
                        Some(col) => {
                            let off = col.checked_sub(self.source.start.col)?;
                            let dst = self.to.col.checked_add(off)?;
                            (dst <= 16_383).then_some(dst)
                        }
                        None => None,
                    };
                    if (p.row.is_some() && row.is_none()) || (p.col.is_some() && col.is_none()) {
                        return None;
                    }
                    Some(RefPart { row, col, ..p })
                };
                match (translate(r.start), r.end.map(translate)) {
                    (Some(a), None) => replacement.push_str(&write_part(&a)),
                    (Some(a), Some(Some(b))) => {
                        replacement.push_str(&write_part(&a));
                        replacement.push(':');
                        replacement.push_str(&write_part(&b));
                    }
                    _ => replacement = "#REF!".into(),
                }
            } else {
                replacement.push_str(&src[span.clone()]);
            }
            if src[span.clone()] != replacement {
                result.get_or_insert_with(|| src.to_string()).replace_range(span, &replacement);
            }
        }
        result
    }

    fn contains(&self, r: &Reference, home: &str) -> bool {
        let name = r.sheet.as_deref().unwrap_or(home);
        let end = r.end.unwrap_or(r.start);
        name.eq_ignore_ascii_case(self.from_sheet)
            && self.source.contains(CellRef::new(r.start.row.unwrap_or(0), r.start.col.unwrap_or(0)))
            && self.source.contains(CellRef::new(end.row.unwrap_or(1_048_575), end.col.unwrap_or(16_383)))
    }
}

/// The formula with table `old` called `new`: `Sales[Amount]` and a bare `Sales` both follow.
/// `None` when the formula doesn't name the table. A scan of the text rather than the parser,
/// so a formula the evaluator can't read still follows. Names
/// compare without case, as tables are found.
pub fn rename_table(src: &str, old: &str, new: &str) -> Option<String> {
    rename_word(src, old, new, |sheet, after| sheet.is_none() && after != Some(b'('))
}

/// A column's name as a formula has it between brackets.
pub(crate) fn column_text(name: &str) -> String {
    let mut out = String::with_capacity(name.len());
    for c in name.chars() {
        if matches!(c, '[' | ']' | '#' | '\'' | '@') {
            out.push('\'');
        }
        out.push(c);
    }
    out
}

/// The formula with a table's columns called what `new` says, where it calls one something else. `is_it` tells the table by
/// its name, or by `None` where the formula means the one it's in. `None` when that changes nothing. As with
/// [`rename_table`], one the evaluator can't read still follows.
pub(crate) fn rename_columns<'n>(src: &str, is_it: impl Fn(Option<&str>) -> bool, new: impl Fn(&str) -> Option<&'n str>) -> Option<String> {
    if !src.contains('[') {
        return None;
    }
    let b = src.as_bytes();
    let (mut out, mut from, mut i) = (String::new(), 0, 0);
    // The name just before.
    let mut word = None;
    while i < b.len() {
        let table = word.take();
        match b[i] {
            b'"' | b'\'' => i = quoted(b, i),
            b'[' => match table_reference(&src[i..], table.map(str::to_string)) {
                Ok((r, len)) => {
                    // One in another workbook (`Book.xlsx!Sales[Amount]`) isn't it.
                    let before = i.checked_sub(1 + table.map_or(0, str::len)).map(|j| b[j]);
                    if !matches!(before, Some(b'!' | b']')) && r.first_column.is_some() && is_it(table) {
                        if let Some(text) = columns_renamed(&src[i..i + len], &new) {
                            out.push_str(&src[from..i]);
                            out.push_str(&text);
                            from = i + len;
                        }
                    }
                    i += len;
                }
                Err(_) => i = bracket_end(b, i).unwrap_or(b.len()),
            },
            _ => {
                let ident = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '\\');
                let rest = &src[i..];
                let len = rest.find(|c| !ident(c)).unwrap_or(rest.len());
                if len > 0 {
                    word = Some(&rest[..len]);
                }
                i += len.max(rest.chars().next().filter(|_| len == 0).map_or(0, char::len_utf8));
            }
        }
    }
    (from > 0).then(|| out + &src[from..])
}

/// Past a string or a quoted sheet name that starts at `i`: `""` and `''` are their own quotes.
fn quoted(b: &[u8], mut i: usize) -> usize {
    let q = b[i];
    i += 1;
    while i < b.len() {
        if b[i] == q && b.get(i + 1) != Some(&q) {
            break;
        }
        i += if b[i] == q { 2 } else { 1 };
    }
    i + 1
}

/// What's in a table reference's brackets (`[Amount]`, `[@Amount]`, `[[#Data],[Name]:[Amount]]`), and those, for
/// [`rename_columns`].
fn columns_renamed<'n>(src: &str, new: &impl Fn(&str) -> Option<&'n str>) -> Option<String> {
    let b = src.as_bytes();
    let row = b.get(1) == Some(&b'@');
    let start = 1 + usize::from(row);
    let nested = src[start..].trim_start().starts_with('[');
    let (mut out, mut from) = (String::new(), 0);
    let mut i = if nested { start } else { start - 1 };
    loop {
        let open = if nested { i + src[i..].find('[')? } else { i };
        let first = open + 1;
        let mut end = first;
        while b.get(end).is_some_and(|c| *c != b']') {
            end += if b[end] == b'\'' { 2 } else { 1 };
        }
        let text = src.get(first..end)?;
        let mut chars = text.chars();
        let name: String = std::iter::from_fn(|| chars.next().and_then(|c| if c == '\'' { chars.next() } else { Some(c) })).collect();
        if let Some(new) = new(&name).filter(|_| !text.starts_with('#')) {
            let text = column_text(new);
            out.push_str(&src[from..first]);
            // `[@Unit price]` needs brackets of its own.
            if row && !nested && !new.chars().all(|c| c.is_alphanumeric() || c == '_') {
                out.push_str(&format!("[{text}]"));
            } else {
                out.push_str(&text);
            }
            from = end;
        }
        i = end + 1;
        if !nested || !src.get(i..)?.contains('[') {
            break;
        }
    }
    if from == 0 {
        return None;
    }
    out.push_str(&src[from..]);
    // Nor do they stay when it no longer needs them, so that a name that changes back leaves the formula as it was.
    let bare = |name: &&str| !name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || c == '_');
    Some(match out.strip_prefix("[@[").and_then(|rest| rest.strip_suffix("]]")).filter(bare) {
        Some(name) => format!("[@{name}]"),
        None => out,
    })
}

/// The same for what `is_it` says yes to, given the sheet that's written before it (`Data!Sales`), if there is one, and what
/// comes after it.
pub(crate) fn rename_word(src: &str, old: &str, new: &str, is_it: impl Fn(Option<&str>, Option<u8>) -> bool) -> Option<String> {
    let old = old.to_uppercase();
    let b = src.as_bytes();
    let ident = |c: char| c.is_alphanumeric() || matches!(c, '_' | '.' | '\\');
    let mut hits = Vec::new();
    let mut sheet = String::new();
    let mut i = 0;
    while i < b.len() {
        match b[i] {
            b'"' | b'\'' => {
                // A string, or a quoted sheet name: `""` and `''` are their own quotes.
                let (q, start) = (b[i], i);
                i += 1;
                while i < b.len() {
                    if b[i] == q && b.get(i + 1) != Some(&q) {
                        break;
                    }
                    i += if b[i] == q { 2 } else { 1 };
                }
                if q == b'\'' && b.get(i + 1) == Some(&b'!') {
                    sheet = src[start + 1..i].replace("''", "'");
                }
                i += 1;
            }
            b'[' => i = bracket_end(b, i).unwrap_or(b.len()),
            // An error (`#NAME?`, `#DIV/0!`, `#N/A`).
            b'#' => {
                i += 1;
                // Not a spill reference's `#` (`A1#/Sales`): an error starts with a letter.
                if b.get(i).is_some_and(u8::is_ascii_alphabetic) {
                    while b.get(i).is_some_and(|c| c.is_ascii_alphanumeric() || matches!(c, b'/' | b'_' | b'?' | b'!')) {
                        i += 1;
                    }
                }
            }
            // A number, with its exponent (`1E+5`).
            b'0'..=b'9' => {
                while b.get(i).is_some_and(|c| c.is_ascii_digit() || *c == b'.') {
                    i += 1;
                }
                if b.get(i).is_some_and(|c| matches!(c, b'e' | b'E'))
                    && b.get(i + 1).is_some_and(|c| c.is_ascii_digit() || matches!(c, b'+' | b'-'))
                {
                    i += 2;
                    while b.get(i).is_some_and(u8::is_ascii_digit) {
                        i += 1;
                    }
                }
            }
            _ => {
                let c = src[i..].chars().next().unwrap();
                if !(c.is_alphabetic() || c == '_' || c == '\\') {
                    i += c.len_utf8();
                    continue;
                }
                let start = i;
                // A whole column (`A:A`, `A : A`), which reads like a name but isn't one.
                let column = reference(src, start, None).filter(|(r, len)| r.start.row.is_none() && b.get(start + len) != Some(&b'['));
                if let Some((_, len)) = column {
                    i = start + len;
                    continue;
                }
                while let Some(c) = src[i..].chars().next().filter(|&c| ident(c)) {
                    i += c.len_utf8();
                }
                // Not a sheet (`Sales!A1`), or a name in another workbook (`[1]Sales`, `$A` of `$A:$A`).
                let after = b.get(i).copied();
                let before = start.checked_sub(1).map(|j| b[j]);
                if after == Some(b'!') {
                    sheet = src[start..i].to_string();
                } else if !matches!(before, Some(b']' | b'$'))
                    && src[start..i].to_uppercase() == old
                    && is_it((before == Some(b'!')).then_some(sheet.as_str()), src[i..].trim_start().bytes().next())
                {
                    hits.push(start..i);
                }
            }
        }
    }
    if hits.is_empty() {
        return None;
    }
    let mut out = src.to_string();
    for span in hits.into_iter().rev() {
        out.replace_range(span, new);
    }
    Some(out)
}

impl Reference {
    fn shifted(&self, rows: i64, cols: i64) -> Option<Self> {
        let mv = |p: &RefPart| -> Option<RefPart> {
            let row = match p.row {
                Some(r) if !p.row_abs => Some(u32::try_from(i64::from(r).checked_add(rows)?).ok().filter(|r| *r <= 1_048_575)?),
                r => r,
            };
            let col = match p.col {
                Some(c) if !p.col_abs => Some(u32::try_from(i64::from(c).checked_add(cols)?).ok().filter(|c| *c <= 16_383)?),
                c => c,
            };
            Some(RefPart { row, col, ..*p })
        };
        let start = mv(&self.start)?;
        let end = match &self.end {
            Some(p) => Some(mv(p)?),
            None => None,
        };
        Some(Self { sheet: self.sheet.clone(), start, end })
    }
}

impl Expr {
    /// Copy a shared formula without lexing it again. Fall back to the text parser for
    /// long operator chains (too deep to copy recursively), unreadable formulas and
    /// intersections, where replacing a reference with #REF! can change space tokens.
    pub(crate) fn shifted(&self, rows: i64, cols: i64) -> Option<Self> {
        fn copy(e: &Expr, rows: i64, cols: i64, depth: usize) -> Option<Expr> {
            if depth == 64 {
                return None;
            }
            let child = |e: &Expr| copy(e, rows, cols, depth + 1);
            let list = |args: &[Expr]| args.iter().map(child).collect::<Option<Vec<_>>>();
            Some(match e {
                Expr::Ref(r) => r.shifted(rows, cols).map(Expr::Ref).unwrap_or_else(|| Expr::Error("#REF!".into())),
                Expr::Neg(a) => Expr::Neg(Box::new(child(a)?)),
                Expr::Percent(a) => Expr::Percent(Box::new(child(a)?)),
                Expr::Binary(Op::Intersect, ..) => return None,
                Expr::Binary(op, a, b) => Expr::Binary(*op, Box::new(child(a)?), Box::new(child(b)?)),
                Expr::Call(name, _) if name == crate::UNREADABLE => return None,
                Expr::Call(name, args) => Expr::Call(name.clone(), list(args)?),
                Expr::Array(array) => Expr::Array(array.iter().map(|row| list(row)).collect::<Option<_>>()?),
                Expr::Number(_) | Expr::Text(_) | Expr::Bool(_) | Expr::Error(_) | Expr::Name(..) | Expr::Table(_) | Expr::Missing => {
                    e.clone()
                }
            })
        }
        copy(self, rows, cols, 0)
    }
}

/// The formula as it reads copied `rows` down and `cols` across: relative references move,
/// absolute ones (`$A$1`) stay. A reference moved off the sheet becomes `#REF!`.
pub fn shift(src: &str, rows: i64, cols: i64) -> Result<String, String> {
    let toks = lex(src)?;
    let mut out = String::with_capacity(src.len());
    let mut last = 0;
    for (tok, span) in toks {
        let Tok::Ref(r) = tok else { continue };
        out.push_str(&src[last..span.start]);
        last = span.end;
        match r.shifted(rows, cols) {
            Some(r) => {
                if let Some(sheet) = &r.sheet {
                    if src[span.start..].starts_with('\'') {
                        out.push_str(&format!("'{}'!", sheet.replace('\'', "''")));
                    } else if sheet.starts_with('[') {
                        out.push_str(&format!("{sheet}!"));
                    } else {
                        out.push_str(&write_sheet(sheet));
                    }
                }
                out.push_str(&write_part(&r.start));
                if let Some(end) = r.end {
                    out.push(':');
                    out.push_str(&write_part(&end));
                }
            }
            // A reference shifted off the sheet becomes `#REF!` without a dangling sheet prefix.
            None => out.push_str("#REF!"),
        }
    }
    out.push_str(&src[last..]);
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn cell(row: u32, col: u32) -> RefPart {
        RefPart { row: Some(row), col: Some(col), row_abs: false, col_abs: false }
    }

    #[test]
    fn renaming_a_table_reaches_every_reference_to_it() {
        assert_eq!(rename_table("SUM(Sales[Amount])+COUNT(sales)", "Sales", "Stock").as_deref(), Some("SUM(Stock[Amount])+COUNT(Stock)"));
        // Next to an external reference.
        assert_eq!(rename_table("RefTable[Item]&[1]Summary!$B$2", "RefTable", "Items").as_deref(), Some("Items[Item]&[1]Summary!$B$2"));
        assert_eq!(rename_table("SUM(VENTESÉTÉ)", "VentesÉté", "Ventes").as_deref(), Some("SUM(Ventes)"));
        // Not text, sheets, functions, columns or other names.
        assert_eq!(rename_table("\"Sales\"&Sales!A1&SALES(1)&T[Sales]&'Sales'!A1&SalesTax", "Sales", "Stock"), None);
        assert_eq!(rename_table("Sheet1!Sales+'Sheet 1'!Sales+[1]Sheet1!Sales", "Sales", "Stock"), None);
        for (formula, table) in
            [("IF(#NAME?,#N/A,#DIV/0!)", "NAME"), ("#N/A", "N"), ("#DIV/0!", "DIV"), ("1E+5+2e3", "E"), ("SUM($A:$A)+SUM(A:A)", "A")]
        {
            assert_eq!(rename_table(formula, table, "T"), None, "{formula}");
        }
        // Tables on either side of the range operator, and a spill reference divided by one.
        assert_eq!(
            rename_table("SUM(Sales[A]:Sales[B])+SUM(A1:Sales)+SUM(Sales:Z10)+A1#/Sales", "Sales", "T").as_deref(),
            Some("SUM(T[A]:T[B])+SUM(A1:T)+SUM(T:Z10)+A1#/T")
        );
    }

    #[test]
    fn repeated_sheet_qualifiers_do_not_split_a_cut_range() {
        let mut moved =
            MovedRange { source: Range::parse("A1").unwrap(), from_sheet: "Q1", to: CellRef::parse("D1").unwrap(), to_sheet: "New totals" };
        let formula = "SUM(Q1!A1:Q1!B1)";
        assert_eq!(moved.rewrite(formula, "Q1", "Q1"), None);
        assert_eq!(
            moved.rewrite("SUM(A1:B1)+SUM(Q1!A1 : 'Q1'!B1)", "Q1", "Other").as_deref(),
            Some("SUM('Q1'!A1:B1)+SUM(Q1!A1 : 'Q1'!B1)")
        );
        assert_eq!(moved.rewrite("SUM(Q1!A1:B1_Total)", "Q1", "Q1"), None);
        assert_eq!(moved.rewrite("SUM((A1):(B1))", "Q1", "Q1"), None);
        moved.source = Range::parse("A1:B1").unwrap();
        assert_eq!(moved.rewrite(formula, "Q1", "Q1").as_deref(), Some("SUM('New totals'!D1:'New totals'!E1)"));
        assert_eq!(moved.rewrite("SUM((A1):(B1))", "Q1", "Q1").as_deref(), Some("SUM(('New totals'!D1):('New totals'!E1))"));
    }

    #[test]
    fn future_function_names_preserve_formula_text() {
        let src = r#"IFNA(XLOOKUP (A1,'_xlfn.IFS'!B1:B3,C1:C3),"_xlfn.XLOOKUP(")"#;
        let stored = r#"_xlfn.IFNA(_xlfn.XLOOKUP (A1,'_xlfn.IFS'!B1:B3,C1:C3),"_xlfn.XLOOKUP(")"#;
        assert_eq!(file_text(src), stored);
        assert_eq!(display_text(stored), src);
        assert_eq!(file_text(stored), stored);
        assert_eq!(file_text("SUMIFS(A1:A2,B1:B2,1)"), "SUMIFS(A1:A2,B1:B2,1)");
        assert_eq!(file_text("stdev.s(A1:A2)+CEILING.MATH(2.2)"), "_xlfn.stdev.s(A1:A2)+_xlfn.CEILING.MATH(2.2)");
        assert_eq!(
            file_text("PERCENTILE.EXC(A1:A9,0.25)+SUM(SORT(A1:A9))"),
            "_xlfn.PERCENTILE.EXC(A1:A9,0.25)+SUM(_xlfn._xlws.SORT(A1:A9))"
        );
        assert_eq!(display_text("_xlfn._xlws.SORT(A1:A9)"), "SORT(A1:A9)");
        assert_eq!(file_text("LAMBDA(_a,_xlB,_a*_xlB)"), "_xlfn.LAMBDA(_xlpm._a,_xlpm._xlB,_xlpm._a*_xlpm._xlB)");
        for (typed, stored) in [
            ("[@Qty]*Sales[@Price]", "Sales[[#This Row],[Qty]]*Sales[[#This Row],[Price]]"),
            ("[@[Unit price '#1]]", "Sales[[#This Row],[Unit price '#1]]"),
            ("SUM([@[Jan]:[Mar]])", "SUM(Sales[[#This Row],[Jan]:[Mar]])"),
            ("COUNTA([@])", "COUNTA(Sales[#This Row])"),
            (r#"[@Größe]&"[@Qty]""#, r#"Sales[[#This Row],[Größe]]&"[@Qty]""#),
        ] {
            assert!(leaves_out_table(typed) && !leaves_out_table(stored), "{typed}");
            assert_eq!(with_tables(typed, Some("Sales")), stored);
            assert_eq!(with_at(stored, |t| t == "Sales"), typed.replace("Sales[@Price]", "[@Price]"));
        }
        assert_eq!(with_tables("SUM([Qty])", Some("Sales")), "SUM(Sales[Qty])");
        assert_eq!(with_tables("[@Qty]", None), "[@Qty]");
        assert_eq!(with_at("Sales[[#this row],[Qty]]", |_| false), "Sales[@Qty]");
        for whole in ["SUM(Sales[Qty])", "[1]Sheet1!A1", "'[Book.xlsx]S'!A1", r#""[@Qty]""#, "Sales[[#All],[Qty]]", "A1+B1"] {
            assert!(!leaves_out_table(whole), "{whole}");
            assert_eq!((with_tables(whole, Some("T")), with_at(whole, |_| true)), (whole.to_string(), whole.to_string()));
        }
        assert_eq!(display_text("_XLFN._XLWS.FILTER(A1:A2,TRUE)"), "FILTER(A1:A2,TRUE)");
        assert_eq!(parse("_xlfn.STDEV.S(1,3)").unwrap(), parse("STDEV.S(1,3)").unwrap());
        assert_eq!(shift("_xlfn.XLOOKUP(A1,B1:B3,C1:C3)", 1, 0).unwrap(), "_xlfn.XLOOKUP(A2,B2:B4,C2:C4)");
        assert_eq!(display_text("_xlfn.unknown(A1)"), "unknown(A1)");
        // Preserve unsupported syntax and markers rather than reconstructing a formula.
        assert_eq!(file_text("Table1[Amount]"), "Table1[Amount]");
    }

    #[test]
    fn a_reference_to_another_workbook_leaves_the_rest_to_be_saved_right() {
        for (typed, stored) in [
            ("[@Amount]*[1]Rates!$B$2", "Sales[[#This Row],[Amount]]*[1]Rates!$B$2"),
            ("[@Amount]*[1]!Rate", "Sales[[#This Row],[Amount]]*[1]!Rate"),
            ("[Amount]+SUM([Book 2.xlsx]Rates!A:A)", "Sales[Amount]+SUM([Book 2.xlsx]Rates!A:A)"),
            (
                "IFNA([1]Rates!B2,XLOOKUP([@Id],[1]Rates!A1:A9,[1]!Items[Price]))",
                "_xlfn.IFNA([1]Rates!B2,_xlfn.XLOOKUP(Sales[[#This Row],[Id]],[1]Rates!A1:A9,[1]!Items[Price]))",
            ),
        ] {
            assert_eq!(with_tables(&file_text(typed), Some("Sales")), stored);
            assert_eq!(with_at(&display_text(stored), |t| t == "Sales"), typed.replace("[Amount]+SUM", "Sales[Amount]+SUM"));
        }
        assert_eq!(file_text("@[1]!Convert(B2)+[1]Jan:Mar!A1#"), "_xlfn.SINGLE([1]!Convert(B2))+_xlfn.ANCHORARRAY([1]Jan:Mar!A1)");
        // It reads like the quoted one, and a copied formula's cells there move along too.
        assert_eq!(parse("[1]Rates!$B$2").unwrap(), parse("'[1]Rates'!$B$2").unwrap());
        assert_eq!(shift("A2*[1]Rates!B2+[1]Rates!$B$2", 1, 0).unwrap(), "A3*[1]Rates!B3+[1]Rates!$B$2");
        assert_eq!(parse("[1]Rates!#REF!").unwrap(), Expr::Error("#REF!".into()));
    }

    #[test]
    fn parses_references_and_calls() {
        assert_eq!(parse("A1").unwrap(), Expr::Ref(Reference { sheet: None, start: cell(0, 0), end: None }));
        let sheet = parse("'My Sheet'!$B$2:C10").unwrap();
        let Expr::Ref(r) = &sheet else { panic!() };
        assert_eq!(r.sheet.as_deref(), Some("My Sheet"));
        assert!(r.start.row_abs && r.start.col_abs);
        assert_eq!(r.end.as_ref(), Some(&cell(9, 2)));
        let column = parse("Data!A:A").unwrap();
        let Expr::Ref(r) = &column else { panic!() };
        assert_eq!((r.start.row, r.start.col), (None, Some(0)));
        let rows = parse("2:3").unwrap();
        let Expr::Ref(r) = &rows else { panic!() };
        assert_eq!((r.start.row, r.end.as_ref().and_then(|part| part.row)), (Some(1), Some(2)));
        for (text, sheet) in [("Data!Sales", "Data"), ("'My Data'!Sales", "My Data"), ("Q1!Sales", "Q1")] {
            assert_eq!(parse(text).unwrap(), Expr::Name(Some(sheet.into()), "Sales".into()));
        }
        // Moving a formula leaves a name on a sheet, and a space after one is an intersection.
        assert_eq!(shift("Data!Sales+A1", 1, 0).unwrap(), "Data!Sales+A2");
        assert!(matches!(parse("Data!Sales A1:B2").unwrap(), Expr::Binary(Op::Intersect, _, _)));
        for text in ["Data!Sales(1)", "Data!Sales[Item]", "Data!Other!Sales", "Data!$Sales", "Data!", "Data!5"] {
            assert!(parse(text).is_err(), "{text}");
        }
        assert_eq!(
            parse("SUM(A1:A3,5)").unwrap(),
            Expr::Call(
                "SUM".into(),
                vec![Expr::Ref(Reference { sheet: None, start: cell(0, 0), end: Some(cell(2, 0)) }), Expr::Number(5.0)]
            )
        );
        assert_eq!(
            parse("_xlfn.CONCAT(\"a\",\"b\"\"c\")").unwrap(),
            Expr::Call("CONCAT".into(), vec![Expr::Text("a".into()), Expr::Text("b\"c".into())])
        );
        assert_eq!(
            parse("IF(A1,,0)").unwrap(),
            Expr::Call(
                "IF".into(),
                vec![Expr::Ref(Reference { sheet: None, start: cell(0, 0), end: None }), Expr::Missing, Expr::Number(0.0)]
            )
        );
        assert_eq!(parse("LOG10(100)").unwrap(), Expr::Call("LOG10".into(), vec![Expr::Number(100.0)]));
        assert_eq!(
            parse("Rate*TRUE").unwrap(),
            Expr::Binary(Op::Mul, Box::new(Expr::Name(None, "Rate".into())), Box::new(Expr::Bool(true)))
        );
        assert_eq!(
            parse("{1,2;3,4}").unwrap(),
            Expr::Array(vec![vec![Expr::Number(1.0), Expr::Number(2.0)], vec![Expr::Number(3.0), Expr::Number(4.0)]])
        );
        assert!(matches!(parse("(A1,A2)").unwrap(), Expr::Binary(Op::Union, _, _)));
        assert!(matches!(parse("A1:A2 A1:B1").unwrap(), Expr::Binary(Op::Intersect, _, _)));
        assert!(matches!(parse("(A1):(B1)").unwrap(), Expr::Binary(Op::Range, _, _)));
        for formula in ["A1 : B1_Total", "A1:B1_Total"] {
            assert_eq!(
                parse(formula).unwrap(),
                Expr::Binary(
                    Op::Range,
                    Box::new(Expr::Ref(Reference { sheet: None, start: cell(0, 0), end: None })),
                    Box::new(Expr::Name(None, "B1_Total".into())),
                )
            );
        }
        assert!(matches!(parse("A1 : B1!C1").unwrap(), Expr::Binary(Op::Range, _, _)));
        assert_eq!(parse("#N/A").unwrap(), Expr::Error("#N/A".into()));
        assert_eq!(parse("1.5E+3").unwrap(), Expr::Number(1500.0));
        assert!(parse("SUM(1").is_err());
        assert!(parse("1+").is_err());
    }

    #[test]
    fn shifting_parsed_formulas_matches_copying_the_text() {
        use crate::eval::{eval, Values, V};
        let mut book = Values::default();
        for i in 0..8 {
            book.cells.insert((i, i), V::Num(f64::from(i + 1)));
        }
        let refs = [
            "A1",
            "$B3",
            "C$2",
            "$A$1",
            "A1:$C3",
            "D$2:$A$1",
            "A:A",
            "$A:$A",
            "$C:D",
            "2:3",
            "$2:$2",
            "2:$4",
            "Sheet1!A1",
            "Q1!A$2",
            "'Bob''s sheet'!$A2:B3",
            "'[Book.xlsx]Sheet1'!A2",
            "'[1]Q1'!A:A",
            "XFD1048576",
            "XFC1:XFD2",
            "1048575:1048576",
            "XFD:XFD",
            "R1C1",
            "R2D2",
            "#REF!",
            "Table1[@Qty]",
        ];
        for reference in refs {
            for src in [
                reference.to_string(),
                format!("SUM({reference},$A1,B$3)"),
                format!("IF(TRUE,-({reference})%,)"),
                format!(r#"IFERROR({reference}*2+$A$1,"A1")"#),
                format!("{{1,{reference};$B2,3}}"),
            ] {
                let leader = parse(&src).unwrap();
                for dr in [-1_048_576, -3, -1, 0, 1, 4, 1_048_575, 1_048_576] {
                    for dc in [-16_384, -2, -1, 0, 1, 3, 16_383, 16_384] {
                        let shifted = leader.shifted(dr, dc).unwrap();
                        let text = shift(&src, dr, dc).unwrap();
                        let expected = crate::parse_formula(&text);
                        assert_eq!(shifted, expected, "{src} copied by {dr}, {dc}: {text}");
                        assert_eq!(eval(&shifted, &mut book), eval(&expected, &mut book), "{text}");
                    }
                }
            }
        }
    }

    #[test]
    fn shifts_like_copying() {
        assert_eq!(shift("A1+$B$1+B$2+$C3", 2, 1).unwrap(), "B3+$B$1+C$2+$C5");
        assert_eq!(shift("SUM(A1:A10)*Sheet2!B2", 1, 0).unwrap(), "SUM(A2:A11)*Sheet2!B3");
        assert_eq!(shift("'My Sheet'!A1", 0, 1).unwrap(), "'My Sheet'!B1");
        assert_eq!(shift("A:A", 5, 1).unwrap(), "B:B");
        assert_eq!(shift("A1-1", -1, 0).unwrap(), "#REF!-1");
        assert_eq!(shift("\"A1\"&A1", 1, 0).unwrap(), "\"A1\"&A2", "text that looks like a reference isn't one");
    }

    #[test]
    fn nested_parentheses_and_unary_prefixes_have_a_limit() {
        assert_eq!(parse(&format!("{}1{}", "(".repeat(128), ")".repeat(128))).unwrap(), Expr::Number(1.0));
        assert!(parse(&format!("{}1{}", "(".repeat(300), ")".repeat(300))).unwrap_err().contains("nested too deeply"));
        assert!(parse(&format!("{}1", "-".repeat(128))).is_ok());
        assert!(parse(&format!("{}1", "+".repeat(128))).is_ok());
        let err = parse(&format!("{}1", "-".repeat(300))).unwrap_err();
        assert!(err.contains("nested too deeply"), "{err}");
        assert!(parse(&format!("{}1", "+".repeat(300))).is_err());
    }

    #[test]
    fn deep_binary_tree_drops() {
        // Far past a thread's stack, if drop walked the left spine by recursion.
        let mut expr = Expr::Number(1.0);
        for _ in 0..20_000 {
            expr = Expr::Binary(Op::Add, Box::new(expr), Box::new(Expr::Number(1.0)));
        }
        drop(expr);
    }
}

#[cfg(test)]
mod whole_row_shift {
    /// The PBO budget's DataQ sheet fills `SUMIFS(110:110,$2:$2,LV$1)` down: the criteria row
    /// stays row 2.
    #[test]
    fn an_absolute_whole_row_stays_put_when_copied() {
        assert_eq!(super::shift("SUMIFS(110:110,$2:$2,LV$1)", 1, 0).unwrap(), "SUMIFS(111:111,$2:$2,LV$1)");
        assert_eq!(super::shift("SUM($2:3)", 2, 0).unwrap(), "SUM($2:5)");
        assert_eq!(super::shift("SUM($A:B)", 0, 1).unwrap(), "SUM($A:C)");
    }
}
