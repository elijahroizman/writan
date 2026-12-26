//! Page styles as Word's sections. A page style says which one follows it: a first page and the ones
//! after are one section with a title page here, and a left and a right one have even pages' headers.

use std::collections::{BTreeMap, HashMap};
use std::rc::Rc;

use crate::odf::list::number_format;
use crate::odf::text::{border, borders, ink, sides};
use crate::odf::{twips, Element, Node, Styles};
use crate::word::model::{Block, Border, Inline, NoteFormat, Para, Paragraph, Section, Shade, Sides, Which};

use super::{measure, Odt, Place, Scope};

/// More sections than any document has; from there on, pages only break.
const MOST: usize = 2000;
/// And more than their headers come to together, in bytes of text and elements.
const MOST_HEADERS: usize = 32 << 20;

#[derive(Default)]
pub struct Pages<'a> {
    masters: HashMap<&'a str, &'a Element>,
    /// The styles of headers and footers.
    styles: Rc<Styles<'a>>,
    /// The section being filled, and the page style it's from.
    now: Section,
    master: Option<&'a Element>,
    /// What comes after this page, when it's too different to share its section.
    then: Option<&'a Element>,
    count: usize,
    /// How much their headers have come to.
    copied: usize,
    /// The columns of the `text:section` being read, on any page it starts.
    columned: Option<Section>,
    /// Each header read already.
    read: HashMap<*const Element, Rc<Vec<Block>>>,
    /// The page this is, as far as the file says, from 1.
    pub number: u32,
    pub break_next: bool,
    pub column_next: bool,
    /// Drawings for pages to come.
    pub waiting: BTreeMap<u32, Vec<Inline>>,
    /// Marks for the next paragraph in the body.
    pub late: Vec<Inline>,
}

/// A page's own measures, in twips.
#[derive(Clone, PartialEq)]
struct Paper {
    width: i32,
    height: i32,
    /// Top, left, bottom and right, to where text starts.
    margins: [i32; 4],
}

fn shown<'a>(master: &'a Element, names: &[&str]) -> Option<&'a Element> {
    names.iter().find_map(|n| master.child(n)).filter(|e| e.attr("style:display") != Some("false"))
}

fn layout_part<'a>(layout: Option<&'a Element>, name: &str) -> Option<&'a Element> {
    layout?.child(name)?.child("style:header-footer-properties")
}

impl<'a> Odt<'a> {
    pub fn first_page(&mut self) {
        self.find_headings();
        self.pages.number = 1;
        self.pages.styles = Rc::new(Styles::of_styles(self.file));
        let list = self.file.styles.child("office:master-styles");
        for master in list.into_iter().flat_map(|l| l.all("style:master-page")) {
            self.pages.masters.insert(master.attr("style:name").unwrap_or(""), master);
        }
        let config = self.file.styles.child("office:styles");
        for (kind, endnote) in [("footnote", false), ("endnote", true)] {
            let c = config.and_then(|s| s.all("text:notes-configuration").find(|c| c.attr("text:note-class") == Some(kind)));
            let Some(c) = c else { continue };
            let format = NoteFormat {
                place: match c.attr("text:footnotes-position") {
                    Some("text") if !endnote => Some("beneathText"),
                    _ => None,
                },
                format: c.attr("style:num-format").map(number_format).filter(|f| *f != "none"),
                // Its first number, less one.
                start: c.attr("text:start-value").and_then(|v| v.parse::<u32>().ok()).filter(|n| *n > 0).map(|n| n.min(16_000) + 1),
                restart: match c.attr("text:start-numbering-at") {
                    Some("page") => Some("eachPage"),
                    Some("chapter") => Some("eachSect"),
                    _ => None,
                },
            };
            *(if endnote { &mut self.doc.endnote_format } else { &mut self.doc.footnote_format }) = format;
        }
        let list = self.file.styles.child("office:master-styles");
        let first = self.pages.masters.get("Standard").copied().or_else(|| list?.child("style:master-page"));
        // Even pages have headers of their own in all of a Word document, or none of it.
        self.doc.even_and_odd = self.pages.masters.values().any(|m| {
            shown(m, &["style:header-left", "style:footer-left"]).is_some() || self.follower(m).is_some_and(|n| self.is_pair(m, n))
        });
        if let Some(first) = first {
            self.open_section(first, None);
        }
        let lines = config.and_then(|s| s.child("text:linenumbering-configuration"));
        if let Some(lines) = lines.filter(|l| l.attr("text:number-lines") != Some("false")) {
            let by = lines.attr("text:increment").and_then(|v| v.parse::<u16>().ok()).unwrap_or(1).clamp(1, 100);
            let far = lines.attr("text:offset").and_then(twips).unwrap_or(0);
            let restart = if lines.attr("text:restart-on-page") == Some("true") { "newPage" } else { "continuous" };
            self.pages.now.line_numbers = Some((by, 1, far, restart));
        }
    }

    fn follower(&self, master: &Element) -> Option<&'a Element> {
        let next = self.pages.masters.get(master.attr("style:next-style-name")?).copied()?;
        (!std::ptr::eq(next, master)).then_some(next)
    }

    /// Two page styles that take turns.
    fn is_pair(&self, a: &Element, b: &Element) -> bool {
        self.follower(b).is_some_and(|n| std::ptr::eq(n, a))
    }

    fn layout(&self, master: &Element) -> Option<&'a Element> {
        self.pages.styles.named("style:page-layout", master.attr("style:page-layout-name")?)
    }

    /// Starts a page of this style. False when an ordinary page break does as well.
    pub fn start_page(&mut self, name: &str, number: Option<u32>, out: &mut Vec<Block>) -> bool {
        let Some(master) = self.pages.masters.get(name).copied() else { return false };
        let same = self.pages.master.is_some_and(|m| std::ptr::eq(m, master));
        if self.pages.count >= MOST
            || self.pages.copied > MOST_HEADERS
            || same && number.is_none() && self.follower(master).is_none() && !out.is_empty()
        {
            return false;
        }
        self.end_section(out);
        self.open_section(master, number);
        if !out.is_empty() {
            self.pages.number += 1;
        }
        true
    }

    /// Something has gone on to another page: one that can be of another style.
    pub fn next_page(&mut self, out: &mut Vec<Block>) {
        if let Some(next) = self.pages.then.take().filter(|_| self.place == Place::Body && self.pages.count < MOST) {
            self.end_section(out);
            self.open_section(next, None);
        }
    }

    pub fn soft_break(&mut self) {
        if matches!(self.place, Place::Body | Place::Cell) {
            self.pages.number += 1;
            // What follows starts there.
            self.pages.break_next |= self.pages.then.is_some();
        }
    }

    /// Puts the section being filled on its last paragraph.
    fn end_section(&mut self, out: &mut Vec<Block>) {
        if out.is_empty() {
            return;
        }
        let section = std::mem::take(&mut self.pages.now);
        self.pages.count += 1;
        match out.last_mut() {
            Some(Block::Paragraph(p)) if p.section.is_none() => p.section = Some(Box::new(section)),
            _ => out.push(Block::Paragraph(Paragraph { section: Some(Box::new(section)), ..small() })),
        }
    }

    pub fn last_section(&mut self, out: &mut Vec<Block>) {
        if !matches!(out.last(), Some(Block::Paragraph(_))) {
            out.push(Block::Paragraph(small()));
        }
        let mut left: Vec<Inline> = std::mem::take(&mut self.waiting);
        left.extend(std::mem::take(&mut self.pages.waiting).into_values().flatten());
        left.append(&mut self.pages.late);
        left.extend(self.bookmarks.close());
        left.extend(self.close_comments());
        let mut section = std::mem::take(&mut self.pages.now);
        if let Some(Block::Paragraph(p)) = out.last_mut() {
            p.content.extend(left);
            // Nothing came after the last one that ended.
            if let Some(last) = p.section.take() {
                section = *last;
            }
        }
        self.doc.section = section;
    }

    fn open_section(&mut self, master: &'a Element, number: Option<u32>) {
        let follower = self.follower(master);
        let (mut first, mut main, mut even) = (None, master, None);
        match follower {
            Some(next) if self.is_pair(master, next) => {
                let usage = self.layout(master).and_then(|l| l.attr("style:page-usage"));
                (main, even) = if usage == Some("left") { (next, Some(master)) } else { (master, Some(next)) };
            }
            Some(next) => {
                (first, main) = (Some(master), next);
                if let Some(other) = self.follower(next).filter(|n| self.is_pair(next, n)) {
                    even = Some(other);
                }
            }
            None => {}
        }
        let paper = |odt: &mut Self, m: &'a Element| odt.paper(m);
        let main_paper = paper(self, main);
        self.pages.then = None;
        let mut used = main_paper.clone();
        if let Some(first) = first {
            let own = paper(self, first);
            let pages = self
                .file
                .meta
                .child("office:meta")
                .and_then(|m| m.child("meta:document-statistic"))
                .and_then(|s| s.attr("meta:page-count"));
            let alike = (own.width, own.height, own.margins[1], own.margins[3])
                == (main_paper.width, main_paper.height, main_paper.margins[1], main_paper.margins[3]);
            if pages == Some("1") {
                used = own;
            } else if !alike {
                self.pages.then = Some(main);
                used = own;
            }
        }
        // A first page without a header starts higher up. There the taller header makes its own room.
        let mut fill = [(false, 0); 2];
        if let Some(first) = first.filter(|_| self.pages.then.is_none() && used == main_paper) {
            let own = paper(self, first);
            for (n, at, name, side) in [(0, 0, "style:header", "fo:margin-top"), (1, 2, "style:footer", "fo:margin-bottom")] {
                let on_first = own.margins[at] > main_paper.margins[at];
                let (larger, page) = if on_first { (&own, first) } else { (&main_paper, main) };
                used.margins[at] = own.margins[at].min(main_paper.margins[at]);
                if let Some(e) = shown(page, &[name]).filter(|_| larger.margins[at] > used.margins[at]) {
                    let edge = self.layout(page).and_then(|l| l.child("style:page-layout-properties"));
                    let edge = edge.and_then(|p| p.attr(side).or_else(|| p.attr("fo:margin"))).and_then(twips).unwrap_or(0);
                    let blocks = self.header(e);
                    fill[n] =
                        (on_first, (larger.margins[at] - edge - measure::height(&self.doc, &self.style_at, &blocks, self.width)).max(0));
                } else {
                    used.margins[at] = own.margins[at].max(main_paper.margins[at]);
                }
            }
        }
        let layout = self.layout(if self.pages.then.is_some() { master } else { main });
        let props = layout.and_then(|l| l.child("style:page-layout-properties"));
        self.width = (used.width - used.margins[1] - used.margins[3]).max(500);

        let mut out = Section { width: used.width, height: used.height, landscape: used.width > used.height, ..Section::default() };
        [out.top, out.left, out.bottom, out.right] = used.margins;
        let side = |name: &str| {
            props.and_then(|p| p.attr(&format!("fo:margin-{name}")).or_else(|| p.attr("fo:margin"))).and_then(twips).unwrap_or(0)
        };
        (out.header, out.footer) = (side("top"), side("bottom"));
        let mut edges = [(out.header, out.header), (out.footer, out.footer)];
        if let Some(props) =
            first.filter(|_| self.pages.then.is_none()).and_then(|f| self.layout(f)).and_then(|l| l.child("style:page-layout-properties"))
        {
            for (n, side) in ["top", "bottom"].into_iter().enumerate() {
                let own = props.attr(&format!("fo:margin-{side}")).or_else(|| props.attr("fo:margin")).and_then(twips);
                edges[n].0 = own.unwrap_or(edges[n].1).max(0);
            }
            (out.header, out.footer) = (edges[0].0.min(edges[0].1), edges[1].0.min(edges[1].1));
        }
        out.page_start = number.or_else(|| props?.attr("style:first-page-number")?.parse().ok());
        out.page_format = props.and_then(|p| p.attr("style:num-format")).map(number_format).filter(|f| !matches!(*f, "none" | "decimal"));
        out.line_numbers = self.pages.now.line_numbers;
        if let Some(p) = props {
            let lines = sides(p, "fo:border");
            let spaces = sides(p, "fo:padding");
            let line = |i: usize| lines[i].map(|v| border(v, spaces[i])).filter(|b| *b != Border::NONE);
            out.borders = Sides { top: line(0), left: line(1), bottom: line(2), right: line(3) };
            if matches!(p.attr("style:writing-mode"), Some("rl-tb" | "rl")) {
                out.rtl = true;
            }
            if self.doc.background.is_none() {
                self.doc.background = p.attr("fo:background-color").and_then(ink);
            }
            columns(p.child("style:columns"), &mut out, self.width);
        }
        self.doc.mirror_margins |= layout.is_some_and(|l| l.attr("style:page-usage") == Some("mirrored"));

        let own_first = [("style:header-first", "loext:header-first"), ("style:footer-first", "loext:footer-first")]
            .map(|(a, b)| [a, b].iter().find_map(|n| main.child(n)));
        out.title_page = first.is_some() || own_first.iter().flatten().any(|e| e.attr("style:display") != Some("false"));
        let before = self.pages.count > 0;
        for (at, names) in [("style:header", "style:header-left"), ("style:footer", "style:footer-left")].into_iter().enumerate() {
            let plain = shown(main, &[names.0]);
            let mut all = vec![(Which::Default, plain)];
            if out.title_page {
                let page = match (first, own_first[at]) {
                    (Some(first), _) => {
                        // It can have one for its own first page, which this is.
                        let own = [["style:header-first", "loext:header-first"], ["style:footer-first", "loext:footer-first"]][at];
                        match own.iter().find_map(|n| first.child(n)) {
                            Some(own) if own.attr("style:display") == Some("false") => None,
                            Some(own) => Some(own),
                            None => shown(first, &[names.0]),
                        }
                    }
                    (_, Some(own)) => Some(own).filter(|o| o.attr("style:display") != Some("false")).or(plain),
                    _ => plain,
                };
                all.push((Which::First, page));
            }
            if self.doc.even_and_odd {
                let page = match (even, main.child(names.1)) {
                    (Some(even), _) => shown(even, &[names.0]),
                    (_, Some(left)) => Some(left).filter(|o| o.attr("style:display") != Some("false")).or(plain),
                    _ => plain,
                };
                all.push((Which::Even, page));
            }
            for (which, e) in all {
                self.pages.copied += e.map_or(0, weight);
                let mut blocks = match e {
                    Some(e) => self.header(e).as_ref().clone(),
                    // Without one, the section before's would show, or the other pages'.
                    None if before || which != Which::Default && plain.is_some() => vec![Block::Paragraph(small())],
                    None => continue,
                };
                // Word has one distance from the page's edge for all of them.
                let own = if which == Which::First { edges[at].0 } else { edges[at].1 };
                let nearest = if at == 0 { out.header } else { out.footer };
                if let Some(Block::Paragraph(p)) =
                    if at == 0 { blocks.first_mut() } else { blocks.last_mut() }.filter(|_| own > nearest && e.is_some())
                {
                    let side = if at == 0 { &mut p.para.before } else { &mut p.para.after };
                    *side = Some(side.unwrap_or(0) + own - nearest);
                }
                let edge = if at == 0 { blocks.last_mut() } else { blocks.first_mut() };
                if let Some(Block::Paragraph(p)) = edge.filter(|_| fill[at].1 > 0 && fill[at].0 == (which == Which::First)) {
                    let side = if at == 0 { &mut p.para.after } else { &mut p.para.before };
                    *side = Some(side.unwrap_or(0) + fill[at].1);
                }
                if at == 0 { &mut out.headers } else { &mut out.footers }.push((which, blocks));
            }
        }
        self.pages.master = Some(master);
        if let Some(inner) = &self.pages.columned {
            same_columns(&mut out, inner);
        }
        self.pages.now = out;
    }

    /// The page's size, and the margins with the room its header and footer take.
    fn paper(&mut self, master: &'a Element) -> Paper {
        let layout = self.layout(master);
        let props = layout.and_then(|l| l.child("style:page-layout-properties"));
        let get = |name: &str| props.and_then(|p| p.attr(name)).and_then(twips);
        let side = |v: Option<i32>, or: i32| v.filter(|v| *v > 100).unwrap_or(or);
        let (width, height) = (side(get("fo:page-width"), 11_906), side(get("fo:page-height"), 16_838));
        let mut margins = ["top", "left", "bottom", "right"].map(|s| {
            let margin = get(&format!("fo:margin-{s}")).or_else(|| get("fo:margin")).unwrap_or(if props.is_some() { 0 } else { 1134 });
            let padding = get(&format!("fo:padding-{s}")).or_else(|| get("fo:padding")).unwrap_or(0);
            margin.max(0).saturating_add(padding.max(0))
        });
        self.width = width.saturating_sub(margins[1]).saturating_sub(margins[3]).max(500);
        for (at, name, style, gap) in
            [(0, "style:header", "style:header-style", "fo:margin-bottom"), (2, "style:footer", "style:footer-style", "fo:margin-top")]
        {
            let Some(e) = shown(master, &[name]) else { continue };
            let style = layout_part(layout, style);
            let get = |name: &str| style.and_then(|s| s.attr(name)).and_then(twips).unwrap_or(0);
            let blocks = self.header(e);
            let tall = measure::height(&self.doc, &self.style_at, &blocks, self.width);
            // Its height has the space to the text in it.
            let room = get("svg:height").max(get("fo:min-height")).max(tall.saturating_add(get(gap)));
            margins[at] = margins[at].saturating_add(room).min(height * 9 / 10);
        }
        Paper { width, height, margins }
    }

    /// The lines and the color of a header's own box, on its paragraphs.
    fn header_look(&mut self, e: &Element, blocks: &mut [Block]) {
        let master = self.pages.masters.values().find(|m| m.elements().any(|c| std::ptr::eq(c, e)));
        let layout = master.and_then(|m| self.layout(m));
        let footer = e.name.contains("footer");
        let Some(style) = layout_part(layout, if footer { "style:footer-style" } else { "style:header-style" }) else { return };
        let [top, _, bottom, _] = borders(style).map(|b| b.filter(|b| *b != Border::NONE));
        let behind = style.attr("fo:background-color").and_then(ink).map(Shade::fill);
        if let Some(Block::Paragraph(p)) = blocks.first_mut().filter(|_| top.is_some()) {
            p.para.top = p.para.top.or(top);
        }
        if let Some(Block::Paragraph(p)) = blocks.last_mut().filter(|_| bottom.is_some()) {
            p.para.bottom = p.para.bottom.or(bottom);
        }
        for b in blocks {
            if let Block::Paragraph(p) = b {
                p.para.shade = p.para.shade.or(behind);
            }
        }
    }

    fn header(&mut self, e: &'a Element) -> Rc<Vec<Block>> {
        if let Some(done) = self.pages.read.get(&(e as *const Element)) {
            return done.clone();
        }
        let scope = std::mem::replace(&mut self.scope, Scope { styles: self.pages.styles.clone(), header: true });
        let mut blocks = Vec::new();
        let (late, column) = (std::mem::take(&mut self.pages.late), std::mem::take(&mut self.pages.column_next));
        self.inside(Place::Header, |odt| {
            odt.blocks(e, &mut blocks);
            odt.header_look(e, &mut blocks);
            if let (false, Some(Block::Paragraph(p))) = (odt.waiting.is_empty(), blocks.first_mut()) {
                p.content.append(&mut odt.waiting);
            }
        });
        self.pages.late.splice(0..0, late);
        self.pages.column_next = column;
        self.scope = scope;
        let out = Rc::new(blocks);
        self.pages.read.insert(e, out.clone());
        out
    }

    /// A `text:section` or an index: only what's in it, unless it has columns.
    pub fn section(&mut self, e: &'a Element, out: &mut Vec<Block>, read: fn(&mut Self, &'a Element, &mut Vec<Block>)) {
        let hidden = self.hidden;
        self.hidden |= e.attr("text:display") == Some("none") || e.attr("text:is-hidden") == Some("true");
        let styles = self.scope.styles.clone();
        let props = e.attr("text:style-name").and_then(|n| styles.style("section", n)).and_then(|s| s.child("style:section-properties"));
        let behind = self.behind;
        self.behind = props.and_then(|p| p.attr("fo:background-color")).and_then(ink).map(Shade::fill).or(behind);
        let columned = props.and_then(|p| p.child("style:columns"));
        let mut inner = Section::default();
        columns(columned, &mut inner, self.width);
        let splits = inner.columns > 1 && self.place == Place::Body && self.pages.now.columns <= 1 && self.pages.count < MOST;
        if !splits {
            read(self, e, out);
            (self.hidden, self.behind) = (hidden, behind);
            return;
        }
        let whole = self.pages.now.clone();
        let go_on = |odt: &mut Self, out: &mut Vec<Block>, like: &Section| {
            if !out.is_empty() {
                odt.end_section(out);
                odt.pages.now = Section {
                    start: "continuous",
                    title_page: false,
                    page_start: None,
                    headers: Vec::new(),
                    footers: Vec::new(),
                    ..like.clone()
                };
            }
        };
        go_on(self, out, &whole);
        same_columns(&mut self.pages.now, &inner);
        self.pages.columned = Some(inner);
        let width = self.width;
        self.width = (width / self.pages.now.columns as i32).max(500);
        read(self, e, out);
        self.width = width;
        self.pages.columned = None;
        let mut after = self.pages.now.clone();
        same_columns(&mut after, &whole);
        go_on(self, out, &after);
        (self.hidden, self.behind) = (hidden, behind);
    }
}

/// About how much there is in an element.
fn weight(e: &Element) -> usize {
    let own = |n: &Node| match n {
        Node::Element(e) => 200 + weight(e),
        Node::Text(t) => t.len(),
    };
    e.children.iter().map(own).sum()
}

/// An empty paragraph that takes up next to no room.
pub fn small() -> Paragraph {
    let para = Para { line: Some(crate::word::model::LineHeight::Exactly(20)), before: Some(0), after: Some(0), ..Para::default() };
    Paragraph { para, mark: crate::word::model::Chars { size: Some(2), ..Default::default() }, ..Paragraph::default() }
}

fn same_columns(to: &mut Section, from: &Section) {
    (to.columns, to.column_gap, to.column_line) = (from.columns, from.column_gap, from.column_line);
    to.column_widths.clone_from(&from.column_widths);
}

fn columns(e: Option<&Element>, out: &mut Section, width: i32) {
    let Some(e) = e else { return };
    let count = e.attr("fo:column-count").and_then(|v| v.parse::<u16>().ok()).unwrap_or(1).min(45);
    if count < 2 {
        return;
    }
    out.columns = count;
    out.column_gap = e.attr("fo:column-gap").and_then(twips).unwrap_or(0);
    out.column_line = e.child("style:column-sep").is_some_and(|s| s.attr("style:style") != Some("none"));
    // Shares of the width, each with its half of the gaps beside it.
    let columns: Vec<(f64, i32, i32)> = e
        .all("style:column")
        .take(count as usize)
        .map(|c| {
            let share =
                c.attr("style:rel-width").and_then(|v| v.trim_end_matches('*').parse::<f64>().ok()).filter(|v| *v > 0.0 && v.is_finite());
            let get = |name: &str| c.attr(name).and_then(twips).unwrap_or(0).max(0);
            (share.unwrap_or(1.0), get("fo:start-indent"), get("fo:end-indent"))
        })
        .collect();
    if columns.len() != count as usize {
        return;
    }
    let all: f64 = columns.iter().map(|c| c.0).sum();
    let widths: Vec<(i32, i32)> = columns
        .iter()
        .enumerate()
        .map(|(i, c)| {
            let gap = c.2.saturating_add(columns.get(i + 1).map_or(0, |n| n.1));
            (((c.0 / all * width as f64) as i32).saturating_sub(c.1).saturating_sub(c.2).max(100), gap)
        })
        .collect();
    // Columns with the same share are the same, whatever the first and last have no gap beside.
    if columns.iter().all(|c| (c.0 - columns[0].0).abs() <= columns[0].0 * 0.02) {
        out.column_gap = widths[0].1;
    } else {
        out.column_widths = widths;
    }
}
