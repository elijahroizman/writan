//! OpenDocument text (`.odt`), read into the Word model.
//!
//! - [`style`] makes Word styles of the named ones, and direct formatting of the automatic ones.
//! - [`text`] has paragraphs and what's in them, [`list`] their numbering, and [`table`] tables.
//! - [`page`] makes sections of page styles, with their headers and footers.
//! - [`frame`] places pictures, text boxes and shapes.

mod frame;
mod list;
mod measure;
mod page;
mod style;
mod table;
mod text;

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use office_legacy::package::Package;

use crate::odf::media::Media;
use crate::odf::text::Fonts;
use crate::odf::{Element, File, Styles};
use crate::word::model::{Block, Change, Doc, Inline, Shade, Style};
use crate::word::write;

/// The most cells and spaces repeat counts may add up to in a document.
const MOST_REPEATS: usize = 1_000_000;

pub fn convert(bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    let mut file = File::open(bytes)?;
    let parts = file.split();
    let body = file.body("office:text").ok_or("this isn't a text document Writan can read")?;
    let mut odt = Odt::new(&file, Media::new(parts, Package::new(write::MAIN)));
    odt.document(body);
    write::write(&odt.doc, odt.media.package)
}

/// What the text being read is in. Word has some things only in some places.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Place {
    Body,
    /// A table in the body, where no section can start.
    Cell,
    Header,
    Note,
    Comment,
    TextBox,
}

/// Which styles count: headers and footers have automatic ones of their own.
#[derive(Clone)]
struct Scope<'a> {
    styles: Rc<Styles<'a>>,
    header: bool,
}

struct Odt<'a> {
    file: &'a File,
    media: Media,
    fonts: Fonts,
    doc: Doc,
    scope: Scope<'a>,
    place: Place,
    /// The width text has here, in twips.
    width: i32,
    /// The Word style each named style became, by where its element is.
    ids: HashMap<*const Element, String>,
    /// Where each Word style is, by its id.
    style_at: HashMap<String, usize>,
    looks: HashMap<(bool, &'a str), Rc<style::ParaStyle>>,
    lists: list::Lists<'a>,
    pages: page::Pages<'a>,
    /// Deleted text and who changed what, by the change's id.
    changes: HashMap<&'a str, &'a Element>,
    /// Insertions going on here.
    inserting: Vec<(&'a str, Change)>,
    /// What's shown now was deleted.
    deleting: Option<Change>,
    /// The color behind the section being read.
    behind: Option<Shade>,
    /// In a section that's hidden.
    hidden: bool,
    bookmarks: text::Bookmarks,
    /// Names that something in the text points at.
    wanted: HashSet<&'a str>,
    /// Comments by their name, for where they end.
    comments: HashMap<&'a str, usize>,
    /// Drawings waiting for the next paragraph.
    waiting: Vec<Inline>,
    tabs_from_indent: bool,
    /// Space above a paragraph counts at the top of a page too.
    space_at_top: bool,
    repeats: usize,
    /// How many groups the shape being read is in.
    groups: usize,
    /// What text in a shape starts from.
    around: frame::Around,
    /// Text boxes in the text box being read, which come after the paragraph they're in.
    after: Vec<Block>,
    /// Numbers for what's on top of what.
    order: u32,
}

impl<'a> Odt<'a> {
    fn new(file: &'a File, media: Media) -> Odt<'a> {
        let setting = |name: &str| setting(&file.settings, name);
        Odt {
            file,
            media,
            fonts: Fonts::read(file),
            doc: Doc { title: file.title(), author: file.author(), font_kinds: Fonts::kinds(file), ..Doc::default() },
            scope: Scope { styles: Rc::new(Styles::of_content(file)), header: false },
            place: Place::Body,
            width: 9000,
            ids: HashMap::new(),
            style_at: HashMap::new(),
            looks: HashMap::new(),
            lists: list::Lists::default(),
            pages: page::Pages::default(),
            changes: HashMap::new(),
            inserting: Vec::new(),
            deleting: None,
            behind: None,
            hidden: false,
            bookmarks: text::Bookmarks::default(),
            wanted: HashSet::new(),
            comments: HashMap::new(),
            waiting: Vec::new(),
            tabs_from_indent: setting("TabsRelativeToIndent") != Some("false"),
            space_at_top: setting("AddParaTableSpacingAtStart") != Some("false"),
            repeats: MOST_REPEATS,
            groups: 0,
            around: None,
            after: Vec::new(),
            order: 0,
        }
    }

    fn document(&mut self, body: &'a Element) {
        self.wanted = text::wanted(body);
        self.doc.hide_changes = setting(&self.file.settings, "ShowRedlineChanges") == Some("false");
        for region in body.child("text:tracked-changes").into_iter().flat_map(|c| c.all("text:changed-region")) {
            if let Some(id) = region.attr("text:id").or_else(|| region.attr("xml:id")) {
                self.changes.insert(id, region);
            }
        }
        self.write_styles();
        self.first_page();
        let mut blocks = Vec::new();
        self.blocks(body, &mut blocks);
        self.last_section(&mut blocks);
        self.doc.blocks = blocks;
    }

    fn word_style(&self, id: &str) -> Option<&Style> {
        self.doc.styles.get(*self.style_at.get(id)?)
    }

    /// Reads something that's in a place of its own, such as a note.
    fn inside<T>(&mut self, place: Place, read: impl FnOnce(&mut Self) -> T) -> T {
        let place = std::mem::replace(&mut self.place, place);
        let waiting = std::mem::take(&mut self.waiting);
        let out = read(self);
        self.waiting = waiting;
        self.place = place;
        out
    }

    /// The blocks in an element, wherever it is.
    fn blocks(&mut self, parent: &'a Element, out: &mut Vec<Block>) {
        for e in parent.elements() {
            self.block(e, out);
        }
    }

    fn block(&mut self, e: &'a Element, out: &mut Vec<Block>) {
        match e.name.as_str() {
            "text:p" | "text:h" => self.paragraph(e, None, out),
            "text:list" => self.list(e, None, out),
            "text:numbered-paragraph" => self.numbered(e, out),
            "table:table" => self.table(e, out),
            "text:section" => self.section(e, out, Self::blocks),
            "text:table-of-content"
            | "text:illustration-index"
            | "text:table-index"
            | "text:object-index"
            | "text:user-index"
            | "text:alphabetical-index"
            | "text:bibliography" => self.section(e, out, Self::index),
            "text:change-start" | "text:change-end" => self.change(e),
            "text:change" => self.deleted_blocks(e, out),
            "text:soft-page-break" => self.soft_break(),
            name if name.starts_with("draw:") || name == "dr3d:scene" => {
                let drawings = self.drawing(e, &Default::default());
                match e.attr("text:anchor-page-number").and_then(|v| v.parse::<u32>().ok()).filter(|n| *n > self.pages.number) {
                    Some(page) if e.attr("text:anchor-type") == Some("page") => {
                        self.pages.waiting.entry(page).or_default().extend(drawings);
                    }
                    _ => self.waiting.extend(drawings),
                }
            }
            _ => {}
        }
    }
}

/// A `config:config-item`'s value.
fn setting<'a>(e: &'a Element, name: &str) -> Option<&'a str> {
    if e.name == "config:config-item" && e.attr("config:name") == Some(name) {
        return e.children.iter().find_map(|n| match n {
            crate::odf::Node::Text(t) => Some(t.trim()),
            _ => None,
        });
    }
    e.elements().find_map(|e| setting(e, name))
}
