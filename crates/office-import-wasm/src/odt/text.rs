//! Paragraphs and what's in them: spans, white space, links, fields, notes, comments and changes.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use crate::odf::{Element, Node};
use crate::word::model::{Block, Change, Chars, Comment, Frame, Inline, LineHeight, Note, Para, Paragraph};

use super::list::InList;
use super::style::{from_right, tab_changes, ParaStyle, TextStyle};
use super::{Odt, Place};

/// A paragraph being read.
pub struct Line {
    done: Paragraph,
    /// What's in it, and in the links around where it's at.
    content: Vec<Vec<Inline>>,
    base: Rc<ParaStyle>,
    /// What the automatic style sets for its text.
    own: Chars,
    /// White space here would come after white space, or first.
    space: bool,
}

impl Line {
    fn push(&mut self, i: Inline) {
        if let (Inline::Text(look, more), Some(Inline::Text(before, text))) = (&i, self.content.last_mut().and_then(|c| c.last_mut())) {
            if look == before {
                text.push_str(more);
                return;
            }
        }
        self.content.last_mut().expect("the paragraph's own").push(i);
    }
}

/// Bookmarks by the names Word lets them have.
#[derive(Default)]
pub struct Bookmarks {
    names: HashMap<String, String>,
    taken: HashSet<String>,
    open: HashMap<String, u32>,
    count: u32,
    /// Headings links go to by their text, and what those links say.
    headings: HashMap<String, String>,
}

impl Bookmarks {
    /// Letters, digits and lines below, at most 40, and none the same.
    fn name(&mut self, name: &str) -> String {
        if let Some(done) = self.names.get(name) {
            return done.clone();
        }
        let mut base: String = name.chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).take(32).collect();
        if !base.starts_with(|c: char| c.is_alphabetic() || c == '_') {
            base.insert(0, '_');
        }
        let mut out = base.clone();
        while !self.taken.insert(out.to_lowercase()) {
            out = format!("{base}_{}", self.taken.len());
        }
        self.names.insert(name.to_string(), out.clone());
        out
    }

    fn start(&mut self, name: &str) -> Inline {
        self.count += 1;
        self.open.insert(name.to_string(), self.count);
        Inline::BookmarkStart(self.count, self.name(name))
    }

    fn end(&mut self, name: &str) -> Option<Inline> {
        self.open.remove(name).map(Inline::BookmarkEnd)
    }

    /// Ends for those that have none.
    pub fn close(&mut self) -> Vec<Inline> {
        let mut left: Vec<u32> = self.open.drain().map(|b| b.1).collect();
        left.sort_unstable();
        left.into_iter().map(Inline::BookmarkEnd).collect()
    }
}

/// The names links and references point at, and the comments that have an end.
pub fn wanted(e: &Element) -> HashSet<&str> {
    fn add<'a>(e: &'a Element, out: &mut HashSet<&'a str>) {
        match e.name.as_str() {
            "text:a" => out.extend(e.attr("xlink:href").and_then(|h| h.strip_prefix('#'))),
            "text:note-ref" | "text:sequence-ref" => out.extend(e.attr("text:ref-name")),
            "office:annotation-end" => out.extend(e.attr("office:name")),
            _ => {}
        }
        e.elements().for_each(|e| add(e, out));
    }
    let mut out = HashSet::new();
    add(e, &mut out);
    out
}

/// A date as XML Schema has it, without the parts of a second.
pub fn date(v: &str) -> Option<String> {
    let v = v.trim();
    let whole = v.get(..19).filter(|d| {
        d.bytes().enumerate().all(|(i, b)| match i {
            4 | 7 => b == b'-',
            10 => b == b'T',
            13 | 16 => b == b':',
            _ => b.is_ascii_digit(),
        })
    });
    whole.map(|d| format!("{d}Z"))
}

/// An address that XML's rules for them let through.
pub fn address(v: &str) -> String {
    let mut out = String::with_capacity(v.len());
    for c in v.trim().chars() {
        match c {
            ' ' | '"' | '<' | '>' | '\\' | '^' | '`' | '{' | '|' | '}' | '\0'..='\u{1F}' => out.push_str(&format!("%{:02X}", c as u32)),
            _ => out.push(c),
        }
    }
    out
}

/// Right-to-left letters, which Word has to be told of.
fn is_rtl(c: char) -> bool {
    matches!(c, '\u{590}'..='\u{8FF}' | '\u{FB1D}'..='\u{FDFF}' | '\u{FE70}'..='\u{FEFC}')
}

impl<'a> Odt<'a> {
    pub fn paragraph(&mut self, e: &'a Element, list: Option<&InList<'a>>, out: &mut Vec<Block>) {
        let named = e.attr("text:style-name").unwrap_or("Standard");
        let base = self.para_style(named);
        let mut para = base.own.clone().unlike(&base.base);
        para.page_break_before = None;
        if self.place == Place::Body {
            let starts = base.page.as_deref().is_some_and(|page| self.start_page(page, base.page_number, out));
            if !starts && (base.break_before == "page" || base.page.is_some() || std::mem::take(&mut self.pages.break_next)) {
                para.page_break_before = Some(true);
                self.pages.number += 1;
                self.next_page(out);
            }
            if !self.space_at_top && (starts || para.page_break_before == Some(true) || out.is_empty()) && base.para.before.unwrap_or(0) > 0
            {
                para.before = Some(0);
            }
            self.pages.break_next = base.break_after == "page";
        }
        para.style = base.id.clone().filter(|id| id != "Normal");
        self.place_in_list(e, list, &base, &mut para);
        let mut own = base.own_chars.clone().unlike(&base.base_chars);
        if para.shade.is_none() && base.para.shade.is_none() {
            para.shade = self.behind;
        }
        if let Some(around) = self.around.clone() {
            para = Para {
                style: para.style.take(),
                list: para.list,
                tabs: para.tabs.clone(),
                ..base.said.clone().over(&around.0).unlike(&base.base)
            };
            own = base.said_chars.clone().over(&around.1).unlike(&base.base_chars);
        }
        if para.rtl.or(base.para.rtl) == Some(true) {
            para.align = Some(from_right(base.para.align));
        }
        if e.name == "text:h" {
            let level = e.attr("text:outline-level").and_then(|v| v.parse::<u8>().ok()).unwrap_or(1).clamp(1, 9) - 1;
            if base.outline != Some(level) {
                para.outline = Some(level);
            }
        }
        if e.attr("text:is-hidden") == Some("true") {
            own.hidden = Some(true);
        }
        let mut line =
            Line { done: Paragraph { para, ..Paragraph::default() }, content: vec![Vec::new()], base: base.clone(), own, space: true };
        if base.break_before == "column" || std::mem::take(&mut self.pages.column_next) {
            line.push(Inline::ColumnBreak(Chars::default()));
        }
        self.pages.column_next = base.break_after == "column";
        if self.place == Place::Body {
            let page = self.pages.number;
            let (now, later) = std::mem::take(&mut self.pages.waiting).into_iter().partition(|w| w.0 <= page);
            self.pages.waiting = later;
            let now: Vec<(u32, Inline)> = now;
            self.waiting.extend(now.into_iter().map(|w| w.1));
        }
        for i in std::mem::take(&mut self.waiting) {
            line.push(i);
        }
        if e.name == "text:h" && !self.bookmarks.headings.is_empty() {
            if let Some(target) = self.bookmarks.headings.remove(e.text().trim()) {
                let start = self.bookmarks.start(&target);
                line.push(start);
                let end = self.bookmarks.end(&target);
                line.content[0].extend(end);
            }
        }
        self.inlines(e, &TextStyle::default(), &mut line, out);
        self.end_paragraph(line, None, out);
    }

    /// The paragraph's number, and the indents that come of it.
    fn place_in_list(&mut self, e: &'a Element, list: Option<&InList<'a>>, base: &ParaStyle, para: &mut Para) {
        let (left, first) = (base.para.left.unwrap_or(0), base.para.first.unwrap_or(0));
        let mut wanted = left;
        // A heading its style numbers.
        let outlined = base.outline.filter(|l| base.list.as_deref() != Some("") && self.lists.outline_numbered(*l));
        match list.and_then(|here| Some((here, self.list_level(here)?))) {
            Some((here, level)) => {
                // Set nearer to the paragraph than its list is.
                let near = if base.list.as_deref() == Some(here.style) {
                    base.indents_win
                } else {
                    (base.own.left.is_some(), base.own.first.is_some())
                };
                let mut to = if level.adds {
                    (level.left + left, if here.marked { level.first + first } else { first })
                } else {
                    (if near.0 { left } else { level.left }, if near.1 { first } else { level.first })
                };
                if !here.marked && !near.1 && !level.adds {
                    to.1 = 0;
                }
                wanted = to.0;
                if here.marked {
                    para.list = Some((here.number, here.level));
                    para.left = (to.0 != level.left).then_some(to.0);
                    para.first = (to.1 != level.first).then_some(to.1);
                } else {
                    para.list = outlined.map(|_| (0, 0));
                    (para.left, para.first) = (Some(to.0), Some(to.1));
                }
            }
            None if e.name == "text:h" && outlined.is_some() => {
                let level = outlined.unwrap_or(0);
                if e.attr("text:is-list-header") == Some("true") {
                    para.list = Some((0, 0));
                } else if let Some(start) = e.attr("text:start-value").and_then(|v| v.parse().ok()) {
                    para.list = self.outline_from(level, start).map(|n| (n, level));
                }
            }
            // Its style has numbers for headings, and it isn't one.
            None if outlined.is_some() || base.outline.is_some_and(|l| self.lists.outline_numbered(l)) => para.list = Some((0, 0)),
            None => {}
        }
        para.tabs = tab_changes(&base.base_tabs, &self.placed_tabs(&base.tabs, Some(wanted)));
    }

    /// Finishes the paragraph. `deleted` is who deleted its end.
    fn end_paragraph(&mut self, mut line: Line, deleted: Option<Change>, out: &mut Vec<Block>) {
        while line.content.len() > 1 {
            let inner = line.content.pop().unwrap_or_default();
            line.content.last_mut().expect("the paragraph's own").extend(inner);
        }
        line.done.content = line.content.pop().unwrap_or_default();
        // Nothing went under the drawing.
        if matches!(&line.done.content[..], [.., Inline::Drawing(..), Inline::Text(_, t)] if t == "\n") {
            line.done.content.pop();
        }
        if self.place == Place::Body {
            line.done.content.append(&mut self.pages.late);
        }
        line.done.mark = line.own.clone();
        line.done.mark.inserted = self.inserting.last().map(|i| i.1.clone());
        line.done.mark.deleted = deleted.or_else(|| self.deleting.clone());
        if self.hidden {
            line.done.mark.hidden = Some(true);
        }
        if let Some(cap) = line.base.drop_cap.and_then(|cap| self.drop_cap(cap, &mut line)) {
            out.push(Block::Paragraph(cap));
        }
        out.push(Block::Paragraph(line.done));
        out.append(&mut self.after);
    }

    /// Large first letters, which Word has in a paragraph of their own.
    fn drop_cap(&self, (lines, length, distance): (u8, usize, i32), line: &mut Line) -> Option<Paragraph> {
        let at = line.done.content.iter().position(|i| matches!(i, Inline::Text(..)))?;
        let Inline::Text(chars, text) = &mut line.done.content[at] else { return None };
        let end = match length {
            0 => text.find(char::is_whitespace).unwrap_or(text.len()),
            n => text.char_indices().nth(n).map_or(text.len(), |c| c.0),
        };
        let rest = text.split_off(end);
        let letters = std::mem::replace(text, rest);
        if letters.trim().is_empty() {
            return None;
        }
        let size = chars.size.or(line.base.chars.size).unwrap_or(24) as i32;
        let each = match line.base.para.line {
            Some(LineHeight::Lines(n)) => size * 23 / 2 * n / 240,
            Some(LineHeight::AtLeast(n)) => n.max(size * 23 / 2),
            Some(LineHeight::Exactly(n)) => n,
            None => size * 23 / 2,
        };
        // From the top of the first line's capitals down to the last line.
        let tall = size + (lines as i32 - 1) * each * 3 / 20;
        let large = Chars { size: Some(tall.clamp(2, 3276) as u16), ..chars.clone() };
        let frame = Frame {
            drop_cap: Some("drop"),
            lines: Some(lines),
            wrap: Some("around"),
            v_anchor: Some("text"),
            h_anchor: Some("text"),
            h_space: Some(distance).filter(|d| *d > 0),
            ..Frame::default()
        };
        let para = Para {
            style: line.done.para.style.clone(),
            keep_next: Some(true),
            line: Some(LineHeight::Exactly(lines as i32 * each)),
            before: line.done.para.before.take(),
            after: Some(0),
            first: Some(0),
            frame: Some(frame),
            page_break_before: line.done.para.page_break_before.take(),
            ..Para::default()
        };
        // The letters take the first line's place.
        line.done.para.before = line.base.para.before.filter(|b| *b > 0).map(|_| 0);
        line.done.para.first = line.base.para.first.filter(|f| *f != 0).map(|_| 0);
        Some(Paragraph { para, mark: large.clone(), content: vec![Inline::Text(large, letters)], section: None })
    }

    fn inlines(&mut self, parent: &'a Element, style: &TextStyle, line: &mut Line, out: &mut Vec<Block>) {
        for (i, n) in parent.children.iter().enumerate() {
            match n {
                Node::Text(t) => self.text(t, style, line),
                Node::Element(e) if e.name == "text:alphabetical-index-mark-start" => {
                    let id = e.attr("text:id");
                    // What it marks is as far as its end.
                    let mut words = String::new();
                    for n in &parent.children[i + 1..] {
                        match n {
                            Node::Text(t) if words.len() < 500 => words.push_str(t),
                            Node::Element(e) if e.name == "text:alphabetical-index-mark-end" && e.attr("text:id") == id => break,
                            Node::Element(e) if words.len() < 500 && !e.name.starts_with("text:alphabetical") => words.push_str(&e.text()),
                            _ => {}
                        }
                        if words.len() >= 500 {
                            break;
                        }
                    }
                    self.index_mark(e, &words, style, line);
                }
                Node::Element(e) => self.inline(e, style, line, out),
            }
        }
    }

    /// Text with OpenDocument's rules: spaces, tabs and new lines in a row are one space, and none at
    /// the paragraph's start.
    fn text(&mut self, text: &str, style: &TextStyle, line: &mut Line) {
        let mut plain = String::with_capacity(text.len());
        for c in text.chars() {
            if matches!(c, ' ' | '\t' | '\n' | '\r') {
                if !line.space {
                    plain.push(' ');
                }
                line.space = true;
            } else {
                plain.push(c);
                line.space = false;
            }
        }
        self.words(&plain, style, line);
    }

    /// Adds text that's as it should be.
    fn words(&mut self, text: &str, style: &TextStyle, line: &mut Line) {
        if text.is_empty() {
            return;
        }
        let look = self.look(style, line);
        let font = look.font.as_ref().or(style.named.font.as_ref()).or(line.base.chars.font.as_ref());
        let symbols = font.filter(|f| self.fonts.is_symbol(f)).cloned();
        let mut run = String::new();
        let mut rtl = false;
        let flush = |run: &mut String, rtl: bool, line: &mut Line| {
            if !run.is_empty() {
                let look = if rtl { Chars { rtl: Some(true), ..look.clone() } } else { look.clone() };
                line.push(Inline::Text(look, std::mem::take(run)));
            }
        };
        for c in text.chars() {
            if let ('\u{F000}'..='\u{F0FF}', Some(font)) = (c, &symbols) {
                flush(&mut run, rtl, line);
                line.push(Inline::Symbol(look.clone(), font.clone(), c as u16));
                continue;
            }
            if c.is_alphanumeric() && is_rtl(c) != rtl {
                flush(&mut run, rtl, line);
                rtl = !rtl;
            }
            run.push(if c == '\u{2011}' { '\u{1E}' } else { c });
        }
        flush(&mut run, rtl, line);
    }

    /// The formatting of text here.
    fn look(&self, style: &TextStyle, line: &Line) -> Chars {
        let mut out = style.direct.clone().over(&line.own.clone().without(&style.named));
        out.style = style.id.clone();
        if style.id.is_none() {
            out = out.unlike(&line.base.base_chars);
        }
        // In Word, bold from a paragraph's style and from a character's cancel each other out.
        macro_rules! both {
            ($($field:ident)*) => {
                $(if out.$field.is_none() && style.named.$field == Some(true) && line.base.base_chars.$field == Some(true) {
                    out.$field = Some(true);
                })*
            };
        }
        both!(bold bold_complex italic italic_complex caps small_caps strike double_strike outline shadow emboss imprint hidden);
        if self.hidden {
            out.hidden = Some(true);
        }
        out.inserted = self.inserting.last().map(|i| i.1.clone());
        out.deleted = self.deleting.clone();
        out
    }

    fn inline(&mut self, e: &'a Element, style: &TextStyle, line: &mut Line, out: &mut Vec<Block>) {
        let count = |name: &str| e.attr(name).and_then(|v| v.parse::<usize>().ok());
        match e.name.as_str() {
            "text:span" => {
                let size = line.base.chars.size.unwrap_or(24);
                let inner = e.attr("text:style-name").map(|n| self.text_style(n, style, size));
                self.inlines(e, inner.as_ref().unwrap_or(style), line, out);
            }
            "text:s" => {
                let n = count("text:c").unwrap_or(1).min(self.repeats).min(4096);
                self.repeats -= n;
                self.words(&" ".repeat(n), style, line);
                line.space = false;
            }
            "text:tab" => {
                self.words("\t", style, line);
                line.space = false;
            }
            "text:line-break" => {
                self.words("\n", style, line);
                line.space = false;
            }
            "text:soft-page-break" => self.soft_break(),
            "text:a" => self.link(e, style, line, out),
            "text:note" => self.note(e, style, line),
            "office:annotation" => self.comment(e, line),
            "office:annotation-end" => {
                if let Some(n) = e.attr("office:name").and_then(|n| self.comments.remove(n)) {
                    if matches!(self.place, Place::Body | Place::Cell) {
                        line.push(Inline::CommentEnd(n));
                    } else {
                        self.pages.late.push(Inline::CommentEnd(n));
                    }
                }
            }
            "text:bookmark" | "text:reference-mark" => {
                let name = e.attr("text:name").unwrap_or("");
                let start = self.bookmarks.start(name);
                line.push(start);
                if let Some(end) = self.bookmarks.end(name) {
                    line.push(end);
                }
            }
            "text:bookmark-start" | "text:reference-mark-start" => {
                let name = e.attr("text:name").unwrap_or("");
                if let Some(end) = self.bookmarks.end(name) {
                    line.push(end);
                }
                let start = self.bookmarks.start(name);
                line.push(start);
            }
            "text:bookmark-end" | "text:reference-mark-end" => {
                if let Some(end) = self.bookmarks.end(e.attr("text:name").unwrap_or("")) {
                    line.push(end);
                }
            }
            "text:change-start" | "text:change-end" => self.change(e),
            "text:change" => self.deleted(e, style, line, out),
            "text:alphabetical-index-mark" => self.index_mark(e, e.attr("text:string-value").unwrap_or(""), style, line),
            "text:alphabetical-index-mark-start"
            | "text:alphabetical-index-mark-end"
            | "text:toc-mark"
            | "text:toc-mark-start"
            | "text:toc-mark-end"
            | "text:user-index-mark"
            | "text:user-index-mark-start"
            | "text:user-index-mark-end"
            | "text:script"
            | "text:sort-key"
            | "office:forms"
            | "office:event-listeners"
            | "text:label"
            | "field:param" => {}
            "text:ruby" => {
                // Word's own keeps the small text over the words. This way none is lost.
                for part in e.elements() {
                    let small = part.name == "text:ruby-text" && !part.text().trim().is_empty();
                    self.words(if small { " (" } else { "" }, style, line);
                    self.inlines(part, style, line, out);
                    self.words(if small { ")" } else { "" }, style, line);
                }
            }
            "field:fieldmark" => {
                let checked = e
                    .all("field:param")
                    .any(|p| p.attr("field:name") == Some("Checkbox_Checked") && matches!(p.attr("field:value"), Some("true" | "1")));
                if e.attr("field:type").is_some_and(|t| t.ends_with("CHECKBOX")) {
                    self.words(if checked { "☒" } else { "☐" }, style, line);
                }
                self.inlines(e, style, line, out);
            }
            name if name.starts_with("draw:") || name == "dr3d:scene" => {
                let look = self.look(style, line);
                for d in self.drawing(e, &look) {
                    line.push(d);
                }
                if e.attr("text:anchor-type") == Some("as-char") {
                    line.space = false;
                }
            }
            _ => match self.field_code(e) {
                Some((code, bookmark)) => {
                    let look = self.look(style, line);
                    if let Some(name) = bookmark {
                        let start = self.bookmarks.start(name);
                        line.push(start);
                    }
                    let shown = std::mem::replace(&mut line.content, vec![Vec::new()]);
                    line.space = false;
                    self.inlines(e, style, line, out);
                    let shown = std::mem::replace(&mut line.content, shown);
                    line.push(Inline::Field(look, code, shown.into_iter().flatten().collect()));
                    if let Some(end) = bookmark.and_then(|name| self.bookmarks.end(name)) {
                        line.push(end);
                    }
                    line.space = false;
                }
                // Whatever else it is, its text counts.
                None => {
                    self.inlines(e, style, line, out);
                    line.space = false;
                }
            },
        }
    }

    fn link(&mut self, e: &'a Element, style: &TextStyle, line: &mut Line, out: &mut Vec<Block>) {
        let named = e.attr("text:style-name").unwrap_or("Internet_20_link");
        let size = line.base.chars.size.unwrap_or(24);
        let inner = self.text_style(named, style, size);
        let to = e.attr("xlink:href").unwrap_or("").trim();
        // One in another isn't one in Word.
        if to.is_empty() || line.content.len() > 1 {
            self.inlines(e, &inner, line, out);
            return;
        }
        line.content.push(Vec::new());
        self.inlines(e, &inner, line, out);
        // A deletion of several paragraphs in it can have ended it already.
        if line.content.len() < 2 {
            return;
        }
        let content = line.content.pop().unwrap_or_default();
        let (address, anchor) = match to.strip_prefix('#') {
            Some(name) => {
                let name = percent_decoded(name);
                (None, Some(self.bookmarks.name(&name)))
            }
            None => (Some(address(to)), None),
        };
        let tip = e.attr("office:title").filter(|t| !t.is_empty()).map(|t| t.chars().take(260).collect());
        line.push(Inline::Link { address, anchor, tip, content });
    }

    fn note(&mut self, e: &'a Element, style: &TextStyle, line: &mut Line) {
        let body = e.child("text:note-body");
        if !matches!(self.place, Place::Body | Place::Cell) || self.deleting.is_some() {
            // Word has no notes here.
            let text: Vec<String> = body.into_iter().flat_map(|b| b.elements()).map(|p| p.text()).collect();
            self.words(&format!(" ({})", text.join(" ")), style, line);
            return;
        }
        // Footnotes can all be at the document's end, where Word has endnotes.
        let position = |c: &Element| c.attr("text:note-class") == Some("footnote") && c.attr("text:footnotes-position") == Some("document");
        let last = self.file.styles.child("office:styles").is_some_and(|s| s.all("text:notes-configuration").any(position));
        let endnote = last || e.attr("text:note-class") == Some("endnote");
        let mark = e.child("text:note-citation").and_then(|c| c.attr("text:label")).filter(|l| !l.is_empty()).map(str::to_string);
        let kind = if endnote { "endnote" } else { "footnote" };
        let config = self
            .file
            .styles
            .child("office:styles")
            .and_then(|s| s.all("text:notes-configuration").find(|c| c.attr("text:note-class") == Some(kind)));
        let citation = |odt: &Self, attr: &str| {
            let named = config.and_then(|c| c.attr(attr)).map(|n| odt.text_style(n, &TextStyle::default(), 24)).unwrap_or_default();
            let mut out = named.direct;
            out.style = named.id;
            out
        };
        let mut at = self.look(style, line);
        let anchor = citation(self, "text:citation-body-style-name");
        at = anchor.clone().over(&at);
        if anchor.style.is_none() && anchor.vertical.is_none() {
            at.vertical = Some("superscript");
        }
        let number = citation(self, "text:citation-style-name");
        let mut blocks = Vec::new();
        self.inside(Place::Note, |odt| body.into_iter().for_each(|b| odt.blocks(b, &mut blocks)));
        if !matches!(blocks.first(), Some(Block::Paragraph(_))) {
            blocks.insert(0, Block::Paragraph(Paragraph::default()));
        }
        if let Some(Block::Paragraph(first)) = blocks.first_mut() {
            let hangs = first.para.first.or_else(|| {
                let style = self.doc.styles.iter().find(|s| Some(&s.id) == first.para.style.as_ref())?;
                style.para.first
            });
            let gap = if hangs.is_some_and(|f| f < 0) { "\t" } else { " " };
            let shown = match &mark {
                Some(mark) => Inline::Text(number.clone(), mark.clone()),
                None => Inline::NoteNumber(number, endnote),
            };
            first.content.splice(0..0, [shown, Inline::Text(Chars::default(), gap.into())]);
        }
        let notes = if endnote { &mut self.doc.endnotes } else { &mut self.doc.footnotes };
        notes.push(Note { blocks });
        let n = notes.len() - 1;
        let name = e.attr("text:id").filter(|id| self.wanted.contains(id));
        if let Some(name) = name {
            let start = self.bookmarks.start(name);
            line.push(start);
        }
        line.push(if endnote { Inline::Endnote(at, n, mark) } else { Inline::Footnote(at, n, mark) });
        if let Some(end) = name.and_then(|n| self.bookmarks.end(n)) {
            line.push(end);
        }
        line.space = false;
    }

    fn comment(&mut self, e: &'a Element, line: &mut Line) {
        let text = |names: &[&str]| names.iter().find_map(|n| e.child(n)).map(|c| c.text()).unwrap_or_default();
        let author = text(&["dc:creator"]);
        let mut initials = text(&["meta:creator-initials", "loext:sender-initials"]);
        if initials.is_empty() {
            initials = author.split_whitespace().filter_map(|w| w.chars().next()).take(9).collect();
        }
        let mut blocks = Vec::new();
        self.inside(Place::Comment, |odt| {
            for e in e.elements().filter(|e| matches!(e.name.as_str(), "text:p" | "text:h" | "text:list")) {
                odt.block(e, &mut blocks);
            }
        });
        self.doc.comments.push(Comment { author, initials, date: e.child("dc:date").and_then(|d| date(&d.text())), blocks });
        let n = self.doc.comments.len() - 1;
        let body = matches!(self.place, Place::Body | Place::Cell);
        let named = e.attr("office:name").filter(|name| self.wanted.contains(name));
        let mut marks = vec![Inline::CommentStart(n)];
        match named {
            Some(name) if self.comments.get(name).is_none() => _ = self.comments.insert(name, n),
            _ => marks.push(Inline::CommentEnd(n)),
        }
        // Word has none in headers, notes and text boxes: they go to the text around those.
        if body {
            marks.into_iter().for_each(|m| line.push(m));
        } else {
            self.pages.late.extend(marks);
        }
    }

    /// Ends for the comments that never got one.
    pub fn close_comments(&mut self) -> Vec<Inline> {
        let mut left: Vec<usize> = self.comments.drain().map(|c| c.1).collect();
        left.sort_unstable();
        left.into_iter().map(Inline::CommentEnd).collect()
    }

    // ---- changes ----

    fn change_info(region: &Element) -> Change {
        let info = region.elements().find_map(|c| c.child("office:change-info"));
        let text = |name: &str| info.and_then(|i| i.child(name)).map(|c| c.text());
        Change { author: text("dc:creator").unwrap_or_default(), date: text("dc:date").and_then(|d| date(&d)) }
    }

    pub fn change(&mut self, e: &'a Element) {
        let Some(id) = e.attr("text:change-id") else { return };
        if e.name == "text:change-end" {
            self.inserting.retain(|i| i.0 != id);
        } else if let Some(region) = self.changes.get(id).filter(|r| r.child("text:insertion").is_some()) {
            if self.inserting.len() < 64 {
                self.inserting.push((id, Self::change_info(region)));
            }
        }
    }

    /// What was deleted here: its paragraphs, once.
    fn take_deletion(&mut self, e: &'a Element) -> Option<(Change, Vec<&'a Element>)> {
        let id = e.attr("text:change-id")?;
        self.changes.get(id)?.child("text:deletion")?;
        let region = self.changes.remove(id)?;
        let content = region.child("text:deletion")?.elements().filter(|e| e.name != "office:change-info").collect();
        Some((Self::change_info(region), content))
    }

    fn deleted(&mut self, e: &'a Element, style: &TextStyle, line: &mut Line, out: &mut Vec<Block>) {
        let Some((change, content)) = self.take_deletion(e) else { return };
        let outer = self.deleting.replace(change.clone());
        let last = content.len().saturating_sub(1);
        let nested = line.content.len() > 1;
        for (i, e) in content.into_iter().enumerate() {
            let paragraph = matches!(e.name.as_str(), "text:p" | "text:h");
            if i > 0 && !nested {
                if i == last || !paragraph {
                    // The end of the paragraph before was deleted too.
                    self.split(line, &change, out);
                } else {
                    let base = self.para_style(e.attr("text:style-name").unwrap_or("Standard"));
                    self.split(line, &change, out);
                    line.done.para.style = base.id.clone();
                }
            }
            if paragraph {
                line.space = i > 0 || line.space;
                self.inlines(e, style, line, out);
            } else if nested {
                self.words(&e.text(), style, line);
            } else {
                self.block(e, out);
            }
        }
        self.deleting = outer;
    }

    /// Ends the paragraph here, with a deleted end, and starts another like it.
    fn split(&mut self, line: &mut Line, change: &Change, out: &mut Vec<Block>) {
        let next = Line {
            done: Paragraph { para: Para { page_break_before: None, ..line.done.para.clone() }, ..Paragraph::default() },
            content: vec![Vec::new()],
            base: line.base.clone(),
            own: line.own.clone(),
            space: true,
        };
        let before = std::mem::replace(line, next);
        self.end_paragraph(before, Some(change.clone()), out);
    }

    /// A deletion between paragraphs.
    pub fn deleted_blocks(&mut self, e: &'a Element, out: &mut Vec<Block>) {
        let Some((change, content)) = self.take_deletion(e) else { return };
        let outer = self.deleting.replace(change);
        content.into_iter().for_each(|e| self.block(e, out));
        self.deleting = outer;
    }

    // ---- fields and indexes ----

    /// Remembers the headings that links name by their text.
    pub fn find_headings(&mut self) {
        for target in &self.wanted {
            if let Some(name) = percent_decoded(target).strip_suffix("|outline") {
                let text = name.trim_start_matches(|c: char| c.is_ascii_digit() || c == '.').trim();
                self.bookmarks.headings.insert(text.to_string(), percent_decoded(target));
            }
        }
    }

    /// Word's field for one of OpenDocument's, and a bookmark that goes around it.
    fn field_code(&mut self, e: &'a Element) -> Option<(String, Option<&'a str>)> {
        let switch = match e.attr("style:num-format") {
            Some("i") => " \\* roman",
            Some("I") => " \\* ROMAN",
            Some("a") => " \\* alphabetic",
            Some("A") => " \\* ALPHABETIC",
            Some("1") => " \\* Arabic",
            _ => "",
        };
        let fixed = e.attr("text:fixed") == Some("true");
        let dated = |odt: &Self| {
            let style = e.attr("style:data-style-name");
            let picture = style.and_then(|n| {
                let styles = &odt.scope.styles;
                styles.named("number:date-style", n).or_else(|| styles.named("number:time-style", n))
            });
            picture.map(date_picture).filter(|p| !p.is_empty()).map(|p| format!(" \\@ \"{p}\"")).unwrap_or_default()
        };
        let word = |name: &str| name.replace(['"', '\\'], "");
        let code = match e.name.as_str() {
            "text:page-number" => {
                let other =
                    matches!(e.attr("text:select-page"), Some("previous" | "next")) || e.attr("text:page-adjust").is_some_and(|a| a != "0");
                if other {
                    return None;
                }
                format!("PAGE{switch}")
            }
            "text:page-count" => format!("NUMPAGES{switch}"),
            "text:date" if !fixed && e.attr("text:date-adjust").is_none() => format!("DATE{}", dated(self)),
            "text:time" if !fixed && e.attr("text:time-adjust").is_none() => format!("TIME{}", dated(self)),
            "text:creation-date" | "text:creation-time" if !fixed => format!("CREATEDATE{}", dated(self)),
            "text:modification-date" | "text:modification-time" if !fixed => format!("SAVEDATE{}", dated(self)),
            "text:print-date" | "text:print-time" if !fixed => format!("PRINTDATE{}", dated(self)),
            "text:title" if !fixed => "TITLE".into(),
            "text:subject" if !fixed => "SUBJECT".into(),
            "text:keywords" if !fixed => "KEYWORDS".into(),
            "text:description" if !fixed => "COMMENTS".into(),
            "text:initial-creator" if !fixed => "AUTHOR".into(),
            "text:file-name" if !fixed && matches!(e.attr("text:display"), Some("name-and-extension")) => "FILENAME".into(),
            "text:word-count" => "NUMWORDS".into(),
            "text:character-count" => "NUMCHARS".into(),
            "text:chapter" => {
                let level = e.attr("text:outline-level").and_then(|v| v.parse::<u8>().ok()).unwrap_or(1).clamp(1, 9);
                match e.attr("text:display") {
                    Some("name") => format!("STYLEREF \"heading {level}\""),
                    Some("number" | "plain-number") => format!("STYLEREF \"heading {level}\" \\n"),
                    _ => return None,
                }
            }
            "text:sequence" => {
                let name = word(e.attr("text:name")?);
                let code = format!("SEQ {} \\* {}", name.replace(' ', "_"), if switch.is_empty() { "ARABIC" } else { &switch[4..] });
                return Some((code, e.attr("text:ref-name").filter(|n| self.wanted.contains(n))));
            }
            "text:bookmark-ref" | "text:reference-ref" | "text:sequence-ref" | "text:note-ref" => {
                let name = self.bookmarks.name(e.attr("text:ref-name")?);
                match (e.name.as_str(), e.attr("text:reference-format").unwrap_or("text")) {
                    (_, "page") => format!("PAGEREF {name} \\h"),
                    (_, "direction") => format!("REF {name} \\p \\h"),
                    ("text:note-ref", _) => format!("NOTEREF {name} \\h"),
                    ("text:sequence-ref", "value") => format!("REF {name} \\h"),
                    ("text:sequence-ref", _) => return None,
                    (_, "number" | "number-all-superior") => format!("REF {name} \\w \\h"),
                    (_, "number-no-superior") => format!("REF {name} \\n \\h"),
                    (_, "text") => format!("REF {name} \\h"),
                    _ => return None,
                }
            }
            _ => return None,
        };
        Some((code, None))
    }

    fn index_mark(&mut self, e: &Element, words: &str, style: &TextStyle, line: &mut Line) {
        let words: Vec<String> = [e.attr("text:key1"), e.attr("text:key2"), Some(words)]
            .into_iter()
            .flatten()
            .map(|w| w.split_whitespace().collect::<Vec<_>>().join(" ").replace(['"', '\\', ':'], " "))
            .filter(|w| !w.trim().is_empty())
            .collect();
        if !words.is_empty() {
            let look = self.look(style, line);
            line.push(Inline::Field(look, format!("XE \"{}\"", words.join(":")), Vec::new()));
        }
    }

    /// A table of contents or another index: its title, then a field over the rest.
    pub fn index(&mut self, e: &'a Element, out: &mut Vec<Block>) {
        let level = |source: &str| {
            let level = e.child(source).and_then(|s| s.attr("text:outline-level")).and_then(|v| v.parse::<u8>().ok());
            level.unwrap_or(9).clamp(1, 9)
        };
        let caption = |source: &str| {
            let name = e.child(source).and_then(|s| s.attr("text:caption-sequence-name"));
            name.filter(|n| !n.is_empty()).map(|n| format!("TOC \\h \\z \\c \"{}\"", n.replace(['"', '\\'], "").replace(' ', "_")))
        };
        let code = match e.name.as_str() {
            "text:table-of-content" => Some(format!("TOC \\o \"1-{}\" \\h \\z", level("text:table-of-content-source"))),
            "text:illustration-index" => caption("text:illustration-index-source"),
            "text:table-index" => caption("text:table-index-source"),
            "text:alphabetical-index" => Some("INDEX".into()),
            _ => None,
        };
        let Some(body) = e.child("text:index-body") else { return };
        let mut from = out.len();
        for part in body.elements() {
            if part.name == "text:index-title" {
                self.blocks(part, out);
                from = out.len();
            } else {
                self.block(part, out);
            }
        }
        let Some(code) = code.filter(|_| self.place != Place::TextBox) else { return };
        let whole = |b: &Block| matches!(b, Block::Paragraph(_));
        if out.len() > from && whole(&out[from]) && whole(&out[out.len() - 1]) {
            if let Some(Block::Paragraph(p)) = out.last_mut() {
                p.content.push(Inline::FieldEnd(Chars::default()));
            }
            if let Some(Block::Paragraph(p)) = out.get_mut(from) {
                p.content.splice(0..0, [Inline::FieldStart(Chars::default(), code), Inline::FieldShown(Chars::default())]);
            }
        }
    }
}

fn percent_decoded(v: &str) -> String {
    if !v.contains('%') {
        return v.to_string();
    }
    let bytes = v.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        let hex = |b: Option<&u8>| b.and_then(|b| (*b as char).to_digit(16));
        match (bytes[i], hex(bytes.get(i + 1)), hex(bytes.get(i + 2))) {
            (b'%', Some(a), Some(b)) => {
                out.push((a * 16 + b) as u8);
                i += 3;
            }
            (b, ..) => {
                out.push(b);
                i += 1;
            }
        }
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// A date's or time's format the way Word writes one: `dd.MM.yyyy`.
fn date_picture(style: &Element) -> String {
    let mut out = String::new();
    let twelve = style.child("number:am-pm").is_some();
    for e in style.elements() {
        let long = e.attr("number:style") == Some("long");
        let either = |a: &'static str, b: &'static str| if long { a } else { b };
        let part = match e.name.as_str() {
            "number:day" => either("dd", "d"),
            "number:month" if e.attr("number:textual") == Some("true") => either("MMMM", "MMM"),
            "number:month" => either("MM", "M"),
            "number:year" => either("yyyy", "yy"),
            "number:day-of-week" => either("dddd", "ddd"),
            "number:hours" if twelve => either("hh", "h"),
            "number:hours" => either("HH", "H"),
            "number:minutes" => either("mm", "m"),
            "number:seconds" => either("ss", "s"),
            "number:am-pm" => "am/pm",
            "number:text" => {
                let text = e.text().replace(['"', '\\', '\''], "");
                let letters = text.contains(|c: char| c.is_alphanumeric());
                out.push_str(&if letters { format!("'{text}'") } else { text });
                ""
            }
            _ => "",
        };
        out.push_str(part);
    }
    out
}
