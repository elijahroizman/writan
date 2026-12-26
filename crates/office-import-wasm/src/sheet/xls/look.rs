//! How cells look: fonts, colors, number formats and cell styles.

use std::io::{Cursor, Read};

use office_legacy::records::{u16_at, u32_at, Bytes};

use super::super::book::*;
use super::super::write;
use super::biff::{id, Letters, Rec, Recs};

/// Excel's colors 8 to 63, until a file has its own.
pub const PALETTE: [u32; 56] = [
    0x000000, 0xFFFFFF, 0xFF0000, 0x00FF00, 0x0000FF, 0xFFFF00, 0xFF00FF, 0x00FFFF, 0x800000, 0x008000, 0x000080, 0x808000, 0x800080,
    0x008080, 0xC0C0C0, 0x808080, 0x9999FF, 0x993366, 0xFFFFCC, 0xCCFFFF, 0x660066, 0xFF8080, 0x0066CC, 0xCCCCFF, 0x000080, 0xFF00FF,
    0xFFFF00, 0x00FFFF, 0x800080, 0x800000, 0x008080, 0x0000FF, 0x00CCFF, 0xCCFFFF, 0xCCFFCC, 0xFFFF99, 0x99CCFF, 0xFF99CC, 0xCC99FF,
    0xFFCC99, 0x3366FF, 0x33CCCC, 0x99CC00, 0xFFCC00, 0xFF9900, 0xFF6600, 0x666699, 0x969696, 0x003366, 0x339966, 0x003300, 0x333300,
    0x993300, 0x993366, 0x333399, 0x333333,
];

/// A cell format before its colors and fonts are looked up.
#[derive(Clone, Default)]
struct Raw {
    xf: Xf,
    font: u16,
    is_style: bool,
    parent: u16,
    fill: (u8, u16, u16),
    border: Border,
    /// Colors, a font and a fill that only newer versions of Excel read.
    colors: Vec<(u16, Color)>,
    gradient: Option<String>,
    indent: Option<u8>,
    scheme: Option<u8>,
}

pub struct Looks {
    version: u8,
    letters: Letters,
    fonts: Vec<Font>,
    /// Each one's place in the new file.
    font_places: Vec<u32>,
    raw: Vec<Raw>,
    /// Each cell format's place in the new file.
    places: Vec<u32>,
    formats: Vec<String>,
    styles: Vec<(u16, String, Option<u8>, u8, bool)>,
    pub palette: Vec<[u8; 3]>,
    /// Whether the cell formats are the ones the additions to them were made for.
    check: (u32, Option<u32>),
}

impl Looks {
    pub fn new(version: u8, letters: Letters) -> Looks {
        Looks {
            version,
            letters,
            fonts: Vec::new(),
            font_places: Vec::new(),
            raw: Vec::new(),
            places: Vec::new(),
            formats: Vec::new(),
            styles: Vec::new(),
            palette: PALETTE.iter().map(|c| [(c >> 16) as u8, (c >> 8) as u8, *c as u8]).collect(),
            check: (0, None),
        }
    }

    pub fn record<'a>(&mut self, rec: Rec<'a>, recs: &mut Recs<'a>) {
        let mut data = Bytes(rec.data);
        match rec.id {
            id::FONT | 0x231 => self.fonts.push(self.font(&mut data).unwrap_or_default()),
            // Excel 2 keeps a font's color apart.
            0x45 => {
                if let (Some(font), Some(color)) = (self.fonts.last_mut(), u16_at(rec.data, 0)) {
                    font.color = (color != 0x7FFF).then_some(Color::Indexed(color as u8));
                }
            }
            id::FORMAT | 0x1E => _ = self.format(&mut data),
            id::XF | 0x43 | 0x243 | 0x443 => {
                self.check.0 = checksum(self.check.0, rec.data);
                let raw = self.raw(rec.data).unwrap_or_default();
                self.raw.push(raw);
            }
            0x87C => self.check.1 = u32_at(rec.data, 16),
            id::XF_EXT => {
                let mut pieces = recs.whole(rec);
                pieces.drain(..12.min(pieces.len()));
                self.extend(&mut Bytes(&pieces));
            }
            id::STYLE => {
                let head = u16_at(rec.data, 0).unwrap_or(0);
                data.0 = data.0.get(2..).unwrap_or(&[]);
                let (name, builtin, level) = if head & 0x8000 != 0 {
                    let (id, level) = (rec.data.get(2).copied().unwrap_or(0), rec.data.get(3).copied().unwrap_or(0));
                    (write::built_in_style(id, level).unwrap_or_default(), Some(id), if matches!(id, 1 | 2) { level } else { 0 })
                } else {
                    (self.letters.counted(&mut data, self.version < 8).unwrap_or_default(), None, 0)
                };
                self.styles.push((head & 0xFFF, name, builtin, level, false));
            }
            // What newer versions add to the style before it.
            0x892 => {
                if let (Some(last), Some(flags)) = (self.styles.last_mut(), rec.data.get(12)) {
                    last.4 = flags & 2 != 0;
                    let len = u16_at(rec.data, 16).unwrap_or(0) as usize;
                    let name = rec.data.get(18..18 + len * 2).map(super::biff::utf16);
                    if let (true, Some(id), Some(name)) = (flags & 1 != 0, rec.data.get(14), name) {
                        (last.1, last.2) = (write::built_in_style(*id, last.3).unwrap_or(name), Some(*id));
                    }
                }
            }
            id::PALETTE => {
                let colors = rec.data.get(2..).unwrap_or(&[]).as_chunks::<4>().0;
                for (own, c) in self.palette.iter_mut().zip(colors) {
                    *own = [c[0], c[1], c[2]];
                }
            }
            _ => {}
        }
    }

    /// The workbook's own theme, in a package inside the record.
    pub fn theme(&self, record: &[u8], book: &mut Book) {
        let Some(zipped) = record.get(16..).filter(|z| z.starts_with(b"PK")) else { return };
        let Ok(mut zip) = zip::ZipArchive::new(Cursor::new(zipped)) else { return };
        let mut xml = Vec::new();
        let read = zip.by_name("theme/theme/theme1.xml").ok().and_then(|f| f.take(4 << 20).read_to_end(&mut xml).ok());
        if read.is_some() && is_theme(&xml) {
            book.theme = Some(xml);
        }
    }

    /// The color with this number, or `None` for the one text and lines have anyway.
    pub fn color(&self, n: u16) -> Option<Color> {
        match n {
            0..=7 => Some(Color::Rgb(self.palette[n as usize])),
            8..=63 => Some(Color::Rgb(self.palette[n as usize - 8])),
            64 | 65 => Some(Color::Indexed(n as u8)),
            _ => None,
        }
    }

    /// The same for something drawn, where there's always one.
    pub fn rgb(&self, n: u16) -> Option<[u8; 3]> {
        match self.color(n)? {
            Color::Rgb(c) => Some(c),
            Color::Indexed(64) => Some([0; 3]),
            _ => Some([255; 3]),
        }
    }

    fn font(&self, data: &mut Bytes) -> Option<Font> {
        let (height, flags) = (data.u16()?, data.u16()?);
        let mut out = Font {
            size: height as u32,
            bold: flags & 1 != 0,
            italic: flags & 2 != 0,
            strike: flags & 8 != 0,
            outline: flags & 0x10 != 0,
            shadow: flags & 0x20 != 0,
            underline: (flags >> 2 & 1) as u8,
            ..Font::default()
        };
        if self.version > 2 {
            // Looked up later: the palette comes after.
            out.color = Some(data.u16()?).filter(|c| *c != 0x7FFF).map(|c| Color::Indexed(c.min(255) as u8));
        }
        if self.version >= 5 {
            out.bold = data.u16()? >= 600;
            out.raised = data.u16()?.min(2) as u8;
            let more = data.take(4)?;
            (out.underline, out.family, out.charset) = (more[0], more[1], more[2]);
        }
        out.name = self.letters.counted(data, true)?.trim_matches('\0').to_string();
        Some(out).filter(|f| !f.name.is_empty())
    }

    fn format(&mut self, data: &mut Bytes) -> Option<()> {
        let n = if self.version >= 4 { data.u16()? } else { self.formats.len() as u16 };
        let code = self.letters.counted(data, self.version < 8)?;
        self.set_format(n, code);
        Some(())
    }

    fn set_format(&mut self, n: u16, code: String) {
        let n = n as usize;
        if n >= self.formats.len() {
            if n > 0x1_0000 {
                return;
            }
            self.formats.resize(n + 1, String::new());
        }
        self.formats[n] = code;
    }

    fn raw(&self, d: &[u8]) -> Option<Raw> {
        let (font, format, flags);
        let mut out = Raw::default();
        let x = &mut out.xf;
        // Lines: their style, and their color's number, looked up later.
        let edge = |style: u32, color: u32| Edge(style as u8, Some(Color::Indexed(color as u8)));
        let old_edge = |bits: u32| edge(bits & 7, colors_3(bits >> 3 & 0x1F));
        match self.version {
            8 => {
                (font, format, flags) = (u16_at(d, 0)?, u16_at(d, 2)?, u16_at(d, 4)?);
                align(&mut x.align, *d.get(6)?);
                x.align.rotation = *d.get(7)?;
                let more = *d.get(8)?;
                (x.align.indent, x.align.shrink, x.align.reading) = (more & 15, more & 16 != 0, more >> 6);
                x.own = d.get(9)? >> 2;
                let (a, b, c) = (u32_at(d, 10)?, u32_at(d, 14)?, u16_at(d, 18)?);
                out.border = Border {
                    left: edge(a & 15, a >> 16 & 0x7F),
                    right: edge(a >> 4 & 15, a >> 23 & 0x7F),
                    top: edge(a >> 8 & 15, b & 0x7F),
                    bottom: edge(a >> 12 & 15, b >> 7 & 0x7F),
                    diagonal: edge(b >> 21 & 15, b >> 14 & 0x7F),
                    down: a & 1 << 30 != 0,
                    up: a & 1 << 31 != 0,
                };
                out.fill = ((b >> 26) as u8, c & 0x7F, c >> 7 & 0x7F);
            }
            5 => {
                (font, format, flags) = (u16_at(d, 0)?, u16_at(d, 2)?, u16_at(d, 4)?);
                align(&mut x.align, *d.get(6)?);
                let more = *d.get(7)?;
                x.align.rotation = [0, 255, 90, 180][more as usize & 3];
                x.own = more >> 2;
                let (a, b) = (u32_at(d, 8)?, u32_at(d, 12)?);
                out.fill = ((a >> 16 & 0x3F) as u8, (a & 0x7F) as u16, (a >> 7 & 0x7F) as u16);
                out.border.bottom = edge(a >> 22 & 7, a >> 25);
                out.border.top = edge(b & 7, b >> 9 & 0x7F);
                out.border.left = edge(b >> 3 & 7, b >> 16 & 0x7F);
                out.border.right = edge(b >> 6 & 7, b >> 23 & 0x7F);
            }
            3 | 4 => {
                (font, format) = (*d.first()? as u16, *d.get(1)? as u16);
                if self.version == 4 {
                    flags = u16_at(d, 2)?;
                    align(&mut x.align, *d.get(4)? & 0x3F);
                    x.align.rotation = [0, 255, 90, 180][*d.get(4)? as usize >> 6];
                    x.own = d.get(5)? >> 2;
                } else {
                    let more = u16_at(d, 4)?;
                    flags = *d.get(2)? as u16 | more & 0xFFF0;
                    align(&mut x.align, more as u8 & 15);
                    x.align.vertical = 2;
                    x.own = d.get(3)? >> 2;
                }
                let (a, b) = (u16_at(d, 6)?, u32_at(d, 8)?);
                out.fill = ((a & 0x3F) as u8, colors_3(a as u32 >> 6 & 0x1F) as u16, colors_3(a as u32 >> 11) as u16);
                (out.border.top, out.border.left) = (old_edge(b), old_edge(b >> 8));
                (out.border.bottom, out.border.right) = (old_edge(b >> 16), old_edge(b >> 24));
            }
            _ => {
                let (more, look) = (*d.get(2)? as u16, *d.get(3)?);
                (font, format, flags) = (*d.first()? as u16, more & 0x3F, more >> 6);
                x.align.horizontal = look & 7;
                let line = |bit: u8| if look & bit != 0 { Edge(1, None) } else { Edge::default() };
                (out.border.left, out.border.right, out.border.top, out.border.bottom) = (line(8), line(16), line(32), line(64));
                out.fill = (if look & 128 != 0 { 17 } else { 0 }, 64, 65);
            }
        }
        x.format = format;
        (x.locked, x.hidden, x.quote) = (flags & 1 != 0, flags & 2 != 0, flags & 8 != 0);
        out.font = font;
        out.is_style = flags & 4 != 0 && self.version > 2;
        out.parent = flags >> 4;
        Some(out)
    }

    /// Exact colors and the like, which Excel 2007 adds for a cell format ([MS-XLS] 2.4.355).
    fn extend(&mut self, data: &mut Bytes) -> Option<()> {
        data.u16()?;
        let n = data.u16()? as usize;
        data.u16()?;
        for _ in 0..data.u16()? {
            let kind = data.u16()?;
            let len = data.u16()?.checked_sub(4)? as usize;
            let mut value = Bytes(data.take(len)?);
            let raw = self.raw.get_mut(n)?;
            match kind {
                4 | 5 | 7..=11 | 13 => {
                    if let Some(color) = full_color(&mut value) {
                        raw.colors.push((kind, color));
                    }
                }
                6 => raw.gradient = gradient(&mut value),
                14 => raw.scheme = value.u16().map(|v| v as u8),
                15 => raw.indent = value.u16().map(|v| v.min(250) as u8),
                _ => {}
            }
        }
        Some(())
    }

    /// A font's place in the new file, by its number in the old one. There's no font 4.
    pub fn font_place(&self, n: u16) -> Option<u32> {
        let n = if n > 4 { n - 1 } else { n };
        self.font_places.get(n as usize).copied()
    }

    /// The font at a place in the new file.
    pub fn placed_font(&self, place: u32) -> Option<&Font> {
        self.fonts.get(self.font_places.iter().position(|p| *p == place)?)
    }

    /// The font itself.
    pub fn font_at(&self, n: u16) -> Option<&Font> {
        self.fonts.get(if n > 4 { n - 1 } else { n } as usize)
    }

    pub fn finish_fonts(&mut self, book: &mut Book) {
        if !self.font_places.is_empty() {
            return;
        }
        let mut fonts = std::mem::take(&mut self.fonts);
        for f in &mut fonts {
            f.color = match f.color {
                Some(Color::Indexed(n)) => self.color(n as u16).filter(|c| *c != Color::Indexed(64)),
                c => c,
            };
        }
        self.font_places = fonts.iter().map(|f| book.styles.fonts.add(f.clone())).collect();
        self.fonts = fonts;
    }

    pub fn rich(&self, text: &str, runs: &[(u16, u16)]) -> Text {
        Text::cut(text, runs.iter().filter_map(|(at, font)| Some((*at as usize, self.font_place(*font)?))))
    }

    /// Makes the new file's formats and styles, once everything about them is read.
    pub fn finish(&mut self, book: &mut Book) {
        self.finish_fonts(book);
        // A program that doesn't know the additions changes the formats and leaves them.
        if self.check.1.is_some_and(|c| c != self.check.0) {
            for r in &mut self.raw {
                (r.colors, r.gradient, r.indent, r.scheme) = Default::default();
            }
        }
        if self.palette.iter().zip(PALETTE).any(|([r, g, b], old)| (*r as u32) << 16 | (*g as u32) << 8 | *b as u32 != old) {
            book.palette = Some(self.palette[..8].iter().chain(&self.palette).copied().collect());
        }
        let formats = std::mem::take(&mut self.formats);
        let ids: Vec<u16> = formats.iter().enumerate().map(|(n, code)| self.number_format(n as u16, code, book)).collect();
        let raw = std::mem::take(&mut self.raw);
        let made: Vec<Xf> = raw.iter().map(|r| self.make(r, &ids, book)).collect();
        // Styles are formats too, in the same list.
        let mut bases = vec![0u32; raw.len()];
        for (n, (r, x)) in raw.iter().zip(&made).enumerate() {
            if r.is_style {
                bases[n] = book.styles.bases.len() as u32;
                // Here a bit says what the style leaves out.
                book.styles.bases.push(Xf { own: !x.own & 0x3F, base: 0, ..*x });
            }
        }
        let cell = |n: usize| Xf { base: bases.get(raw[n].parent as usize).copied().unwrap_or(0), ..made[n] };
        // The one cells have that say nothing.
        let first = if self.version >= 3 { 15 } else { 0 };
        if first < raw.len() {
            book.styles.cells.add(cell(first));
        } else {
            book.styles.cells.add(Xf::default());
        }
        self.places = (0..raw.len()).map(|n| book.styles.cells.add(cell(n))).collect();
        for (n, name, builtin, level, hidden) in &self.styles {
            if raw.get(*n as usize).is_some_and(|r| r.is_style) {
                let base = bases[*n as usize];
                book.styles.named.push(CellStyle { name: name.clone(), base, builtin: *builtin, level: *level, hidden: *hidden });
            }
        }
    }

    fn number_format(&self, n: u16, code: &str, book: &mut Book) -> u16 {
        // Up to Excel 4 formats go by their place, and their first ones aren't always the same.
        if self.version < 5 {
            return if code.eq_ignore_ascii_case("general") { 0 } else { book.styles.format(code) };
        }
        // The first ones are how the computer that wrote the file shows money and dates.
        if n < 164 && (code.is_empty() || BUILT_IN.iter().any(|b| b.0 == n && !(5..=8).contains(&n))) {
            return n;
        }
        if code.is_empty() || code.eq_ignore_ascii_case("general") {
            return 0;
        }
        if n >= 5 && write::fits(code, 255) {
            book.styles.formats.insert(n, code.to_string());
            return n;
        }
        book.styles.format(code)
    }

    /// A number format's place in the new file.
    fn format_id(&self, n: u16, ids: &[u16]) -> u16 {
        match ids.get(n as usize) {
            Some(id) => *id,
            None if n < 164 && self.version >= 5 => n,
            None => 0,
        }
    }

    fn make(&self, r: &Raw, ids: &[u16], book: &mut Book) -> Xf {
        let own = |kind: u16| r.colors.iter().find(|c| c.0 == kind).map(|c| c.1);
        let mut out = r.xf;
        out.format = self.format_id(r.xf.format, ids);
        out.font = self.font_place(r.font).unwrap_or(0);
        if let (true, Some(font)) = (own(13).is_some() || r.scheme.is_some(), self.font_at(r.font)) {
            let scheme = r.scheme.unwrap_or(0).min(2);
            out.font = book.styles.fonts.add(Font { color: own(13).or(font.color), scheme, ..font.clone() });
        }
        if let Some(indent) = r.indent {
            out.align.indent = indent;
        }
        let edge = |e: Edge, kind: u16| match e {
            Edge(0, _) => Edge::default(),
            Edge(style, Some(Color::Indexed(n))) => Edge(style.min(13), own(kind).or_else(|| self.color(n as u16))),
            e => e,
        };
        let b = &r.border;
        let mut border = Border {
            top: edge(b.top, 7),
            bottom: edge(b.bottom, 8),
            left: edge(b.left, 9),
            right: edge(b.right, 10),
            diagonal: edge(b.diagonal, 11),
            ..*b
        };
        if border.diagonal.0 == 0 {
            (border.up, border.down) = (false, false);
        }
        out.border = book.styles.borders.add(border);
        out.fill = book.styles.fills.add(match (&r.gradient, r.fill) {
            (Some(xml), _) => Fill::Gradient(xml.clone()),
            (_, (0 | 19.., ..)) => Fill::Pattern(0, None, None),
            (_, (kind, front, back)) => Fill::Pattern(kind, own(4).or_else(|| self.color(front)), own(5).or_else(|| self.color(back))),
        });
        out
    }

    /// A cell format's place in the new file.
    pub fn place(&self, n: u16) -> u32 {
        self.places.get(n as usize).copied().unwrap_or(0)
    }

    /// What a conditional format changes ([MS-XLS] 2.5.95), and how long it is there.
    pub fn change(&self, d: &[u8], book: &mut Book) -> Option<(String, usize)> {
        use std::fmt::Write;
        let mut data = Bytes(d);
        let flags = data.u32()?;
        let more = data.u16()?;
        let (has, keeps) = (|bit: u32| flags & 1 << bit != 0, |bit: u32| flags & 1 << bit == 0);
        let [mut font, mut format, mut fill, mut place, mut border, mut protection] = [const { String::new() }; 6];
        if has(25) {
            if more & 1 != 0 {
                let size = data.u16()? as usize;
                let mut data = Bytes(data.take(size.checked_sub(2)?)?);
                if let (true, Some(code)) = (keeps(19), self.letters.counted(&mut data, false)) {
                    let id = book.styles.format(&code);
                    let _ = write!(format, "<numFmt numFmtId=\"{id}\" formatCode=\"{}\"/>", office_legacy::xml::escape(&code));
                }
            } else {
                let n = data.u16()? >> 8;
                if keeps(19) {
                    let code = office_legacy::xml::escape(book.styles.code(n)).into_owned();
                    let _ = write!(format, "<numFmt numFmtId=\"{n}\" formatCode=\"{code}\"/>");
                }
            }
        }
        if has(26) {
            let f = data.take(118)?;
            let long = |at: usize| u32_at(f, at).unwrap_or(0);
            let (height, look, weight) = (long(64), long(68), u16_at(f, 72)?);
            if long(100) == 0 && weight != 0xFFFF {
                font.push_str(if weight >= 600 { "<b/>" } else { "<b val=\"0\"/>" });
            }
            if long(88) & 2 == 0 {
                font.push_str(if look & 2 != 0 { "<i/>" } else { "<i val=\"0\"/>" });
            }
            if long(88) & 0x80 == 0 {
                font.push_str(if look & 0x80 != 0 { "<strike/>" } else { "<strike val=\"0\"/>" });
            }
            if long(96) == 0 && f[76] != 0xFF {
                match f[76] {
                    0 => font.push_str("<u val=\"none\"/>"),
                    u => write::underline(&mut font, u),
                }
            }
            if (20..=8191).contains(&height) {
                let _ = write!(font, "<sz val=\"{}\"/>", height as f64 / 20.0);
            }
            if let Some(c) = u16::try_from(long(80)).ok().and_then(|c| self.color(c)) {
                write::color(&mut font, "color", c);
            }
        }
        if has(27) {
            let a = data.take(8)?;
            let mut to = Align::default();
            align(&mut to, a[0]);
            if !keeps(0) {
                to.horizontal = 0;
            }
            if !keeps(1) {
                to.vertical = 2;
            }
            to.wrap &= keeps(2);
            to.rotation = if keeps(3) { a[1] } else { 0 };
            place = write::alignment(&to).unwrap_or_default();
        }
        if has(28) {
            let (a, b) = (data.u32()?, data.u32()?);
            border.push_str("<border>");
            for (tag, bit, style, color) in
                [("left", 10, a, a >> 16), ("right", 11, a >> 4, a >> 23), ("top", 12, a >> 8, b), ("bottom", 13, a >> 12, b >> 7)]
            {
                if keeps(bit) {
                    write::edge(&mut border, tag, Edge((style & 15) as u8, self.color((color & 0x7F) as u16)));
                }
            }
            border.push_str("</border>");
        }
        if has(29) {
            let p = data.u32()?;
            let (kind, front, back) = ((p >> 10 & 0x3F) as u8, (p >> 16 & 0x7F) as u16, (p >> 23 & 0x7F) as u16);
            let kind = if keeps(16) { kind } else { 1 };
            let color = |on: bool, n: u16| on.then(|| self.color(n)).flatten();
            let (front, back) = (color(keeps(17), front), color(keeps(18), back));
            // A plain fill's color is the one behind here, in both old files and new.
            let f = match kind {
                0 => Fill::Pattern(0, None, None),
                1 => Fill::Pattern(1, None, back.or(front)),
                _ => Fill::Pattern(kind, front, back),
            };
            write::fill(&mut fill, &f);
        }
        if has(30) {
            let p = data.u16()?;
            if keeps(8) || keeps(9) {
                let _ = write!(protection, "<protection locked=\"{}\" hidden=\"{}\"/>", p & 1, p >> 1 & 1);
            }
        }
        if !font.is_empty() {
            font = format!("<font>{font}</font>");
        }
        Some((format!("{font}{format}{fill}{place}{border}{protection}"), d.len() - data.0.len()))
    }
}

/// Excel 3 and 4 have 24 colors: eight, then the first sixteen of the palette, then the system's.
fn colors_3(n: u32) -> u32 {
    match n {
        24 => 64,
        25.. => 65,
        n => n,
    }
}

fn align(out: &mut Align, bits: u8) {
    (out.horizontal, out.wrap, out.vertical, out.justify_last) = (bits & 7, bits & 8 != 0, (bits >> 4 & 7).min(4), bits & 0x80 != 0);
}

/// A color however it's kept: its kind, how much lighter or darker, and its value ([MS-XLS] 2.5.155).
pub fn full_color(data: &mut Bytes) -> Option<Color> {
    let (kind, tint, value) = (data.u16()?, data.u16()? as i16, data.u32()?);
    new_color(kind, tint, value)
}

pub fn new_color(kind: u16, tint: i16, value: u32) -> Option<Color> {
    let [r, g, b, _] = value.to_le_bytes();
    match kind {
        1 if value < 64 => {
            let c = PALETTE[if value < 8 { value } else { value - 8 } as usize];
            Some(Color::Rgb([(c >> 16) as u8, (c >> 8) as u8, c as u8]))
        }
        1 => Some(Color::Indexed(if value == 65 { 65 } else { 64 })),
        2 => Some(Color::Rgb([r, g, b])),
        3 if value < 12 => Some(Color::Theme(value as u8, tint.max(-i16::MAX))),
        _ => None,
    }
}

/// A gradient ([MS-XLS] 2.5.280).
fn gradient(data: &mut Bytes) -> Option<String> {
    let boxed = data.u32()? != 0;
    let mut numbers = [0f64; 5];
    for n in &mut numbers {
        *n = f64::from_le_bytes(data.take(8)?.try_into().ok()?);
    }
    let count = data.u32()?.min(256);
    let mut stops = Vec::new();
    for _ in 0..count {
        let (kind, value) = (data.u16()?, data.u32()?);
        let at = f64::from_le_bytes(data.take(8)?.try_into().ok()?);
        let tint = f64::from_le_bytes(data.take(8)?.try_into().ok()?);
        stops.push((at, new_color(kind, (tint.clamp(-1.0, 1.0) * 32767.0) as i16, value)?));
    }
    write_gradient(boxed, numbers, &stops)
}

/// `numbers` are the angle, then how far the inner box is from the left, right, top and bottom.
pub fn write_gradient(boxed: bool, numbers: [f64; 5], stops: &[(f64, Color)]) -> Option<String> {
    use std::fmt::Write;
    if stops.len() < 2 || numbers.iter().chain(stops.iter().map(|s| &s.0)).any(|n| !n.is_finite()) {
        return None;
    }
    let mut out = String::from("<gradientFill");
    if boxed {
        out.push_str(" type=\"path\"");
        for (name, v) in ["left", "right", "top", "bottom"].iter().zip(&numbers[1..]) {
            let _ = write!(out, " {name}=\"{}\"", v.clamp(0.0, 1.0));
        }
    } else {
        let _ = write!(out, " degree=\"{}\"", numbers[0]);
    }
    out.push('>');
    for (at, color) in stops {
        let _ = write!(out, "<stop position=\"{}\">", at.clamp(0.0, 1.0));
        write::color(&mut out, "color", *color);
        out.push_str("</stop>");
    }
    out.push_str("</gradientFill>");
    Some(out)
}

/// Whether XML is a theme, whole and in the namespace a new file has it in. Not one with pictures, which
/// would need those too.
pub fn is_theme(xml: &[u8]) -> bool {
    let has = |what: &[u8]| xml.windows(what.len()).any(|w| w == what);
    has(b"schemas.openxmlformats.org/drawingml/2006/main") && has(b":theme>") && !has(b"r:embed=") && std::str::from_utf8(xml).is_ok()
}

/// Office's checksum ([MS-OSHARED] 2.4.3), of `data` after what gave `before`.
fn checksum(before: u32, data: &[u8]) -> u32 {
    data.iter().fold(before, |sum, byte| {
        let mut value = ((sum >> 24) as u8 ^ byte) as u32;
        value <<= 24;
        for _ in 0..8 {
            value = if value & 0x8000_0000 != 0 { value << 1 ^ 0xAF } else { value << 1 };
        }
        sum << 8 ^ (value & 0xFFFF)
    })
}
