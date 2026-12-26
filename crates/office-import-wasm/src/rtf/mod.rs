//! Rich Text Format (`.rtf`), from Microsoft's specification of it (1.9.1).
//!
//! The file is text with words that change how what follows looks, and braces that undo the changes at
//! their end. Some groups aren't text but something else ([`Dest`]): fonts, pictures, headers. [`token`]
//! splits the file up, and [`Reader`] goes through it once.

mod shapes;
mod table;
mod token;

use std::collections::HashMap;

use encoding_rs::Encoding;
use office_legacy::language::language_tag;
use office_legacy::package::Package;
use office_legacy::xml::escape;

use crate::doc::props::{date, highlight};
use crate::doc::styles::style_id;
use crate::word::diff::{chars_against, chars_over, para_against};
use crate::word::fields::{kind, link, Field};
use crate::word::model::*;
use crate::word::write::{write, MAIN};
use shapes::{Media, Pict, ShapeIn};
use table::{Open, RowDef};
use token::{Token, Tokens};

/// How deep groups may be inside each other. What's deeper reads as part of the last one.
const DEEPEST: usize = 1000;
/// How deep text may be inside other text: a note's in a text box's in a header's.
const STORIES: usize = 8;

pub fn convert(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    let start = bytes.iter().position(|b| !b.is_ascii_whitespace() && !matches!(b, 0xEF | 0xBB | 0xBF)).unwrap_or(0);
    if !bytes[start..].starts_with(b"{\\rt") {
        return Err("this isn't an RTF document Writan can read".into());
    }
    let mut reader = Reader::new();
    reader.read(&bytes[start..]);
    let (doc, package) = reader.finish();
    write(&doc, package)
}

/// What the text of a group is for.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Dest {
    /// The document, or a header's or note's text.
    Body,
    Skip,
    Fonts,
    Colors,
    Styles,
    Authors,
    /// Text kept for the group that ends it ([`End`]).
    Kept,
    Picture,
    /// A list's definition, one of its levels, and what a level's number looks like.
    Lists,
    LevelText,
    Overrides,
    /// The number in front of a paragraph in a list, for programs that can't work it out.
    ListText,
    /// A shape's instructions: only the words in it count.
    Shape,
    /// An equation, whose words are the new format's elements with an `m` in front.
    Math,
}

/// What to do when a group ends.
#[derive(Clone, Copy, Debug, PartialEq)]
enum End {
    Nothing,
    Title,
    Author,
    BookmarkFrom,
    BookmarkTo,
    FieldCode,
    Choice,
    Field,
    Header(bool, Which),
    Note(bool),
    Comment,
    CommentInitials,
    CommentAuthor,
    CommentDate,
    CommentRef,
    CommentFrom,
    CommentTo,
    Picture,
    Shape,
    Group,
    ShapeText,
    PropName,
    PropValue,
    List,
    Level,
    Override,
    OverrideLevel,
    Font,
    OtherFont,
    Style,
    OldBox,
    Background,
    Math,
    MathElement,
    MathValue,
}

/// Which text the words for complex scripts, East Asian text and the rest are about.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Script {
    Latin,
    Asian,
    Complex,
}

/// What a border word is about.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Line {
    None,
    Para(usize),
    Cell(usize),
    Row(usize),
    Page(usize),
    Char,
}

/// Everything a group's end puts back.
#[derive(Clone)]
struct State {
    dest: Dest,
    end: End,
    chars: Chars,
    para: Para,
    style: u32,
    char_style: Option<u32>,
    font: i32,
    in_table: bool,
    depth: usize,
    script: Script,
    rtl_run: bool,
    /// How many characters stand in for one that's given as Unicode.
    fallback: usize,
}

/// A stretch of text on its own: the document's, a header's, a note's.
#[derive(Default)]
struct Story {
    out: Vec<Block>,
    tables: Vec<Open>,
    content: Vec<Inline>,
    /// How many paragraphs have ended in it.
    ended: usize,
    note: Option<bool>,
}

struct FieldIn {
    code: String,
    /// The chars it starts with, and where what it shows starts: the paragraph and the place in it.
    chars: Chars,
    shown: Option<(usize, usize)>,
    story: usize,
    form: Form,
}

/// A form's box or list: its choices, which one it has, and which it starts with.
#[derive(Default)]
struct Form {
    result: Option<i32>,
    default: i32,
    choices: Vec<String>,
}

#[derive(Default)]
struct FontIn {
    font: Font,
    charset: Option<i32>,
    page: Option<i32>,
}

struct StyleIn {
    number: u32,
    kind: StyleKind,
    base: Option<u32>,
    next: Option<u32>,
    para: Para,
    chars: Chars,
    id: String,
}

struct Reader {
    doc: Doc,
    media: Media,
    states: Vec<State>,
    state: State,
    /// Groups past [`DEEPEST`].
    beyond: usize,
    stories: Vec<Story>,
    /// The last group's `\*` hasn't been followed by a word yet.
    optional: bool,
    /// Characters still to leave out after one given as Unicode.
    leave: usize,
    /// Bytes of text not yet read as text.
    bytes: Vec<u8>,
    text: String,
    /// Half of a character given as two numbers.
    high: Option<u16>,
    kept: Vec<String>,
    page: &'static Encoding,
    default_font: i32,
    fonts: HashMap<i32, FontIn>,
    font_now: i32,
    colors: Vec<Ink>,
    color: [Option<u8>; 3],
    authors: Vec<String>,
    styles: HashMap<u32, usize>,
    char_styles: HashMap<u32, usize>,
    all_styles: Vec<StyleIn>,
    style_now: Option<StyleIn>,
    /// Definitions by the number lists refer to them by.
    definitions: HashMap<i32, usize>,
    definition: Definition,
    level: Level,
    level_numbers: bool,
    list_id: i32,
    list: List,
    list_level: Option<(u8, Option<Level>, Option<u32>)>,
    lists: HashMap<i32, u32>,
    list_text: Vec<Inline>,
    row: RowDef,
    line: Line,
    tab: Tab,
    section: Section,
    column: usize,
    even_and_odd: bool,
    fields: Vec<FieldIn>,
    picts: Vec<Pict>,
    shapes: Vec<ShapeIn>,
    prop: String,
    comment: Comment,
    comment_ref: Option<String>,
    comment_names: HashMap<String, usize>,
    comment_events: Vec<String>,
    bookmarks: HashMap<String, u32>,
    old_box: [i32; 4],
    /// Equations being read, the elements open in them, and how their letters look.
    math: Vec<String>,
    math_open: Vec<String>,
    math_style: &'static str,
    note_chars: Chars,
}

/// A code page by Windows' number for it.
fn code_page(number: i32) -> Option<&'static Encoding> {
    let label: &[u8] = match number {
        874 => b"windows-874",
        932 => b"shift_jis",
        936 | 54936 => b"gbk",
        949 | 1361 => b"euc-kr",
        950 => b"big5",
        866 => b"ibm866",
        1250 => b"windows-1250",
        1251 => b"windows-1251",
        1252 | 437 | 850 => b"windows-1252",
        1253 => b"windows-1253",
        1254 => b"windows-1254",
        1255 => b"windows-1255",
        1256 => b"windows-1256",
        1257 => b"windows-1257",
        1258 => b"windows-1258",
        10000 => b"macintosh",
        65001 => b"utf-8",
        _ => return None,
    };
    Encoding::for_label(label)
}

/// The code page of a font's character set.
fn charset_page(charset: i32) -> Option<&'static Encoding> {
    code_page(match charset {
        0 => 1252,
        77 => 10000,
        128 => 932,
        129 | 130 => 949,
        134 => 936,
        136 => 950,
        161 => 1253,
        162 => 1254,
        163 => 1258,
        177 => 1255,
        178..=180 => 1256,
        186 => 1257,
        204 => 1251,
        222 => 874,
        238 => 1250,
        _ => return None,
    })
}

const UNDERLINES: &[(&str, &str)] = &[
    ("ul", "single"),
    ("uld", "dotted"),
    ("uldash", "dash"),
    ("uldashd", "dotDash"),
    ("uldashdd", "dotDotDash"),
    ("uldb", "double"),
    ("ulhwave", "wavyHeavy"),
    ("ulldash", "dashLong"),
    ("ulth", "thick"),
    ("ulthd", "dottedHeavy"),
    ("ulthdash", "dashedHeavy"),
    ("ulthdashd", "dashDotHeavy"),
    ("ulthdashdd", "dashDotDotHeavy"),
    ("ulthldash", "dashLongHeavy"),
    ("ululdbwave", "wavyDouble"),
    ("ulw", "words"),
    ("ulwave", "wave"),
];

const BORDERS: &[(&str, &str)] = &[
    ("brdrs", "single"),
    ("brdrth", "thick"),
    ("brdrdb", "double"),
    ("brdrdot", "dotted"),
    ("brdrdash", "dashed"),
    ("brdrhair", "single"),
    ("brdrdashsm", "dashSmallGap"),
    ("brdrdashd", "dotDash"),
    ("brdrdashdd", "dotDotDash"),
    ("brdrdashdot", "dotDash"),
    ("brdrdashdotdot", "dotDotDash"),
    ("brdrtriple", "triple"),
    ("brdrtnthsg", "thinThickSmallGap"),
    ("brdrthtnsg", "thickThinSmallGap"),
    ("brdrtnthtnsg", "thinThickThinSmallGap"),
    ("brdrtnthmg", "thinThickMediumGap"),
    ("brdrthtnmg", "thickThinMediumGap"),
    ("brdrtnthtnmg", "thinThickThinMediumGap"),
    ("brdrtnthlg", "thinThickLargeGap"),
    ("brdrthtnlg", "thickThinLargeGap"),
    ("brdrtnthtnlg", "thinThickThinLargeGap"),
    ("brdrwavy", "wave"),
    ("brdrwavydb", "doubleWave"),
    ("brdrdashdotstr", "dashDotStroked"),
    ("brdremboss", "threeDEmboss"),
    ("brdrengrave", "threeDEngrave"),
    ("brdroutset", "outset"),
    ("brdrinset", "inset"),
    ("brdrnone", "nil"),
    ("brdrnil", "nil"),
];

/// Characters that have a word.
const CHARACTERS: &[(&str, &str)] = &[
    ("tab", "\t"),
    ("line", "\n"),
    ("lbr", "\n"),
    ("~", "\u{A0}"),
    ("-", "\u{AD}"),
    ("_", "\u{1E}"),
    ("lquote", "\u{2018}"),
    ("rquote", "\u{2019}"),
    ("ldblquote", "\u{201C}"),
    ("rdblquote", "\u{201D}"),
    ("bullet", "\u{2022}"),
    ("endash", "\u{2013}"),
    ("emdash", "\u{2014}"),
    ("emspace", "\u{2003}"),
    ("enspace", "\u{2002}"),
    ("qmspace", "\u{2005}"),
    ("zwj", "\u{200D}"),
    ("zwnj", "\u{200C}"),
    ("zwbo", "\u{200B}"),
    ("zwnbo", "\u{2060}"),
    ("ltrmark", "\u{200E}"),
    ("rtlmark", "\u{200F}"),
];

fn shading(percent: i32) -> &'static str {
    match percent / 100 {
        ..=2 => "clear",
        3..=7 => "pct5",
        8..=11 => "pct10",
        12..=13 => "pct12",
        14..=17 => "pct15",
        18..=22 => "pct20",
        23..=27 => "pct25",
        28..=32 => "pct30",
        33..=36 => "pct35",
        37..=38 => "pct37",
        39..=42 => "pct40",
        43..=47 => "pct45",
        48..=52 => "pct50",
        53..=57 => "pct55",
        58..=61 => "pct60",
        62..=63 => "pct62",
        64..=67 => "pct65",
        68..=72 => "pct70",
        73..=77 => "pct75",
        78..=82 => "pct80",
        83..=86 => "pct85",
        87..=88 => "pct87",
        89..=92 => "pct90",
        93..=98 => "pct95",
        _ => "solid",
    }
}

/// Reads a table's shading words: its strength, the pattern's color and the fill's.
fn shade_word(shade: &mut Option<Shade>, what: &str, value: i32, color: Ink) {
    let s = shade.get_or_insert(Shade::fill(Ink::Auto));
    match what {
        "strength" => s.pattern = shading(value),
        "front" => s.color = color,
        _ => s.fill = color,
    }
}

impl Reader {
    fn new() -> Reader {
        let state = State {
            dest: Dest::Body,
            end: End::Nothing,
            chars: Chars { size: Some(24), ..Chars::default() },
            para: Para { widow_control: Some(false), ..Para::default() },
            style: 0,
            char_style: None,
            font: 0,
            in_table: false,
            depth: 1,
            script: Script::Latin,
            rtl_run: false,
            fallback: 1,
        };
        // The space between two paragraphs adds up unless the file says otherwise.
        let mut doc = Doc { compat: "<w:doNotUseHTMLParagraphAutoSpacing/>".into(), ..Doc::default() };
        doc.default_chars = Chars { size: Some(24), size_complex: Some(24), ..Chars::default() };
        doc.default_para = Para { widow_control: Some(false), ..Para::default() };
        Reader {
            doc,
            media: Media::new(Package::new(MAIN)),
            states: Vec::new(),
            state,
            beyond: 0,
            stories: vec![Story::default()],
            optional: false,
            leave: 0,
            bytes: Vec::new(),
            text: String::new(),
            high: None,
            kept: Vec::new(),
            page: encoding_rs::WINDOWS_1252,
            default_font: 0,
            fonts: HashMap::new(),
            font_now: 0,
            colors: Vec::new(),
            color: [None; 3],
            authors: Vec::new(),
            styles: HashMap::new(),
            char_styles: HashMap::new(),
            all_styles: Vec::new(),
            style_now: None,
            definitions: HashMap::new(),
            definition: Definition::default(),
            level: Level::default(),
            level_numbers: false,
            list_id: 0,
            list: List::default(),
            list_level: None,
            lists: HashMap::new(),
            list_text: Vec::new(),
            row: RowDef::default(),
            line: Line::None,
            tab: Tab { kind: "left", at: 0, leader: "none" },
            section: Section { left: 1800, right: 1800, ..Section::default() },
            column: 0,
            even_and_odd: false,
            fields: Vec::new(),
            picts: Vec::new(),
            shapes: Vec::new(),
            prop: String::new(),
            comment: Comment::default(),
            comment_ref: None,
            comment_names: HashMap::new(),
            comment_events: Vec::new(),
            bookmarks: HashMap::new(),
            old_box: [0; 4],
            math: Vec::new(),
            math_open: Vec::new(),
            math_style: "",
            note_chars: Chars::default(),
        }
    }

    fn read(&mut self, data: &[u8]) {
        for token in Tokens::new(data) {
            match token {
                Token::Open => {
                    self.flush();
                    self.leave = 0;
                    self.optional = false;
                    if self.states.len() >= DEEPEST {
                        self.beyond += 1;
                        continue;
                    }
                    self.states.push(self.state.clone());
                    self.state.end = End::Nothing;
                    if self.state.dest == Dest::Fonts {
                        self.state.end = End::Font;
                    } else if self.state.dest == Dest::Styles {
                        self.state.end = End::Style;
                        self.style_now = Some(StyleIn {
                            number: 0,
                            kind: StyleKind::Paragraph,
                            base: None,
                            next: None,
                            para: Para::default(),
                            chars: Chars::default(),
                            id: String::new(),
                        });
                        self.plain();
                        self.state.para = Para { widow_control: Some(false), ..Para::default() };
                        self.state.dest = Dest::Kept;
                        self.kept.push(String::new());
                    }
                }
                Token::Close => {
                    self.flush();
                    self.leave = 0;
                    self.optional = false;
                    if self.beyond > 0 {
                        self.beyond -= 1;
                        continue;
                    }
                    let end = self.state.end;
                    self.end(end);
                    match self.states.pop() {
                        Some(state) => self.state = state,
                        None => break,
                    }
                    // What comes after the last brace isn't the document's.
                    if self.states.is_empty() {
                        break;
                    }
                }
                Token::Optional => self.optional = true,
                Token::Word(name, value) => {
                    if self.leave > 0 && !matches!(name, "u" | "uc") {
                        self.leave -= 1;
                        continue;
                    }
                    self.word(name, value);
                }
                Token::Byte(b) => {
                    if self.leave > 0 {
                        self.leave -= 1;
                    } else if self.state.dest != Dest::Skip {
                        // Not read yet: a character can take two.
                        self.high = None;
                        self.bytes.push(b);
                    }
                }
                Token::Text(mut t) => {
                    let skip = self.leave.min(t.len());
                    self.leave -= skip;
                    t = &t[skip..];
                    match self.state.dest {
                        Dest::Skip | Dest::Shape => {}
                        Dest::Picture => self.hex(t),
                        _ if t.is_empty() => {}
                        _ => {
                            self.high = None;
                            self.bytes.extend_from_slice(t);
                        }
                    }
                }
                Token::Binary(b) => {
                    if let (Dest::Picture, Some(p)) = (self.state.dest, self.picts.last_mut()) {
                        p.data.extend_from_slice(b);
                    }
                }
            }
        }
        // A file cut short.
        while !self.states.is_empty() {
            self.flush();
            let end = self.state.end;
            self.end(end);
            if let Some(state) = self.states.pop() {
                self.state = state;
            }
        }
    }

    fn hex(&mut self, text: &[u8]) {
        let Some(p) = self.picts.last_mut() else { return };
        for c in text {
            let Some(d) = (*c as char).to_digit(16) else { continue };
            match p.half.take() {
                Some(high) => p.data.push(high << 4 | d as u8),
                None => p.half = Some(d as u8),
            }
        }
    }

    // ── Text

    /// A half of a character, or the end of any that waits for its other half.
    fn unicode(&mut self, unit: Option<u16>) {
        self.decode();
        match (self.high.take(), unit) {
            (Some(high), Some(low)) if (0xDC00..0xE000).contains(&low) => {
                self.text.extend(char::decode_utf16([high, low]).flatten());
            }
            (_, Some(unit)) if (0xD800..0xDC00).contains(&unit) => self.high = Some(unit),
            (_, Some(unit)) => self.text.extend(char::from_u32(unit as u32)),
            (_, None) => {}
        }
    }

    fn is_symbol(&self) -> bool {
        self.fonts.get(&self.state.font).is_some_and(|f| f.charset == Some(2))
    }

    /// Reads the bytes there are in the font's code page.
    fn decode(&mut self) {
        if self.bytes.is_empty() {
            return;
        }
        let bytes = std::mem::take(&mut self.bytes);
        if self.state.dest == Dest::Body && self.is_symbol() {
            // Symbols have a place of their own in Unicode, where Word keeps them too.
            self.text.extend(bytes.iter().filter_map(|b| if *b < 0x20 { None } else { char::from_u32(0xF000 + *b as u32) }));
            return;
        }
        let font = self.fonts.get(if self.state.dest == Dest::Fonts { &self.font_now } else { &self.state.font });
        // A Western font in an East Asian document: what it doesn't have is in the document's own code page.
        let own = font.filter(|f| f.page.is_some() || self.page.is_single_byte() || f.charset != Some(0));
        let own = own.and_then(|f| f.page.and_then(code_page).or_else(|| charset_page(f.charset?)));
        self.text.push_str(&own.unwrap_or(self.page).decode_without_bom_handling(&bytes).0);
    }

    /// Puts the text read so far where it goes.
    fn flush(&mut self) {
        self.unicode(None);
        if self.text.is_empty() {
            return;
        }
        let text = std::mem::take(&mut self.text);
        match self.state.dest {
            Dest::Body => {
                let chars = self.chars();
                self.push(Inline::Text(chars, text));
            }
            Dest::ListText => {
                let chars = self.chars();
                self.list_text.push(Inline::Text(chars, text));
            }
            Dest::Kept => {
                if let Some(k) = self.kept.last_mut() {
                    // Nothing kept is long: a name, a code, a property.
                    if k.len() < 1 << 20 {
                        k.push_str(&text);
                    }
                }
            }
            Dest::Fonts => {
                let mut parts = text.split(';');
                let f = self.fonts.entry(self.font_now).or_default();
                f.font.name.push_str(parts.next().unwrap_or(""));
            }
            Dest::Colors => {
                for _ in text.matches(';') {
                    let color = match self.color {
                        [None, None, None] => Ink::Auto,
                        [r, g, b] => Ink::Rgb(r.unwrap_or(0), g.unwrap_or(0), b.unwrap_or(0)),
                    };
                    self.colors.push(color);
                    self.color = [None; 3];
                }
            }
            Dest::Authors => self.authors.extend(text.split_terminator(';').map(|a| a.trim().to_string())),
            Dest::LevelText => self.level_text(&text),
            Dest::Math => {
                // Only a run has text of its own.
                if let Some(m) = self.math.last_mut().filter(|_| self.math_open.last().is_some_and(|e| e == "r") && !text.trim().is_empty())
                {
                    let style = self.math_style;
                    if !style.is_empty() {
                        m.push_str(&format!("<m:rPr><m:sty m:val=\"{style}\"/></m:rPr>"));
                    }
                    m.push_str(&format!("<m:t xml:space=\"preserve\">{}</m:t>", escape(&text)));
                }
            }
            Dest::Skip | Dest::Picture | Dest::Lists | Dest::Overrides | Dest::Shape | Dest::Styles => {}
        }
    }

    fn story(&mut self) -> &mut Story {
        if self.stories.is_empty() {
            self.stories.push(Story::default());
        }
        let last = self.stories.len() - 1;
        &mut self.stories[last]
    }

    fn push(&mut self, i: Inline) {
        // A paragraph's number for older programs, when there's no list to work it out from.
        if self.state.dest == Dest::Body && !self.list_text.is_empty() {
            let number = std::mem::take(&mut self.list_text);
            if self.state.para.list.is_none() {
                self.story().content.extend(number);
            }
        }
        let content = &mut self.story().content;
        if let (Some(Inline::Text(last, before)), Inline::Text(chars, text)) = (content.last_mut(), &i) {
            if last == chars {
                before.push_str(text);
                return;
            }
        }
        content.push(i);
    }

    fn style_of(&self, number: u32) -> Option<&StyleIn> {
        self.styles.get(&number).map(|i| &self.all_styles[*i])
    }

    /// The run's formatting now, as what differs from its styles'.
    fn chars(&self) -> Chars {
        let mut now = self.state.chars.clone();
        now.font = self.font_name(self.state.font).or(now.font);
        if self.state.rtl_run {
            now.rtl = Some(true);
            // The words for this text's look are the usual ones.
            (now.font_complex, now.size_complex) = (now.font.clone().or(now.font_complex), now.size.or(now.size_complex));
            (now.bold_complex, now.italic_complex) = (now.bold.or(now.bold_complex), now.italic.or(now.italic_complex));
        }
        let mut style = self.style_of(self.state.style).map_or_else(|| self.doc.default_chars.clone(), |s| s.chars.clone());
        if let Some(own) = self.state.char_style.and_then(|n| self.char_styles.get(&n)).map(|i| &self.all_styles[*i]) {
            style = chars_over(&own.chars, &style);
            now.style = Some(own.id.clone());
        }
        chars_against(&now, &style)
    }

    fn font_name(&self, number: i32) -> Option<String> {
        self.fonts.get(&number).map(|f| f.font.name.trim().to_string()).filter(|n| !n.is_empty())
    }

    fn color(&self, i: i32) -> Ink {
        usize::try_from(i).ok().and_then(|i| self.colors.get(i)).copied().unwrap_or(Ink::Auto)
    }

    fn author(&self, i: i32) -> String {
        usize::try_from(i).ok().and_then(|i| self.authors.get(i)).cloned().unwrap_or_else(|| "Unknown".into())
    }

    // ── Paragraphs and tables

    fn paragraph(&mut self) -> Paragraph {
        self.flush();
        if !self.list_text.is_empty() && self.state.para.list.is_none() {
            let number = std::mem::take(&mut self.list_text);
            self.story().content.extend(number);
        }
        self.list_text.clear();
        let mut mark = self.chars();
        mark.style = None;
        let none = Para { widow_control: Some(false), ..Para::default() };
        let style = self.style_of(self.state.style);
        let mut para = para_against(&self.state.para, style.map_or(&none, |s| &s.para));
        para.style = style.map(|s| s.id.clone()).filter(|_| self.state.style != 0);
        let story = self.story();
        story.ended += 1;
        Paragraph { para, mark, content: std::mem::take(&mut story.content), section: None }
    }

    fn end_paragraph(&mut self) {
        let depth = if self.state.in_table { self.state.depth.clamp(1, 12) } else { 0 };
        let mut p = self.paragraph();
        let story = self.story();
        table::settle(&mut story.tables, &mut story.out, depth);
        match story.tables.last_mut() {
            Some(t) => {
                p.para.frame = None;
                t.blocks.push(Block::Paragraph(p));
            }
            None => story.out.push(Block::Paragraph(p)),
        }
    }

    fn end_cell(&mut self, nested: bool) {
        let depth = if nested { self.state.depth.clamp(2, 12) } else { 1 };
        // The mark of a cell ends the paragraph in it.
        let (was, was_depth) = (self.state.in_table, self.state.depth);
        (self.state.in_table, self.state.depth) = (true, depth);
        self.end_paragraph();
        (self.state.in_table, self.state.depth) = (was, was_depth);
        if let Some(t) = self.story().tables.last_mut() {
            // Most cells have one paragraph, and room for four is a lot in a long table.
            let mut cell = std::mem::take(&mut t.blocks);
            cell.shrink_to_fit();
            t.cells.push(cell);
        }
    }

    fn end_row(&mut self, nested: bool) {
        self.flush();
        let row = self.row.clone();
        let depth = if nested { self.state.depth.clamp(2, 12) } else { 1 };
        let story = self.story();
        // Text after the last cell, which some programs don't end.
        story.content.clear();
        if story.tables.len() < depth {
            return;
        }
        table::settle(&mut story.tables, &mut story.out, depth);
        if let Some(t) = story.tables.last_mut() {
            t.blocks.clear();
            let cells = std::mem::take(&mut t.cells);
            if !cells.is_empty() {
                t.rows.push((row, cells));
            }
        }
    }

    /// The blocks of the story that's ending.
    fn end_story(&mut self) -> Vec<Block> {
        self.flush();
        if !self.story().content.is_empty() || self.story().ended == 0 {
            self.end_paragraph();
        }
        let mut story = self.stories.pop().unwrap_or_default();
        table::settle(&mut story.tables, &mut story.out, 0);
        story.out
    }

    fn start_story(&mut self, end: End, note: Option<bool>) {
        if self.stories.len() >= STORIES {
            self.state.dest = Dest::Skip;
            return;
        }
        self.stories.push(Story { note, ..Story::default() });
        self.state.dest = Dest::Body;
        self.state.end = end;
        self.state.in_table = false;
        self.state.depth = 1;
    }

    fn end_section(&mut self) {
        self.flush();
        if !self.story().content.is_empty() || self.story().ended == 0 {
            self.end_paragraph();
        }
        let story = self.story();
        table::settle(&mut story.tables, &mut story.out, 0);
        let section = self.section.clone();
        let out = &mut self.story().out;
        // A section ends with a paragraph of its own if it can't with its last one.
        if !matches!(out.last(), Some(Block::Paragraph(p)) if p.section.is_none()) {
            out.push(Block::Paragraph(Paragraph::default()));
        }
        if let Some(Block::Paragraph(p)) = out.last_mut() {
            p.section = Some(Box::new(section));
        }
        self.section.headers.clear();
        self.section.footers.clear();
    }

    // ── Groups' ends

    fn end(&mut self, end: End) {
        let mut kept = || self.kept.pop().unwrap_or_default();
        match end {
            End::Nothing => {}
            End::Title => self.doc.title = Some(kept()).filter(|t| !t.trim().is_empty()),
            End::Author => self.doc.author = Some(kept()).filter(|t| !t.trim().is_empty()),
            End::Font => {
                let f = self.fonts.entry(self.font_now).or_default();
                f.font.symbol = f.charset == Some(2);
            }
            End::OtherFont => {
                let name = kept();
                self.fonts.entry(self.font_now).or_default().font.other = Some(name.trim().to_string()).filter(|n| !n.is_empty());
            }
            End::BookmarkFrom => {
                let name = kept();
                let id = self.bookmarks.len() as u32;
                if !self.bookmarks.contains_key(&name) && !name.is_empty() {
                    self.bookmarks.insert(name.clone(), id);
                    self.push(Inline::BookmarkStart(id, name));
                }
            }
            End::BookmarkTo => {
                let name = kept();
                // Taken, so that a second end is left out.
                if let Some(id) = self.bookmarks.get_mut(&name).filter(|id| **id != u32::MAX) {
                    let id = std::mem::replace(id, u32::MAX);
                    self.push(Inline::BookmarkEnd(id));
                }
            }
            End::FieldCode => {
                let code = kept();
                if let Some(f) = self.fields.last_mut() {
                    f.code.push_str(&code);
                }
            }
            End::Choice => {
                let choice = kept();
                if let Some(f) = self.fields.last_mut() {
                    f.form.choices.push(choice);
                }
            }
            End::Field => self.end_field(),
            End::Header(header, which) => {
                let blocks = self.end_story();
                let all = if header { &mut self.section.headers } else { &mut self.section.footers };
                all.retain(|(w, _)| *w != which);
                all.push((which, blocks));
            }
            End::Note(end_note) => {
                let blocks = self.end_story();
                let chars = std::mem::take(&mut self.note_chars);
                let all = if end_note { &mut self.doc.endnotes } else { &mut self.doc.footnotes };
                all.push(Note { blocks });
                let n = all.len() - 1;
                self.push(if end_note { Inline::Endnote(chars, n, None) } else { Inline::Footnote(chars, n, None) });
            }
            End::Comment => {
                let blocks = self.end_story();
                let comment = Comment { blocks, ..std::mem::take(&mut self.comment) };
                let n = self.doc.comments.len();
                self.doc.comments.push(comment);
                if let Some(name) = self.comment_ref.take() {
                    self.comment_names.insert(name, n);
                }
                self.push(Inline::CommentEnd(n));
            }
            End::CommentInitials => self.comment.initials = kept(),
            End::CommentAuthor => self.comment.author = kept(),
            End::CommentDate => self.comment.date = kept().trim().parse::<i64>().ok().and_then(|d| date(d as u32)),
            End::CommentRef => self.comment_ref = Some(kept()),
            End::CommentFrom => {
                // Which comment it is isn't known until that comes, so its name's place is kept.
                let name = kept();
                let i = self.comment_events.len();
                self.comment_events.push(name);
                self.push(Inline::CommentStart(usize::MAX - i));
            }
            End::CommentTo => _ = kept(),
            End::Picture => {
                let Some(p) = self.picts.pop() else { return };
                if let Some(s) = self.shapes.last_mut().filter(|_| !self.prop.is_empty()) {
                    s.pictures.push((self.prop.clone(), p));
                } else if let Some(d) = self.media.picture(&p) {
                    let chars = self.states.last().map(|_| self.chars()).unwrap_or_default();
                    self.push(Inline::Drawing(chars, Box::new(d)));
                }
            }
            End::PropName => self.prop = kept().trim().to_string(),
            End::PropValue => {
                let value = kept();
                let name = std::mem::take(&mut self.prop);
                if let Some(s) = self.shapes.last_mut().filter(|s| s.props.len() < 1000) {
                    s.props.push((name, value));
                }
            }
            End::ShapeText => {
                let blocks = self.end_story();
                if let Some(s) = self.shapes.last_mut() {
                    s.text = Some(blocks);
                }
            }
            End::Shape | End::Group => {
                let Some(s) = self.shapes.pop() else { return };
                if let Some(group) = self.shapes.last_mut().and_then(|g| g.group.as_mut()) {
                    group.push(s);
                } else if let Some(d) = s.drawing(&mut self.media) {
                    self.push(Inline::Drawing(Chars::default(), Box::new(d)));
                }
            }
            End::Background => {
                // A shape as large as the page, of which only its color counts.
                if let Some(Inline::Drawing(_, d)) = self.story().content.pop() {
                    self.doc.background = d.fill();
                }
            }
            End::OldBox => {
                let blocks = self.end_story();
                let [x, y, w, h] = self.old_box.map(|v| v as i64 * 635);
                let anchor = Anchor {
                    h_from: "column",
                    v_from: "paragraph",
                    h: Place::At(x),
                    v: Place::At(y),
                    wrap: Wrap::None,
                    behind: false,
                    distance: [0; 4],
                    order: 1,
                    in_cell: true,
                    overlap: true,
                };
                let shape = Shape {
                    geometry: "<a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>".into(),
                    look: "<a:noFill/><a:ln><a:noFill/></a:ln>".into(),
                    text: Some(blocks),
                    ..Shape::default()
                };
                let (name, description) = Default::default();
                let d = Drawing { width: w, height: h, anchor: Some(anchor), name, description, link: None, content: Shown::Shape(shape) };
                self.push(Inline::Drawing(Chars::default(), Box::new(d)));
            }
            End::List => {
                self.definitions.insert(self.list_id, self.doc.definitions.len());
                self.doc.definitions.push(std::mem::take(&mut self.definition));
            }
            End::Level => {
                self.level.para = Para {
                    left: self.state.para.left,
                    first: self.state.para.first,
                    tabs: self.state.para.tabs.clone(),
                    ..Para::default()
                };
                let c = &self.state.chars;
                self.level.chars =
                    Chars { font: self.font_name(self.state.font).filter(|_| self.state.font != self.default_font), ..c.clone() };
                let level = std::mem::take(&mut self.level);
                match &mut self.list_level {
                    Some((_, own, _)) => *own = Some(level),
                    None if self.definition.levels.len() < 9 => self.definition.levels.push(level),
                    None => {}
                }
            }
            End::OverrideLevel => {
                if let Some((n, own, start)) = self.list_level.take() {
                    self.list.levels.extend(own.map(|l| (n, l)));
                    self.list.starts.extend(start.map(|s| (n, s)));
                }
            }
            End::Override => {
                let mut list = std::mem::take(&mut self.list);
                if let Some(d) = self.definitions.get(&self.list_id) {
                    list.definition = *d;
                    self.doc.lists.push(list);
                    self.lists.insert(self.level.start as i32, self.doc.lists.len() as u32);
                }
                self.level = Level::default();
            }
            End::Style => self.end_style(),
            End::Math => {
                let Some(m) = self.math.pop() else { return };
                // One in the group for a paragraph's equations is part of that.
                match self.math.last_mut() {
                    Some(outer) => outer.push_str(&format!("<m:oMath>{m}</m:oMath>")),
                    None if m.starts_with("<m:oMath>") => self.push(Inline::Math(m)),
                    None if m.is_empty() => {}
                    None => self.push(Inline::Math(format!("<m:oMath>{m}</m:oMath>"))),
                }
            }
            End::MathElement => {
                if let (Some(name), Some(m)) = (self.math_open.pop(), self.math.last_mut()) {
                    m.push_str(&format!("</m:{name}>"));
                }
            }
            End::MathValue => {
                let value = kept();
                if let (Some(name), Some(m)) = (self.math_open.pop(), self.math.last_mut()) {
                    m.push_str(&format!("<m:{name} m:val=\"{}\"/>", escape(value.trim())));
                }
            }
        }
    }

    fn end_style(&mut self) {
        let name = self.kept.pop().unwrap_or_default();
        let Some(mut style) = self.style_now.take() else { return };
        // Table styles' looks are in the tables too. Word has no more than this many styles.
        if style.kind == StyleKind::Table || self.doc.styles.len() >= 4096 {
            return;
        }
        let name = name.trim().trim_end_matches(';').split(',').next().unwrap_or("").trim().to_string();
        let mut name = if name.is_empty() { format!("Style {}", style.number) } else { name };
        // Word's own names are in small letters.
        let lower = name.to_lowercase();
        if ["heading ", "toc ", "index "]
            .iter()
            .any(|p| lower.strip_prefix(p).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit()))
        {
            name = lower;
        }
        while self.doc.styles.iter().any(|s| s.name.eq_ignore_ascii_case(&name)) {
            name.push_str(" 1");
        }
        style.id = style_id(&name, |id| self.doc.styles.iter().any(|s| s.id.eq_ignore_ascii_case(id)));
        style.para = self.state.para.clone();
        style.chars = self.state.chars.clone();
        let character = style.kind == StyleKind::Character;
        // Unless it was named, the font is only the default.
        style.chars.font = self.font_name(self.state.font).filter(|_| !character || self.state.font != self.default_font);
        if character {
            style.chars.size = style.chars.size.filter(|s| Some(*s) != self.doc.default_chars.size);
        }
        let map = if character { &self.char_styles } else { &self.styles };
        let base = style.base.and_then(|b| map.get(&b)).map(|i| &self.all_styles[*i]);
        let default = Para { widow_control: Some(false), ..Para::default() };
        let (base_para, base_chars) = match base {
            Some(b) => (&b.para, &b.chars),
            None if character => (&default, &Chars::default()),
            None => (&default, &self.doc.default_chars),
        };
        let out = Style {
            kind: style.kind,
            id: style.id.clone(),
            name,
            based_on: base.map(|b| b.id.clone()),
            next: None,
            default: style.number == 0 && !character,
            hidden: false,
            para: if character { Para::default() } else { para_against(&style.para, base_para) },
            chars: if character { style.chars.clone() } else { chars_against(&style.chars, base_chars) },
        };
        self.doc.styles.push(out);
        let map = if character { &mut self.char_styles } else { &mut self.styles };
        map.insert(style.number, self.all_styles.len());
        self.all_styles.push(style);
    }

    fn end_field(&mut self) {
        self.flush();
        let Some(f) = self.fields.pop() else { return };
        if self.stories.len() != f.story {
            return;
        }
        let kind = kind(&f.code);
        // A form's box or list has no text of its own.
        let now = f.form.result.unwrap_or(f.form.default);
        let form = match f.code.trim() {
            c if c.starts_with("FORMCHECKBOX") => Some(if now == 1 { "☒".into() } else { "☐".into() }),
            c if c.starts_with("FORMDROPDOWN") => usize::try_from(now).ok().and_then(|i| f.form.choices.get(i)).cloned(),
            _ => None,
        };
        if let Some(form) = form {
            return self.push(Inline::Text(f.chars, form));
        }
        let Some((ended, at)) = f.shown else {
            // Nothing shown yet. Word works it out.
            if kind == Field::Kept {
                self.push(Inline::Field(f.chars, f.code, Vec::new()));
            }
            return;
        };
        let story = self.story();
        if story.ended == ended && at <= story.content.len() {
            let shown = story.content.split_off(at);
            match kind {
                Field::Shown => story.content.extend(shown),
                Field::Kept => story.content.push(Inline::Field(f.chars, f.code, shown)),
                Field::Link => {
                    let mut link = link(&f.code);
                    if let Inline::Link { content, .. } = &mut link {
                        *content = shown;
                    }
                    story.content.push(link);
                }
            }
        }
        // One over several paragraphs, such as a table of contents, is left as what it shows.
    }

    // ── Words

    fn plain(&mut self) {
        let c = &mut self.state.chars;
        let (inserted, deleted) = (c.inserted.take(), c.deleted.take());
        *c = Chars { size: Some(24), inserted, deleted, ..Chars::default() };
        self.state.font = self.default_font;
        self.state.char_style = None;
        self.state.script = Script::Latin;
        self.state.rtl_run = false;
    }

    fn keep(&mut self, end: End) {
        self.state.dest = Dest::Kept;
        self.state.end = end;
        self.kept.push(String::new());
    }

    /// Words that say what the group is. Returns whether this was one.
    fn destination(&mut self, name: &str) -> bool {
        match name {
            "fonttbl" => self.state.dest = Dest::Fonts,
            "falt" => self.keep(End::OtherFont),
            "colortbl" => self.state.dest = Dest::Colors,
            "stylesheet" => self.state.dest = Dest::Styles,
            "revtbl" => self.state.dest = Dest::Authors,
            "listtable" => self.state.dest = Dest::Lists,
            "list" if self.state.dest == Dest::Lists => {
                self.definition = Definition::default();
                self.list_level = None;
                self.state.end = End::List;
            }
            "listlevel" => {
                self.plain();
                self.state.para = Para::default();
                self.state.chars.size = None;
                self.state.end = End::Level;
                self.level = Level { start: 1, format: "decimal", ..Level::default() };
            }
            "leveltext" => {
                self.state.dest = Dest::LevelText;
                self.level_numbers = false;
            }
            "levelnumbers" => self.state.dest = Dest::Skip,
            "listname" | "liststylename" | "listpicture" => self.state.dest = Dest::Skip,
            "listoverridetable" => self.state.dest = Dest::Overrides,
            "listoverride" => {
                self.state.end = End::Override;
                (self.list_id, self.level.start) = (0, 0);
            }
            "lfolevel" => {
                self.list_level = Some((self.list.levels.len().max(self.list.starts.len()) as u8, None, None));
                self.state.end = End::OverrideLevel;
            }
            // Every paragraph and run says these again.
            "defchp" | "defpap" => self.state.dest = Dest::Skip,
            "info" => {}
            "title" => self.keep(End::Title),
            "author" => self.keep(End::Author),
            "pntext" | "listtext" => {
                self.state.dest = Dest::ListText;
                self.list_text.clear();
            }
            "field" => {
                let (chars, story) = (self.chars(), self.stories.len());
                self.fields.push(FieldIn { code: String::new(), chars, shown: None, story, form: Form::default() });
                self.state.end = End::Field;
            }
            "fldinst" => self.keep(End::FieldCode),
            "formfield" => self.state.dest = Dest::Shape,
            "ffl" => self.keep(End::Choice),
            "ffname" | "ffhelptext" | "ffstattext" | "ffformat" | "ffentrymcr" | "ffexitmcr" => self.state.dest = Dest::Skip,
            "fldrslt" => {
                let (ended, at) = (self.story().ended, self.story().content.len());
                if let Some(f) = self.fields.last_mut() {
                    f.shown = Some((ended, at));
                }
                self.state.dest = Dest::Body;
            }
            "bkmkstart" => self.keep(End::BookmarkFrom),
            "bkmkend" => self.keep(End::BookmarkTo),
            "header" | "headerr" => self.start_story(End::Header(true, Which::Default), None),
            "headerl" => self.start_story(End::Header(true, Which::Even), None),
            "headerf" => self.start_story(End::Header(true, Which::First), None),
            "footer" | "footerr" => self.start_story(End::Header(false, Which::Default), None),
            "footerl" => self.start_story(End::Header(false, Which::Even), None),
            "footerf" => self.start_story(End::Header(false, Which::First), None),
            "footnote" => {
                self.note_chars = self.chars();
                self.start_story(End::Note(false), Some(false));
            }
            "atnid" => self.keep(End::CommentInitials),
            "atnauthor" => self.keep(End::CommentAuthor),
            "atndate" => self.keep(End::CommentDate),
            "atnref" => self.keep(End::CommentRef),
            "atrfstart" => self.keep(End::CommentFrom),
            "atrfend" => self.keep(End::CommentTo),
            "annotation" => self.start_story(End::Comment, None),
            "pict" => {
                self.state.dest = Dest::Picture;
                self.state.end = End::Picture;
                self.picts.push(Pict::default());
            }
            "shppict" | "mmath" => {}
            // The equation again, for programs that don't know them.
            "mmathPict" => self.state.dest = Dest::Skip,
            "moMathPara" | "moMath" => {
                self.math.push(String::new());
                self.state.dest = Dest::Math;
                self.state.end = End::Math;
            }
            // The same again for older programs.
            "nonshppict" | "shprslt" | "result" if name != "result" => self.state.dest = Dest::Skip,
            "shp" | "shpgrp" if self.shapes.len() < 32 => {
                self.prop.clear();
                self.shapes.push(ShapeIn { group: (name == "shpgrp").then(Vec::new), wrap: 3, ..ShapeIn::default() });
                self.state.dest = Dest::Shape;
                self.state.end = if name == "shp" { End::Shape } else { End::Group };
            }
            "background" => self.state.end = End::Background,
            "shpinst" => self.state.dest = Dest::Shape,
            "sp" => {}
            "sn" => self.keep(End::PropName),
            "sv" => self.keep(End::PropValue),
            "shptxt" => {
                self.plain();
                self.state.para = Para::default();
                self.start_story(End::ShapeText, None);
            }
            "do" => self.state.dest = Dest::Shape,
            "dptxbxtext" => self.start_story(End::OldBox, None),
            "ud" => self.state.dest = self.states.iter().rev().map(|s| s.dest).find(|d| *d != Dest::Skip).unwrap_or(Dest::Body),
            // Its first group is for programs that don't know Unicode.
            "upr" => self.state.dest = Dest::Skip,
            "object" => {}
            "objdata" | "objclass" | "objname" | "objalias" | "objsect" | "filetbl" | "rsidtbl" | "generator" | "xmlnstbl"
            | "themedata" | "colorschememapping" | "latentstyles" | "datastore" | "mmathPr" | "pgptbl" | "template" | "operator"
            | "keywords" | "comment" | "subject" | "doccomm" | "company" | "manager" | "category" | "hlinkbase" | "creatim" | "revtim"
            | "printim" | "buptim" | "userprops" | "docvar" | "ftnsep" | "ftnsepc" | "ftncn" | "aftnsep" | "aftnsepc" | "aftncn" | "tc"
            | "xe" | "rxe" | "txe" | "pnseclvl" | "pn" | "nonesttables" | "panose" | "fontemb" | "fontfile" | "fname" | "ffdeftext"
            | "blipuid" | "picprop" | "atnicn" | "atnparent" | "bkmkpub" | "wgrffmtfilter" | "passwordhash" | "private" | "oldpprops"
            | "oldcprops" | "oldtprops" | "oldsprops" | "factoidname" | "hsv" | "keycode" | "datafield" | "protusertbl"
            | "writereservhash" | "xform" | "xmlopen" | "xmlclose" | "xmlattrname" | "xmlattrvalue" | "staticval" | "propname"
            | "linkval" => {
                self.state.dest = Dest::Skip;
            }
            _ => return false,
        }
        true
    }

    fn word(&mut self, name: &str, value: Option<i32>) {
        let optional = std::mem::take(&mut self.optional);
        if self.state.dest == Dest::Skip && name != "ud" {
            return;
        }
        let n = value.unwrap_or(0);
        let yes = value != Some(0);
        if name == "u" {
            self.leave = self.state.fallback;
            self.unicode(Some(n as u16));
            return;
        }
        if let Some((_, c)) = CHARACTERS.iter().find(|c| c.0 == name) {
            self.unicode(None);
            self.text.push_str(c);
            return;
        }
        self.flush();
        if self.destination(name) {
            return;
        }
        // What's optional is skipped, unless it's a word that's known anyway.
        if optional && !self.format_word(name, value, n, yes) {
            self.state.dest = Dest::Skip;
        }
        if optional {
            return;
        }
        let dest = self.state.dest;
        match dest {
            Dest::Picture => return self.picture_word(name, n),
            Dest::Math => return self.math_word(name, n),
            Dest::Shape => return self.shape_word(name, n),
            Dest::Fonts => return self.font_word(name, n),
            Dest::Colors => {
                let i = ["red", "green", "blue"].iter().position(|c| *c == name);
                if let Some(i) = i {
                    self.color[i] = Some(n.clamp(0, 255) as u8);
                }
                return;
            }
            Dest::Lists | Dest::Overrides if self.list_word(name, n) => return,
            _ => {}
        }
        if let Some(style) = &mut self.style_now {
            match name {
                "s" => style.number = n.max(0) as u32,
                "cs" => (style.number, style.kind) = (n.max(0) as u32, StyleKind::Character),
                "ds" | "ts" => style.kind = StyleKind::Table,
                "sbasedon" => style.base = Some(n.max(0) as u32),
                "snext" => style.next = Some(n.max(0) as u32),
                _ => {
                    self.format_word(name, value, n, yes);
                }
            }
            return;
        }
        if self.format_word(name, value, n, yes) || self.row_word(name, n) || self.section_word(name, n) {
            return;
        }
        match name {
            "par" => self.end_paragraph(),
            "sect" => self.end_section(),
            "page" => {
                let c = self.chars();
                self.push(Inline::PageBreak(c));
            }
            "column" => {
                let c = self.chars();
                self.push(Inline::ColumnBreak(c));
            }
            "cell" => self.end_cell(false),
            "nestcell" => self.end_cell(true),
            "row" => self.end_row(false),
            "nestrow" => self.end_row(true),
            "chftn" => {
                let c = self.chars();
                // In the text, the note's group that follows stands for its number.
                if let Some(end) = self.story().note {
                    self.push(Inline::NoteNumber(c, end));
                }
            }
            "ftnalt" => {
                if self.state.end == End::Note(false) {
                    self.state.end = End::Note(true);
                    self.story().note = Some(true);
                }
            }
            "chpgn" => self.simple_field("PAGE"),
            "sectnum" => self.simple_field("SECTION"),
            "chdate" => self.simple_field("DATE"),
            "chtime" => self.simple_field("TIME"),
            // The document's own settings.
            "ansicpg" => self.page = code_page(n).unwrap_or(self.page),
            "mac" => self.page = encoding_rs::MACINTOSH,
            "deff" => {
                self.default_font = n;
                self.state.font = n;
            }
            "uc" => self.state.fallback = n.clamp(0, 16) as usize,
            "deftab" => self.doc.default_tab = Some(n).filter(|t| *t > 0),
            "facingp" => self.even_and_odd = true,
            "margmirror" => self.doc.mirror_margins = true,
            "hyphauto" => self.doc.hyphenate = yes,
            "revisions" => self.doc.track_changes = true,
            "htmautsp" => self.doc.compat.clear(),
            _ => {}
        }
    }

    fn simple_field(&mut self, code: &str) {
        let c = self.chars();
        self.push(Inline::Field(c.clone(), code.into(), vec![Inline::Text(c, "1".into())]));
    }

    /// A word in an equation: `\\mf` for a fraction, `\\mnum` for its top.
    fn math_word(&mut self, name: &str, n: i32) {
        const ELEMENTS: &str =
            " acc accPr bar barPr box boxPr borderBox borderBoxPr d dPr e eqArr eqArrPr f fName fPr func funcPr groupChr \
             groupChrPr den deg lim limLow limLowPr limUpp limUppPr m mPr mr mc mcs mcPr nary naryPr num phant phantPr r rad radPr sPre \
             sPrePr sSub sSubPr sSubSup sSubSupPr sSup sSupPr sub sup ";
        const VALUES: &str =
            " chr begChr endChr sepChr pos vertJc type degHide subHide supHide limLoc grow shp count mcJc baseJc rSpRule rSp cGpRule \
             cGp plcHide hideTop hideBot hideLeft hideRight strikeH strikeV strikeBLTR strikeTLBR show zeroWid zeroAsc zeroDesc transp \
             opEmu noBreak diff maxDist objDist ";
        let Some(element) = name.strip_prefix('m') else { return };
        let is = |list: &str| list.split_whitespace().any(|e| e == element);
        // One to a group, and anything else says nothing here.
        let own = self.state.end == End::Nothing;
        match element {
            "sty" => self.math_style = ["p", "b", "i", "bi"].get(n as usize).copied().unwrap_or(""),
            "nor" => self.math_style = "p",
            "ctrlPr" | "oMathParaPr" | "argPr" => self.state.dest = Dest::Skip,
            _ if own && is(ELEMENTS) => {
                if element == "r" {
                    self.math_style = "";
                }
                if let Some(m) = self.math.last_mut() {
                    m.push_str(&format!("<m:{element}>"));
                }
                self.math_open.push(element.into());
                self.state.end = End::MathElement;
            }
            _ if own && is(VALUES) => {
                self.math_open.push(element.into());
                self.keep(End::MathValue);
            }
            _ => {}
        }
    }

    fn picture_word(&mut self, name: &str, n: i32) {
        let Some(p) = self.picts.last_mut() else { return };
        match name {
            "pngblip" | "jpegblip" => p.kind = "image",
            "emfblip" => p.kind = "emf",
            "wmetafile" => p.kind = "wmf",
            "dibitmap" => p.kind = "dib",
            "picw" => p.size.0 = n,
            "pich" => p.size.1 = n,
            "picwgoal" => p.goal.0 = n,
            "pichgoal" => p.goal.1 = n,
            "picscalex" => p.scale.0 = Some(n),
            "picscaley" => p.scale.1 = Some(n),
            "piccropl" => p.crop[0] = n,
            "piccropt" => p.crop[1] = n,
            "piccropr" => p.crop[2] = n,
            "piccropb" => p.crop[3] = n,
            _ => {}
        }
    }

    fn shape_word(&mut self, name: &str, n: i32) {
        match name {
            "dpx" => self.old_box[0] = n,
            "dpy" => self.old_box[1] = n,
            "dpxsize" => self.old_box[2] = n,
            "dpysize" => self.old_box[3] = n,
            "ffres" => _ = self.fields.last_mut().map(|f| f.form.result = Some(n).filter(|n| *n != 25)),
            "ffdefres" => _ = self.fields.last_mut().map(|f| f.form.default = n),
            _ => {}
        }
        let Some(s) = self.shapes.last_mut() else { return };
        match name {
            "shpleft" => s.rect.left = n,
            "shptop" => s.rect.top = n,
            "shpright" => s.rect.right = n,
            "shpbottom" => s.rect.bottom = n,
            "shpbxpage" => s.h_from = Some("page"),
            "shpbxmargin" => s.h_from = Some("margin"),
            "shpbxcolumn" => s.h_from = Some("column"),
            "shpbypage" => s.v_from = Some("page"),
            "shpbymargin" => s.v_from = Some("margin"),
            "shpbypara" => s.v_from = Some("paragraph"),
            "shpwr" => s.wrap = n,
            "shpwrk" => s.side = n,
            "shpfblwtxt" => s.behind = n != 0,
            "shpz" => s.order = n,
            _ => {}
        }
    }

    fn font_word(&mut self, name: &str, n: i32) {
        if name == "f" {
            self.font_now = n;
            self.fonts.insert(n, FontIn::default());
            return;
        }
        let f = self.fonts.entry(self.font_now).or_default();
        match name {
            "fcharset" => f.charset = Some(n),
            "cpg" => f.page = Some(n),
            "froman" => f.font.family = Some("roman"),
            "fswiss" => f.font.family = Some("swiss"),
            "fmodern" => f.font.family = Some("modern"),
            "fscript" => f.font.family = Some("script"),
            "fdecor" => f.font.family = Some("decorative"),
            "fprq" => f.font.fixed = n == 1,
            _ => {}
        }
    }

    fn list_word(&mut self, name: &str, n: i32) -> bool {
        match name {
            "listid" => self.list_id = n,
            "ls" if self.state.dest == Dest::Overrides => self.level.start = n.max(0) as u32,
            "levelnfc" | "levelnfcn" => self.level.format = crate::doc::lists::format(n.clamp(0, 255) as u8),
            "leveljc" | "leveljcn" => self.level.align = [None, Some("center"), Some("right")].get(n as usize).copied().flatten(),
            "levelfollow" => self.level.suffix = [None, Some("space"), Some("nothing")].get(n as usize).copied().flatten(),
            "levelstartat" => match &mut self.list_level {
                // In an override it's the level's own start, whether or not the rest of it follows.
                Some((_, _, start)) if self.state.end != End::Level => *start = Some(n.max(0) as u32),
                _ => self.level.start = n.max(0) as u32,
            },
            "levellegal" => self.level.legal = n != 0,
            "levelnorestart" => self.level.restart = (n != 0).then_some(0),
            "listoverridestartat" => {
                if let Some((_, _, start)) = &mut self.list_level {
                    start.get_or_insert(1);
                }
            }
            _ => return false,
        }
        true
    }

    /// What a level's number looks like: its length, then text with the levels' numbers as their places.
    fn level_text(&mut self, text: &str) {
        for c in text.chars() {
            match c {
                // The length comes first.
                c if !self.level_numbers && (c as u32) < 0x20 => self.level_numbers = true,
                '\0'..='\u{8}' => self.level.text.push_str(&format!("%{}", c as u8 + 1)),
                ';' => {}
                c => self.level.text.push(c),
            }
        }
    }

    /// Where the border that words are about now is kept.
    fn border_place(&mut self) -> Option<&mut Option<Border>> {
        let place = match self.line {
            Line::None => return None,
            Line::Char => &mut self.state.chars.border,
            Line::Para(i) => {
                let p = &mut self.state.para;
                [&mut p.top, &mut p.left_border, &mut p.bottom, &mut p.right_border, &mut p.between, &mut p.bar].into_iter().nth(i)?
            }
            Line::Cell(i) => self.row.cell_border(i)?,
            Line::Row(i) => self.row.border(i)?,
            Line::Page(i) => {
                let b = &mut self.section.borders;
                [&mut b.top, &mut b.left, &mut b.bottom, &mut b.right].into_iter().nth(i)?
            }
        };
        Some(place)
    }

    fn border(&mut self) -> Option<&mut Border> {
        let place = self.border_place()?;
        Some(place.get_or_insert(Border { style: "single", size: 4, space: 0, color: Ink::Auto, shadow: false }))
    }

    /// Words for borders, whatever they're around.
    fn border_word(&mut self, name: &str, n: i32) -> bool {
        const SIDES: [&str; 4] = ["t", "l", "b", "r"];
        let side = |prefix: &str| name.strip_prefix(prefix).and_then(|s| SIDES.iter().position(|x| *x == s));
        self.line = match name {
            "brdrbtw" => Line::Para(4),
            "brdrbar" => Line::Para(5),
            "chbrdr" => Line::Char,
            "trbrdrh" => Line::Row(4),
            "trbrdrv" => Line::Row(5),
            "cldglu" => Line::Cell(4),
            "cldgll" => Line::Cell(5),
            "box" => {
                let b = Border { style: "single", size: 4, space: 0, color: Ink::Auto, shadow: false };
                let p = &mut self.state.para;
                for side in [&mut p.top, &mut p.left_border, &mut p.bottom, &mut p.right_border] {
                    *side = Some(b);
                }
                Line::Para(0)
            }
            _ => {
                if let Some((_, style)) = BORDERS.iter().find(|b| b.0 == name) {
                    if let Some(b) = self.border() {
                        b.style = style;
                    }
                    return true;
                }
                match name {
                    // The table's own.
                    "brdrtbl" => _ = self.border_place().map(|b| *b = None),
                    // Twips, for eighths of a point.
                    "brdrw" => _ = self.border().map(|b| b.size = (n.clamp(0, 255) * 2 / 5) as u16),
                    "brsp" => _ = self.border().map(|b| b.space = (n.clamp(0, 620) / 20) as u16),
                    "brdrsh" => _ = self.border().map(|b| b.shadow = true),
                    "brdrcf" => {
                        let color = self.color(n);
                        _ = self.border().map(|b| b.color = color);
                    }
                    _ => {
                        let Some(line) = side("clbrdr")
                            .map(Line::Cell)
                            .or_else(|| side("trbrdr").map(Line::Row))
                            .or_else(|| side("pgbrdr").map(Line::Page))
                            .or_else(|| side("brdr").map(Line::Para))
                        else {
                            return false;
                        };
                        self.line = line;
                        // Named again, it starts over.
                        self.border();
                    }
                }
                return true;
            }
        };
        true
    }

    /// Words for how text and paragraphs look.
    fn format_word(&mut self, name: &str, value: Option<i32>, n: i32, yes: bool) -> bool {
        if self.border_word(name, n) {
            return true;
        }
        let on = Some(yes);
        if let Some((_, style)) = UNDERLINES.iter().find(|u| u.0 == name) {
            let color = self.state.chars.underline.as_ref().and_then(|u| u.color);
            self.state.chars.underline = Some(Underline { style: if yes { style } else { "none" }, color });
            return true;
        }
        let color = self.color(n);
        let script = self.state.script;
        let c = &mut self.state.chars;
        match name {
            "plain" => self.plain(),
            "f" => self.state.font = n,
            "af" => match script {
                Script::Asian => c.font_asian = self.fonts.get(&n).map(|f| f.font.name.clone()),
                Script::Complex => c.font_complex = self.fonts.get(&n).map(|f| f.font.name.clone()),
                Script::Latin => {}
            },
            "fs" => c.size = Some(n.clamp(2, 3276) as u16),
            "afs" if script == Script::Complex => c.size_complex = Some(n.clamp(2, 3276) as u16),
            "b" => c.bold = on,
            "ab" if script == Script::Complex => c.bold_complex = on,
            "i" => c.italic = on,
            "ai" if script == Script::Complex => c.italic_complex = on,
            "ulnone" => c.underline = None,
            "ulc" => {
                if let Some(u) = &mut c.underline {
                    u.color = Some(color);
                }
            }
            "strike" => c.strike = on,
            "striked" => c.double_strike = on,
            "caps" => c.caps = on,
            "scaps" => c.small_caps = on,
            "v" => c.hidden = on,
            "outl" => c.outline = on,
            "shad" => c.shadow = on,
            "embo" => c.emboss = on,
            "impr" => c.imprint = on,
            "noproof" => c.no_proof = on,
            "super" => c.vertical = Some(if yes { "superscript" } else { "baseline" }),
            "sub" => c.vertical = Some(if yes { "subscript" } else { "baseline" }),
            "nosupersub" => c.vertical = None,
            // Six half points unless it says.
            "up" => c.position = Some(value.unwrap_or(6)),
            "dn" => c.position = Some(-value.unwrap_or(6)),
            "cf" => c.color = Some(color).filter(|c| *c != Ink::Auto),
            "cb" | "chcbpat" => shade_word(&mut c.shade, "fill", n, color),
            "chcfpat" => shade_word(&mut c.shade, "front", n, color),
            "chshdng" => shade_word(&mut c.shade, "strength", n, color),
            "highlight" => c.highlight = Some(highlight(n.clamp(0, 255) as u8)).filter(|h| *h != "none"),
            "expnd" => c.spacing = Some(n.clamp(-1584, 1584) * 5),
            "expndtw" => c.spacing = Some(n),
            "kerning" => c.kern = Some(n.clamp(0, 3276) as u16),
            "charscalex" => c.scale = Some(n.clamp(1, 600) as u16),
            "accnone" => c.emphasis = None,
            "accdot" => c.emphasis = Some("dot"),
            "acccomma" => c.emphasis = Some("comma"),
            "lang" => c.lang = language_tag(n as u16).map(str::to_string),
            "langfe" => c.lang_asian = language_tag(n as u16).map(str::to_string),
            "alang" => c.lang_complex = language_tag(n as u16).map(str::to_string),
            "cs" => self.state.char_style = Some(n.max(0) as u32),
            "rtlch" => {
                self.state.script = Script::Complex;
                self.state.rtl_run = true;
            }
            "ltrch" => {
                self.state.script = Script::Latin;
                self.state.rtl_run = false;
            }
            "loch" | "hich" => self.state.script = Script::Latin,
            "dbch" => self.state.script = Script::Asian,
            "fcs" => {}
            "revised" => c.inserted = yes.then(Change::default),
            "deleted" => c.deleted = yes.then(Change::default),
            "revauth" => {
                let author = self.author(n);
                self.state.chars.inserted.get_or_insert_default().author = author;
            }
            "revauthdel" => {
                let author = self.author(n);
                self.state.chars.deleted.get_or_insert_default().author = author;
            }
            "revdttm" => c.inserted.get_or_insert_default().date = date(n as u32),
            "revdttmdel" => c.deleted.get_or_insert_default().date = date(n as u32),
            _ => return self.para_word(name, n, yes),
        }
        true
    }

    fn para_word(&mut self, name: &str, n: i32, yes: bool) -> bool {
        let on = Some(yes);
        let color = self.color(n);
        let p = &mut self.state.para;
        let mut frame = |f: &mut dyn FnMut(&mut Frame)| f(p.frame.get_or_insert_default());
        match name {
            "phmrg" => frame(&mut |f| f.h_anchor = Some("margin")),
            "phpg" => frame(&mut |f| f.h_anchor = Some("page")),
            "phcol" => frame(&mut |f| f.h_anchor = Some("text")),
            "pvmrg" => frame(&mut |f| f.v_anchor = Some("margin")),
            "pvpg" => frame(&mut |f| f.v_anchor = Some("page")),
            "pvpara" => frame(&mut |f| f.v_anchor = Some("text")),
            "posx" | "posnegx" => frame(&mut |f| f.x = Some(n)),
            "posy" | "posnegy" => frame(&mut |f| f.y = Some(n)),
            "posxc" => frame(&mut |f| f.x_align = Some("center")),
            "posxr" => frame(&mut |f| f.x_align = Some("right")),
            "posxl" => frame(&mut |f| f.x_align = Some("left")),
            "posxi" => frame(&mut |f| f.x_align = Some("inside")),
            "posxo" => frame(&mut |f| f.x_align = Some("outside")),
            "posyt" => frame(&mut |f| f.y_align = Some("top")),
            "posyc" => frame(&mut |f| f.y_align = Some("center")),
            "posyb" => frame(&mut |f| f.y_align = Some("bottom")),
            "absw" => frame(&mut |f| f.width = Some(n).filter(|w| *w > 0)),
            "absh" => frame(&mut |f| {
                f.height = Some(n.saturating_abs()).filter(|h| *h > 0);
                f.exact_height = n < 0;
            }),
            "dxfrtext" | "dfrmtxtx" => frame(&mut |f| f.h_space = Some(n)),
            "dfrmtxty" => frame(&mut |f| f.v_space = Some(n)),
            "wraparound" => frame(&mut |f| f.wrap = Some("around")),
            "nowrap" => frame(&mut |f| f.wrap = Some("notBeside")),
            "dropcapli" => frame(&mut |f| f.lines = Some(n.clamp(1, 10) as u8)),
            "dropcapt" => frame(&mut |f| f.drop_cap = Some(if n == 2 { "margin" } else { "drop" })),
            "pard" => {
                self.state.para = Para { widow_control: Some(false), ..Para::default() };
                self.state.style = 0;
                self.state.in_table = false;
                self.state.depth = 1;
                self.tab = Tab { kind: "left", at: 0, leader: "none" };
            }
            "s" => self.state.style = n.max(0) as u32,
            "ql" => p.align = Some("left"),
            "qr" => p.align = Some("right"),
            "qc" => p.align = Some("center"),
            "qj" => p.align = Some("both"),
            "qd" => p.align = Some("distribute"),
            // The side a line starts at, when there's a word for it as well, is the one that counts.
            "li" | "lin" => p.left = Some(n),
            "ri" | "rin" => p.right = Some(n),
            "fi" => p.first = Some(n),
            "sb" => p.before = Some(n),
            "sa" => p.after = Some(n),
            "sbauto" => p.before_auto = on,
            "saauto" => p.after_auto = on,
            "sl" => {
                let multiple = matches!(p.line, Some(LineHeight::Lines(_)));
                p.line = match n {
                    0 => None,
                    n if multiple => Some(LineHeight::Lines(n.saturating_abs())),
                    n if n < 0 => Some(LineHeight::Exactly(n.saturating_neg())),
                    n => Some(LineHeight::AtLeast(n)),
                };
            }
            "slmult" => {
                if let (true, Some(LineHeight::AtLeast(v) | LineHeight::Exactly(v))) = (n == 1, p.line) {
                    p.line = Some(LineHeight::Lines(v));
                }
            }
            "keep" => p.keep_lines = on,
            "keepn" => p.keep_next = on,
            "pagebb" => p.page_break_before = on,
            "widctlpar" => p.widow_control = Some(true),
            "nowidctlpar" => p.widow_control = Some(false),
            "noline" => p.no_line_numbers = Some(true),
            "hyphpar" => p.no_hyphens = Some(!yes),
            "contextualspace" => p.contextual = on,
            "rtlpar" => p.rtl = Some(true),
            "ltrpar" => p.rtl = None,
            "outlinelevel" => p.outline = Some(n.clamp(0, 9) as u8),
            "intbl" => self.state.in_table = yes,
            "itap" => {
                self.state.depth = n.clamp(1, 12) as usize;
                self.state.in_table = n > 0;
            }
            "ls" => p.list = Some((self.lists.get(&n).copied().unwrap_or(0), p.list.map_or(0, |l| l.1))),
            "ilvl" => p.list = Some((p.list.map_or(0, |l| l.0), n.clamp(0, 8) as u8)),
            "cbpat" => shade_word(&mut p.shade, "fill", n, color),
            "cfpat" => shade_word(&mut p.shade, "front", n, color),
            "shading" => shade_word(&mut p.shade, "strength", n, color),
            "tqr" => self.tab.kind = "right",
            "tqc" => self.tab.kind = "center",
            "tqdec" => self.tab.kind = "decimal",
            "tldot" => self.tab.leader = "dot",
            "tlhyph" => self.tab.leader = "hyphen",
            "tlul" => self.tab.leader = "underscore",
            "tlth" => self.tab.leader = "heavy",
            "tlmdot" => self.tab.leader = "middleDot",
            "tx" | "tb" => {
                let mut tab = Tab { at: n, ..self.tab };
                if name == "tb" {
                    tab.kind = "bar";
                }
                if p.tabs.len() < 64 && !p.tabs.iter().any(|t| t.at == n) {
                    p.tabs.push(tab);
                }
                self.tab = Tab { kind: "left", at: 0, leader: "none" };
            }
            _ => return false,
        }
        true
    }

    fn row_word(&mut self, name: &str, n: i32) -> bool {
        if name == "trowd" {
            self.row = RowDef::default();
            return true;
        }
        let color = self.color(n);
        self.row.word(name, n, color)
    }

    fn section_word(&mut self, name: &str, n: i32) -> bool {
        let s = &mut self.section;
        let side = n.clamp(0, 31_680);
        match name {
            "sectd" => {
                // Back to the document's own page.
                let (headers, footers) = (std::mem::take(&mut s.headers), std::mem::take(&mut s.footers));
                *s = Section { headers, footers, ..self.doc.section.clone() };
            }
            "paperw" | "pgwsxn" => s.width = side,
            "paperh" | "pghsxn" => s.height = side,
            "margl" | "marglsxn" => s.left = side,
            "margr" | "margrsxn" => s.right = side,
            "margt" | "margtsxn" => s.top = n,
            "margb" | "margbsxn" => s.bottom = n,
            "gutter" | "guttersxn" => s.gutter = side,
            "headery" => s.header = side,
            "footery" => s.footer = side,
            "landscape" | "lndscpsxn" => s.landscape = true,
            "sbknone" => s.start = "continuous",
            "sbkcol" => s.start = "nextColumn",
            "sbkpage" => s.start = "nextPage",
            "sbkeven" => s.start = "evenPage",
            "sbkodd" => s.start = "oddPage",
            "cols" => s.columns = n.clamp(1, 45) as u16,
            "colsx" => s.column_gap = side,
            "linebetcol" => s.column_line = true,
            "colno" => self.column = n.clamp(1, 45) as usize,
            "colw" | "colsr" => {
                let i = self.column.max(1);
                if s.column_widths.len() < i {
                    s.column_widths.resize(i, (0, 0));
                }
                let place = &mut s.column_widths[i - 1];
                *if name == "colw" { &mut place.0 } else { &mut place.1 } = side;
            }
            "titlepg" => s.title_page = true,
            "pgnstart" | "pgnstarts" => s.page_start = Some(n.max(0) as u32),
            "pgnrestart" => _ = s.page_start.get_or_insert(1),
            "pgncont" => s.page_start = None,
            "pgnucrm" => s.page_format = Some("upperRoman"),
            "pgnlcrm" => s.page_format = Some("lowerRoman"),
            "pgnucltr" => s.page_format = Some("upperLetter"),
            "pgnlcltr" => s.page_format = Some("lowerLetter"),
            "vertalc" => s.vertical = Some("center"),
            "vertalb" => s.vertical = Some("bottom"),
            "vertalj" => s.vertical = Some("both"),
            "rtlsect" => s.rtl = true,
            "linemod" => s.line_numbers = Some((side as u16, 1, 0, "newPage")).filter(|l| l.0 > 0),
            "linecont" => _ = s.line_numbers.as_mut().map(|l| l.3 = "continuous"),
            "linerestart" => _ = s.line_numbers.as_mut().map(|l| l.3 = "newSection"),
            "linex" => _ = s.line_numbers.as_mut().map(|l| l.2 = side),
            "linestarts" => _ = s.line_numbers.as_mut().map(|l| l.1 = side as u16),
            _ => return false,
        }
        // Words before the text are the document's, and every section starts from them.
        if matches!(name, "paperw" | "paperh" | "margl" | "margr" | "margt" | "margb" | "gutter" | "landscape") {
            self.doc.section = Section { headers: Vec::new(), footers: Vec::new(), ..self.section.clone() };
        }
        true
    }

    fn finish(mut self) -> (Doc, Package) {
        while self.stories.len() > 1 {
            self.stories.pop();
        }
        self.flush();
        if !self.story().content.is_empty() || self.story().ended == 0 {
            self.end_paragraph();
        }
        let story = self.story();
        table::settle(&mut story.tables, &mut story.out, 0);
        let mut doc = self.doc;
        doc.blocks = self.stories.pop().unwrap_or_default().out;
        doc.section = self.section;
        // The last section can end without anything after it.
        let ends = matches!(doc.blocks.last(), Some(Block::Paragraph(p)) if p.section.is_some());
        if ends {
            if let Some(Block::Paragraph(p)) = doc.blocks.last_mut() {
                doc.section = p.section.take().map(|s| *s).unwrap_or_default();
            }
        }
        doc.even_and_odd = self.even_and_odd;
        doc.default_chars.font = doc.default_chars.font.take().or_else(|| {
            let f = self.fonts.get(&self.default_font)?;
            Some(f.font.name.trim().to_string()).filter(|n| !n.is_empty())
        });
        doc.default_chars.font.get_or_insert_with(|| "Times New Roman".into());
        let mut fonts: Vec<(i32, Font)> =
            self.fonts.into_iter().map(|(n, f)| (n, Font { name: f.font.name.trim().into(), ..f.font })).collect();
        fonts.sort_by_key(|f| f.0);
        doc.fonts = fonts.into_iter().map(|f| f.1).collect();
        let starts: Vec<Option<usize>> = self.comment_events.iter().map(|name| self.comment_names.get(name).copied()).collect();
        let mut started = std::collections::HashSet::new();
        comments(&mut doc.blocks, &starts, &mut started);
        (doc, self.media.package)
    }
}

/// Gives comments' starts their numbers, and those without one a start where they end.
fn comments(blocks: &mut [Block], starts: &[Option<usize>], started: &mut std::collections::HashSet<usize>) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                let all = std::mem::take(&mut p.content);
                for i in all {
                    match i {
                        Inline::CommentStart(n) => {
                            if let Some(n) = starts.get(usize::MAX - n).copied().flatten().filter(|n| started.insert(*n)) {
                                p.content.push(Inline::CommentStart(n));
                            }
                        }
                        Inline::CommentEnd(n) => {
                            if started.insert(n) {
                                p.content.push(Inline::CommentStart(n));
                            }
                            p.content.push(Inline::CommentEnd(n));
                        }
                        i => p.content.push(i),
                    }
                }
            }
            Block::Table(t) => t.rows.iter_mut().flat_map(|r| &mut r.cells).for_each(|c| comments(&mut c.blocks, starts, started)),
        }
    }
}
