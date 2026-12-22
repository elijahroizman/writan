//! The presentation: its slides in order, the masters they follow, and the styles their text starts
//! from ([MS-PPT] 2.4 and 2.5).

use std::collections::{HashMap, HashSet};

use super::color::{read_scheme, Scheme, DEFAULT_SCHEME};
use super::file::File;
use super::records::{kind, records, u16_at, u32_at, utf16, Record};
use super::shape::{Drawing, Shape};
use super::style::{self, Chars, Fonts, Levels, Para};
use super::text::{self, role, Footers, Text};

/// Masters in a file: more than any deck has, and an end to one made to grow.
pub const MOST_MASTERS: usize = 200;

/// Placeholders by number ([MS-PPT] 2.13.21).
pub mod place {
    pub const MASTER_TITLE: u8 = 1;
    pub const MASTER_BODY: u8 = 2;
    pub const MASTER_CENTER_TITLE: u8 = 3;
    pub const MASTER_SUBTITLE: u8 = 4;
    pub const MASTER_NOTES_IMAGE: u8 = 5;
    pub const MASTER_NOTES_BODY: u8 = 6;
    pub const DATE: u8 = 7;
    pub const NUMBER: u8 = 8;
    pub const FOOTER: u8 = 9;
    pub const NOTES_IMAGE: u8 = 11;
    pub const NOTES_BODY: u8 = 12;
    pub const TITLE: u8 = 13;
    pub const BODY: u8 = 14;
    pub const CENTER_TITLE: u8 = 15;
    pub const SUBTITLE: u8 = 16;
    pub const VERTICAL_TITLE: u8 = 17;
    pub const VERTICAL_BODY: u8 = 18;
    pub const CHART: u8 = 20;
    pub const TABLE: u8 = 21;
    pub const CLIP_ART: u8 = 22;
    pub const DIAGRAM: u8 = 23;
    pub const MEDIA: u8 = 24;
    pub const VERTICAL_OBJECT: u8 = 25;
    pub const PICTURE: u8 = 26;
}

/// Where a link goes: a file or a page, and a place in it.
#[derive(Default)]
pub struct Target {
    pub file: String,
    pub place: String,
}

/// What a slide, a master or a notes page has in common.
pub struct Page<'a> {
    pub drawing: Drawing<'a>,
    pub scheme: Option<Scheme>,
    /// Whether it shows its master's shapes, and has its master's colors and background.
    pub follows_shapes: bool,
    pub follows_scheme: bool,
    pub follows_background: bool,
    pub name: Option<String>,
    /// Where each placeholder is among its shapes, and each shape by its number.
    places: HashMap<u8, usize>,
    numbers: HashMap<u32, usize>,
}

pub struct Master<'a> {
    pub id: u32,
    pub page: Page<'a>,
    /// For a title master, the master it goes with.
    pub main: Option<usize>,
    /// The formatting for each type of text ([`role`]).
    pub styles: Box<[Levels; 9]>,
}

pub struct Slide<'a> {
    pub id: u32,
    pub page: Page<'a>,
    /// The kind of layout, and the placeholders it has.
    pub layout: u32,
    pub slots: [u8; 8],
    pub master: Option<usize>,
    pub hidden: bool,
    pub footers: Option<Footers>,
    /// The texts of its placeholders. Each is taken by the shape that shows it.
    pub texts: Vec<Option<Text<'a>>>,
    pub notes: Option<u32>,
    pub comments: Vec<Comment>,
}

pub struct Comment {
    pub author: String,
    pub initials: String,
    pub text: String,
    /// Year, month, day of the week, day, hour, minute, second.
    pub time: [u16; 7],
    pub at: (u32, u32),
}

pub struct Deck<'a> {
    pub file: &'a File,
    pub size: (i32, i32),
    pub notes_size: (i32, i32),
    pub first_number: u16,
    /// Title slides leave out the footers.
    pub bare_titles: bool,
    pub right_to_left: bool,
    pub fonts: Fonts,
    pub language: Option<u16>,
    pub targets: HashMap<u32, Target>,
    pub masters: Vec<Master<'a>>,
    pub slides: Vec<Slide<'a>>,
    pub notes: HashMap<u32, Record<'a>>,
    pub footers: Option<Footers>,
    pub notes_footers: Option<Footers>,
    /// Text that belongs to no placeholder, on a slide without a master.
    pub plain: Box<[Levels; 9]>,
    pub picture_list: Option<Record<'a>>,
    /// Pictures used as bullets.
    pub bullets: Vec<(u16, &'a [u8])>,
}

/// The tag PowerPoint 2000 or later keeps something under that older versions don't read.
fn tag<'a>(tags: Record<'a>, name: &str) -> Option<Record<'a>> {
    let of = |r: Record<'a>| r.child(kind::STRING).is_some_and(|s| utf16(s.data) == name).then(|| r.child(kind::TAG_DATA))?;
    tags.children().filter(|r| r.kind == kind::BINARY_TAG).find_map(of)
}

fn add_extras<'a>(text: &mut Text<'a>, records: impl Iterator<Item = Record<'a>>) {
    let tags = records.filter(|r| r.kind == kind::TAGS).find_map(|r| tag(r, "___PPT9"));
    if let Some(style) = tags.and_then(|t| t.child(kind::TEXT_STYLE_9)) {
        text.add(&style);
    }
}

impl<'a> Page<'a> {
    pub fn read(record: &Record<'a>) -> Page<'a> {
        let flags = match record.kind {
            kind::NOTES => record.child(kind::NOTES_ATOM).and_then(|a| u16_at(a.data, 4)),
            _ => record.child(kind::SLIDE_ATOM).and_then(|a| u16_at(a.data, 20)),
        }
        .unwrap_or(7);
        let scheme = record.children().find(|r| r.kind == kind::COLOR_SCHEME && r.instance == 1);
        let name = record.children().find(|r| r.kind == kind::STRING && r.instance == 3);
        let drawing = Drawing::read(record);
        let (mut places, mut numbers) = (HashMap::new(), HashMap::new());
        for (i, shape) in drawing.shapes.iter().enumerate() {
            numbers.entry(shape.id).or_insert(i);
            if let Some((id, _)) = shape.placeholder() {
                places.entry(id).or_insert(i);
            }
        }
        Page {
            drawing,
            places,
            numbers,
            scheme: scheme.and_then(|r| read_scheme(r.data)),
            follows_shapes: flags & 1 != 0,
            follows_scheme: flags & 2 != 0,
            follows_background: flags & 4 != 0,
            name: name.map(|r| utf16(r.data)).filter(|n| !n.is_empty()),
        }
    }

    /// The shape with this placeholder.
    pub fn placeholder(&self, id: u8) -> Option<&Shape<'a>> {
        self.drawing.shapes.get(*self.places.get(&id)?)
    }

    /// The shape with this number.
    pub fn shape(&self, id: u32) -> Option<&Shape<'a>> {
        self.drawing.shapes.get(*self.numbers.get(&id)?)
    }
}

/// The text in a shape's own box: what's in it, or which of the slide's texts it shows.
pub enum Source<'a> {
    Own(Text<'a>),
    /// The text's place in the slide's list, and the box's ruler.
    Outline(u32, Option<[Para; 5]>),
}

pub fn text_of<'a>(shape: &Shape<'a>) -> Option<Source<'a>> {
    let inside = shape.text_box?;
    if let Some(r) = records(inside).find(|r| r.kind == kind::OUTLINE_REF) {
        let ruler = records(inside).find(|r| r.kind == kind::RULER).and_then(|r| style::ruler(r.data));
        return Some(Source::Outline(u32_at(r.data, 0)?, ruler));
    }
    let mut text = text::read_all(records(inside)).into_iter().next()?;
    add_extras(&mut text, shape.client());
    Some(Source::Own(text))
}

impl<'a> Deck<'a> {
    pub fn read(file: &'a File) -> Deck<'a> {
        let document = file.document().unwrap_or(Record { instance: 0, kind: kind::DOCUMENT, data: &[] });
        let atom = document.child(kind::DOCUMENT_ATOM).map_or(&[][..], |r| r.data);
        let size = |at: usize, default: (i32, i32)| {
            let of = |at| u32_at(atom, at).filter(|v| (0x240..=0x7E00).contains(v)).map(|v| v as i32);
            of(at).zip(of(at + 4)).unwrap_or(default)
        };
        let environment = document.child(kind::ENVIRONMENT);
        let drawings = document.child(kind::DRAWING_GROUP).and_then(|g| g.child(kind::DRAWINGS));
        let newer = document
            .children()
            .filter(|r| r.kind == kind::LIST)
            .find_map(|l| l.children().filter(|r| r.kind == kind::TAGS).find_map(|r| tag(r, "___PPT9")));
        let footers =
            |instance: u16| document.children().find(|r| r.kind == kind::FOOTERS && r.instance == instance).and_then(|r| Footers::read(&r));

        let mut deck = Deck {
            file,
            size: size(0, (5760, 4320)),
            notes_size: size(8, (4320, 5760)),
            first_number: u16_at(atom, 32).unwrap_or(1).min(9999),
            bare_titles: atom.get(37).is_some_and(|b| *b != 0),
            right_to_left: atom.get(38).is_some_and(|b| *b != 0),
            fonts: environment.and_then(|e| e.child(kind::FONTS)).map(|f| Fonts::read(f.data)).unwrap_or_default(),
            language: environment.and_then(|e| e.child(kind::DEFAULT_LANGUAGE)).and_then(|r| style::default_language(r.data)),
            targets: targets(&document),
            masters: Vec::new(),
            slides: Vec::new(),
            notes: HashMap::new(),
            footers: footers(3),
            notes_footers: footers(4),
            plain: Box::new(document_styles(environment)),
            picture_list: drawings.and_then(|d| d.child(kind::PICTURES)),
            bullets: newer.and_then(|t| t.child(kind::BULLET_PICTURES)).map(bullet_pictures).unwrap_or_default(),
        };

        // Each record counts once, however often a damaged list names it.
        let mut seen = HashSet::new();
        for (id, object, _) in listed(&document, 1) {
            if deck.masters.len() == MOST_MASTERS {
                break;
            }
            let Some((at, record)) = file.object(object).filter(|(_, r)| matches!(r.kind, kind::MAIN_MASTER | kind::SLIDE)) else {
                continue;
            };
            if seen.insert(at) {
                deck.add_master(id, &record);
            }
        }
        for m in 0..deck.masters.len() {
            // A title master's texts look like its main master's.
            let main = deck.masters[m].main.map(|id| deck.masters.iter().position(|o| o.id == id as u32 && o.main.is_none()));
            if let Some(main) = main {
                let main = main.or_else(|| deck.masters.iter().position(|o| o.main.is_none()));
                deck.masters[m].main = main;
                if let Some(styles) = main.map(|main| deck.masters[main].styles.clone()) {
                    deck.masters[m].styles = styles;
                }
            }
        }
        for (id, object, _) in listed(&document, 2) {
            if let Some((at, record)) = file.object(object).filter(|(_, r)| r.kind == kind::NOTES) {
                if seen.insert(at) {
                    deck.notes.insert(id, record);
                }
            }
        }
        for (id, object, texts) in listed(&document, 0) {
            // One whose record is lost can still have its texts in the list.
            match file.object(object).filter(|(_, r)| r.kind == kind::SLIDE) {
                Some((at, record)) if seen.insert(at) => deck.add_slide(id, Some(record), texts),
                None if !texts.is_empty() => deck.add_slide(id, None, texts),
                _ => {}
            }
        }
        if deck.slides.is_empty() {
            // No list of slides: the file is damaged, or cut short. Take them as they come.
            for (i, record) in records(&file.stream).filter(|r| r.kind == kind::SLIDE).enumerate() {
                deck.add_slide(0x100 + i as u32, Some(record), Vec::new());
            }
        }
        if let Some(extras) = newer.and_then(|t| t.child(kind::OUTLINE_STYLES_9)) {
            deck.add_outline_extras(extras);
        }
        deck
    }

    fn add_master(&mut self, id: u32, record: &Record<'a>) {
        let main =
            (record.kind == kind::SLIDE).then(|| record.child(kind::SLIDE_ATOM).and_then(|a| u32_at(a.data, 12)).unwrap_or(0) as usize);
        let mut styles = self.plain.clone();
        let atoms = |kind: u16, of: Record<'a>| of.children().filter(move |r| r.kind == kind);
        // The kinds that start from another kind come after it. Text outside placeholders has the
        // document's style: PowerPoint doesn't use a master's for it, though the format has one.
        for (role, from) in
            [(0, 0), (1, 1), (2, 2), (role::CENTER_BODY, 1), (role::CENTER_TITLE, 0), (role::HALF_BODY, 1), (role::QUARTER_BODY, 1)]
        {
            let mut levels = styles[from as usize].clone();
            if let Some(atom) = atoms(kind::MASTER_STYLE, *record).find(|r| r.instance == role) {
                levels = style::master_style(atom.data, role, &levels);
            }
            let newer = atoms(kind::TAGS, *record).find_map(|r| tag(r, "___PPT9"));
            if let Some(atom) = newer.and_then(|t| atoms(kind::MASTER_STYLE_9, t).find(|r| r.instance == role)) {
                style::master_style_9(atom.data, role, &mut levels);
            }
            styles[role as usize] = levels;
        }
        self.masters.push(Master { id, page: Page::read(record), main, styles });
    }

    fn add_slide(&mut self, id: u32, record: Option<Record<'a>>, texts: Vec<Text<'a>>) {
        let record = record.unwrap_or(Record { instance: 0, kind: kind::SLIDE, data: &[] });
        let atom = record.child(kind::SLIDE_ATOM).map_or(&[][..], |a| a.data);
        let mut slots = [0; 8];
        if let Some(bytes) = atom.get(4..12) {
            slots.copy_from_slice(bytes);
        }
        let master = u32_at(atom, 12).and_then(|id| self.masters.iter().position(|m| m.id == id));
        let shown = record.child(kind::SLIDE_SHOW).and_then(|r| u16_at(r.data, 10));
        let own = record.children().find(|r| r.kind == kind::FOOTERS && r.instance == 0);
        let newer = record.children().filter(|r| r.kind == kind::TAGS).find_map(|r| tag(r, "___PPT10"));
        self.slides.push(Slide {
            id,
            page: Page::read(&record),
            layout: u32_at(atom, 0).unwrap_or(0x10),
            slots,
            master: master.or((!self.masters.is_empty()).then_some(0)),
            hidden: shown.is_some_and(|flags| flags & 4 != 0),
            footers: own.and_then(|r| Footers::read(&r)),
            texts: texts.into_iter().map(Some).collect(),
            notes: u32_at(atom, 16).filter(|&n| n != 0),
            comments: newer
                .into_iter()
                .flat_map(|t| t.children())
                .filter(|r| r.kind == kind::COMMENT)
                .filter_map(|r| comment(&r))
                .collect(),
        });
    }

    /// The numbering of placeholders' texts, which PowerPoint 2000 and later keep apart from them.
    fn add_outline_extras(&mut self, entries: Record<'a>) {
        let slides: HashMap<u32, usize> = self.slides.iter().enumerate().map(|(i, s)| (s.id, i)).collect();
        let mut to = None;
        for r in entries.children() {
            match r.kind {
                kind::OUTLINE_STYLES_HEADER => to = u32_at(r.data, 0).and_then(|id| Some((*slides.get(&id)?, r.instance as usize))),
                kind::TEXT_STYLE_9 => {
                    if let Some(text) = to.and_then(|(slide, text)| self.slides[slide].texts.get_mut(text)?.as_mut()) {
                        text.add(&r);
                    }
                }
                _ => {}
            }
        }
    }

    /// The master that sets a slide's text styles and colors: a title master's own main one.
    pub fn main_master(&self, master: Option<usize>) -> Option<usize> {
        let m = master?;
        Some(self.masters[m].main.unwrap_or(m))
    }

    pub fn styles(&self, master: Option<usize>) -> &[Levels; 9] {
        master.map_or(&self.plain, |m| &self.masters[m].styles)
    }

    /// The colors of a slide with this master.
    pub fn scheme(&self, page: &Page, master: Option<usize>) -> Scheme {
        if let Some(own) = page.scheme.filter(|_| !page.follows_scheme || master.is_none()) {
            return own;
        }
        let Some(m) = master else { return DEFAULT_SCHEME };
        let of = |m: &Master| m.page.scheme.filter(|_| m.main.is_none() || !m.page.follows_scheme);
        of(&self.masters[m]).or_else(|| of(&self.masters[self.masters[m].main?])).unwrap_or(DEFAULT_SCHEME)
    }
}

/// The document's own styles: every type of text starts from its defaults, and the ones outside
/// placeholders have a style of their own.
fn document_styles(environment: Option<Record>) -> [Levels; 9] {
    let child = |kind: u16| environment.and_then(|e| e.child(kind)).map(|r| r.data);
    let chars = child(kind::DEFAULT_CHARS).and_then(|d| Chars::read(&mut super::records::Bytes(d))).unwrap_or_default();
    let para = child(kind::DEFAULT_PARA).and_then(|d| Para::read(&mut super::records::Bytes(d.get(2..)?))).unwrap_or_default();
    let base = Chars { size: Some(18), ..Chars::default() };
    let level = (para, chars.over(&base));
    let levels: Levels = std::array::from_fn(|_| level.clone());
    let other = environment.and_then(|e| e.children().find(|r| r.kind == kind::MASTER_STYLE && r.instance == role::OTHER));
    let mut out: [Levels; 9] = std::array::from_fn(|_| levels.clone());
    if let Some(r) = other {
        out[role::OTHER as usize] = style::master_style(r.data, role::OTHER, &levels);
    }
    out
}

/// The slides (0), masters (1) or notes (2) the document lists: each one's id and object number, and
/// the texts that follow it.
fn listed<'a>(document: &Record<'a>, instance: u16) -> Vec<(u32, u32, Vec<Text<'a>>)> {
    let mut out: Vec<(u32, u32, Vec<Text>)> = Vec::new();
    for r in document.children().filter(|r| r.kind == kind::SLIDE_LIST && r.instance == instance).flat_map(|l| l.children()) {
        match (r.kind, out.last_mut()) {
            (kind::SLIDE_PERSIST, _) => out.extend(u32_at(r.data, 12).zip(u32_at(r.data, 0)).map(|(id, object)| (id, object, Vec::new()))),
            (kind::TEXT_HEADER, Some((.., texts))) => texts.push(Text::new(&r)),
            (_, Some((.., texts))) => {
                if let Some(text) = texts.last_mut() {
                    text.add(&r);
                }
            }
            _ => {}
        }
    }
    out
}

fn targets(document: &Record) -> HashMap<u32, Target> {
    let links = document.child(kind::EXTERNAL_OBJECTS).into_iter().flat_map(|l| l.children()).filter(|r| r.kind == kind::HYPERLINK);
    let read = |r: Record| {
        let id = u32_at(r.child(kind::HYPERLINK_ATOM)?.data, 0)?;
        let text = |instance: u16| {
            r.children().find(|r| r.kind == kind::STRING && r.instance == instance).map(|r| utf16(r.data)).unwrap_or_default()
        };
        // No address is this long, and each text with the link would get a copy.
        if r.data.len() > 0x8000 {
            return None;
        }
        let target = Target { file: text(1), place: text(3) };
        // Some have only a name, which is the address.
        Some((id, if target.file.is_empty() && target.place.is_empty() { Target { file: text(0), ..target } } else { target }))
    };
    links.filter_map(read).collect()
}

/// Each picture bullet's number, and its picture's record.
fn bullet_pictures<'a>(collection: Record<'a>) -> Vec<(u16, &'a [u8])> {
    collection
        .children()
        .filter(|r| r.kind == kind::BULLET_PICTURE)
        .take(256)
        .filter_map(|r| Some((r.instance, r.data.get(2..)?)))
        .collect()
}

fn comment(record: &Record) -> Option<Comment> {
    let atom = record.child(kind::COMMENT_ATOM)?.data;
    let text = |instance: u16| {
        record.children().find(|r| r.kind == kind::STRING && r.instance == instance).map(|r| utf16(r.data)).unwrap_or_default()
    };
    let mut time = [0; 7];
    for (i, part) in time.iter_mut().enumerate() {
        *part = u16_at(atom, 4 + i * 2)?;
    }
    Some(Comment { author: text(0), text: text(1), initials: text(2), time, at: (u32_at(atom, 20)?, u32_at(atom, 24)?) })
}
