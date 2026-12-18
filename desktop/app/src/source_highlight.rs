// Syntax colors for Markdown: the source editor's, as main's CodeMirror
// HighlightStyle in MarkdownEditor.tsx, and fenced code in both the source and
// the preview, in main's light highlight.js palette (markdown.css). Languages
// are the ones highlight.js's common bundle reads, plus main's source-editor
// ones. Each is a table of comments, strings and keywords, which is enough to
// color them as highlight.js does without shipping a grammar per language.
use gpui::*;
use gpui_base::input::{
    EditorState, FoldRange, HighlightStyleResolver, InputEdit, InputHighlighter, Rope,
};
use std::ops::Range;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Token {
    Keyword,
    String,
    Number,
    Comment,
    Function,
    Type,
    Attr,
    Meta,
    Variable,
}

pub fn style(t: Token) -> HighlightStyle {
    // Main's highlight.js colors: one palette for dark, a few darker for light.
    let c = crate::theme::c();
    let light = !c.dark;
    let hex = |dark: u32, lite: u32| -> Hsla { rgb(if light { lite } else { dark }).into() };
    let (color, italic) = match t {
        Token::Keyword => (hex(0xc678dd, 0xa626a4), false),
        Token::String => (hex(0x98c379, 0x50a14f), false),
        Token::Number => (hex(0xd19a66, 0x986801), false),
        Token::Comment => (c.fg_faint, true),
        Token::Function => (hex(0x61afef, 0x4078f2), false),
        Token::Type => (hex(0xe5c07b, 0xc18401), false),
        Token::Attr | Token::Variable => (hex(0xe5a052, 0xc5762b), false),
        Token::Meta => (c.fg_muted, false),
    };
    HighlightStyle {
        color: Some(color),
        font_style: italic.then_some(FontStyle::Italic),
        ..Default::default()
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mode {
    Code,
    Markup,
    Css,
    Diff,
    Keys,
    Shell,
    Sql,
}

struct Lang {
    mode: Mode,
    line: &'static [&'static str],
    block: &'static [(&'static str, &'static str)],
    quotes: &'static str,
    keywords: &'static str,
    types: &'static str,
    literals: &'static str,
}

const C_KW: &str = "auto break case char const continue default do double else enum extern float for goto if inline int long register restrict return short signed sizeof static struct switch typedef union unsigned void volatile while include define ifdef ifndef endif pragma";
const JS_KW: &str = "as async await break case catch class const continue debugger default delete do else export extends finally for from function if import in instanceof let new of return static super switch this throw try typeof var void while with yield console window document require module";

fn lang(name: &str) -> Option<&'static Lang> {
    macro_rules! lang {
        ($mode:ident, $line:expr, $block:expr, $quotes:expr, $kw:expr, $ty:expr, $lit:expr) => {{
            static L: Lang = Lang {
                mode: Mode::$mode,
                line: $line,
                block: $block,
                quotes: $quotes,
                keywords: $kw,
                types: $ty,
                literals: $lit,
            };
            Some(&L)
        }};
    }
    const SLASH: &[&str] = &["//"];
    const C_BLOCK: &[(&str, &str)] = &[("/*", "*/")];
    match name.to_ascii_lowercase().as_str() {
        "c" | "h" => lang!(
            Code,
            SLASH,
            C_BLOCK,
            "\"'",
            C_KW,
            "size_t int8_t int16_t int32_t int64_t uint8_t uint16_t uint32_t uint64_t FILE bool",
            "NULL true false"
        ),
        "cpp" | "c++" | "cc" | "cxx" | "hpp" | "hh" | "hxx" => lang!(
            Code,
            SLASH,
            C_BLOCK,
            "\"'",
            concat!(
                "auto break case char const continue default do double else enum extern float for goto if inline int long register return short signed sizeof static struct switch typedef union unsigned void volatile while include define ifdef ifndef endif pragma ",
                "alignas alignof and asm bool catch class constexpr const_cast decltype delete dynamic_cast explicit export false friend mutable namespace new noexcept not nullptr operator or private protected public reinterpret_cast static_assert static_cast template this thread_local throw true try typeid typename using virtual override final"
            ),
            "string vector map set unique_ptr shared_ptr size_t std",
            "true false nullptr NULL"
        ),
        "cs" | "csharp" | "c#" => lang!(
            Code,
            SLASH,
            C_BLOCK,
            "\"'",
            "abstract as base break case catch checked class const continue default delegate do else enum event explicit extern finally fixed for foreach goto if implicit in interface internal is lock namespace new operator out override params private protected public readonly ref return sealed sizeof stackalloc static struct switch this throw try typeof unchecked unsafe using virtual void volatile while async await var get set init record yield",
            "bool byte char decimal double float int long object sbyte short string uint ulong ushort dynamic",
            "true false null"
        ),
        "css" | "scss" | "less" | "sass" => lang!(Css, &["//"], C_BLOCK, "\"'", "", "", ""),
        "diff" | "patch" => lang!(Diff, &[], &[], "", "", "", ""),
        "go" | "golang" => lang!(
            Code,
            SLASH,
            C_BLOCK,
            "\"'`",
            "break case chan const continue default defer else fallthrough for func go goto if import interface map package range return select struct switch type var make len cap append new panic recover print println",
            "bool byte complex64 complex128 error float32 float64 int int8 int16 int32 int64 rune string uint uint8 uint16 uint32 uint64 uintptr any",
            "true false nil iota"
        ),
        "graphql" | "gql" => lang!(
            Code,
            &["#"],
            &[],
            "\"",
            "query mutation subscription fragment on type input enum interface union scalar schema extend implements directive",
            "Int Float String Boolean ID",
            "true false null"
        ),
        "ini" | "toml" | "conf" | "cfg" | "properties" => {
            lang!(Keys, &["#", ";"], &[], "\"'", "", "", "true false")
        }
        "java" | "jsp" => lang!(
            Code,
            SLASH,
            C_BLOCK,
            "\"'",
            "abstract assert break case catch class const continue default do else enum extends final finally for goto if implements import instanceof interface native new package private protected public return static strictfp super switch synchronized this throw throws transient try volatile while var record yield sealed permits",
            "boolean byte char double float int long short void String Object Integer List Map",
            "true false null"
        ),
        "js" | "javascript" | "jsx" | "mjs" | "cjs" | "node" => lang!(
            Code,
            SLASH,
            C_BLOCK,
            "\"'`",
            JS_KW,
            "Array Object String Number Boolean Promise Map Set Date RegExp Error JSON Math Symbol",
            "true false null undefined NaN Infinity"
        ),
        "ts" | "typescript" | "tsx" | "mts" | "cts" => lang!(
            Code,
            SLASH,
            C_BLOCK,
            "\"'`",
            concat!(
                "as async await break case catch class const continue debugger default delete do else export extends finally for from function if import in instanceof let new of return static super switch this throw try typeof var void while with yield console window document require module ",
                "abstract declare enum implements interface keyof namespace private protected public readonly type infer is satisfies"
            ),
            "string number boolean any unknown never void object symbol bigint Array Promise Record Partial Readonly Map Set",
            "true false null undefined"
        ),
        "json" | "jsonc" | "json5" => lang!(Keys, SLASH, C_BLOCK, "\"", "", "", "true false null"),
        "kotlin" | "kt" | "kts" => lang!(
            Code,
            SLASH,
            C_BLOCK,
            "\"'",
            "abstract as break by catch class companion const constructor continue data do else enum external final finally for fun get if import in init inline inner interface internal is lateinit object open operator out override package private protected public reified return sealed set super suspend this throw try typealias val var vararg when where while",
            "Int Long Short Byte Double Float Boolean Char String Unit Any Nothing List Map Set",
            "true false null"
        ),
        "lua" => lang!(
            Code,
            &["--"],
            &[("--[[", "]]")],
            "\"'",
            "and break do else elseif end for function goto if in local not or repeat return then until while require print pairs ipairs",
            "",
            "true false nil"
        ),
        "makefile" | "make" | "mk" | "mak" => lang!(
            Shell,
            &["#"],
            &[],
            "\"'",
            "ifeq ifneq ifdef ifndef else endif include define endef export override",
            "",
            ""
        ),
        "objectivec" | "objc" | "obj-c" | "m" | "mm" => lang!(
            Code,
            SLASH,
            C_BLOCK,
            "\"'",
            concat!(
                "auto break case char const continue default do double else enum extern float for goto if inline int long register return short signed sizeof static struct switch typedef union unsigned void volatile while include define ifdef ifndef endif pragma ",
                "interface implementation end property synthesize protocol import self super nil YES NO id"
            ),
            "NSString NSArray NSDictionary NSObject NSInteger BOOL",
            "YES NO nil NULL true false"
        ),
        "perl" | "pl" | "pm" => lang!(
            Shell,
            &["#"],
            &[],
            "\"'",
            "my our local sub if elsif else unless while until for foreach last next redo return use require package print say die",
            "",
            ""
        ),
        "php" | "php-template" => lang!(
            Code,
            &["//", "#"],
            C_BLOCK,
            "\"'",
            "abstract and array as break callable case catch class clone const continue declare default do echo else elseif empty enddeclare endfor endforeach endif endswitch endwhile extends final finally fn for foreach function global goto if implements include include_once instanceof insteadof interface isset list match namespace new or print private protected public readonly require require_once return static switch throw trait try unset use var while yield",
            "int float string bool array object mixed void",
            "true false null TRUE FALSE NULL"
        ),
        "py" | "python" | "gyp" | "ipython" | "python-repl" | "pycon" => lang!(
            Code,
            &["#"],
            &[],
            "\"'",
            "and as assert async await break class continue def del elif else except finally for from global if import in is lambda nonlocal not or pass raise return try while with yield print len range self match case",
            "int float str bool list dict set tuple bytes object",
            "True False None"
        ),
        "r" => lang!(
            Code,
            &["#"],
            &[],
            "\"'",
            "if else repeat while function for in next break library require return",
            "",
            "TRUE FALSE NULL NA Inf NaN"
        ),
        "rb" | "ruby" | "gemspec" | "podspec" | "thor" | "irb" => lang!(
            Code,
            &["#"],
            &[("=begin", "=end")],
            "\"'`",
            "alias and begin break case class def defined do else elsif end ensure for if in module next not or redo rescue retry return self super then undef unless until when while yield require attr_accessor puts",
            "",
            "true false nil"
        ),
        "rs" | "rust" => lang!(
            Code,
            SLASH,
            C_BLOCK,
            "\"",
            "as async await break const continue crate dyn else enum extern fn for if impl in let loop match mod move mut pub ref return self Self static struct super trait type unsafe use where while macro_rules",
            "i8 i16 i32 i64 i128 isize u8 u16 u32 u64 u128 usize f32 f64 bool char str String Vec Option Result Box",
            "true false None Some Ok Err"
        ),
        "sql" => lang!(
            Sql,
            &["--"],
            C_BLOCK,
            "'\"",
            "select from where and or not insert into values update set delete create table drop alter add primary key foreign references join left right inner outer on group by order having limit offset as distinct union all exists in is null like between case when then else end index view begin commit rollback",
            "int integer varchar text date timestamp boolean float real numeric char",
            "true false null"
        ),
        "swift" => lang!(
            Code,
            SLASH,
            C_BLOCK,
            "\"",
            "associatedtype class deinit enum extension fileprivate func import init inout internal let open operator private protocol public rethrows static struct subscript typealias var break case continue default defer do else fallthrough for guard if in repeat return switch where while as catch is throw throws try async await self Self super",
            "Int Double Float String Bool Character Array Dictionary Set Optional Any",
            "true false nil"
        ),
        "vb" | "vbnet" => lang!(
            Code,
            &["'"],
            &[],
            "\"",
            "and as boolean byval byref call case catch class const dim do each else elseif end enum exit false for function get handles if imports in inherits integer interface is let loop me module new next not nothing of on or private property protected public raise return select set shared static string structure sub then throw to true try until using when while with",
            "",
            "True False Nothing"
        ),
        "wasm" | "wat" => lang!(
            Code,
            &[";;"],
            &[("(;", ";)")],
            "\"",
            "module func param result local global memory table export import type call br br_if loop block end if then else return",
            "i32 i64 f32 f64",
            ""
        ),
        "xml" | "html" | "xhtml" | "htm" | "svg" | "rss" | "atom" | "plist" | "xsl" | "vue" => {
            lang!(Markup, &[], &[("<!--", "-->")], "\"'", "", "", "")
        }
        "yaml" | "yml" => lang!(Keys, &["#"], &[], "\"'", "", "", "true false null yes no ~"),
        "sh" | "bash" | "shell" | "zsh" | "console" | "shellsession" => lang!(
            Shell,
            &["#"],
            &[],
            "\"'`",
            "if then else elif fi for while until do done case esac in function return local export source echo cd exit set unset readonly declare sudo",
            "",
            "true false"
        ),
        "dockerfile" | "docker" => lang!(
            Shell,
            &["#"],
            &[],
            "\"'",
            "FROM RUN CMD LABEL EXPOSE ENV ADD COPY ENTRYPOINT VOLUME USER WORKDIR ARG ONBUILD STOPSIGNAL HEALTHCHECK SHELL AS",
            "",
            ""
        ),
        _ => None,
    }
}

fn word(list: &str, w: &str, fold: bool) -> bool {
    if fold {
        list.split(' ').any(|k| k.eq_ignore_ascii_case(w))
    } else {
        list.split(' ').any(|k| k == w)
    }
}

/// Colored ranges of `code` in `lang`. Unknown languages stay plain.
pub fn code(lang_name: &str, code: &str) -> Vec<(Range<usize>, Token)> {
    let Some(l) = lang(lang_name) else {
        return vec![];
    };
    let mut out = Vec::new();
    match l.mode {
        Mode::Diff => {
            let mut at = 0;
            for line in code.split_inclusive('\n') {
                let t = if line.starts_with("@@")
                    || line.starts_with("diff ")
                    || line.starts_with("index ")
                {
                    Some(Token::Meta)
                } else if line.starts_with('+') {
                    Some(Token::String)
                } else if line.starts_with('-') {
                    Some(Token::Keyword)
                } else {
                    None
                };
                if let Some(t) = t {
                    out.push((at..at + line.trim_end_matches('\n').len(), t));
                }
                at += line.len();
            }
            return out;
        }
        Mode::Markup => return markup(code),
        _ => {}
    }
    let b = code.as_bytes();
    let mut i = 0;
    let mut line_start = true;
    let mut prev_word = "";
    while i < b.len() {
        let rest = &code[i..];
        let c = rest.chars().next().unwrap_or(' ');
        let start = i;
        if c == '\n' {
            line_start = true;
            i += 1;
            continue;
        }
        if let Some(&(open, close)) = l.block.iter().find(|(o, _)| rest.starts_with(o)) {
            let end = rest[open.len()..]
                .find(close)
                .map_or(code.len(), |j| i + open.len() + j + close.len());
            out.push((start..end, Token::Comment));
            i = end;
            continue;
        }
        if l.line.iter().any(|m| rest.starts_with(m))
            && !(l.mode == Mode::Shell && rest.starts_with("#!") && i > 0)
        {
            // `#` starts a comment in a shell only at a word's start.
            if !(l.mode == Mode::Shell && i > 0 && !b[i - 1].is_ascii_whitespace()) {
                let end = rest.find('\n').map_or(code.len(), |j| i + j);
                out.push((start..end, Token::Comment));
                i = end;
                continue;
            }
        }
        if l.quotes.contains(c)
            && !(c == '\'' && l.mode == Mode::Code && lang_name.eq_ignore_ascii_case("rust"))
        {
            let triple: String = std::iter::repeat_n(c, 3).collect();
            let end = if l.mode == Mode::Code && rest.starts_with(&triple) && c != '`' {
                rest[3..]
                    .find(&triple)
                    .map_or(code.len(), |j| i + 3 + j + 3)
            } else {
                let mut j = i + c.len_utf8();
                loop {
                    let Some(ch) = code[j..].chars().next() else {
                        break code.len();
                    };
                    if ch == '\\' {
                        j += 1 + code[j + 1..].chars().next().map_or(0, char::len_utf8);
                    } else if ch == c {
                        break j + 1;
                    } else if ch == '\n' && c != '`' {
                        break j;
                    } else {
                        j += ch.len_utf8();
                    }
                }
            };
            // A JSON or YAML string before a colon is a key.
            let key = l.mode == Mode::Keys
                && code[end..].trim_start_matches([' ', '\t']).starts_with(':');
            out.push((start..end, if key { Token::Attr } else { Token::String }));
            i = end;
            line_start = false;
            continue;
        }
        if c == '$' && matches!(l.mode, Mode::Shell) {
            let n = rest[1..]
                .find(|ch: char| !(ch.is_alphanumeric() || ch == '_' || ch == '{' || ch == '}'))
                .map_or(rest.len(), |j| j + 1);
            if n > 1 {
                out.push((start..i + n, Token::Variable));
                i += n;
                continue;
            }
        }
        if c.is_ascii_digit() && (i == 0 || !(b[i - 1].is_ascii_alphanumeric() || b[i - 1] == b'_'))
        {
            let n = rest
                .find(|ch: char| !(ch.is_ascii_alphanumeric() || ch == '.' || ch == '_'))
                .unwrap_or(rest.len());
            out.push((start..i + n, Token::Number));
            i += n;
            line_start = false;
            continue;
        }
        if c.is_alphabetic()
            || c == '_'
            || (c == '@' && l.mode == Mode::Css)
            || (c == '-' && l.mode == Mode::Css)
        {
            let n = rest
                .find(|ch: char| {
                    !(ch.is_alphanumeric()
                        || ch == '_'
                        || (l.mode == Mode::Css && ch == '-')
                        || (l.mode == Mode::Keys && (ch == '-' || ch == '.')))
                })
                .unwrap_or(rest.len())
                .max(c.len_utf8());
            let w = &rest[..n];
            let after = rest[n..].trim_start_matches([' ', '\t']);
            let token = match l.mode {
                Mode::Css
                    if after.starts_with(':') && !line_start
                        || after.starts_with(':')
                            && !after.starts_with("::")
                            && code[..i].rfind('{') > code[..i].rfind('}') =>
                {
                    Some(Token::Attr)
                }
                Mode::Css if c == '@' => Some(Token::Keyword),
                Mode::Css if code[..i].rfind('{') <= code[..i].rfind('}') => Some(Token::Keyword),
                Mode::Keys if line_start && (after.starts_with(':') || after.starts_with('=')) => {
                    Some(Token::Attr)
                }
                Mode::Keys if word(l.literals, w, false) => Some(Token::Number),
                Mode::Keys => None,
                _ if word(l.keywords, w, l.mode == Mode::Sql) => Some(Token::Keyword),
                _ if word(l.literals, w, l.mode == Mode::Sql) => Some(Token::Number),
                _ if word(l.types, w, l.mode == Mode::Sql) => Some(Token::Type),
                _ if matches!(
                    prev_word,
                    "class" | "struct" | "enum" | "interface" | "trait" | "type"
                ) =>
                {
                    Some(Token::Type)
                }
                _ if after.starts_with('(')
                    || matches!(prev_word, "def" | "fn" | "func" | "function" | "fun") =>
                {
                    Some(Token::Function)
                }
                _ => None,
            };
            if let Some(t) = token {
                out.push((start..i + n, t));
            }
            prev_word = w;
            i += n;
            line_start = false;
            continue;
        }
        if l.mode == Mode::Keys && c == '[' && line_start {
            let end = rest.find(['\n', ']']).map_or(code.len(), |j| i + j + 1);
            out.push((start..end, Token::Function));
            i = end;
            continue;
        }
        if !c.is_whitespace() {
            line_start = false;
        }
        i += c.len_utf8();
    }
    out
}

/// XML and HTML: comments, tags, attribute names and values.
fn markup(code: &str) -> Vec<(Range<usize>, Token)> {
    let mut out = Vec::new();
    let mut i = 0;
    while let Some(j) = code[i..].find('<') {
        let start = i + j;
        let rest = &code[start..];
        if rest.starts_with("<!--") {
            let end = rest.find("-->").map_or(code.len(), |k| start + k + 3);
            out.push((start..end, Token::Comment));
            i = end;
            continue;
        }
        let end = rest.find('>').map_or(code.len(), |k| start + k + 1);
        let tag = &code[start..end];
        let name = tag
            .trim_start_matches(['<', '/', '!', '?'])
            .find(|c: char| c.is_whitespace() || c == '>' || c == '/')
            .unwrap_or(0);
        let lead = tag.len() - tag.trim_start_matches(['<', '/', '!', '?']).len();
        out.push((start..start + lead + name, Token::Meta));
        let mut k = lead + name;
        let tb = tag.as_bytes();
        while k < tag.len() {
            let c = tb[k];
            if c == b'"' || c == b'\'' {
                let close = tag[k + 1..]
                    .find(c as char)
                    .map_or(tag.len(), |m| k + 1 + m + 1);
                out.push((start + k..start + close, Token::String));
                k = close;
            } else if c.is_ascii_alphabetic() {
                let n = tag[k..]
                    .find(|ch: char| {
                        !(ch.is_ascii_alphanumeric() || ch == '-' || ch == ':' || ch == '_')
                    })
                    .unwrap_or(tag.len() - k);
                out.push((start + k..start + k + n, Token::Attr));
                k += n;
            } else {
                k += 1;
            }
        }
        i = end;
    }
    out
}

/// The preview's code block colors.
pub fn preview_code(lang: &str, source: &str) -> Vec<(Range<usize>, HighlightStyle)> {
    code(lang, source)
        .into_iter()
        .map(|(r, t)| (r, style(t)))
        .collect()
}

// ---- The Markdown source editor ----

#[derive(Clone, Copy)]
enum Ink {
    Faint,
    Accent,
    Muted,
    Code,
}

fn color(ink: Ink) -> HighlightStyle {
    let c = crate::theme::c();
    HighlightStyle {
        color: Some(match ink {
            Ink::Faint => c.fg_faint,
            Ink::Accent => c.accent_ink,
            Ink::Muted => c.fg_muted,
            Ink::Code => c.md_code,
        }),
        ..Default::default()
    }
}
const FAINT: Ink = Ink::Faint;
const ACCENT: Ink = Ink::Accent;
const MUTED: Ink = Ink::Muted;

#[derive(Clone, Default, PartialEq)]
enum LineKind {
    #[default]
    Text,
    /// Inside a fence, with its language.
    Code(String),
    FenceMark,
    Matter,
}

/// What each line of a Markdown document is, kept between edits so drawing
/// a screenful only tokenizes the lines on it.
#[derive(Default)]
pub struct MarkdownHighlighter {
    text: String,
    lines: Vec<(usize, LineKind)>,
}

impl MarkdownHighlighter {
    fn scan(&mut self, text: String) {
        self.lines.clear();
        let matter = crate::markdown_text::front_matter(&text).unwrap_or(0);
        let mut fence: Option<(char, usize, String)> = None;
        let mut at = 0;
        for line in text.split_inclusive('\n') {
            let t = line.trim();
            let lead = line.len() - line.trim_start().len();
            let kind = if at < matter {
                LineKind::Matter
            } else if let Some((c, n, lang)) = &fence {
                if lead <= 3 && t.len() >= *n && t.chars().all(|x| x == *c) {
                    fence = None;
                    LineKind::FenceMark
                } else {
                    LineKind::Code(lang.clone())
                }
            } else if lead <= 3 && (t.starts_with("```") || t.starts_with("~~~")) {
                let c = t.chars().next().unwrap_or('`');
                let n = t.chars().take_while(|x| *x == c).count();
                let lang = t[n..].split_whitespace().next().unwrap_or("").to_owned();
                fence = Some((c, n, lang));
                LineKind::FenceMark
            } else {
                LineKind::Text
            };
            self.lines.push((at, kind));
            at += line.len();
        }
        if text.is_empty() || text.ends_with('\n') {
            self.lines.push((text.len(), LineKind::Text));
        }
        self.text = text;
    }

    /// The styled ranges of one line, starting at `start`.
    fn line(&self, n: usize, out: &mut Vec<(Range<usize>, HighlightStyle)>) {
        let (start, kind) = &self.lines[n];
        let end = self.lines.get(n + 1).map_or(self.text.len(), |l| l.0);
        let line = self.text[*start..end].trim_end_matches(['\n', '\r']);
        let s = *start;
        match kind {
            LineKind::Matter | LineKind::FenceMark => out.push((s..s + line.len(), color(FAINT))),
            LineKind::Code(lang) => {
                for (r, t) in code(lang, line) {
                    out.push((s + r.start..s + r.end, style(t)));
                }
            }
            LineKind::Text => markdown_line(line, s, self.next_is_setext(n), out),
        }
    }

    fn next_is_setext(&self, n: usize) -> bool {
        let Some((start, LineKind::Text)) = self.lines.get(n + 1) else {
            return false;
        };
        let end = self.lines.get(n + 2).map_or(self.text.len(), |l| l.0);
        let next = self.text[*start..end].trim();
        let this = &self.text[self.lines[n].0..*start];
        !this.trim().is_empty()
            && !next.is_empty()
            && (next.bytes().all(|c| c == b'=')
                || next.bytes().all(|c| c == b'-') && next.len() >= 2)
    }
}

fn heading(level: usize) -> HighlightStyle {
    HighlightStyle {
        font_weight: Some(if level <= 2 {
            FontWeight::BOLD
        } else {
            FontWeight(650.)
        }),
        ..Default::default()
    }
}

/// One line of Markdown prose: block markers, then inline marks.
fn markdown_line(
    line: &str,
    s: usize,
    setext: bool,
    out: &mut Vec<(Range<usize>, HighlightStyle)>,
) {
    let t = line.trim_start();
    let mut i = line.len() - t.len();
    let mut base = HighlightStyle::default();
    // Blockquote markers, then a list marker or task box.
    while line[i..].starts_with('>') {
        out.push((s + i..s + i + 1, color(FAINT)));
        i += 1;
        i += line[i..].len() - line[i..].trim_start().len();
        base = HighlightStyle {
            color: color(MUTED).color,
            font_style: Some(FontStyle::Italic),
            ..Default::default()
        };
    }
    let rest = &line[i..];
    let hashes = rest.bytes().take_while(|&c| c == b'#').count();
    let trimmed = rest.trim();
    if (1..=6).contains(&hashes)
        && (rest.len() == hashes || rest[hashes..].starts_with([' ', '\t']))
    {
        out.push((s + i..s + i + hashes, color(FAINT)));
        base = heading(hashes);
        i += hashes;
    } else if setext {
        base = heading(1);
    } else if trimmed.len() >= 3
        && ["-", "*", "_", "="].iter().any(|m| {
            trimmed
                .replace(' ', "")
                .bytes()
                .all(|c| c == m.as_bytes()[0])
        })
    {
        out.push((s + i..s + line.len(), color(FAINT)));
        return;
    } else if let Some(n) = ["- ", "* ", "+ "]
        .iter()
        .find(|m| rest.starts_with(**m))
        .map(|_| 1)
        .or_else(|| {
            let d = rest.bytes().take_while(u8::is_ascii_digit).count();
            (d > 0 && rest[d..].starts_with(['.', ')']) && rest[d + 1..].starts_with(' '))
                .then_some(d + 1)
        })
    {
        out.push((s + i..s + i + n, color(FAINT)));
        i += n;
        let after = &line[i..];
        let gap = after.len() - after.trim_start().len();
        if after.trim_start().starts_with("[ ]")
            || after.trim_start().to_ascii_lowercase().starts_with("[x]")
        {
            out.push((s + i + gap..s + i + gap + 3, color(FAINT)));
            i += gap + 3;
        }
    }
    inline(&line[i..], s + i, base, out);
}

/// Inline marks: code, links, emphasis, strikethrough, HTML tags.
fn inline(
    text: &str,
    s: usize,
    base: HighlightStyle,
    out: &mut Vec<(Range<usize>, HighlightStyle)>,
) {
    let b = text.as_bytes();
    let mut i = 0;
    let push =
        |out: &mut Vec<(Range<usize>, HighlightStyle)>, r: Range<usize>, st: HighlightStyle| {
            out.push((s + r.start..s + r.end, base.highlight(st)));
        };
    let mut plain = 0;
    let flush = |out: &mut Vec<_>, from: usize, to: usize| {
        if to > from && base != HighlightStyle::default() {
            out.push((s + from..s + to, base));
        }
    };
    while i < b.len() {
        let rest = &text[i..];
        let mut styled: Option<usize> = None;
        match b[i] {
            b'\\' => {
                i += 1 + rest[1..].chars().next().map_or(0, char::len_utf8);
                continue;
            }
            b'`' => {
                let n = rest.bytes().take_while(|&c| c == b'`').count();
                if let Some(j) = rest[n..].find(&rest[..n]) {
                    flush(out, plain, i);
                    push(out, i..i + n + j + n, color(Ink::Code));
                    styled = Some(i + n + j + n);
                }
            }
            b'[' | b'!' => {
                let open = if b[i] == b'!' { 1 } else { 0 };
                if rest[open..].starts_with('[')
                    && let Some(close) = rest.find("](")
                    && let Some(end) = rest[close..].find(')')
                {
                    flush(out, plain, i);
                    push(out, i..i + open + 1, color(FAINT));
                    push(out, i + open + 1..i + close, color(ACCENT));
                    push(out, i + close..i + close + end + 1, color(ACCENT));
                    styled = Some(i + close + end + 1);
                }
            }
            b'<' => {
                if let Some(end) = rest.find('>')
                    && rest[1..]
                        .starts_with(|c: char| c.is_ascii_alphabetic() || c == '/' || c == '!')
                {
                    flush(out, plain, i);
                    let link = rest[1..end].contains("://") || rest[1..end].contains('@');
                    push(
                        out,
                        i..i + end + 1,
                        color(if link { ACCENT } else { FAINT }),
                    );
                    styled = Some(i + end + 1);
                }
            }
            b'h' if rest.starts_with("http://") || rest.starts_with("https://") => {
                let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
                flush(out, plain, i);
                push(out, i..i + end, color(ACCENT));
                styled = Some(i + end);
            }
            c @ (b'*' | b'_' | b'~') => {
                let n = rest.bytes().take_while(|&x| x == c).count();
                let mark = &rest[..n];
                let word_start = i == 0 || !b[i - 1].is_ascii_alphanumeric() || c == b'*';
                if (c != b'~' || n == 2)
                    && word_start
                    && rest[n..].starts_with(|ch: char| !ch.is_whitespace())
                    && let Some(j) = rest[n..].find(mark)
                    && j > 0
                    && !rest[n + j - 1..].starts_with(char::is_whitespace)
                {
                    flush(out, plain, i);
                    let st = match (c, n) {
                        (b'~', _) => HighlightStyle {
                            strikethrough: Some(StrikethroughStyle {
                                thickness: px(1.),
                                color: None,
                            }),
                            ..Default::default()
                        },
                        (_, 1) => HighlightStyle {
                            font_style: Some(FontStyle::Italic),
                            ..Default::default()
                        },
                        (_, 2) => HighlightStyle {
                            font_weight: Some(FontWeight::BOLD),
                            ..Default::default()
                        },
                        _ => HighlightStyle {
                            font_weight: Some(FontWeight::BOLD),
                            font_style: Some(FontStyle::Italic),
                            ..Default::default()
                        },
                    };
                    push(out, i..i + n, color(FAINT));
                    let inner = base.highlight(st);
                    inline(&rest[n..n + j], s + i + n, inner, out);
                    push(out, i + n + j..i + n + j + n, color(FAINT));
                    styled = Some(i + n + j + n);
                }
            }
            _ => {}
        }
        match styled {
            Some(end) => {
                i = end;
                plain = end;
            }
            None => i += rest.chars().next().map_or(1, char::len_utf8),
        }
    }
    flush(out, plain, text.len());
}

impl InputHighlighter for MarkdownHighlighter {
    fn language(&self) -> SharedString {
        "markdown".into()
    }
    fn update(
        &mut self,
        _: Option<InputEdit>,
        text: &Rope,
        _: bool,
        _: &mut Window,
        _: &mut Context<EditorState>,
    ) {
        self.scan(text.to_string());
    }
    fn update_batch(
        &mut self,
        edits: &[(InputEdit, Rope)],
        _: bool,
        _: &mut Window,
        _: &mut Context<EditorState>,
    ) {
        if let Some((_, text)) = edits.last() {
            self.scan(text.to_string());
        }
    }
    fn styles(
        &self,
        range: &Range<usize>,
        _: &dyn HighlightStyleResolver,
    ) -> Vec<(Range<usize>, HighlightStyle)> {
        let first = self
            .lines
            .partition_point(|l| l.0 <= range.start)
            .saturating_sub(1);
        let mut found = Vec::new();
        for n in first..self.lines.len() {
            if self.lines[n].0 >= range.end {
                break;
            }
            self.line(n, &mut found);
        }
        // Ordered, non-overlapping runs that cover the whole range.
        found.retain(|(r, _)| r.start < r.end);
        found.sort_by_key(|(r, _)| r.start);
        let mut out = Vec::with_capacity(found.len() * 2 + 1);
        let mut at = range.start;
        for (r, st) in found {
            let (a, b) = (r.start.max(at), r.end.min(range.end));
            if a >= b {
                continue;
            }
            if a > at {
                out.push((at..a, HighlightStyle::default()));
            }
            out.push((a..b, st));
            at = b;
        }
        if at < range.end {
            out.push((at..range.end, HighlightStyle::default()));
        }
        out
    }
    fn fold_ranges(&self, _: &Rope) -> Vec<FoldRange> {
        vec![]
    }
}

/// Highlighters for the source editor by language name.
pub fn factory() -> gpui_base::input::InputHighlighterFactory {
    std::rc::Rc::new(|name: &str| match name {
        "markdown" => Some(Box::new(MarkdownHighlighter::default()) as Box<dyn InputHighlighter>),
        _ => None,
    })
}

/// Markdown is prose: typing a bracket or quote types just that, as in main.
pub fn markdown_language(cx: &mut App) {
    use gpui_component::input::language_config::LanguageConfig;
    gpui_component::input::set_language_config(
        "markdown",
        LanguageConfig::default()
            .brackets([])
            .auto_closing_pairs([]),
        cx,
    );
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    fn tokens<'a>(lang: &str, src: &'a str) -> Vec<(&'a str, Token)> {
        code(lang, src)
            .into_iter()
            .map(|(r, t)| (&src[r], t))
            .collect()
    }

    #[test]
    fn code_ranges_follow_utf8_and_quoted_delimiters() {
        let src = r#"let оne = get("a\"//b", 42); /* 三 */ // end"#;
        assert_eq!(
            tokens("ts", src),
            [
                ("let", Token::Keyword),
                ("get", Token::Function),
                (r#""a\"//b""#, Token::String),
                ("42", Token::Number),
                ("/* 三 */", Token::Comment),
                ("// end", Token::Comment)
            ]
        );
        assert!(code("plaintext", src).is_empty());
    }

    #[test]
    fn languages_color_their_own_syntax() {
        assert_eq!(
            tokens("python", "def f(x):\n    return \"\"\"doc\"\"\" # c"),
            [
                ("def", Token::Keyword),
                ("f", Token::Function),
                ("return", Token::Keyword),
                ("\"\"\"doc\"\"\"", Token::String),
                ("# c", Token::Comment)
            ]
        );
        assert_eq!(
            tokens("json", "{\"a\": [1, true, \"s\"]}"),
            [
                ("\"a\"", Token::Attr),
                ("1", Token::Number),
                ("true", Token::Number),
                ("\"s\"", Token::String)
            ]
        );
        assert_eq!(
            tokens("html", "<a href=\"x\"><!-- c --></a>"),
            [
                ("<a", Token::Meta),
                ("href", Token::Attr),
                ("\"x\"", Token::String),
                ("<!-- c -->", Token::Comment),
                ("</a", Token::Meta)
            ]
        );
        assert_eq!(
            tokens("bash", "echo $HOME # x"),
            [
                ("echo", Token::Keyword),
                ("$HOME", Token::Variable),
                ("# x", Token::Comment)
            ]
        );
        assert_eq!(
            tokens("sql", "SELECT 1 FROM t"),
            [
                ("SELECT", Token::Keyword),
                ("1", Token::Number),
                ("FROM", Token::Keyword)
            ]
        );
        assert_eq!(
            tokens("rust", "fn x<'a>(s: &'a str)"),
            [
                ("fn", Token::Keyword),
                ("x", Token::Function),
                ("str", Token::Type)
            ]
        );
        assert_eq!(
            tokens("diff", "@@ -1 +1 @@\n-a\n+b\n c"),
            [
                ("@@ -1 +1 @@", Token::Meta),
                ("-a", Token::Keyword),
                ("+b", Token::String)
            ]
        );
    }

    #[test]
    fn markdown_source_styles_cover_the_range_in_order() {
        let mut h = MarkdownHighlighter::default();
        let text = "# Title\n\nSome **bold** and `code` [link](http://x).\n```rs\nfn main() {}\n```\nSetext\n===\n";
        h.scan(text.to_owned());
        let styles = h.styles(&(0..text.len()), &NoStyles);
        let mut at = 0;
        for (r, _) in &styles {
            assert_eq!(r.start, at);
            at = r.end;
        }
        assert_eq!(at, text.len());
        let style_of = |needle: &str| {
            let i = text.find(needle).unwrap();
            styles.iter().find(|(r, _)| r.contains(&i)).unwrap().1
        };
        assert_eq!(style_of("Title").font_weight, Some(FontWeight::BOLD));
        assert_eq!(style_of("bold").font_weight, Some(FontWeight::BOLD));
        assert_eq!(style_of("link").color, color(ACCENT).color);
        assert_eq!(style_of("fn main"), style(Token::Keyword));
        assert_eq!(style_of("Setext").font_weight, Some(FontWeight::BOLD));
        assert_eq!(style_of("Some"), HighlightStyle::default());
    }

    struct NoStyles;
    impl HighlightStyleResolver for NoStyles {
        fn style(&self, _: &str) -> Option<HighlightStyle> {
            None
        }
    }
}
