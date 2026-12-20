//! CSV in and out. A CSV file is a one-sheet workbook. How the file was written (delimiter,
//! line endings, encoding, quoting) is kept as a [`Dialect`] in the document's extensions, so
//! saving it again writes it the same way.

use std::borrow::Cow;
use std::collections::HashMap;

use super::typed;
use super::xlsx::dates::{self, DateSystem};
use crate::model::{Body, Document, Kind, Origin, Sheet, SheetCell, SheetRow, Value};
use crate::xml::{Element, Node};
use crate::{Error, Result};

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Dialect {
    pub delimiter: char,
    pub line_ending: LineEnding,
    pub encoding: Encoding,
    /// Every field in quotes, not just the ones that need them.
    pub quote_all: bool,
    /// The file ends with a line ending.
    pub trailing_newline: bool,
    /// The file starts with Excel's `sep=;` line naming the delimiter.
    pub sep_line: bool,
    /// Fields that start or end with a space go in quotes, so nothing trims them. Off when
    /// the file had such fields unquoted (`name, age`).
    pub quote_spaces: bool,
    /// Numbers have a decimal comma (`1.240,50`), as in files from much of Europe.
    pub decimal_comma: bool,
    /// Dates with slashes put the day first (`31/01/2026`).
    pub day_first: bool,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LineEnding {
    CrLf,
    Lf,
    Cr,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Encoding {
    Utf8,
    Utf8Bom,
    Utf16Le,
    Utf16Be,
    /// Old Excel on Windows, and anything that isn't valid UTF-8.
    Windows1252,
}

impl Default for Dialect {
    /// What Excel's "CSV UTF-8" writes: commas, CRLF, a byte order mark so Excel reads the
    /// encoding right.
    fn default() -> Dialect {
        Dialect {
            delimiter: ',',
            line_ending: LineEnding::CrLf,
            encoding: Encoding::Utf8Bom,
            quote_all: false,
            trailing_newline: true,
            sep_line: false,
            quote_spaces: true,
            decimal_comma: false,
            day_first: false,
        }
    }
}

/// Reads a CSV (or TSV) file into a one-sheet workbook named `sheet_name`.
///
/// Fields become numbers, dates and TRUE or FALSE the way typing them into a cell would make
/// them ([`typed`]), except text that looks like an ID (`007`, a card number), which stays
/// text. A field that the value doesn't write back the same (`-62.30`, `$5`, `1/31/2026`) keeps
/// how it was written in the cell's origin (see [`field_text`]), so saving the file again
/// writes the fields that weren't edited as they were.
pub fn read(bytes: &[u8], sheet_name: &str, tab_hint: bool) -> Result<Document> {
    let (text, encoding) = decode(bytes)?;
    let mut text = text.as_str();
    let mut sep_line = false;
    let mut delimiter = None;
    // Excel's `sep=;` first line.
    if let Some(rest) = text.strip_prefix("sep=") {
        let mut chars = rest.chars();
        if let (Some(d), Some(next)) = (chars.next(), chars.next()) {
            if !matches!(d, '\r' | '\n' | '"') && (next == '\n' || next == '\r') {
                delimiter = Some(d);
                sep_line = true;
                text = &rest[d.len_utf8()..];
                text = text.strip_prefix("\r\n").or_else(|| text.strip_prefix('\n')).or_else(|| text.strip_prefix('\r')).unwrap_or(text);
            }
        }
    }
    let delimiter = delimiter.unwrap_or_else(|| sniff_delimiter(text, tab_hint));
    let trailing_newline = text.ends_with(['\n', '\r']);

    let Parsed { records, quote_all, line_ending, spaces_unquoted } = parse(text, delimiter);
    let (decimal_comma, day_first) = conventions(&records, delimiter);
    let mut shapes = Shapes { decimal_comma, day_first, by_key: HashMap::new(), key: String::new(), text: String::new() };
    let mut sheet = Sheet::new(sheet_name);
    for (r, fields) in records.into_iter().enumerate() {
        let mut row = SheetRow { index: r as u32, ..Default::default() };
        let last = fields.len().saturating_sub(1);
        let blank = fields.len() == 1;
        for (c, field) in fields.into_iter().enumerate() {
            // Inner empty fields are implied by the columns around them; a row's last one marks
            // how long the row is, so `a,b,` keeps its trailing comma.
            if field.is_empty() && c != last {
                continue;
            }
            let (value, origin) = match typed_field(&field, decimal_comma, day_first) {
                None if field.is_empty() => (Value::Empty, Origin::default()),
                None => (Value::Text(field.into()), Origin::default()),
                Some((v, None)) if shapes.plain(&v, &field) => (v, Origin::default()),
                Some((v, show)) => {
                    let origin = shapes.origin(field, &v, show);
                    (v, origin)
                }
            };
            row.cells.push(SheetCell { col: c as u32, value, origin, ..Default::default() });
        }
        // A blank line is one empty field; there's nothing to keep but the row. (`,,` is three
        // empty fields, and keeps its last one so it's written back the same.)
        if blank && row.cells.len() == 1 && row.cells[0].value.is_empty() {
            row.cells.clear();
        }
        sheet.rows.push(row);
    }

    let mut doc = Document::new(Kind::Csv);
    doc.body = Body::Workbook { sheets: vec![sheet] };
    let line_ending = line_ending.unwrap_or(LineEnding::Lf);
    doc.extensions.insert(Dialect {
        delimiter,
        line_ending,
        encoding,
        quote_all,
        trailing_newline,
        sep_line,
        quote_spaces: !spaces_unquoted,
        decimal_comma,
        day_first,
    });
    Ok(doc)
}

/// Writes the document's first visible sheet as CSV, in the document's dialect if it was read
/// from CSV, else [`Dialect::default`]. Formulas write their last result.
pub fn write(doc: &Document) -> Result<Vec<u8>> {
    write_with(doc, &mut |_| None)
}

/// [`write`], with `shown` giving the text of a number that wasn't read from a field, such as
/// a date in its number format (`3/16/2026`), where `None` writes the number itself.
pub fn write_with(doc: &Document, shown: &mut dyn FnMut(&SheetCell) -> Option<String>) -> Result<Vec<u8>> {
    let Body::Workbook { sheets } = &doc.body else {
        return Err(Error::Invalid("only a workbook can be saved as CSV".into()));
    };
    let dialect = doc.extensions.get::<Dialect>().cloned().unwrap_or_default();
    let sheet = sheets.iter().find(|s| !s.hidden).or(sheets.first());
    let mut out = String::new();
    let eol = match dialect.line_ending {
        LineEnding::CrLf => "\r\n",
        LineEnding::Lf => "\n",
        LineEnding::Cr => "\r",
    };
    if dialect.sep_line {
        out.push_str(&format!("sep={}{eol}", dialect.delimiter));
    }
    let rows = sheet.map(|s| s.rows.as_slice()).unwrap_or_default();
    if let Some(last) = rows.last() {
        const MAX_CSV_EMITTED: u64 = 4_000_000;
        let line_count = u64::from(last.index) + 1;
        let mut emitted = line_count;
        for row in rows {
            let width = row.cells.last().map(|c| u64::from(c.col) + 1).unwrap_or(0);
            emitted = emitted.saturating_add(width);
            if emitted > MAX_CSV_EMITTED {
                return Err(Error::Invalid(format!("sheet exceeds CSV export size limit ({emitted} cells/lines > {MAX_CSV_EMITTED})")));
            }
        }
        if line_count > MAX_CSV_EMITTED {
            return Err(Error::Invalid(format!("sheet exceeds CSV export line limit ({line_count} lines > {MAX_CSV_EMITTED})")));
        }
    }
    let count = rows.last().map(|r| r.index as usize + 1).unwrap_or(0);
    let mut next = rows.iter().peekable();
    let mut field = String::new();
    for r in 0..count {
        if r > 0 {
            out.push_str(eol);
        }
        let Some(row) = next.next_if(|row| row.index as usize == r) else { continue };
        let width = row.cells.last().map(|c| c.col as usize + 1).unwrap_or(0);
        let mut cells = row.cells.iter().peekable();
        for c in 0..width {
            if c > 0 {
                out.push(dialect.delimiter);
            }
            let text = match cells.next_if(|cell| cell.col as usize == c) {
                Some(cell) => {
                    field.clear();
                    cell_field(cell, &dialect, shown, &mut field);
                    &field
                }
                None => "",
            };
            write_field(&mut out, text, &dialect);
        }
    }
    if dialect.trailing_newline && count > 0 {
        out.push_str(eol);
    }
    Ok(encode(&out, dialect.encoding))
}

/// A cell's field: as the file had it if it was read from one and holds the value it read as,
/// else its value.
fn cell_field(cell: &SheetCell, dialect: &Dialect, shown: &mut dyn FnMut(&SheetCell) -> Option<String>, out: &mut String) {
    if let Some(el) = csv_origin(cell) {
        if let Some(shape) = el.attr("shape").and_then(Shape::parse) {
            // A shape writes only a value it holds exactly.
            if shape.write(&cell.value, out) {
                return;
            }
            out.clear();
        } else if let [Node::Text(text)] = el.children.as_slice() {
            if infer(text, dialect.decimal_comma, dialect.day_first).as_ref() == Some(&cell.value) {
                out.push_str(text);
                return;
            }
        }
    }
    match &cell.value {
        Value::Text(t) => out.push_str(t),
        Value::Number(_) if let Some(text) = shown(cell) => out.push_str(&text),
        Value::Number(n) => {
            crate::model::write_number(*n, out);
            if dialect.decimal_comma {
                *out = out.replace('.', ",");
            }
        }
        v => out.push_str(&v.display()),
    }
}

fn write_field(out: &mut String, text: &str, d: &Dialect) {
    let needs =
        d.quote_all || text.contains([d.delimiter, '"', '\n', '\r']) || (d.quote_spaces && (text.starts_with(' ') || text.ends_with(' ')));
    if needs {
        out.push('"');
        out.push_str(&text.replace('"', "\"\""));
        out.push('"');
    } else {
        out.push_str(text);
    }
}

/// The local name of the origins that keep how fields were written.
const SOURCE: &str = "csv";

/// How a CSV file's fields were written, kept as their cells' origins. Fields of one shape
/// share an origin, `<csv shape="n2g,"/>` for every `1,234.50` (see [`Shape`]); any other field
/// (`.5`, `1e5`) keeps its own text, `<csv>.5</csv>`. `show` is the number format the cell
/// shows, as typing the field would give it.
struct Shapes {
    decimal_comma: bool,
    day_first: bool,
    /// Origins by shape and shown format.
    by_key: HashMap<String, Origin>,
    /// Buffers kept between fields to spare allocations.
    key: String,
    text: String,
}

impl Shapes {
    /// Whether writing `value` plainly gives `field`.
    fn plain(&mut self, value: &Value, field: &str) -> bool {
        self.text.clear();
        match value {
            Value::Number(n) => crate::model::write_number(*n, &mut self.text),
            Value::Bool(b) => self.text.push_str(if *b { "TRUE" } else { "FALSE" }),
            _ => return false,
        }
        if self.decimal_comma {
            self.text.len() == field.len() && self.text.chars().zip(field.chars()).all(|(a, b)| a == b || (a == '.' && b == ','))
        } else {
            self.text == field
        }
    }

    fn origin(&mut self, field: String, value: &Value, show: Option<&'static str>) -> Origin {
        self.key.clear();
        // The date formats typing gives a cell are the ones with a year.
        let shape = match show.is_some_and(|s| s.contains("yy")) {
            true => Shape::date_of(&field, self.day_first, &mut self.key),
            false => Shape::number_of(&field, self.decimal_comma, &mut self.key),
        };
        // A shape made from a field writes it back by construction (it has at most 15 digits,
        // which a number keeps exactly), except a percentage, which is stored divided by 100,
        // -0, and the first two months of 1900. Those are written out to check.
        let exact = |shape: Shape, text: &mut String| match shape {
            Shape::Number { percent: false, .. } if !matches!(value, Value::Number(n) if *n == 0.0 && n.is_sign_negative()) => true,
            // Before March 1900, Excel's days count a 29 February that never was.
            Shape::Date { .. } if matches!(value, Value::Number(n) if *n >= 61.0) => true,
            shape => {
                text.clear();
                shape.write(value, text) && *text == field
            }
        };
        if shape.is_some_and(|s| exact(s, &mut self.text)) {
            let spec = self.key.len();
            self.key.push('|');
            self.key.push_str(show.unwrap_or(""));
            if let Some(origin) = self.by_key.get(self.key.as_str()) {
                return origin.clone();
            }
            let mut el = Element::new("", SOURCE);
            el.set_attr("", "shape", &self.key[..spec]);
            if let Some(show) = show {
                el.set_attr("", "show", show);
            }
            let origin = Origin::new(el);
            self.by_key.insert(self.key.clone(), origin.clone());
            return origin;
        }
        let mut el = Element::new("", SOURCE);
        if let Some(show) = show {
            el.set_attr("", "show", show);
        }
        el.children.push(Node::Text(field));
        Origin::new(el)
    }
}

/// How a field writes its value, as a short code. A number is `n`, its decimals, then flags:
/// `g` and the character that groups thousands, `%` a percentage, `+` a plus sign, `(`
/// negatives in parentheses, `$`, `€` or `£` before it, `a`, the space or `_` for none and the
/// sign for a currency sign after it, `c` a decimal comma (`n2g.ca €` writes `1.234,50 €`). A date is `d`,
/// its order (`y` year first, `m` month first, `d` day first), its separator, then `2` or `1`
/// for the digits of its month and of its day (`dm/22` writes `03/05/2026`).
#[derive(Clone, Copy)]
enum Shape {
    Number {
        decimals: usize,
        group: Option<char>,
        percent: bool,
        plus: bool,
        parens: bool,
        currency: Option<char>,
        /// A currency sign after the amount, and the space before it if any.
        after: Option<(Option<char>, char)>,
        comma: bool,
    },
    Date {
        order: u8,
        sep: char,
        month: usize,
        day: usize,
    },
}

impl Shape {
    /// The shape of a number field (`-$1,234.50`, `(4)`, `+3`, `12.5%`), its code put in `key`.
    fn number_of(field: &str, decimal_comma: bool, key: &mut String) -> Option<Shape> {
        let (t, parens) = match field.strip_prefix('(').and_then(|t| t.strip_suffix(')')) {
            Some(t) => (t, true),
            None => (field, false),
        };
        let (t, plus) = match t.strip_prefix('+') {
            Some(t) => (t, true),
            None => (t.strip_prefix('-').unwrap_or(t), false),
        };
        let (t, currency) = match t.chars().next()? {
            c @ ('$' | '€' | '£') => (&t[c.len_utf8()..], Some(c)),
            _ => (t, None),
        };
        let after = match typed::currency_after(t) {
            (rest, Some(c)) => {
                let gap = t[rest.len()..t.len() - c.len_utf8()].chars().next();
                Some((rest, gap, c))
            }
            _ => None,
        };
        let t = after.map_or(t, |(rest, ..)| rest);
        let after = after.map(|(_, gap, c)| (gap, c));
        let (t, percent) = match t.strip_suffix('%') {
            Some(t) => (t, true),
            None => (t, false),
        };
        let point = if decimal_comma { ',' } else { '.' };
        let (int, decimals) = t.split_once(point).unwrap_or((t, ""));
        // `5.` has a point but no decimals for the shape to write.
        if t.ends_with(point) {
            return None;
        }
        let group = int.chars().find(|c| !c.is_ascii_digit());
        // Groups of three after the first, which has one to three digits: what the shape writes.
        let grouped = |g: char| {
            let mut groups = int.split(g);
            groups.next().is_some_and(|first| (1..=3).contains(&first.len())) && groups.all(|part| part.len() == 3)
        };
        let int_ok = int.starts_with(|c: char| c.is_ascii_digit())
            && !(int.starts_with('0') && int.len() > 1)
            && int.chars().all(|c| c.is_ascii_digit() || Some(c) == group)
            && group.is_none_or(|g| (g == if decimal_comma { '.' } else { ',' } || typed::SPACES.contains(&g)) && grouped(g));
        if !int_ok || !decimals.bytes().all(|b| b.is_ascii_digit()) || decimals.len() > 15 {
            return None;
        }
        key.push('n');
        key.push_str(itoa::Buffer::new().format(decimals.len()));
        if let Some(g) = group {
            key.push('g');
            key.push(g);
        }
        for (on, flag) in [(percent, '%'), (plus, '+'), (parens, '('), (decimal_comma, 'c')] {
            if on {
                key.push(flag);
            }
        }
        if let Some(c) = currency {
            key.push(c);
        }
        if let Some((gap, c)) = after {
            key.push('a');
            key.push(gap.unwrap_or('_'));
            key.push(c);
        }
        Some(Shape::Number { decimals: decimals.len(), group, percent, plus, parens, currency, after, comma: decimal_comma })
    }

    /// The shape of a date field (`03/15/2026`, `2026-3-15`, `1.7.2026`), its code put in `key`.
    fn date_of(field: &str, day_first: bool, key: &mut String) -> Option<Shape> {
        let sep = field.chars().find(|c| matches!(c, '-' | '/' | '.'))?;
        let mut parts = field.split(sep);
        let (a, b, c) = (parts.next()?, parts.next()?, parts.next()?);
        let (order, month, day) = if a.len() == 4 {
            ('y', b, c)
        } else if sep == '.' || day_first {
            ('d', b, a)
        } else {
            ('m', a, b)
        };
        if parts.next().is_some() || !(1..=2).contains(&month.len()) || !(1..=2).contains(&day.len()) {
            return None;
        }
        key.push('d');
        key.push(order);
        key.push(sep);
        key.push(if month.len() == 2 { '2' } else { '1' });
        key.push(if day.len() == 2 { '2' } else { '1' });
        Some(Shape::Date { order: order as u8, sep, month: month.len(), day: day.len() })
    }

    fn parse(code: &str) -> Option<Shape> {
        let mut chars = code.chars();
        match chars.next()? {
            'n' => {
                let rest = chars.as_str();
                let digits = rest.bytes().take_while(u8::is_ascii_digit).count();
                let decimals = rest[..digits].parse().ok()?;
                let mut shape = Shape::Number {
                    decimals,
                    group: None,
                    percent: false,
                    plus: false,
                    parens: false,
                    currency: None,
                    after: None,
                    comma: false,
                };
                let Shape::Number { group, percent, plus, parens, currency, after, comma, .. } = &mut shape else { unreachable!() };
                let mut flags = rest[digits..].chars();
                while let Some(flag) = flags.next() {
                    match flag {
                        'g' => *group = Some(flags.next()?),
                        '%' => *percent = true,
                        '+' => *plus = true,
                        '(' => *parens = true,
                        'c' => *comma = true,
                        'a' => {
                            let gap = flags.next()?;
                            *after = Some(((gap != '_').then_some(gap), flags.next()?));
                        }
                        c @ ('$' | '€' | '£') => *currency = Some(c),
                        _ => return None,
                    }
                }
                Some(shape)
            }
            'd' => {
                let (order, sep, month, day) = (chars.next()?, chars.next()?, chars.next()?, chars.next()?);
                let digits = |c: char| if c == '2' { 2 } else { 1 };
                Some(Shape::Date { order: order as u8, sep, month: digits(month), day: digits(day) })
            }
            _ => None,
        }
    }

    /// Writes `value` in this shape to `out`, or returns false when the shape can't write it
    /// exactly (`1.234` in a shape with two decimals).
    fn write(self, value: &Value, out: &mut String) -> bool {
        let Value::Number(n) = *value else { return false };
        match self {
            Shape::Number { decimals, group, percent, plus, parens, currency, after, comma } => {
                let shown = if percent { n * 100.0 } else { n };
                let mut buf = Digits { bytes: [0; 40], len: 0 };
                if std::fmt::Write::write_fmt(&mut buf, format_args!("{:.*}", decimals, shown.abs())).is_err() {
                    return false;
                }
                let digits = buf.as_str();
                let exact = digits.parse::<f64>().ok().map(|d| if percent { d / 100.0 } else { d });
                if exact != Some(n.abs()) {
                    return false;
                }
                let negative = n < 0.0;
                if negative && parens {
                    out.push('(');
                } else if negative {
                    out.push('-');
                } else if plus {
                    out.push('+');
                }
                if let Some(c) = currency {
                    out.push(c);
                }
                let (int, frac) = digits.split_once('.').unwrap_or((digits, ""));
                let point = if comma { ',' } else { '.' };
                for (i, d) in int.chars().enumerate() {
                    if let Some(g) = group.filter(|_| i > 0 && (int.len() - i).is_multiple_of(3)) {
                        out.push(g);
                    }
                    out.push(d);
                }
                if !frac.is_empty() {
                    out.push(point);
                    out.push_str(frac);
                }
                if percent {
                    out.push('%');
                }
                if let Some((gap, c)) = after {
                    out.extend(gap);
                    out.push(c);
                }
                if negative && parens {
                    out.push(')');
                }
                true
            }
            Shape::Date { order, sep, month, day } => {
                if n.fract() != 0.0 || n < 61.0 {
                    return false;
                }
                let Some(date) = dates::from_serial(n, DateSystem::From1900) else { return false };
                let (y, m, d) = ((date.year as u32, 4), (date.month, month), (date.day, day));
                let parts = match order {
                    b'y' => [y, m, d],
                    b'd' => [d, m, y],
                    _ => [m, d, y],
                };
                for (i, (value, width)) in parts.into_iter().enumerate() {
                    if i > 0 {
                        out.push(sep);
                    }
                    if width == 2 && value < 10 {
                        out.push('0');
                    }
                    out.push_str(itoa::Buffer::new().format(value));
                }
                true
            }
        }
    }
}

/// A short number's digits, written without allocating.
struct Digits {
    bytes: [u8; 40],
    len: usize,
}

impl Digits {
    fn as_str(&self) -> &str {
        std::str::from_utf8(&self.bytes[..self.len]).unwrap_or("")
    }
}

impl std::fmt::Write for Digits {
    fn write_str(&mut self, s: &str) -> std::fmt::Result {
        let end = self.len + s.len();
        self.bytes.get_mut(self.len..end).ok_or(std::fmt::Error)?.copy_from_slice(s.as_bytes());
        self.len = end;
        Ok(())
    }
}

/// The origin that has a CSV file write a cell holding `value` the way `text` was typed into
/// it (`4250.00`, `03/15/2026`), or none when the file would read `text` as something else.
pub fn typed_origin(text: &str, value: &Value, dialect: &Dialect) -> Origin {
    let mut shapes = Shapes {
        decimal_comma: dialect.decimal_comma,
        day_first: dialect.day_first,
        by_key: HashMap::new(),
        key: String::new(),
        text: String::new(),
    };
    match typed_field(text, dialect.decimal_comma, dialect.day_first) {
        Some((v, show)) if v == *value && !(show.is_none() && shapes.plain(&v, text)) => shapes.origin(text.to_string(), &v, show),
        _ => Origin::default(),
    }
}

fn csv_origin(cell: &SheetCell) -> Option<&Element> {
    cell.origin.get().filter(|el| el.is("", SOURCE))
}

/// Whether a cell's origin says how a CSV field was written.
pub fn has_field_origin(cell: &SheetCell) -> bool {
    csv_origin(cell).is_some()
}

/// How a cell's field was written in the CSV file it was read from (`-62.30`, `$5`,
/// `1/31/2026`), when its value writes differently. For a cell changed since, the field its
/// new value would be in the same shape; `None` when the shape can't write it.
pub fn field_text(cell: &SheetCell) -> Option<Cow<'_, str>> {
    let el = csv_origin(cell)?;
    if let Some(code) = el.attr("shape") {
        let mut out = String::new();
        return Shape::parse(code)?.write(&cell.value, &mut out).then_some(Cow::Owned(out));
    }
    match el.children.as_slice() {
        [Node::Text(t)] => Some(Cow::Borrowed(t)),
        _ => None,
    }
}

/// The number format a cell read from a CSV field shows, as typing the field would give it:
/// a date's, a percentage's or money's.
pub fn shown_format(cell: &SheetCell) -> Option<&str> {
    csv_origin(cell)?.attr("show")
}

/// What a CSV field holds, when it isn't text: a number, a date or TRUE or FALSE, read as
/// typing it into a cell reads it ([`typed`]). IDs that look like numbers (`02134`, a card
/// number) stay text.
pub fn infer(field: &str, decimal_comma: bool, day_first: bool) -> Option<Value> {
    typed_field(field, decimal_comma, day_first).map(|(v, _)| v)
}

/// [`infer`], with the number format typing the field would give its cell.
fn typed_field(field: &str, decimal_comma: bool, day_first: bool) -> Option<(Value, Option<&'static str>)> {
    if field.is_empty() || field.contains(['\n', '\r', '\t']) {
        return None;
    }
    let first = field.trim_start().chars().next()?;
    if first.is_ascii_digit() || matches!(first, '-' | '+' | '.' | ',' | '(' | '$' | '€' | '£') {
        let swapped;
        let number = if decimal_comma && field.contains([',', '.']) {
            swapped = swap_separators(field);
            &swapped
        } else {
            field
        };
        if let Some(n) = typed::parse_number(number).filter(|_| !typed::looks_like_an_id(number)) {
            return Some((Value::Number(n), typed::number_format(number)));
        }
        if let Some((date, show)) = typed::parse_date_ordered(field, day_first) {
            return Some((Value::Number(dates::to_serial(date, DateSystem::From1900)), Some(show)));
        }
        return None;
    }
    let t = field.trim();
    if t.eq_ignore_ascii_case("true") || t.eq_ignore_ascii_case("false") {
        return Some((Value::Bool(t.eq_ignore_ascii_case("true")), None));
    }
    None
}

/// `1.240,50` as `1,240.50`.
fn swap_separators(field: &str) -> String {
    field
        .chars()
        .map(|c| match c {
            '.' => ',',
            ',' => '.',
            c => c,
        })
        .collect()
}

/// How the file writes numbers and dates: whether numbers have a decimal comma (`1.240,50`), and
/// whether slashed dates put the day first (`31/01/2026`). The fields that only read one way
/// vote; a comma-separated file never has decimal commas.
fn conventions(records: &[Vec<String>], delimiter: char) -> (bool, bool) {
    let (mut comma, mut point, mut day, mut month) = (0usize, 0usize, 0usize, 0usize);
    for field in records.iter().take(5000).flatten() {
        if delimiter != ',' && field.contains([',', '.']) {
            let us = typed::parse_number(field).is_some();
            let eu = typed::parse_number(&swap_separators(field)).is_some();
            comma += usize::from(eu && !us);
            point += usize::from(us && !eu);
        }
        if field.contains('/') {
            let parts: Vec<&str> = field.trim().split('/').collect();
            if let [a, b, y] = parts.as_slice() {
                if let (Ok(a), Ok(b), 4) = (a.parse::<u32>(), b.parse::<u32>(), y.len()) {
                    day += usize::from(a > 12 && b <= 12);
                    month += usize::from(b > 12 && a <= 12);
                }
            }
        }
    }
    (comma > point, day > month)
}

/// Splits CSV text into records. Lenient where files are commonly wrong: a quote inside an
/// unquoted field is just a character, and text after a closing quote joins the field.
struct Parsed {
    records: Vec<Vec<String>>,
    /// Every field was quoted.
    quote_all: bool,
    /// The first line ending outside quotes (inside them, line breaks are field text).
    line_ending: Option<LineEnding>,
    /// Some unquoted field starts or ends with a space.
    spaces_unquoted: bool,
}

fn parse(text: &str, delimiter: char) -> Parsed {
    let mut records = Vec::new();
    let mut record = Vec::new();
    let mut field = String::new();
    let mut quoted_fields = 0usize;
    let mut fields = 0usize;
    let mut chars = text.chars().peekable();
    let mut at_start = true;
    let mut in_quotes = false;
    let mut was_quoted = false;
    let mut line_ending = None;
    let mut spaces_unquoted = false;
    let mut end_field = |record: &mut Vec<String>, field: &mut String, was_quoted: &mut bool, fields: &mut usize, quoted: &mut usize| {
        if !*was_quoted && (field.starts_with(' ') || field.ends_with(' ')) {
            spaces_unquoted = true;
        }
        record.push(std::mem::take(field));
        *fields += 1;
        if *was_quoted {
            *quoted += 1;
        }
        *was_quoted = false;
    };
    while let Some(c) = chars.next() {
        if in_quotes {
            if c == '"' {
                if chars.peek() == Some(&'"') {
                    chars.next();
                    field.push('"');
                } else {
                    in_quotes = false;
                }
            } else {
                field.push(c);
            }
            continue;
        }
        match c {
            '"' if at_start => {
                in_quotes = true;
                was_quoted = true;
                at_start = false;
            }
            c if c == delimiter => {
                end_field(&mut record, &mut field, &mut was_quoted, &mut fields, &mut quoted_fields);
                at_start = true;
            }
            '\r' | '\n' => {
                let ending = if c == '\n' {
                    LineEnding::Lf
                } else if chars.next_if_eq(&'\n').is_some() {
                    LineEnding::CrLf
                } else {
                    LineEnding::Cr
                };
                line_ending.get_or_insert(ending);
                end_field(&mut record, &mut field, &mut was_quoted, &mut fields, &mut quoted_fields);
                records.push(std::mem::take(&mut record));
                at_start = true;
            }
            c => {
                field.push(c);
                at_start = false;
            }
        }
    }
    // The last line, unless the file ended with a line ending.
    if !at_start || !record.is_empty() || in_quotes || !field.is_empty() {
        end_field(&mut record, &mut field, &mut was_quoted, &mut fields, &mut quoted_fields);
        records.push(record);
    }
    let quote_all = fields > 0 && quoted_fields == fields;
    Parsed { records, quote_all, line_ending, spaces_unquoted }
}

/// The delimiter that splits the first lines into the same number of fields most often:
/// comma, semicolon (Excel in much of Europe), tab or pipe.
fn sniff_delimiter(text: &str, tab_hint: bool) -> char {
    if tab_hint {
        return '\t';
    }
    let sample: String = text.chars().take(64 * 1024).collect();
    let mut best = (if tab_hint { '\t' } else { ',' }, 0usize, 0usize);
    for d in [',', ';', '\t', '|'] {
        let records = parse(&sample, d).records;
        let lines: Vec<usize> = records.iter().take(50).filter(|r| !(r.len() == 1 && r[0].is_empty())).map(Vec::len).collect();
        let Some(&first) = lines.first() else { continue };
        if first < 2 {
            continue;
        }
        // Lines that agree with the first, then how many fields: more agreement wins.
        let agree = lines.iter().filter(|&&n| n == first).count();
        if (agree, first) > (best.1, best.2) {
            best = (d, agree, first);
        }
    }
    best.0
}

fn decode(bytes: &[u8]) -> Result<(String, Encoding)> {
    let utf16 = |b: &[u8], f: fn([u8; 2]) -> u16| -> Result<String> {
        if !b.len().is_multiple_of(2) {
            return Err(Error::Invalid("truncated UTF-16 text".into()));
        }
        let units: Vec<u16> = b.as_chunks::<2>().0.iter().map(|c| f(*c)).collect();
        String::from_utf16(&units).map_err(|e| Error::Invalid(format!("not valid UTF-16 text: {e}")))
    };
    Ok(match bytes {
        [0xEF, 0xBB, 0xBF, rest @ ..] => (String::from_utf8_lossy(rest).into_owned(), Encoding::Utf8Bom),
        [0xFF, 0xFE, rest @ ..] => (utf16(rest, u16::from_le_bytes)?, Encoding::Utf16Le),
        [0xFE, 0xFF, rest @ ..] => (utf16(rest, u16::from_be_bytes)?, Encoding::Utf16Be),
        _ => match std::str::from_utf8(bytes) {
            Ok(s) => (s.to_string(), Encoding::Utf8),
            Err(_) => (bytes.iter().map(|&b| windows_1252(b)).collect(), Encoding::Windows1252),
        },
    })
}

fn encode(text: &str, encoding: Encoding) -> Vec<u8> {
    match encoding {
        Encoding::Utf8 => text.as_bytes().to_vec(),
        Encoding::Utf8Bom => [&[0xEF, 0xBB, 0xBF][..], text.as_bytes()].concat(),
        Encoding::Utf16Le => [0xFF, 0xFE].into_iter().chain(text.encode_utf16().flat_map(u16::to_le_bytes)).collect(),
        Encoding::Utf16Be => [0xFE, 0xFF].into_iter().chain(text.encode_utf16().flat_map(u16::to_be_bytes)).collect(),
        Encoding::Windows1252 => {
            let bytes: Option<Vec<u8>> = text.chars().map(to_windows_1252).collect();
            // Text that Windows-1252 can't hold (it was edited) is saved as UTF-8 with a BOM.
            bytes.unwrap_or_else(|| encode(text, Encoding::Utf8Bom))
        }
    }
}

/// Windows-1252 is Latin-1 except for 0x80–0x9F.
const CP1252_HIGH: [char; 32] = [
    '€', '\u{81}', '‚', 'ƒ', '„', '…', '†', '‡', 'ˆ', '‰', 'Š', '‹', 'Œ', '\u{8D}', 'Ž', '\u{8F}', '\u{90}', '‘', '’', '“', '”', '•', '–',
    '—', '˜', '™', 'š', '›', 'œ', '\u{9D}', 'ž', 'Ÿ',
];

fn windows_1252(b: u8) -> char {
    match b {
        0x80..=0x9F => CP1252_HIGH[(b - 0x80) as usize],
        b => b as char,
    }
}

fn to_windows_1252(c: char) -> Option<u8> {
    match c as u32 {
        n @ (0..=0x7F | 0xA0..=0xFF) => Some(n as u8),
        _ => CP1252_HIGH.iter().position(|&h| h == c).map(|i| 0x80 + i as u8),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::CellRef;

    fn round_trip(src: &[u8]) -> Document {
        let doc = read(src, "Sheet1", false).unwrap();
        assert_eq!(write(&doc).unwrap(), src, "{:?}", String::from_utf8_lossy(src));
        doc
    }

    #[test]
    fn reads_rfc_4180() {
        let doc = round_trip(b"name,qty,note\r\n\"Smith, J\",3,\"said \"\"hi\"\"\"\r\nLee,4,\r\n");
        assert_eq!(doc.sheet_value(CellRef::new(1, 0)), Some(&Value::Text("Smith, J".into())));
        assert_eq!(doc.sheet_value(CellRef::new(1, 1)), Some(&Value::Number(3.0)));
        assert_eq!(doc.sheet_value(CellRef::new(1, 2)), Some(&Value::Text("said \"hi\"".into())));
        assert_eq!(doc.sheet_value(CellRef::new(2, 2)), Some(&Value::Empty));
        let d = doc.extensions.get::<Dialect>().unwrap();
        assert_eq!((d.delimiter, d.line_ending, d.encoding, d.trailing_newline), (',', LineEnding::CrLf, Encoding::Utf8, true));
    }

    fn values(doc: &Document, row: u32) -> Vec<Value> {
        let Body::Workbook { sheets } = &doc.body else { unreachable!() };
        let row = sheets[0].rows.iter().find(|r| r.index == row).unwrap();
        row.cells.iter().map(|c| c.value.clone()).collect()
    }

    #[test]
    fn amounts_read_as_numbers_and_save_back_as_written() {
        let src =
            b"Date,Amount,Balance,Fee,Change,Share\r\n03/15/2026,-62.30,\"4,250.00\",$1.50,+3,12%\r\n2026-03-16,1e5,-0,.5,(4),-$1.00\r\n";
        let doc = round_trip(src);
        let row = values(&doc, 1);
        assert_eq!(row[0], Value::Number(46096.0), "March 15, 2026");
        assert_eq!(row[1..], [Value::Number(-62.3), Value::Number(4250.0), Value::Number(1.5), Value::Number(3.0), Value::Number(0.12)]);
        let row = values(&doc, 2);
        assert_eq!(
            row,
            [Value::Number(46097.0), Value::Number(1e5), Value::Number(-0.0), Value::Number(0.5), Value::Number(-4.0), Value::Number(-1.0)]
        );
    }

    #[test]
    fn ids_and_words_stay_text() {
        let src =
            b"02134,007,4111111111111111,12345678901234567890,+14155550123,555-123-4567,(555) 123-4567,1.2.3,inf,NaN,=SUM(A1),13/13/2026\n";
        let doc = round_trip(src);
        for v in values(&doc, 0) {
            assert!(matches!(v, Value::Text(_)), "{v:?}");
        }
        let doc = round_trip(b"true,FALSE,True\n");
        assert_eq!(values(&doc, 0), [Value::Bool(true), Value::Bool(false), Value::Bool(true)]);
    }

    #[test]
    fn plain_numbers_keep_no_origin() {
        let doc = round_trip(b"3,-2.5,1250,TRUE\n");
        let Body::Workbook { sheets } = &doc.body else { unreachable!() };
        assert!(sheets[0].rows[0].cells.iter().all(|c| !has_field_origin(c)), "nothing to keep");
    }

    #[test]
    fn edited_cells_write_their_new_value() {
        let mut doc = read(b"a,-62.30,4250.00,01/02/2026,1e5\n", "Sheet1", false).unwrap();
        let Body::Workbook { sheets } = &mut doc.body else { unreachable!() };
        // A new value keeps the field's shape where the shape writes it exactly.
        sheets[0].set(CellRef::new(0, 1), Value::Number(-70.0));
        sheets[0].set(CellRef::new(0, 2), Value::Number(1.234));
        sheets[0].set(CellRef::new(0, 4), Value::Number(7.0));
        assert_eq!(write(&doc).unwrap(), b"a,-70.00,1.234,01/02/2026,7\n");
        let Body::Workbook { sheets } = &mut doc.body else { unreachable!() };
        sheets[0].cell_mut(CellRef::new(0, 1)).origin = Origin::default();
        assert_eq!(write(&doc).unwrap(), b"a,-70,1.234,01/02/2026,7\n");
    }

    #[test]
    fn european_files() {
        let src =
            "\u{feff}Buchungstag;Betrag;Saldo;Kunde\r\n01.07.2026;-1.240,00;12.345,67;02134\r\n15.07.2026;2.500;0,50;Café\r\n".as_bytes();
        let doc = round_trip(src);
        let d = doc.extensions.get::<Dialect>().unwrap();
        assert!(d.decimal_comma && !d.day_first);
        assert_eq!(values(&doc, 1)[..3], [Value::Number(46204.0), Value::Number(-1240.0), Value::Number(12345.67)]);
        assert_eq!(values(&doc, 1)[3], Value::Text("02134".into()));
        assert_eq!(values(&doc, 2)[1..3], [Value::Number(2500.0), Value::Number(0.5)]);
        // An edited amount is written with the file's decimal comma.
        let mut doc = doc;
        let Body::Workbook { sheets } = &mut doc.body else { unreachable!() };
        sheets[0].cell_mut(CellRef::new(2, 2)).origin = Origin::default();
        sheets[0].set(CellRef::new(2, 2), Value::Number(-3.25));
        assert!(String::from_utf8_lossy(&write(&doc).unwrap()).contains("2.500;-3,25;Café"));
        // A semicolon file with decimal points reads them as points.
        let doc = round_trip(b"a;b\n1.234;62.30\n");
        assert!(!doc.extensions.get::<Dialect>().unwrap().decimal_comma);
        assert_eq!(values(&doc, 1), [Value::Number(1.234), Value::Number(62.3)]);
        // Comma-separated files never have decimal commas.
        let doc = round_trip(b"a,\"1,5\"\n");
        assert_eq!(values(&doc, 0)[1], Value::Text("1,5".into()));
    }

    #[test]
    fn currency_signs_after_amounts_and_spaces_between_thousands() {
        let src = "Date;Montant;Solde;Frais\n31/07/2026;-62,30 €;1\u{202f}240,00 €;1,50€\n01/08/2026;1.240,00 €;12\u{a0}345,67;(4 €)\n"
            .as_bytes();
        let doc = round_trip(src);
        assert!(doc.extensions.get::<Dialect>().unwrap().decimal_comma);
        assert_eq!(values(&doc, 1)[1..], [Value::Number(-62.3), Value::Number(1240.0), Value::Number(1.5)]);
        assert_eq!(values(&doc, 2)[1..], [Value::Number(1240.0), Value::Number(12345.67), Value::Number(-4.0)]);
        let Body::Workbook { sheets } = &doc.body else { unreachable!() };
        assert_eq!(shown_format(&sheets[0].rows[1].cells[1]), Some("#,##0.00\" €\""));
        let doc = round_trip(b"Amount,Fee,Total\n12.50 $,$1.00,1 240.00\n");
        assert_eq!(values(&doc, 1), [Value::Number(12.5), Value::Number(1.0), Value::Number(1240.0)]);
    }

    #[test]
    fn spaces_around_amounts_write_back() {
        // A space at either end is not a thousands separator: these keep their own text.
        let doc = round_trip(b"\"1 \",\" 1\",\"12 345 \",1  \xe2\x82\xac,1 2,1 234\n");
        let row = values(&doc, 0);
        assert_eq!(row[..3], [Value::Number(1.0), Value::Number(1.0), Value::Number(12345.0)]);
        assert_eq!(row[4], Value::Text("1 2".into()));
        assert_eq!(row[5], Value::Number(1234.0));
        let doc = round_trip(b"0 000,0 123,0\n");
        assert_eq!(values(&doc, 0), [Value::Text("0 000".into()), Value::Text("0 123".into()), Value::Number(0.0)]);
    }

    /// Every field up to `len` characters long made of what amounts are made of: each that reads
    /// as a value must write back as it was, in both conventions.
    fn every_short_field_writes_back(len: u32) {
        let alphabet: Vec<char> = "01 ,.$€%()+-\u{a0}/".chars().collect();
        for n in 1..=len {
            for mut i in 0..(alphabet.len() as u64).pow(n) {
                let field: String = (0..n)
                    .map(|_| {
                        let c = alphabet[(i % alphabet.len() as u64) as usize];
                        i /= alphabet.len() as u64;
                        c
                    })
                    .collect();
                for (decimal_comma, day_first) in [(false, false), (true, true)] {
                    let mut shapes = Shapes { decimal_comma, day_first, by_key: HashMap::new(), key: String::new(), text: String::new() };
                    let Some((value, show)) = typed_field(&field, decimal_comma, day_first) else { continue };
                    if show.is_none() && shapes.plain(&value, &field) {
                        continue;
                    }
                    let origin = shapes.origin(field.clone(), &value, show);
                    let cell = SheetCell { value, origin, ..Default::default() };
                    assert_eq!(field_text(&cell).as_deref(), Some(field.as_str()), "{field:?} {decimal_comma}");
                }
            }
        }
    }

    #[test]
    fn every_short_amount_writes_back() {
        every_short_field_writes_back(4);
    }

    #[test]
    #[ignore = "slow in a debug build"]
    fn every_longer_amount_writes_back() {
        every_short_field_writes_back(6);
    }

    #[test]
    fn slashed_dates_put_the_day_first_when_the_file_does() {
        let doc = round_trip(b"31/01/2026,03/02/2026\n");
        assert!(doc.extensions.get::<Dialect>().unwrap().day_first);
        assert_eq!(values(&doc, 0), [Value::Number(46053.0), Value::Number(46056.0)]);
        let doc = round_trip(b"01/31/2026,03/02/2026\n");
        assert_eq!(values(&doc, 0), [Value::Number(46053.0), Value::Number(46083.0)]);
    }

    #[test]
    fn many_amounts_and_dates_write_back_exactly() {
        // Amounts with up to 15 digits and every shape, and dates of every width, in both
        // conventions: the shapes made from them must give the same text back.
        let mut seed = 0x2545_f491_4f6c_dd1du64;
        let mut next = |n: u64| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            seed % n
        };
        for comma in [false, true] {
            let mut src = String::from("a;b;c;d\n");
            let mut phones = 0;
            for _ in 0..4000 {
                let int_digits = 1 + next(12) as usize;
                let decimals = next(4.min(16 - int_digits as u64)) as usize;
                let mut int: String =
                    (0..int_digits).map(|i| char::from(b'0' + if i == 0 { 1 + next(9) } else { next(10) } as u8)).collect();
                if next(2) == 0 && int.len() > 3 {
                    let mut grouped = String::new();
                    let group = [if comma { '.' } else { ',' }, ' ', '\u{a0}', '\u{202f}'][next(4) as usize];
                    for (i, c) in int.chars().enumerate() {
                        if i > 0 && (int.len() - i).is_multiple_of(3) {
                            grouped.push(group);
                        }
                        grouped.push(c);
                    }
                    int = grouped;
                }
                let frac: String = (0..decimals).map(|_| char::from(b'0' + next(10) as u8)).collect();
                let mut field = if frac.is_empty() { int } else { format!("{int}{}{frac}", if comma { ',' } else { '.' }) };
                field = match next(9) {
                    0 => format!("-{field}"),
                    1 => format!("${field}"),
                    2 => format!("-€{field}"),
                    3 => format!("({field})"),
                    5 => format!("{field} €"),
                    6 => format!("-{field}\u{a0}$"),
                    7 => format!("({field}£)"),
                    4 => {
                        // `+` and eight or more digits is a phone number, kept as text.
                        phones += usize::from(!field.contains(['.', ',']) && field.chars().filter(char::is_ascii_digit).count() >= 8);
                        format!("+{field}")
                    }
                    _ => field,
                };
                let (y, m, d) = (1900 + next(200), 1 + next(12), 1 + next(28));
                let date = match next(4) {
                    0 => format!("{y}-{m:02}-{d:02}"),
                    1 => format!("{m}/{d}/{y}"),
                    2 => format!("{d:02}.{m:02}.{y}"),
                    _ => format!("{m:02}/{d:02}/{y}"),
                };
                let pct = format!(
                    "{}{}%",
                    next(100),
                    if next(2) == 0 {
                        ""
                    } else if comma {
                        ",5"
                    } else {
                        ".5"
                    }
                );
                src.push_str(&format!("{field};{date};{pct};x\n"));
            }
            let doc = read(src.as_bytes(), "Sheet1", false).unwrap();
            let back = String::from_utf8(write(&doc).unwrap()).unwrap();
            let wrong: Vec<(&str, &str)> = src.lines().zip(back.lines()).filter(|(a, b)| a != b).take(8).collect();
            assert!(wrong.is_empty(), "{wrong:#?}");
            assert_eq!(doc.extensions.get::<Dialect>().unwrap().decimal_comma, comma);
            let Body::Workbook { sheets } = &doc.body else { unreachable!() };
            let numbers = sheets[0].rows.iter().flat_map(|r| &r.cells).filter(|c| matches!(c.value, Value::Number(_))).count();
            assert_eq!(numbers, 4000 * 3 - phones, "every amount, date and percentage is a number");
        }
    }

    #[test]
    fn fields_that_look_alike_share_one_origin() {
        let src = b"03/15/2026,-62.30,\"4,250.00\",$1.50,12.5%,(4),+3,.5,1e5,3/5/2026\n03/16/2026,-1.20,\"1,000.10\",$2.00,0.5%,(5),+4,.25,2e5,3/05/2026\n";
        let doc = round_trip(src);
        let Body::Workbook { sheets } = &doc.body else { unreachable!() };
        let [a, b] = [&sheets[0].rows[0].cells, &sheets[0].rows[1].cells];
        for c in 0..7 {
            assert_eq!(a[c].origin.id(), b[c].origin.id(), "column {c}");
            assert!(a[c].origin.get().unwrap().attr("shape").is_some(), "column {c}");
        }
        for c in 7..10 {
            assert_ne!(a[c].origin.id(), b[c].origin.id(), "column {c} keeps each field's text");
        }
        let shown: Vec<Option<&str>> = a.iter().map(shown_format).collect();
        assert_eq!(shown[..5], [Some("m/d/yyyy"), None, None, Some("\"$\"#,##0.00"), Some("0%")]);
        assert_eq!(field_text(&b[3]).as_deref(), Some("$2.00"));
        let doc = round_trip(b"Datum;Betrag;Text\n03/02/2026;1.240,50;a\n31/01/2026;-0,10;b\n");
        let Body::Workbook { sheets } = &doc.body else { unreachable!() };
        let date = sheets[0].rows[1].cells[0].origin.get().unwrap();
        assert_eq!((date.attr("show"), date.attr("shape")), (Some("dd/mm/yyyy"), Some("dd/22")));
        let amount = sheets[0].rows[1].cells[1].origin.get().unwrap();
        assert_eq!(amount.attr("shape"), Some("n2g.c"));
    }

    #[test]
    fn dialects() {
        let doc = round_trip(b"a;b;c\n1;2;3\n");
        assert_eq!(doc.extensions.get::<Dialect>().unwrap().delimiter, ';');
        let doc = round_trip(b"a\tb, c\td\n1\t2\t3");
        assert_eq!(doc.extensions.get::<Dialect>().unwrap().delimiter, '\t');
        assert!(!doc.extensions.get::<Dialect>().unwrap().trailing_newline);
        let doc = round_trip(b"sep=;\r\na;b\r\n");
        assert!(doc.extensions.get::<Dialect>().unwrap().sep_line);
        assert_eq!(doc.sheet_value(CellRef::new(0, 1)), Some(&Value::Text("b".into())));
        round_trip(b"\"a\",\"b\"\n\"1\",\"x\"\n");
        round_trip(b"one\rtwo\r");
    }

    #[test]
    fn ragged_rows_blank_lines_and_line_breaks_in_fields() {
        let doc = round_trip(b"a,b,c\n\nd\n,,e\n\"two\nlines\",x\n");
        assert_eq!(doc.sheet_value(CellRef::new(4, 0)), Some(&Value::Text("two\nlines".into())));
        assert_eq!(doc.sheet_value(CellRef::new(3, 2)), Some(&Value::Text("e".into())));
        round_trip(b"a,b,\n");
    }

    #[test]
    fn line_endings_come_from_outside_quotes() {
        let doc = round_trip(b"\"a\r\nb\",c\nd,e\n");
        assert_eq!(doc.extensions.get::<Dialect>().unwrap().line_ending, LineEnding::Lf);
        let doc = round_trip(b"one,\"x\ny\"\rtwo\r");
        assert_eq!(doc.extensions.get::<Dialect>().unwrap().line_ending, LineEnding::Cr);
    }

    #[test]
    fn empty_rows_in_the_used_range_keep_their_commas() {
        let doc = round_trip(b"a,b,c\r\n,,\r\n1,2,3\r\n");
        let Body::Workbook { sheets } = &doc.body else { unreachable!() };
        assert_eq!(sheets[0].rows[1].cells.len(), 1, "the last field marks the width");
    }

    #[test]
    fn spaces_are_quoted_only_if_the_file_quoted_them() {
        round_trip(b"name, age\nBob, 3\n");
        round_trip(b"\" padded \",x\n");
    }

    #[test]
    fn encodings() {
        round_trip("\u{feff}café,1\r\n".as_bytes());
        let mut utf16 = vec![0xFF, 0xFE];
        utf16.extend("naïve\t2\r\n".encode_utf16().flat_map(u16::to_le_bytes));
        let doc = round_trip(&utf16);
        assert_eq!(doc.sheet_value(CellRef::new(0, 0)), Some(&Value::Text("naïve".into())));
        // "café €5" in Windows-1252.
        let doc = round_trip(b"caf\xe9,\x805\n");
        assert_eq!(doc.sheet_value(CellRef::new(0, 1)), Some(&Value::Number(5.0)));
        assert_eq!(doc.extensions.get::<Dialect>().unwrap().encoding, Encoding::Windows1252);
    }

    #[test]
    fn new_workbooks_write_excel_style() {
        let mut doc = Document::new(Kind::Sheets);
        let Body::Workbook { sheets } = &mut doc.body else { unreachable!() };
        sheets[0].set(CellRef::new(0, 0), Value::Text("x, y".into()));
        sheets[0].set(CellRef::new(0, 2), Value::Bool(true));
        sheets[0].set(CellRef::new(1, 1), Value::Number(0.5));
        assert_eq!(write(&doc).unwrap(), b"\xEF\xBB\xBF\"x, y\",,TRUE\r\n,0.5\r\n");
    }

    #[test]
    fn empty_input() {
        let doc = read(b"", "Sheet1", false).unwrap();
        assert_eq!(write(&doc).unwrap(), b"");
    }
}
