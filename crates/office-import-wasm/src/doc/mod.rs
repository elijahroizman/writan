//! Word 97 to 2003 documents (`.doc`), from Microsoft's published format ([MS-DOC]).
//!
//! All of the text is one row of characters: the document's own, then its footnotes', headers' and so on.
//! Marks in it end paragraphs and cells and stand for pictures, notes and fields. [`file`] finds it,
//! [`styles`] the formatting of each stretch of it, and [`Reader`] here goes through it.

mod art;
mod file;
mod lists;
mod props;
mod styles;
mod table;

use std::collections::{BTreeMap, HashMap};

use office_legacy::package::Package;
use office_legacy::records::{i32_at, u16_at, u32_at};

use crate::word::model::*;
use crate::word::write::{write, MAIN};
use art::Art;
use file::{plc, strings, utf16, File, Story, Table as Part};
use props::{Names, Run};
use styles::{Formatting, Styles};
use table::RowProps;

/// How many tables may be inside each other.
const DEEPEST: usize = 12;

pub fn convert(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    let file = File::open(bytes)?;
    let (doc, package) = Reader::read(&file);
    write(&doc, package)
}

/// A mark in the text.
mod mark {
    pub const PICTURE: u16 = 0x01;
    pub const NOTE: u16 = 0x02;
    pub const COMMENT: u16 = 0x05;
    pub const CELL: u16 = 0x07;
    pub const DRAWING: u16 = 0x08;
    pub const TAB: u16 = 0x09;
    pub const LINE: u16 = 0x0B;
    pub const PAGE: u16 = 0x0C;
    pub const PARAGRAPH: u16 = 0x0D;
    pub const COLUMN: u16 = 0x0E;
    pub const FIELD: u16 = 0x13;
    pub const FIELD_SHOWN: u16 = 0x14;
    pub const FIELD_END: u16 = 0x15;
    pub const FIXED_HYPHEN: u16 = 0x1E;
    pub const SOFT_HYPHEN: u16 = 0x1F;
    pub const SYMBOL: u16 = 0x28;
}

struct Reader<'a> {
    file: &'a File,
    names: Names,
    styles: Styles,
    formatting: Formatting<'a>,
    art: Art<'a>,
    /// Where each section ends, and what it looks like.
    sections: Vec<(usize, Section)>,
    /// Which of them each place ends.
    section_ends: HashMap<usize, usize>,
    /// Notes' and comments' places in the text, and which one each is.
    footnotes: HashMap<usize, (usize, bool)>,
    endnotes: HashMap<usize, (usize, bool)>,
    comments: HashMap<usize, usize>,
    /// Bookmarks and the text of comments start and end at these places.
    events: BTreeMap<usize, Vec<Inline>>,
    /// How many text boxes the text being read is in.
    boxes: usize,
}

/// What a field turns into.
#[derive(Clone, Copy, PartialEq)]
enum Field {
    Kept,
    /// Only what it shows: Word can't work it out again without what's left out.
    Shown,
    Link,
}

/// A table being read: its rows so far, the row's cells, and the cell's blocks.
#[derive(Default)]
struct Open {
    rows: Vec<(RowProps, Vec<Vec<Block>>)>,
    cells: Vec<Vec<Block>>,
    blocks: Vec<Block>,
}

impl Open {
    fn close(mut self) -> Option<Block> {
        // A row cut short.
        if !self.blocks.is_empty() || !self.cells.is_empty() {
            if !self.blocks.is_empty() {
                self.cells.push(self.blocks);
            }
            let props = self.rows.last().map(|(p, _)| p.clone()).unwrap_or_default();
            self.rows.push((props, self.cells));
        }
        table::build(self.rows).map(Block::Table)
    }
}

/// Puts the tables deeper than `depth` where they belong, and opens those missing.
fn settle(tables: &mut Vec<Open>, out: &mut Vec<Block>, depth: usize) {
    while tables.len() > depth {
        let done = tables.pop().and_then(Open::close);
        tables.last_mut().map_or(&mut *out, |t| &mut t.blocks).extend(done);
    }
    while tables.len() < depth {
        tables.push(Open::default());
    }
}

impl<'a> Reader<'a> {
    fn read(file: &'a File) -> (Doc, Package) {
        let fonts = fonts(file.table(Part::Fonts));
        let authors = strings(file.table(Part::Authors)).into_iter().map(|(name, _)| name).collect();
        let names = Names { fonts: fonts.iter().map(|f| f.name.clone()).collect(), authors };
        let mut doc = Doc { title: file.title.clone(), author: file.author.clone(), ..Doc::default() };
        doc.fonts = fonts;
        let styles = Styles::read(file, &names, &mut doc);
        lists::read(file, &names, &styles, &mut doc);
        let sections = sections(file);
        let mut reader = Reader {
            file,
            names,
            styles,
            formatting: Formatting::read(file),
            art: Art::read(file, Package::new(MAIN)),
            section_ends: sections.iter().enumerate().map(|(i, s)| (s.0, i)).collect(),
            sections,
            footnotes: note_places(file, Part::FootnoteRefs),
            endnotes: note_places(file, Part::EndnoteRefs),
            comments: HashMap::new(),
            events: BTreeMap::new(),
            boxes: 0,
        };
        settings(file, &mut doc);
        reader.bookmarks();
        reader.read_comments(&mut doc);
        doc.footnotes = reader.notes(Story::Footnotes, Part::FootnoteText);
        doc.endnotes = reader.notes(Story::Endnotes, Part::EndnoteText);
        reader.headers();
        doc.blocks = reader.blocks(file.story(Story::Main), Story::Main);
        if let Some((_, last)) = reader.sections.pop() {
            doc.section = last;
        }
        let known = doc.lists.len() as u32;
        each_para(&mut doc, &mut |p| p.list = p.list.filter(|(list, _)| *list <= known));
        doc.background = reader.art.background;
        (doc, reader.art.package)
    }

    /// The names in the text, and where each starts and ends.
    fn bookmarks(&mut self) {
        let file = self.file;
        let (starts, entries) = plc(file.table(Part::BookmarkStarts), 4);
        let (ends, _) = plc(file.table(Part::BookmarkEnds), 0);
        let ends = if ends.is_empty() { places(file.table(Part::BookmarkEnds)) } else { ends };
        for (i, (name, _)) in strings(file.table(Part::BookmarkNames)).into_iter().enumerate() {
            let (Some(&start), Some(entry)) = (starts.get(i), entries.get(i)) else { break };
            let Some(&end) = u16_at(entry, 0).and_then(|e| ends.get(e as usize)) else { continue };
            if end >= start && end <= file.text.len() && !name.is_empty() {
                self.events.entry(start).or_default().push(Inline::BookmarkStart(i as u32, name));
                self.events.entry(end).or_default().push(Inline::BookmarkEnd(i as u32));
            }
        }
    }

    fn read_comments(&mut self, doc: &mut Doc) {
        let file = self.file;
        let (at, entries) = plc(file.table(Part::CommentRefs), 30);
        let texts = places(file.table(Part::CommentText));
        let story = file.story(Story::Comments);
        let authors = authors(file.table(Part::CommentAuthors));
        let dates: Vec<Option<String>> =
            file.table(Part::CommentDates).as_chunks::<18>().0.iter().map(|d| u32_at(d, 0).and_then(props::date)).collect();
        // The text a comment is about is a bookmark that only a number names.
        let ranges: HashMap<u32, usize> = strings(file.table(Part::CommentRangeNames))
            .iter()
            .enumerate()
            .filter_map(|(i, (_, extra))| Some((u32_at(extra, 2)?, i)))
            .collect();
        let (starts, start_entries) = plc(file.table(Part::CommentRangeStarts), 4);
        let ends = places(file.table(Part::CommentRangeEnds));
        for (i, entry) in entries.iter().enumerate() {
            let (Some(from), Some(to)) = (texts.get(i), texts.get(i + 1)) else { break };
            let range = story.start + from..(story.start + to).min(story.end);
            let blocks = without_last(self.blocks(range, Story::Comments));
            let len = (u16_at(entry, 0).unwrap_or(0) as usize).min(9);
            doc.comments.push(Comment {
                author: u16_at(entry, 20).and_then(|a| authors.get(a as usize)).cloned().unwrap_or_else(|| "Unknown".into()),
                initials: utf16(&entry[2..2 + len * 2]),
                date: dates.get(i).cloned().flatten(),
                blocks,
            });
            let range = u32_at(entry, 26).and_then(|tag| ranges.get(&tag)).and_then(|&r| {
                let end = *ends.get(u16_at(start_entries.get(r)?, 0)? as usize)?;
                Some((*starts.get(r)?, end))
            });
            let start = range.map_or(at[i], |r| r.0.min(at[i]));
            self.events.entry(start).or_default().push(Inline::CommentStart(i));
            self.comments.insert(at[i], i);
        }
    }

    fn notes(&mut self, story: Story, table: Part) -> Vec<Note> {
        let all = self.file.story(story);
        let texts = places(self.file.table(table));
        let refs = if story == Story::Footnotes { self.footnotes.len() } else { self.endnotes.len() };
        (0..refs)
            .map(|i| {
                let (Some(from), Some(to)) = (texts.get(i), texts.get(i + 1)) else { return Note::default() };
                let range = all.start + from..(all.start + to).min(all.end);
                Note { blocks: without_last(self.blocks(range, story)) }
            })
            .collect()
    }

    /// Each section's headers and footers, which come after six separators for notes.
    fn headers(&mut self) {
        let all = self.file.story(Story::Headers);
        let texts = places(self.file.table(Part::Headers));
        for i in 0..self.sections.len() {
            for (n, (header, which)) in [
                (true, Which::Even),
                (true, Which::Default),
                (false, Which::Even),
                (false, Which::Default),
                (true, Which::First),
                (false, Which::First),
            ]
            .into_iter()
            .enumerate()
            {
                let at = 6 + i * 6 + n;
                let (Some(from), Some(to)) = (texts.get(at), texts.get(at + 1)) else { continue };
                // An empty one goes on from the section before.
                if to <= from {
                    continue;
                }
                let range = all.start + from..(all.start + to).min(all.end);
                let blocks = without_last(self.blocks(range, Story::Headers));
                let section = &mut self.sections[i].1;
                if header { &mut section.headers } else { &mut section.footers }.push((which, blocks));
            }
        }
    }

    /// Reads a stretch of the text.
    fn blocks(&mut self, range: std::ops::Range<usize>, story: Story) -> Vec<Block> {
        let file = self.file;
        let end = range.end.min(file.text.len());
        let range = range.start.min(end)..end;
        let mut out = Vec::new();
        let mut tables: Vec<Open> = Vec::new();
        let fields = fields(&file.text[range.clone()], range.start);
        let mut at = range.start;
        while at < range.end {
            let mut end = at;
            // A paragraph ends at its mark, a cell's, or a section's.
            while end < range.end {
                match file.text[end] {
                    mark::PARAGRAPH | mark::CELL => break,
                    mark::PAGE if story == Story::Main && self.section_ends.contains_key(&(end + 1)) => break,
                    _ => end += 1,
                }
            }
            let last = end.min(range.end - 1);
            let (style, mut state, list) = self.formatting.para(last);
            let level = state.level();
            let mut para = state.finish(self.styles.is_rtl(style));
            para.style = self.styles.para_id(style).filter(|_| style != 0).map(str::to_string);
            if let (None, Some(level)) = (para.list, level) {
                para.list = self.styles.list(style).filter(|l| l.1 != level && l.0 > 0).map(|(list, _)| (list, level));
            }
            let base = self.styles.toggles(style);
            let depth = match (state.in_table, state.depth) {
                (false, 0) => 0,
                (_, depth) => (depth.max(1) as usize).min(DEEPEST),
            };
            settle(&mut tables, &mut out, depth);
            let char = file.text.get(end).copied().filter(|_| end < range.end);
            let row_end = depth > 0 && if depth == 1 { state.row_end } else { state.inner_row_end };
            if let Some(t) = tables.last_mut().filter(|_| row_end) {
                let props = RowProps::read(list, &file.data);
                if !t.blocks.is_empty() {
                    let rest = std::mem::take(&mut t.blocks);
                    t.cells.push(rest);
                }
                let cells = std::mem::take(&mut t.cells);
                t.rows.push((props, cells));
                at = end + 1;
                continue;
            }
            let content = self.inlines(at..end, base, story, &fields);
            let run = self.run(last, base);
            let mut paragraph = Paragraph { para, mark: run.chars, content, section: None };
            if char == Some(mark::PAGE) {
                if let Some(i) = self.section_ends.get(&(end + 1)).copied().filter(|i| i + 1 < self.sections.len()) {
                    // Its headers are read before the text is.
                    paragraph.section = Some(Box::new(std::mem::take(&mut self.sections[i].1)));
                }
            }
            match tables.last_mut() {
                None => out.push(Block::Paragraph(paragraph)),
                Some(t) => {
                    t.blocks.push(Block::Paragraph(paragraph));
                    let cell_end = if depth == 1 { char == Some(mark::CELL) } else { state.inner_cell_end };
                    if cell_end {
                        let cell = std::mem::take(&mut t.blocks);
                        t.cells.push(cell);
                    }
                }
            }
            at = end + 1;
        }
        settle(&mut tables, &mut out, 0);
        out
    }

    fn run(&self, at: usize, base: u16) -> Run {
        self.formatting.run(self.formatting.run_at(at), base, &self.names, &self.styles)
    }

    /// What's in a paragraph.
    fn inlines(&mut self, range: std::ops::Range<usize>, base: u16, story: Story, fields: &Fields) -> Vec<Inline> {
        let file = self.file;
        let mut out = Vec::new();
        // Links are around what they show, so what comes after one starts waits here.
        let mut links: Vec<(Vec<Inline>, Inline)> = Vec::new();
        let mut text: Vec<u16> = Vec::new();
        let mut index = self.formatting.run_at(range.start);
        let mut run = self.formatting.run(index, base, &self.names, &self.styles);
        let mut run_end = self.formatting.run_end(index);
        let mut next_event = self.events.range(range.start..).next().map_or(usize::MAX, |e| *e.0);
        let mut at = range.start;
        let flush = |out: &mut Vec<Inline>, text: &mut Vec<u16>, run: &Run| {
            if !text.is_empty() {
                out.push(Inline::Text(run.chars.clone(), String::from_utf16_lossy(text)));
                text.clear();
            }
        };
        // The place after the last character counts as well: a bookmark can end there.
        while at <= range.end {
            if at >= next_event {
                flush(&mut out, &mut text, &run);
                for (_, all) in self.events.range(at..=at) {
                    out.extend(all.iter().cloned());
                }
                // Once is enough, for a paragraph's end and the start of the next one.
                self.events.remove(&at);
                next_event = self.events.range(at + 1..).next().map_or(usize::MAX, |e| *e.0);
            }
            if at == range.end {
                break;
            }
            if at >= run_end {
                flush(&mut out, &mut text, &run);
                index = self.formatting.run_at(at);
                run = self.formatting.run(index, base, &self.names, &self.styles);
                run_end = self.formatting.run_end(index);
            }
            let c = file.text[at];
            at += 1;
            let chars = &run.chars;
            match c {
                mark::TAB => text.push('\t' as u16),
                mark::LINE => text.push('\n' as u16),
                mark::FIXED_HYPHEN => text.push(0x1E),
                mark::SOFT_HYPHEN => text.push(0xAD),
                mark::PAGE | mark::COLUMN => {
                    flush(&mut out, &mut text, &run);
                    out.push(if c == mark::PAGE { Inline::PageBreak(chars.clone()) } else { Inline::ColumnBreak(chars.clone()) });
                }
                mark::SYMBOL if run.special && run.symbol.is_some() => {
                    flush(&mut out, &mut text, &run);
                    if let Some((font, char)) = &run.symbol {
                        out.push(Inline::Symbol(chars.clone(), font.clone(), *char));
                    }
                }
                mark::FIELD => {
                    let Some(field) = fields.get(&(at - 1)) else { continue };
                    flush(&mut out, &mut text, &run);
                    let ends_here = field.end < range.end;
                    match field.kind {
                        Field::Link if ends_here => links.push((std::mem::take(&mut out), link(&field.code))),
                        Field::Shown => {
                            // A form's box or list has no text of its own.
                            if field.code.starts_with("FORM") && field.shown + 1 >= field.end {
                                let data = (at..field.end).map(|c| self.run(c, base)).find(|r| r.is_data).and_then(|r| r.picture);
                                if let Some(shown) = data.and_then(|d| art::form_field(&file.data, d as usize)) {
                                    out.push(Inline::Text(chars.clone(), shown));
                                }
                            }
                        }
                        _ => out.push(Inline::FieldStart(chars.clone(), field.code.clone())),
                    }
                    // Its code isn't text. A shape can be in it.
                    if field.shown < range.end {
                        at = field.shown;
                    } else {
                        at = range.end;
                    }
                }
                mark::FIELD_SHOWN => {
                    if fields.get(&(at - 1)).is_some_and(|f| f.kind == Field::Kept || f.kind == Field::Link && !fields_in(f, &range)) {
                        flush(&mut out, &mut text, &run);
                        out.push(Inline::FieldShown(chars.clone()));
                    }
                }
                mark::FIELD_END => {
                    let Some(field) = fields.get(&(at - 1)) else { continue };
                    flush(&mut out, &mut text, &run);
                    match field.kind {
                        Field::Shown => {}
                        Field::Link if fields_in(field, &range) => {
                            if let Some((before, mut link)) = links.pop() {
                                let shown = std::mem::replace(&mut out, before);
                                if let Inline::Link { content, .. } = &mut link {
                                    *content = shown;
                                }
                                out.push(link);
                            }
                        }
                        _ => out.push(Inline::FieldEnd(chars.clone())),
                    }
                }
                mark::NOTE | mark::COMMENT | mark::PICTURE | mark::DRAWING if run.special || c == mark::COMMENT => {
                    flush(&mut out, &mut text, &run);
                    self.special(&mut out, c, at - 1, &run, story);
                }
                _ if story == Story::Main && self.is_own_note_mark(at - 1) => {
                    flush(&mut out, &mut text, &run);
                    let shown = char::from_u32(c as u32).filter(|c| !c.is_control()).map(String::from);
                    out.extend(self.note(at - 1, chars, shown));
                }
                // Other marks, and what's left of a damaged file.
                0..=0x1D => {}
                c => text.push(c),
            }
        }
        flush(&mut out, &mut text, &run);
        while let Some((before, mut link)) = links.pop() {
            let shown = std::mem::replace(&mut out, before);
            if let Inline::Link { content, .. } = &mut link {
                *content = shown;
            }
            out.push(link);
        }
        out
    }

    fn is_own_note_mark(&self, at: usize) -> bool {
        [&self.footnotes, &self.endnotes].iter().any(|n| n.get(&at).is_some_and(|n| !n.1))
    }

    fn note(&self, at: usize, chars: &Chars, own: Option<String>) -> Option<Inline> {
        let foot = self.footnotes.get(&at).map(|n| Inline::Footnote(chars.clone(), n.0, own.clone()));
        foot.or_else(|| self.endnotes.get(&at).map(|n| Inline::Endnote(chars.clone(), n.0, own)))
    }

    /// A character that stands for something.
    fn special(&mut self, out: &mut Vec<Inline>, c: u16, at: usize, run: &Run, story: Story) {
        let chars = &run.chars;
        match c {
            mark::NOTE => match story {
                Story::Main => out.extend(self.note(at, chars, None)),
                Story::Footnotes | Story::Endnotes => out.push(Inline::NoteNumber(chars.clone(), story == Story::Endnotes)),
                _ => {}
            },
            mark::COMMENT => out.extend(self.comments.get(&at).map(|&i| Inline::CommentEnd(i))),
            mark::PICTURE => {
                let Some(place) = run.picture.filter(|_| !run.is_data) else { return };
                let drawing = self.art.inline(&self.file.data, place as usize, 0);
                out.extend(drawing.map(|d| Inline::Drawing(chars.clone(), Box::new(d))));
            }
            _ => {
                let (which, first, boxes) = match story {
                    Story::Main => (0, 0, Story::TextBoxes),
                    Story::Headers => (1, self.file.story(Story::Headers).start, Story::HeaderTextBoxes),
                    _ => return,
                };
                let all = self.file.story(boxes);
                // The shapes are read apart from the text in them, which needs the rest of this.
                let mut wanted = Vec::new();
                let drawing = self.art.floating(which, at - first, &mut |range| {
                    wanted.push(range);
                    Some(Vec::new())
                });
                let Some(mut drawing) = drawing else { return };
                let mut texts = wanted.into_iter().map(|(from, to)| {
                    if self.boxes >= 2 {
                        return Vec::new();
                    }
                    self.boxes += 1;
                    let blocks = without_last(self.blocks(all.start + from..(all.start + to).min(all.end), boxes));
                    self.boxes -= 1;
                    blocks
                });
                fill(&mut drawing.content, &mut texts);
                drop(texts);
                out.push(Inline::Drawing(chars.clone(), Box::new(drawing)));
            }
        }
    }
}

/// Gives shapes with text theirs, in the order they were asked for.
fn fill(shown: &mut Shown, texts: &mut dyn Iterator<Item = Vec<Block>>) {
    match shown {
        Shown::Shape(Shape { text: Some(text), .. }) if text.is_empty() => *text = texts.next().unwrap_or_default(),
        Shown::Group { members, .. } => members.iter_mut().for_each(|m| fill(&mut m.content, texts)),
        _ => {}
    }
}

/// A field in the text: where what it shows starts, where it ends, and its code.
struct FieldAt {
    start: usize,
    shown: usize,
    end: usize,
    code: String,
    kind: Field,
}

/// The fields by the places of their marks.
type Fields = HashMap<usize, std::rc::Rc<FieldAt>>;

/// Whether all of a field is in one paragraph.
fn fields_in(f: &FieldAt, range: &std::ops::Range<usize>) -> bool {
    f.start >= range.start && f.end < range.end
}

/// Finds the fields that have both ends here. `first` is the place of the text's first character.
fn fields(text: &[u16], first: usize) -> Fields {
    let mut out = Fields::new();
    let mut open: Vec<(usize, Option<usize>, Vec<u16>)> = Vec::new();
    for (i, &c) in text.iter().enumerate() {
        match c {
            mark::FIELD => open.push((i, None, Vec::new())),
            mark::FIELD_SHOWN => {
                if let Some(f) = open.last_mut() {
                    f.1.get_or_insert(i);
                }
            }
            mark::FIELD_END => {
                let Some((start, shown, code)) = open.pop() else { continue };
                let code = String::from_utf16_lossy(&code).trim().to_string();
                let name = code.split([' ', '\\', '"']).next().unwrap_or("").to_uppercase();
                let kind = match name.as_str() {
                    "HYPERLINK" => Field::Link,
                    // Objects show as their pictures, and forms and shapes as they are.
                    "EMBED" | "LINK" | "SHAPE" | "CONTROL" | "FORMTEXT" | "FORMCHECKBOX" | "FORMDROPDOWN" | "PRIVATE" | "ADDIN" | "" => {
                        Field::Shown
                    }
                    _ => Field::Kept,
                };
                let shown_at = shown.unwrap_or(i);
                let field = std::rc::Rc::new(FieldAt { start: start + first, shown: shown_at + first, end: i + first, code, kind });
                for mark in [start, shown_at, i] {
                    out.insert(mark + first, field.clone());
                }
            }
            // What a field in another's code shows is part of that code.
            c if c >= 0x20 => {
                if let Some(f) = open.iter_mut().rev().find(|f| f.1.is_none()) {
                    if f.2.len() < 8192 {
                        f.2.push(c);
                    }
                }
            }
            _ => {}
        }
    }
    out
}

/// A link's address, place in it, and tip, from its field's code.
fn link(code: &str) -> Inline {
    let (mut address, mut anchor, mut tip) = (None, None, None);
    let mut next = &mut address;
    let mut rest = code.trim_start().get(9..).unwrap_or("").trim_start();
    while !rest.is_empty() {
        let word;
        if let Some(quoted) = rest.strip_prefix('"') {
            // A backslash is written twice in quotes.
            let end = quoted.find('"').unwrap_or(quoted.len());
            word = quoted[..end].replace("\\\\", "\\");
            rest = quoted.get(end + 1..).unwrap_or("");
        } else {
            let end = rest.find(char::is_whitespace).unwrap_or(rest.len());
            word = rest[..end].to_string();
            rest = &rest[end..];
            match word.as_str() {
                "\\l" => {
                    next = &mut anchor;
                    rest = rest.trim_start();
                    continue;
                }
                "\\o" => {
                    next = &mut tip;
                    rest = rest.trim_start();
                    continue;
                }
                w if w.starts_with('\\') => {
                    rest = rest.trim_start();
                    continue;
                }
                _ => {}
            }
        }
        if !word.is_empty() {
            next.get_or_insert(word);
        }
        rest = rest.trim_start();
    }
    Inline::Link { address, anchor, tip, content: Vec::new() }
}

/// The paragraph a header, note or comment ends with isn't one of its own.
fn without_last(mut blocks: Vec<Block>) -> Vec<Block> {
    if blocks.len() > 1 && matches!(blocks.last(), Some(Block::Paragraph(p)) if p.content.is_empty()) {
        blocks.pop();
    }
    blocks
}

/// The places in a table that has nothing at each.
fn places(data: &[u8]) -> Vec<usize> {
    data.as_chunks::<4>().0.iter().map(|b| u32::from_le_bytes(*b) as usize).collect()
}

/// The places of notes in the text, which one each is, and whether it's numbered by itself.
fn note_places(file: &File, table: Part) -> HashMap<usize, (usize, bool)> {
    let (at, entries) = plc(file.table(table), 2);
    at.into_iter().zip(entries).enumerate().map(|(i, (at, entry))| (at, (i, u16_at(entry, 0) != Some(0)))).collect()
}

fn sections(file: &File) -> Vec<(usize, Section)> {
    let (at, entries) = plc(file.table(Part::Sections), 12);
    let mut out: Vec<(usize, Section)> = Vec::new();
    for (i, entry) in entries.iter().enumerate() {
        // No properties at all is -1.
        let place = i32_at(entry, 2).unwrap_or(-1);
        let list = usize::try_from(place).ok().and_then(|p| Some((p, u16_at(&file.main, p)? as usize)));
        let list = list.and_then(|(p, len)| file.main.get(p + 2..p + 2 + len)).unwrap_or(&[]);
        out.push((at[i + 1], props::section(list)));
    }
    if out.is_empty() {
        out.push((file.text.len(), props::section(&[])));
    }
    out
}

fn fonts(data: &[u8]) -> Vec<Font> {
    let mut rest = data.get(4..).unwrap_or(&[]);
    let mut out = Vec::new();
    while let Some((&len, after)) = rest.split_first() {
        let Some((font, after)) = after.split_at_checked(len as usize) else { break };
        let text = utf16(font.get(39..).unwrap_or(&[]));
        let mut names = text.split('\0').map(str::to_string);
        let how = font.first().copied().unwrap_or(0);
        out.push(Font {
            name: names.next().unwrap_or_default(),
            other: names.next().filter(|n| !n.is_empty()),
            family: [None, Some("roman"), Some("swiss"), Some("modern"), Some("script"), Some("decorative")]
                .get((how >> 4 & 7) as usize)
                .copied()
                .flatten(),
            fixed: how & 3 == 1,
            symbol: font.get(3) == Some(&2),
        });
        rest = after;
    }
    out
}

/// Comments' authors: names one after another, each with its length.
fn authors(mut data: &[u8]) -> Vec<String> {
    let mut out = Vec::new();
    while let Some(len) = u16_at(data, 0) {
        let Some((name, rest)) = data[2..].split_at_checked(len as usize * 2) else { break };
        out.push(utf16(name));
        data = rest;
    }
    out
}

/// Ways older versions lay text out that a document can ask for, by their bits in `Copts60` and `Copts`.
fn compat(data: &[u8]) -> String {
    let old = u16_at(data, 8).unwrap_or(0);
    // Word 97 files, which have no more than that, always add the space between paragraphs up.
    let new = data.get(508 + 4..508 + 8).and_then(|d| u32_at(d, 0)).unwrap_or(4);
    // In the schema's order.
    let all = [
        ("noTabHangInd", old & 1 != 0),
        ("noColumnBalance", old & 0x20 != 0),
        ("doNotExpandShiftReturn", old & 0x2000 == 0),
        ("showBreaksInFrames", old & 0x400 != 0),
        ("suppressSpBfAfterPgBrk", old & 4 != 0),
        ("wrapTrailSpaces", old & 8 != 0),
        ("alignTablesRowByRow", new & 0x40 != 0),
        ("noSpaceRaiseLower", old & 2 != 0),
        ("doNotUseHTMLParagraphAutoSpacing", new & 4 != 0),
        ("useWord97LineBreakRules", new & 0x200 != 0),
    ];
    all.iter().filter(|(_, on)| *on).map(|(name, _)| format!("<w:{name}/>")).collect()
}

/// The document's own settings (`Dop`).
fn settings(file: &File, doc: &mut Doc) {
    let data = file.table(Part::Settings);
    let word = |at: usize| u16_at(data, at).unwrap_or(0);
    doc.even_and_odd = word(0) & 1 != 0;
    doc.compat = compat(data);
    doc.track_changes = word(4) & 0x8000 != 0;
    doc.hyphenate = word(4) & 0x1000 != 0;
    doc.mirror_margins = word(6) & 0x20 != 0;
    doc.default_tab = Some(word(10) as i32).filter(|t| *t > 0);
    let restart = |v: u16| [None, Some("eachSect"), Some("eachPage")].get((v & 3) as usize).copied().flatten();
    let own = |v: u16| Some((v >> 2) as u32).filter(|n| *n > 1);
    doc.footnote_format = NoteFormat {
        place: (word(0) >> 5 & 3 == 2).then_some("beneathText"),
        format: Some(lists::format((word(54) >> 2 & 0xF) as u8)).filter(|f| *f != "decimal"),
        start: own(word(2)),
        restart: restart(word(2)),
    };
    doc.endnote_format = NoteFormat {
        place: (word(54) & 3 == 0).then_some("sectEnd"),
        // Word's own way for endnotes is small Roman numerals.
        format: Some(lists::format((word(54) >> 6 & 0xF) as u8)),
        start: own(word(52)),
        restart: restart(word(52)),
    };
}

/// Calls `f` on every paragraph's formatting, wherever it is.
fn each_para(doc: &mut Doc, f: &mut dyn FnMut(&mut Para)) {
    fn blocks(all: &mut [Block], f: &mut dyn FnMut(&mut Para)) {
        for b in all {
            match b {
                Block::Paragraph(p) => {
                    f(&mut p.para);
                    if let Some(s) = &mut p.section {
                        section(s, f);
                    }
                    inlines(&mut p.content, f);
                }
                Block::Table(t) => t.rows.iter_mut().flat_map(|r| &mut r.cells).for_each(|c| blocks(&mut c.blocks, f)),
            }
        }
    }
    fn inlines(all: &mut [Inline], f: &mut dyn FnMut(&mut Para)) {
        for i in all {
            match i {
                Inline::Drawing(_, d) => shown(&mut d.content, f),
                Inline::Link { content, .. } => inlines(content, f),
                _ => {}
            }
        }
    }
    fn shown(s: &mut Shown, f: &mut dyn FnMut(&mut Para)) {
        match s {
            Shown::Shape(s) => blocks(s.text.as_deref_mut().unwrap_or(&mut []), f),
            Shown::Group { members, .. } => members.iter_mut().for_each(|m| shown(&mut m.content, f)),
            Shown::Picture(_) => {}
        }
    }
    fn section(s: &mut Section, f: &mut dyn FnMut(&mut Para)) {
        s.headers.iter_mut().chain(&mut s.footers).for_each(|(_, b)| blocks(b, f));
    }
    doc.styles.iter_mut().for_each(|s| f(&mut s.para));
    blocks(&mut doc.blocks, f);
    section(&mut doc.section, f);
    doc.footnotes.iter_mut().chain(&mut doc.endnotes).for_each(|n| blocks(&mut n.blocks, f));
    doc.comments.iter_mut().for_each(|c| blocks(&mut c.blocks, f));
}
