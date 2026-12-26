//! A workbook, whatever file it came from. [`super::write`] makes the `.xlsx` of it.
//!
//! Rows, columns and sheets count from 0, and areas include their last row and column.

use std::collections::{BTreeMap, HashMap, HashSet};
use std::fmt;
use std::hash::Hash;

use office_legacy::package::{Package, Relations};

/// Excel's own limits.
pub const ROWS: u32 = 1_048_576;
pub const COLS: u32 = 16_384;
/// The longest text of a cell, in UTF-16 units, and the longest formula.
pub const LONGEST_TEXT: usize = 32_767;
pub const LONGEST_FORMULA: usize = 8_192;
/// The most cell styles a workbook may have.
const MOST_STYLES: usize = 65_000;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Area {
    pub top: u32,
    pub left: u32,
    pub bottom: u32,
    pub right: u32,
}

impl Area {
    /// The area between two corners, cut to the sheet. `None` when it's outside.
    pub fn new(top: u32, left: u32, bottom: u32, right: u32) -> Option<Area> {
        let (top, bottom) = (top.min(bottom), top.max(bottom).min(ROWS - 1));
        let (left, right) = (left.min(right), left.max(right).min(COLS - 1));
        (top < ROWS && left < COLS).then_some(Area { top, left, bottom, right })
    }

    pub fn cell(row: u32, col: u32) -> Area {
        Area { top: row, left: col, bottom: row, right: col }
    }

    pub fn is_cell(&self) -> bool {
        self.top == self.bottom && self.left == self.right
    }

    pub fn has(&self, row: u32, col: u32) -> bool {
        (self.top..=self.bottom).contains(&row) && (self.left..=self.right).contains(&col)
    }
}

impl fmt::Display for Area {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        write!(f, "{}{}", Column(self.left), self.top + 1)?;
        if !self.is_cell() {
            write!(f, ":{}{}", Column(self.right), self.bottom + 1)?;
        }
        Ok(())
    }
}

/// Areas as one list, with spaces between them (`sqref`).
pub fn areas(list: &[Area]) -> String {
    list.iter().map(|a| a.to_string()).collect::<Vec<_>>().join(" ")
}

/// A column's letters.
pub struct Column(pub u32);

impl fmt::Display for Column {
    fn fmt(&self, f: &mut fmt::Formatter) -> fmt::Result {
        let (mut n, mut letters, mut at) = (self.0.min(COLS - 1) + 1, [0u8; 3], 3);
        while n > 0 {
            at -= 1;
            letters[at] = b'A' + ((n - 1) % 26) as u8;
            n = (n - 1) / 26;
        }
        f.write_str(std::str::from_utf8(&letters[at..]).unwrap_or("A"))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Color {
    Auto,
    Rgb([u8; 3]),
    /// A place in the theme, and how much lighter or darker, in 32,767ths.
    Theme(u8, i16),
    Indexed(u8),
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Font {
    pub name: String,
    /// In twentieths of a point.
    pub size: u32,
    pub bold: bool,
    pub italic: bool,
    pub strike: bool,
    pub outline: bool,
    pub shadow: bool,
    /// 1 single, 2 double, 0x21 and 0x22 the same for accounting.
    pub underline: u8,
    /// 1 above the line, 2 below.
    pub raised: u8,
    pub color: Option<Color>,
    pub family: u8,
    pub charset: u8,
    /// 1 the theme's font for headings, 2 its font for text.
    pub scheme: u8,
}

impl Default for Font {
    fn default() -> Font {
        Font {
            name: "Arial".into(),
            size: 200,
            bold: false,
            italic: false,
            strike: false,
            outline: false,
            shadow: false,
            underline: 0,
            raised: 0,
            color: None,
            family: 0,
            charset: 0,
            scheme: 0,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub enum Fill {
    /// One of Excel's 19 patterns, by number, with its lines' color and what's behind them.
    Pattern(u8, Option<Color>, Option<Color>),
    /// A `gradientFill`, as written.
    Gradient(String),
}

impl Fill {
    pub fn solid(color: Color) -> Fill {
        Fill::Pattern(1, Some(color), None)
    }
}

/// A side's line style (0 to 13, in Excel's order) and its color.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Edge(pub u8, pub Option<Color>);

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct Border {
    pub left: Edge,
    pub right: Edge,
    pub top: Edge,
    pub bottom: Edge,
    pub diagonal: Edge,
    pub up: bool,
    pub down: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Align {
    /// Both in Excel's order: general, left, center… and top, center, bottom…
    pub horizontal: u8,
    pub vertical: u8,
    /// 0 to 90 up, 91 to 180 down, 255 stacked.
    pub rotation: u8,
    pub indent: u8,
    /// 1 left to right, 2 right to left.
    pub reading: u8,
    pub wrap: bool,
    pub shrink: bool,
    pub justify_last: bool,
}

impl Default for Align {
    fn default() -> Align {
        Align { horizontal: 0, vertical: 2, rotation: 0, indent: 0, reading: 0, wrap: false, shrink: false, justify_last: false }
    }
}

/// Which parts of an [`Xf`] are its own, not its named style's.
pub mod own {
    pub const FORMAT: u8 = 1;
    pub const FONT: u8 = 2;
    pub const ALIGN: u8 = 4;
    pub const BORDER: u8 = 8;
    pub const FILL: u8 = 16;
    pub const PROTECTION: u8 = 32;
}

/// How a cell looks: places in [`Styles`]' lists.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Xf {
    pub format: u16,
    pub font: u32,
    pub fill: u32,
    pub border: u32,
    /// The named style it's based on, a place in [`Styles::bases`].
    pub base: u32,
    pub align: Align,
    pub locked: bool,
    pub hidden: bool,
    /// An apostrophe before the text, which keeps it from being a number.
    pub quote: bool,
    pub own: u8,
}

impl Default for Xf {
    fn default() -> Xf {
        Xf { format: 0, font: 0, fill: 0, border: 0, base: 0, align: Align::default(), locked: true, hidden: false, quote: false, own: 0 }
    }
}

pub struct CellStyle {
    pub name: String,
    /// A place in [`Styles::bases`].
    pub base: u32,
    /// Excel's number for one of its own styles, and its level in an outline.
    pub builtin: Option<u8>,
    pub level: u8,
    pub hidden: bool,
}

/// A list without repeats.
pub struct Set<T> {
    pub list: Vec<T>,
    places: HashMap<T, u32>,
}

impl<T> Default for Set<T> {
    fn default() -> Set<T> {
        Set { list: Vec::new(), places: HashMap::new() }
    }
}

impl<T: Clone + Eq + Hash> Set<T> {
    pub fn add(&mut self, item: T) -> u32 {
        if let Some(&at) = self.places.get(&item) {
            return at;
        }
        // More than Excel can open: the first one stands in.
        if self.list.len() >= MOST_STYLES {
            return 0;
        }
        let at = self.list.len() as u32;
        self.list.push(item.clone());
        self.places.insert(item, at);
        at
    }
}

#[derive(Default)]
pub struct Styles {
    pub fonts: Set<Font>,
    pub fills: Set<Fill>,
    pub borders: Set<Border>,
    /// Number formats by id. Those under 164 are Excel's own.
    pub formats: BTreeMap<u16, String>,
    codes: HashMap<String, u16>,
    /// What cells use. The first is the workbook's default.
    pub cells: Set<Xf>,
    /// What named styles use.
    pub bases: Vec<Xf>,
    pub named: Vec<CellStyle>,
    /// What conditional formats change, as written.
    pub changes: Set<String>,
}

/// Excel's number formats that have an id of their own everywhere.
pub const BUILT_IN: [(u16, &str); 28] = [
    (0, "General"),
    (1, "0"),
    (2, "0.00"),
    (3, "#,##0"),
    (4, "#,##0.00"),
    (9, "0%"),
    (10, "0.00%"),
    (11, "0.00E+00"),
    (12, "# ?/?"),
    (13, "# ??/??"),
    (14, "mm-dd-yy"),
    (15, "d-mmm-yy"),
    (16, "d-mmm"),
    (17, "mmm-yy"),
    (18, "h:mm AM/PM"),
    (19, "h:mm:ss AM/PM"),
    (20, "h:mm"),
    (21, "h:mm:ss"),
    (22, "m/d/yy h:mm"),
    (37, "#,##0 ;(#,##0)"),
    (38, "#,##0 ;[Red](#,##0)"),
    (39, "#,##0.00;(#,##0.00)"),
    (40, "#,##0.00;[Red](#,##0.00)"),
    (45, "mm:ss"),
    (46, "[h]:mm:ss"),
    (47, "mmss.0"),
    (48, "##0.0E+0"),
    (49, "@"),
];

impl Styles {
    /// The id of a number format, new if there's none like it.
    pub fn format(&mut self, code: &str) -> u16 {
        // Id 14 is the short date of whoever opens the file, and 22 has it too, so neither is its code.
        if let Some((id, _)) = BUILT_IN.iter().find(|(id, c)| *c == code && !matches!(id, 14 | 22 | 37..=40)) {
            return *id;
        }
        if let Some(id) = self.codes.get(code) {
            return *id;
        }
        let id = self.formats.last_key_value().map_or(164, |(id, _)| id.saturating_add(1).max(164));
        if id >= 50_000 || !super::write::fits(code, 255) || code.is_empty() {
            return 0;
        }
        self.formats.insert(id, code.to_string());
        self.codes.insert(code.to_string(), id);
        id
    }

    /// A number format's code.
    pub fn code(&self, id: u16) -> &str {
        let own = self.formats.get(&id).map(String::as_str);
        own.or_else(|| BUILT_IN.iter().find(|b| b.0 == id).map(|b| b.1)).unwrap_or("General")
    }
}

/// Text in pieces, each with the font it has where that isn't its cell's.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash)]
pub struct Text(pub Vec<(String, Option<u32>)>);

impl Text {
    pub fn plain(text: impl Into<String>) -> Text {
        Text(vec![(text.into(), None)])
    }

    /// `text` cut where another font starts: places in UTF-16 units, in order.
    pub fn cut(text: &str, runs: impl Iterator<Item = (usize, u32)>) -> Text {
        let mut out = Vec::new();
        let (mut from, mut units, mut font) = (0, 0, None);
        let mut chars = text.char_indices().peekable();
        for (start, next) in runs {
            while units < start {
                let Some((_, c)) = chars.next() else { break };
                units += c.len_utf16();
            }
            let Some(&(at, _)) = chars.peek() else { break };
            if at > from {
                out.push((text[from..at].to_string(), font));
                from = at;
            }
            font = Some(next);
        }
        if from < text.len() || out.is_empty() {
            out.push((text[from..].to_string(), font));
        }
        Text(out)
    }

    pub fn string(&self) -> String {
        self.0.iter().map(|p| p.0.as_str()).collect()
    }

    pub fn is_empty(&self) -> bool {
        self.0.iter().all(|p| p.0.is_empty())
    }
}

#[derive(Clone, Debug, Default)]
pub enum Value {
    #[default]
    Empty,
    Number(f64),
    /// A place in [`Book::texts`].
    Shared(u32),
    /// A formula's result.
    Text(Box<str>),
    Bool(bool),
    Error(&'static str),
}

/// The errors Excel's older files have, by their number.
pub fn error(code: u8) -> &'static str {
    match code {
        0x00 => "#NULL!",
        0x07 => "#DIV/0!",
        0x0F => "#VALUE!",
        0x17 => "#REF!",
        0x1D => "#NAME?",
        0x24 => "#NUM!",
        _ => "#N/A",
    }
}

#[derive(Clone, Debug)]
pub enum Formula {
    Cell(String),
    /// One formula for all of these cells, kept by the first.
    Array(String, Area),
    /// A what-if table: its cells, whether it has two inputs, whether the one it has is for its row,
    /// and the cells its inputs go in.
    Table {
        area: Area,
        two: bool,
        row: bool,
        inputs: [Option<Area>; 2],
    },
}

#[derive(Clone, Debug, Default)]
pub struct Cell {
    pub col: u32,
    pub style: u32,
    pub value: Value,
    pub formula: Option<Box<Formula>>,
}

#[derive(Clone, Debug, Default)]
pub struct Row {
    pub cells: Vec<Cell>,
    /// In twentieths of a point.
    pub height: Option<u32>,
    /// Whether someone set the height, or it only fits what's in the row.
    pub set: bool,
    pub hidden: bool,
    pub level: u8,
    pub collapsed: bool,
    pub style: Option<u32>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Col {
    pub first: u32,
    pub last: u32,
    /// In widths of the default font's digits.
    pub width: Option<f64>,
    pub style: u32,
    pub hidden: bool,
    pub level: u8,
    pub collapsed: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum Shown {
    #[default]
    Yes,
    Hidden,
    /// Only a macro can show it.
    VeryHidden,
}

pub struct Pane {
    /// How many columns and rows are frozen, or how far the split is, in twentieths of a point.
    pub x: f64,
    pub y: f64,
    /// The first cell of the lower right part.
    pub top: u32,
    pub left: u32,
    pub frozen: bool,
    /// Which part is selected: 0 lower right, 1 upper right, 2 lower left, 3 upper left.
    pub active: u8,
}

pub struct View {
    pub formulas: bool,
    pub gridlines: bool,
    pub headings: bool,
    pub zeros: bool,
    pub right_to_left: bool,
    pub selected: bool,
    pub page_breaks: bool,
    pub outline: bool,
    /// The number of a palette color, for gridlines that don't have the usual one.
    pub grid_color: Option<u8>,
    pub zoom: u16,
    pub top: u32,
    pub left: u32,
    pub pane: Option<Pane>,
    /// For a part of the window, its cell with the cursor and what's selected.
    pub selections: Vec<(u8, Area, Vec<Area>)>,
}

impl Default for View {
    fn default() -> View {
        View {
            formulas: false,
            gridlines: true,
            headings: true,
            zeros: true,
            right_to_left: false,
            selected: false,
            page_breaks: false,
            outline: true,
            grid_color: None,
            zoom: 100,
            top: 0,
            left: 0,
            pane: None,
            selections: Vec::new(),
        }
    }
}

pub struct Page {
    /// Left, right, top, bottom, header and footer, in inches.
    pub margins: [f64; 6],
    pub paper: Option<u16>,
    pub landscape: Option<bool>,
    pub scale: u16,
    /// How many pages wide and tall it's made to fit; 0 is any number.
    pub fit: Option<(u16, u16)>,
    pub first: Option<u16>,
    pub across_first: bool,
    pub gray: bool,
    pub draft: bool,
    /// 1 where the notes are, 2 at the end.
    pub notes: u8,
    pub gridlines: bool,
    pub headings: bool,
    pub center: (bool, bool),
    /// The header and footer of odd pages, even ones, and the first.
    pub odd: [String; 2],
    pub even: Option<[String; 2]>,
    pub start: Option<[String; 2]>,
}

impl Default for Page {
    fn default() -> Page {
        Page {
            margins: [0.7, 0.7, 0.75, 0.75, 0.3, 0.3],
            paper: None,
            landscape: None,
            scale: 100,
            fit: None,
            first: None,
            across_first: false,
            gray: false,
            draft: false,
            notes: 0,
            gridlines: false,
            headings: false,
            center: (false, false),
            odd: Default::default(),
            even: None,
            start: None,
        }
    }
}

/// A conditional format's rule, written as far as its place among the others.
pub struct Rule {
    /// `type="cellIs" operator="between"` and the like.
    pub attrs: String,
    /// A place in [`Styles::changes`].
    pub change: Option<u32>,
    pub stop: bool,
    pub priority: i32,
    /// Its formulas, or a scale's colors.
    pub inner: String,
}

pub struct Conditional {
    pub areas: Vec<Area>,
    pub rules: Vec<Rule>,
}

#[derive(Default)]
pub struct Validation {
    pub areas: Vec<Area>,
    /// Any value, whole, decimal, list, date, time, text length or custom.
    pub kind: u8,
    /// Between, not between, equal, not equal, greater, less, at least, at most.
    pub operator: u8,
    /// Stop, warn or tell.
    pub severity: u8,
    pub blank: bool,
    pub no_arrow: bool,
    pub prompts: bool,
    pub alerts: bool,
    pub prompt: [String; 2],
    pub error: [String; 2],
    pub formulas: [String; 2],
}

pub struct Link {
    pub area: Area,
    pub address: Option<String>,
    pub place: Option<String>,
    pub tip: Option<String>,
}

pub struct Note {
    pub row: u32,
    pub col: u32,
    pub author: String,
    pub text: Text,
    pub visible: bool,
    /// Its box: a column, how far into it, a row, how far into it, for each corner, in pixels.
    pub anchor: Option<[u32; 8]>,
    pub color: Option<[u8; 3]>,
}

/// A button, a check box and the like, as much of it as goes in the drawing Excel 2007 keeps them in.
pub struct Control {
    /// `Button`, `Checkbox`…
    pub kind: &'static str,
    /// Its box, as a note's.
    pub anchor: [u32; 8],
    /// Its state and what it's linked to, as written.
    pub data: String,
    /// Its text, as written.
    pub text: String,
}

/// What a protected sheet still allows, and its password's old hash.
#[derive(Default)]
pub struct Protection {
    pub password: u16,
    pub objects: bool,
    pub scenarios: bool,
    /// The names of what's allowed or not that isn't Excel's default.
    pub attrs: String,
}

#[derive(Default)]
pub struct Filter {
    pub area: Option<Area>,
    /// For a column of it, its `filterColumn`'s inside.
    pub columns: Vec<(u32, String)>,
}

/// A part with parts of its own, such as a drawing.
pub struct Linked {
    pub xml: String,
    pub relations: Relations,
}

/// A part written already, and the kind and target of the relationship to it.
pub struct Ready {
    pub kind: &'static str,
    pub target: String,
}

#[derive(Default)]
pub struct Sheet {
    pub name: String,
    pub shown: Shown,
    /// A sheet that's one chart. It has a drawing and no cells.
    pub is_chart: bool,
    pub rows: BTreeMap<u32, Row>,
    pub cols: Vec<Col>,
    pub base_width: Option<u32>,
    pub default_width: Option<f64>,
    pub default_height: Option<u32>,
    /// Someone set that height.
    pub default_set: bool,
    /// Rows without a height of their own are hidden.
    pub default_hidden: bool,
    pub merges: Vec<Area>,
    pub view: View,
    pub tab: Option<Color>,
    pub summary_above: bool,
    pub summary_left: bool,
    pub page: Page,
    pub row_breaks: Vec<(u32, u32, u32)>,
    pub col_breaks: Vec<(u32, u32, u32)>,
    pub protection: Option<Protection>,
    pub filter: Option<Filter>,
    pub conditionals: Vec<Conditional>,
    pub validations: Vec<Validation>,
    pub links: Vec<Link>,
    pub notes: Vec<Note>,
    pub controls: Vec<Control>,
    /// The anchors of what's drawn on it, and their relationships.
    pub drawing: Option<Linked>,
    /// A drawing whose part is in the package already.
    pub drawn: Option<Ready>,
    /// Tables' parts, written already.
    pub tables: Vec<Ready>,
    /// The picture behind its cells.
    pub background: Option<String>,
    /// The drawing of its notes and controls, and of its header's pictures, in the package already.
    pub legacy: Option<Ready>,
    pub legacy_header: Option<Ready>,
}

impl Sheet {
    pub fn row(&mut self, row: u32) -> &mut Row {
        self.rows.entry(row).or_default()
    }

    /// Adds a cell, unless it's outside the sheet.
    pub fn put(&mut self, row: u32, cell: Cell) {
        if row < ROWS && cell.col < COLS {
            self.row(row).cells.push(cell);
        }
    }

    /// Adds a merged area, unless one of its cells is in another. Excel won't open a file with those.
    pub fn merge(&mut self, area: Area) {
        if !area.is_cell() {
            self.merges.push(area);
        }
    }
}

pub struct Name {
    pub name: String,
    /// The one sheet that has it.
    pub sheet: Option<usize>,
    pub formula: String,
    pub hidden: bool,
    pub note: String,
}

/// Another workbook that formulas use, and what its cells were.
#[derive(Default)]
pub struct External {
    pub target: String,
    pub sheets: Vec<String>,
    /// By sheet and row: columns and their values.
    pub cells: BTreeMap<(usize, u32), Vec<(u32, Value)>>,
    pub names: Vec<String>,
}

#[derive(Default)]
pub struct Book {
    pub title: Option<String>,
    pub author: Option<String>,
    pub from_1904: bool,
    pub sheets: Vec<Sheet>,
    pub active: usize,
    pub names: Vec<Name>,
    pub styles: Styles,
    pub texts: Texts,
    pub externals: Vec<External>,
    /// How often and how closely a circular formula is worked out, if it is.
    pub iterate: Option<(u32, f64)>,
    /// The same in a file that says it before whether it is.
    pub steps: (u32, f64),
    pub manual: bool,
    /// Works with numbers as they're shown.
    pub as_shown: bool,
    pub locked: bool,
    /// The theme's part, where the file has its own.
    pub theme: Option<Vec<u8>>,
    /// A palette that isn't Excel's.
    pub palette: Option<Vec<[u8; 3]>>,
}

impl Book {
    /// An empty workbook. The first two fills are the ones Excel always has there.
    pub fn new() -> Book {
        let mut book = Book::default();
        book.styles.fills.add(Fill::Pattern(0, None, None));
        book.styles.fills.add(Fill::Pattern(17, None, None));
        book.styles.borders.add(Border::default());
        book
    }
}

/// The texts cells share.
#[derive(Default)]
pub struct Texts {
    pub list: Vec<Text>,
    places: HashMap<Text, u32>,
}

impl Texts {
    /// Adds a text as it is, for a file whose cells have its place.
    pub fn push(&mut self, text: Text) {
        self.list.push(text);
    }

    pub fn add(&mut self, text: Text) -> u32 {
        if let Some(&at) = self.places.get(&text) {
            return at;
        }
        let at = self.list.len() as u32;
        self.list.push(text.clone());
        self.places.insert(text, at);
        at
    }
}

/// Sheet names as Excel takes them: 31 characters at most, none of `[]:*?/\`, and none twice.
#[derive(Default)]
pub struct SheetNames(HashSet<String>);

impl SheetNames {
    pub fn add(&mut self, name: &str) -> String {
        let clean = |c: char| if matches!(c, '[' | ']' | ':' | '*' | '?' | '/' | '\\') || c < ' ' { '_' } else { c };
        let cut = |name: &str, most: usize| {
            let mut units = 0;
            name.chars().take_while(|c| (units += c.len_utf16(), units <= most).1).collect::<String>()
        };
        let name: String = name.chars().map(clean).collect();
        let name = cut(name.trim_matches('\''), 31);
        let name = if name.trim().is_empty() { "Sheet".to_string() } else { name };
        let mut out = name.clone();
        let mut n = 1;
        while !self.0.insert(out.to_lowercase()) {
            n += 1;
            let end = format!(" ({n})");
            out = cut(&name, 31 - end.len()) + &end;
        }
        out
    }
}

/// What a reader needs to write parts as it finds them.
pub struct Parts {
    pub package: Package,
    /// Charts wait for the cells they're drawn from.
    pub charts: Vec<super::chart::Chart>,
    pub backgrounds: usize,
    pub tables: usize,
    /// Pictures' files in the new one, by where they were in the old.
    pub pictures: HashMap<String, String>,
}

impl Default for Parts {
    fn default() -> Parts {
        Parts { package: Package::new("xl/workbook.xml"), charts: Vec::new(), backgrounds: 0, tables: 0, pictures: HashMap::new() }
    }
}
