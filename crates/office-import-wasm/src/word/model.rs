//! A document as Word sees it. Names and units follow WordprocessingML: lengths are twips (1,440 to
//! an inch), font sizes and raised text half points, border widths eighths of a point, and drawings
//! EMU (914,400 to an inch). `None` always means "says nothing", so the style's value holds.

/// A color, or Word's automatic one.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Ink {
    Auto,
    Rgb(u8, u8, u8),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Border {
    /// Its name in WordprocessingML (`single`, `double`, `nil`…).
    pub style: &'static str,
    /// Eighths of a point.
    pub size: u16,
    /// Points from the text.
    pub space: u16,
    pub color: Ink,
    pub shadow: bool,
}

impl Border {
    pub const NONE: Border = Border { style: "nil", size: 0, space: 0, color: Ink::Auto, shadow: false };
}

/// The color behind something, and the pattern over it (`clear` for none).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Shade {
    pub pattern: &'static str,
    pub color: Ink,
    pub fill: Ink,
}

impl Drawing {
    /// The color a shape is filled with, if it's one color.
    pub fn fill(&self) -> Option<Ink> {
        let Shown::Shape(s) = &self.content else { return None };
        let hex = s.look.strip_prefix("<a:solidFill><a:srgbClr val=\"")?.get(..6)?;
        let n = u32::from_str_radix(hex, 16).ok()?;
        Some(Ink::Rgb((n >> 16) as u8, (n >> 8) as u8, n as u8))
    }
}

impl Shade {
    pub fn fill(fill: Ink) -> Shade {
        Shade { pattern: "clear", color: Ink::Auto, fill }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Underline {
    pub style: &'static str,
    pub color: Option<Ink>,
}

/// Who changed something, and when (`2024-05-01T10:00:00Z`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Change {
    pub author: String,
    pub date: Option<String>,
}

/// A run's formatting.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Chars {
    /// A character style's id.
    pub style: Option<String>,
    /// Latin text's font. The other two are for East Asian and right-to-left text.
    pub font: Option<String>,
    pub font_asian: Option<String>,
    pub font_complex: Option<String>,
    pub bold: Option<bool>,
    pub bold_complex: Option<bool>,
    pub italic: Option<bool>,
    pub italic_complex: Option<bool>,
    pub caps: Option<bool>,
    pub small_caps: Option<bool>,
    pub strike: Option<bool>,
    pub double_strike: Option<bool>,
    pub outline: Option<bool>,
    pub shadow: Option<bool>,
    pub emboss: Option<bool>,
    pub imprint: Option<bool>,
    pub no_proof: Option<bool>,
    pub hidden: Option<bool>,
    pub color: Option<Ink>,
    /// Space between letters, in twips.
    pub spacing: Option<i32>,
    /// The letters' width, in percent.
    pub scale: Option<u16>,
    /// The smallest size that's kerned, in half points.
    pub kern: Option<u16>,
    /// How far it's raised, in half points.
    pub position: Option<i32>,
    pub size: Option<u16>,
    pub size_complex: Option<u16>,
    /// One of Word's highlight names, or `none`.
    pub highlight: Option<&'static str>,
    pub underline: Option<Underline>,
    pub border: Option<Border>,
    pub shade: Option<Shade>,
    /// `superscript`, `subscript` or `baseline`.
    pub vertical: Option<&'static str>,
    pub rtl: Option<bool>,
    /// Uses the complex-script settings whatever its letters are.
    pub complex: Option<bool>,
    /// `dot`, `comma`, `circle`, `underDot` or `none`.
    pub emphasis: Option<&'static str>,
    pub lang: Option<String>,
    pub lang_asian: Option<String>,
    pub lang_complex: Option<String>,
    pub inserted: Option<Change>,
    pub deleted: Option<Change>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tab {
    /// `left`, `center`, `right`, `decimal`, `bar`, or `clear` to take one of the style's out.
    pub kind: &'static str,
    pub at: i32,
    /// `none`, `dot`, `hyphen`, `underscore`, `heavy` or `middleDot`.
    pub leader: &'static str,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum LineHeight {
    /// 240ths of a line.
    Lines(i32),
    AtLeast(i32),
    Exactly(i32),
}

/// Where a paragraph outside the text's flow is (`w:framePr`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Frame {
    pub width: Option<i32>,
    pub height: Option<i32>,
    pub exact_height: bool,
    pub x: Option<i32>,
    pub y: Option<i32>,
    /// `left`, `center`, `right`, `inside`, `outside`; `top`, `center`, `bottom`, `inline`.
    pub x_align: Option<&'static str>,
    pub y_align: Option<&'static str>,
    /// `text`, `margin` or `page`.
    pub h_anchor: Option<&'static str>,
    pub v_anchor: Option<&'static str>,
    pub h_space: Option<i32>,
    pub v_space: Option<i32>,
    /// `around`, `none`, `notBeside`…
    pub wrap: Option<&'static str>,
    /// `drop` or `margin`, and the lines a dropped letter goes down.
    pub drop_cap: Option<&'static str>,
    pub lines: Option<u8>,
}

impl Frame {
    /// This, and `base`'s where it says nothing. A side it's aligned to and a place replace each other.
    pub fn over(self, base: &Frame) -> Frame {
        let (x, y) = (self.x.is_some() || self.x_align.is_some(), self.y.is_some() || self.y_align.is_some());
        Frame {
            width: self.width.or(base.width),
            exact_height: if self.height.is_some() { self.exact_height } else { base.exact_height },
            height: self.height.or(base.height),
            x: if x { self.x } else { base.x },
            x_align: if x { self.x_align } else { base.x_align },
            y: if y { self.y } else { base.y },
            y_align: if y { self.y_align } else { base.y_align },
            h_anchor: self.h_anchor.or(base.h_anchor),
            v_anchor: self.v_anchor.or(base.v_anchor),
            h_space: self.h_space.or(base.h_space),
            v_space: self.v_space.or(base.v_space),
            wrap: self.wrap.or(base.wrap),
            drop_cap: self.drop_cap.or(base.drop_cap),
            lines: self.lines.or(base.lines),
        }
    }
}

/// A paragraph's formatting.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Para {
    /// A paragraph style's id.
    pub style: Option<String>,
    pub keep_next: Option<bool>,
    pub keep_lines: Option<bool>,
    pub page_break_before: Option<bool>,
    pub widow_control: Option<bool>,
    /// The list (`Doc::lists`, counting from 1; 0 for none) and the level.
    pub list: Option<(u32, u8)>,
    pub no_line_numbers: Option<bool>,
    pub top: Option<Border>,
    pub left_border: Option<Border>,
    pub bottom: Option<Border>,
    pub right_border: Option<Border>,
    pub between: Option<Border>,
    pub bar: Option<Border>,
    pub shade: Option<Shade>,
    pub tabs: Vec<Tab>,
    pub no_hyphens: Option<bool>,
    pub rtl: Option<bool>,
    pub before: Option<i32>,
    pub after: Option<i32>,
    pub before_auto: Option<bool>,
    pub after_auto: Option<bool>,
    pub line: Option<LineHeight>,
    /// Indents: `left` and `right` as the text runs (WordprocessingML's start and end).
    pub left: Option<i32>,
    pub right: Option<i32>,
    /// The first line's, from `left`. Below zero it hangs.
    pub first: Option<i32>,
    /// No space between paragraphs of the same style.
    pub contextual: Option<bool>,
    /// `left`, `center`, `right`, `both` or `distribute`. `left` is where a line starts, on the
    /// right in right-to-left text.
    pub align: Option<&'static str>,
    pub outline: Option<u8>,
    pub frame: Option<Frame>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum StyleKind {
    #[default]
    Paragraph,
    Character,
    Table,
}

#[derive(Clone, Debug, Default)]
pub struct Style {
    pub kind: StyleKind,
    /// Unique, letters and digits.
    pub id: String,
    /// As Word names it (`heading 1`).
    pub name: String,
    pub based_on: Option<String>,
    pub next: Option<String>,
    pub default: bool,
    pub hidden: bool,
    pub para: Para,
    pub chars: Chars,
}

#[derive(Clone, Debug, Default)]
pub struct Level {
    pub start: u32,
    /// WordprocessingML's name (`decimal`, `bullet`, `lowerRoman`, `none`…).
    pub format: &'static str,
    /// With `%1` to `%9` for the levels' numbers, or the bullet.
    pub text: String,
    /// `tab`, `space` or `nothing`.
    pub suffix: Option<&'static str>,
    pub align: Option<&'static str>,
    /// Numbers of the levels above show as plain digits.
    pub legal: bool,
    /// The level above which its number doesn't start again (0 never starts again).
    pub restart: Option<u8>,
    /// A paragraph style that gets this level.
    pub style: Option<String>,
    pub para: Para,
    pub chars: Chars,
}

/// A list: its levels, and where it starts again from another list's numbering.
#[derive(Clone, Debug, Default)]
pub struct List {
    /// Lists with the same definition (`Doc::definitions`, from 0) count on together.
    pub definition: usize,
    /// Levels that start again for this list, and at which number.
    pub starts: Vec<(u8, u32)>,
    /// Levels this list has in place of the definition's.
    pub levels: Vec<(u8, Level)>,
}

#[derive(Clone, Debug, Default)]
pub struct Definition {
    /// Up to nine.
    pub levels: Vec<Level>,
}

// Nearly every block is a paragraph, so a smaller table would save nothing.
#[allow(clippy::large_enum_variant)]
#[derive(Clone, Debug)]
pub enum Block {
    Paragraph(Paragraph),
    Table(Table),
}

#[derive(Clone, Debug, Default)]
pub struct Paragraph {
    pub para: Para,
    /// How its mark is formatted, which sets an empty paragraph's height.
    pub mark: Chars,
    pub content: Vec<Inline>,
    /// It's the last of a section, which looks like this. The document's last section is `Doc::section`.
    pub section: Option<Box<Section>>,
}

#[derive(Clone, Debug)]
pub enum Inline {
    /// Text: `\t` is a tab, `\n` a line break, `\u{1E}` a hyphen that doesn't break, `\u{AD}` one that shows only at a line's end.
    Text(Chars, String),
    PageBreak(Chars),
    ColumnBreak(Chars),
    /// A symbol font's character.
    Symbol(Chars, String, u16),
    /// A field: what it says to work out (`PAGE`, `TOC \o "1-3"`), and what it showed last.
    Field(Chars, String, Vec<Inline>),
    /// The start, middle and end of a field that goes on over paragraphs.
    FieldStart(Chars, String),
    FieldShown(Chars),
    FieldEnd(Chars),
    /// A link to an address, or to a bookmark when `anchor` is set.
    Link {
        address: Option<String>,
        anchor: Option<String>,
        tip: Option<String>,
        content: Vec<Inline>,
    },
    BookmarkStart(u32, String),
    BookmarkEnd(u32),
    /// A note (`Doc::footnotes`, `Doc::endnotes`, from 0), with a mark of its own if it has one.
    Footnote(Chars, usize, Option<String>),
    Endnote(Chars, usize, Option<String>),
    /// In a note: its number.
    NoteNumber(Chars, bool),
    /// A comment (`Doc::comments`, from 0): where its text starts and ends, and its mark.
    CommentStart(usize),
    CommentEnd(usize),
    Drawing(Chars, Box<Drawing>),
    /// A formula: what goes in `<m:oMath>`.
    Math(Chars, String),
}

#[derive(Clone, Debug, Default)]
pub struct Note {
    pub blocks: Vec<Block>,
}

#[derive(Clone, Debug, Default)]
pub struct Comment {
    pub author: String,
    pub initials: String,
    pub date: Option<String>,
    pub blocks: Vec<Block>,
}

/// Where a floating drawing is.
#[derive(Clone, Debug)]
pub struct Anchor {
    /// `column`, `margin`, `page`, `character`…; `paragraph`, `margin`, `page`, `line`….
    pub h_from: &'static str,
    pub v_from: &'static str,
    /// An offset in EMU, or an alignment (`left`, `center`…).
    pub h: Place,
    pub v: Place,
    pub wrap: Wrap,
    pub behind: bool,
    /// Space kept around it: top, bottom, left, right, in EMU.
    pub distance: [i64; 4],
    pub order: u32,
    pub in_cell: bool,
    pub overlap: bool,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Place {
    At(i64),
    Align(&'static str),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Wrap {
    None,
    TopAndBottom,
    /// On `bothSides`, `left`, `right` or `largest`.
    Square(&'static str),
    Tight(&'static str),
    Through(&'static str),
}

#[derive(Clone, Debug)]
pub struct Drawing {
    pub width: i64,
    pub height: i64,
    /// `None` when it's in the line, like a letter.
    pub anchor: Option<Anchor>,
    pub name: String,
    pub description: String,
    /// Its link's address.
    pub link: Option<String>,
    pub content: Shown,
}

#[derive(Clone, Debug)]
pub enum Shown {
    Picture(Picture),
    Shape(Shape),
    /// Shapes in the group's own units: its box, then each with its place in it.
    Group {
        x: i64,
        y: i64,
        width: i64,
        height: i64,
        members: Vec<Member>,
    },
}

#[derive(Clone, Debug)]
pub struct Member {
    pub x: i64,
    pub y: i64,
    pub width: i64,
    pub height: i64,
    pub name: String,
    pub content: Shown,
}

#[derive(Clone, Debug, Default)]
pub struct Picture {
    /// The file in `word/media` (`image1.png`), from `Doc::media` or `picture::Store`.
    pub file: String,
    /// How much is cut from the left, top, right and bottom, in thousandths of a percent.
    pub crop: [i32; 4],
    /// Degrees, clockwise.
    pub rotation: f64,
    pub flip: (bool, bool),
    /// `<a:ln>` and what comes after it, if any.
    pub line: String,
    /// What changes its colors, inside `<a:blip>`.
    pub colors: String,
}

#[derive(Clone, Debug, Default)]
pub struct Shape {
    /// `<a:prstGeom>` or `<a:custGeom>` (`office_legacy::geometry`).
    pub geometry: String,
    /// The fill, line and effects, in DrawingML's order (`office_legacy::paint`). A picture in the fill is
    /// named by its file (`r:embed="media/image1.png"`).
    pub look: String,
    pub rotation: f64,
    pub flip: (bool, bool),
    /// Attributes for `<wps:bodyPr>`, such as `lIns="91440" anchor="ctr"`, and what goes in it.
    pub body: String,
    pub body_inner: String,
    /// A text box's text.
    pub text: Option<Vec<Block>>,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Width {
    Auto,
    Twips(i32),
    /// Fiftieths of a percent.
    Percent(i32),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Sides<T> {
    pub top: Option<T>,
    pub left: Option<T>,
    pub bottom: Option<T>,
    pub right: Option<T>,
}

impl<T> Default for Sides<T> {
    fn default() -> Sides<T> {
        Sides { top: None, left: None, bottom: None, right: None }
    }
}

/// A table's own place on the page (`w:tblpPr`).
#[derive(Clone, Debug, Default)]
pub struct TablePlace {
    pub x: i32,
    pub y: i32,
    pub x_align: Option<&'static str>,
    pub y_align: Option<&'static str>,
    pub h_anchor: &'static str,
    pub v_anchor: &'static str,
    /// Left, right, top, bottom.
    pub distance: [i32; 4],
}

#[derive(Clone, Debug, Default)]
pub struct Table {
    pub style: Option<String>,
    pub width: Option<Width>,
    /// `left`, `center` or `right`.
    pub align: Option<&'static str>,
    pub indent: Option<i32>,
    pub borders: Sides<Border>,
    pub inside_h: Option<Border>,
    pub inside_v: Option<Border>,
    pub padding: Sides<i32>,
    pub spacing: Option<i32>,
    /// Columns keep their widths whatever's in them.
    pub fixed: bool,
    pub rtl: bool,
    pub place: Option<TablePlace>,
    /// The columns' widths.
    pub grid: Vec<i32>,
    pub rows: Vec<Row>,
}

#[derive(Clone, Debug, Default)]
pub struct Row {
    pub height: Option<i32>,
    pub exact_height: bool,
    pub header: bool,
    pub cant_split: bool,
    /// Grid columns before its first cell and after its last.
    pub before: u32,
    pub after: u32,
    pub cells: Vec<Cell>,
    pub inserted: Option<Change>,
    pub deleted: Option<Change>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Merge {
    #[default]
    No,
    Start,
    Continue,
}

#[derive(Clone, Debug, Default)]
pub struct Cell {
    pub width: Option<Width>,
    /// Grid columns it covers; 0 is 1.
    pub span: u32,
    pub down: Merge,
    pub borders: Sides<Border>,
    pub diagonal_down: Option<Border>,
    pub diagonal_up: Option<Border>,
    pub shade: Option<Shade>,
    pub padding: Sides<i32>,
    /// `top`, `center` or `bottom`.
    pub align: Option<&'static str>,
    /// `btLr`, `tbRl`…
    pub direction: Option<&'static str>,
    pub no_wrap: bool,
    /// Never empty in the file: the writer adds a paragraph where one must end a cell.
    pub blocks: Vec<Block>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Which {
    Default,
    First,
    Even,
}

#[derive(Clone, Debug)]
pub struct Section {
    /// `nextPage`, `continuous`, `evenPage`, `oddPage` or `nextColumn`.
    pub start: &'static str,
    pub width: i32,
    pub height: i32,
    pub landscape: bool,
    pub top: i32,
    pub bottom: i32,
    pub left: i32,
    pub right: i32,
    pub header: i32,
    pub footer: i32,
    pub gutter: i32,
    pub columns: u16,
    pub column_gap: i32,
    pub column_line: bool,
    /// Each column's width and the space after it, when they differ.
    pub column_widths: Vec<(i32, i32)>,
    /// The first page has a header and footer of its own.
    pub title_page: bool,
    /// The page number it starts at, and its format.
    pub page_start: Option<u32>,
    pub page_format: Option<&'static str>,
    pub borders: Sides<Border>,
    /// Borders are measured from the page's edge, not the text.
    pub borders_from_page: bool,
    /// `top`, `center`, `both` or `bottom`.
    pub vertical: Option<&'static str>,
    /// Line numbers: every how many lines, where they start, how far from the text, and when they
    /// start again (`newPage`, `newSection`, `continuous`).
    pub line_numbers: Option<(u16, u16, i32, &'static str)>,
    pub rtl: bool,
    /// `tbRl`…
    pub direction: Option<&'static str>,
    /// The document grid: its kind (`lines`, `linesAndChars`…) and pitch.
    pub grid: Option<(&'static str, i32)>,
    /// A header or footer it doesn't have goes on from the section before.
    pub headers: Vec<(Which, Vec<Block>)>,
    pub footers: Vec<(Which, Vec<Block>)>,
}

impl Default for Section {
    /// Word's own, on Letter paper.
    fn default() -> Section {
        Section {
            start: "nextPage",
            width: 12240,
            height: 15840,
            landscape: false,
            top: 1440,
            bottom: 1440,
            left: 1440,
            right: 1440,
            header: 720,
            footer: 720,
            gutter: 0,
            columns: 1,
            column_gap: 720,
            column_line: false,
            column_widths: Vec::new(),
            title_page: false,
            page_start: None,
            page_format: None,
            borders: Sides::default(),
            borders_from_page: false,
            vertical: None,
            line_numbers: None,
            rtl: false,
            direction: None,
            grid: None,
            headers: Vec::new(),
            footers: Vec::new(),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Font {
    pub name: String,
    /// Another name it goes by.
    pub other: Option<String>,
    /// `roman`, `swiss`, `modern`, `script` or `decorative`.
    pub family: Option<&'static str>,
    pub fixed: bool,
    /// It holds symbols, not letters.
    pub symbol: bool,
}

#[derive(Default)]
pub struct Doc {
    pub title: Option<String>,
    pub author: Option<String>,
    /// What every style starts from.
    pub default_para: Para,
    pub default_chars: Chars,
    /// The pages' color.
    pub background: Option<Ink>,
    pub styles: Vec<Style>,
    pub definitions: Vec<Definition>,
    pub lists: Vec<List>,
    pub blocks: Vec<Block>,
    pub section: Section,
    pub footnotes: Vec<Note>,
    pub endnotes: Vec<Note>,
    pub comments: Vec<Comment>,
    /// Left and right pages have headers and footers of their own.
    pub even_and_odd: bool,
    pub mirror_margins: bool,
    pub gutter_at_top: bool,
    /// Space between default tab stops, if not Word's half inch.
    pub default_tab: Option<i32>,
    pub hyphenate: bool,
    pub track_changes: bool,
    /// Changes don't show until someone asks for them.
    pub hide_changes: bool,
    /// Settings for older layouts (`<w:compat>`'s children), as they're written.
    pub compat: String,
    /// What's known of its fonts, for a computer that doesn't have them.
    pub fonts: Vec<Font>,
    /// `footnotePr` and `endnotePr`: position, number format, start and when it starts again.
    pub footnote_format: NoteFormat,
    pub endnote_format: NoteFormat,
}

#[derive(Clone, Debug, Default)]
pub struct NoteFormat {
    /// `pageBottom`, `beneathText`; `sectEnd`, `docEnd`.
    pub place: Option<&'static str>,
    pub format: Option<&'static str>,
    pub start: Option<u32>,
    /// `continuous`, `eachSect` or `eachPage`.
    pub restart: Option<&'static str>,
}
