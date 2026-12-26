//! Lists. Word has a definition for each list style, and a list of its own for each time one starts
//! counting again.

use std::collections::HashMap;

use crate::odf::list::{levels, plain_bullet, ListLevel};
use crate::odf::text::chars;
use crate::odf::Element;
use crate::word::model::{Block, Chars, Definition, Level, List, Tab};

use super::Odt;

/// Word stops reading lists well before this many.
const MOST: usize = 30_000;

#[derive(Default)]
pub struct Lists<'a> {
    /// The definition made from each list style, by where its element is.
    definitions: HashMap<*const Element, usize>,
    levels: Vec<[Option<ListLevel<'a>>; 10]>,
    /// The first Word list of each.
    first: HashMap<usize, u32>,
    /// The definition of the numbers on headings, if any have them.
    outline: Option<usize>,
    pub outline_number: Option<u32>,
    /// The Word list a list became, by its id, and the last one of each style.
    by_id: HashMap<&'a str, u32>,
    last: HashMap<&'a str, u32>,
}

/// Where in a list a paragraph is.
#[derive(Clone)]
pub struct InList<'a> {
    pub style: &'a str,
    /// The Word list, counting from 1, or 0 when its style isn't there.
    pub number: u32,
    pub level: u8,
    /// It has a number or mark, and isn't text that goes on under one.
    pub marked: bool,
}

impl<'a> Lists<'a> {
    pub fn outline_numbered(&self, level: u8) -> bool {
        let level = self.outline.and_then(|o| self.levels[o][level as usize].as_ref());
        level.is_some_and(|l| l.format != "none" || !l.prefix.is_empty() || !l.suffix.is_empty())
    }

    pub fn level(&self, definition: usize, level: u8) -> Option<&ListLevel<'a>> {
        self.levels.get(definition)?.get(level as usize)?.as_ref()
    }
}

impl<'a> Odt<'a> {
    /// The list for headings, when the outline numbers them.
    pub fn outline_list(&mut self) -> Option<u32> {
        let style = self.file.styles.child("office:styles")?.child("text:outline-style")?;
        let numbered = |l: &ListLevel| l.format != "none" || !l.prefix.is_empty() || !l.suffix.is_empty();
        if !levels(style).iter().flatten().any(numbered) {
            return None;
        }
        let definition = self.define(style);
        self.lists.outline = Some(definition);
        self.lists.outline_number = self.new_list(definition, Vec::new());
        self.lists.outline_number
    }

    fn new_list(&mut self, definition: usize, starts: Vec<(u8, u32)>) -> Option<u32> {
        if self.doc.lists.len() >= MOST {
            return self.lists.first.get(&definition).copied();
        }
        self.doc.lists.push(List { definition, starts, levels: Vec::new() });
        let number = self.doc.lists.len() as u32;
        self.lists.first.entry(definition).or_insert(number);
        Some(number)
    }

    /// Word's definition of a list style, made the first time it's used.
    fn define(&mut self, style: &'a Element) -> usize {
        if let Some(done) = self.lists.definitions.get(&(style as *const Element)) {
            return *done;
        }
        let all = levels(style);
        let mut out = Definition::default();
        for (n, l) in all.iter().take(9).enumerate() {
            let Some(l) = l else {
                out.levels.push(Level { start: 1, format: "none", suffix: Some("nothing"), ..Level::default() });
                continue;
            };
            let size = self.doc.default_chars.size.unwrap_or(24);
            let mut look =
                l.style.map(|s| self.text_style(s, &Default::default(), size)).map(|s| s.direct.over(&s.named)).unwrap_or_default();
            look = l.text.map(|t| chars(t, &self.fonts, size)).unwrap_or_default().over(&look);
            let mut level = Level { start: l.start, format: l.format, text: l.pattern(n), align: Some(l.align), ..Level::default() };
            if let Some(size) = look.size.as_mut().filter(|_| l.text.and_then(|t| t.attr("fo:font-size")).is_some_and(|s| s.ends_with('%')))
            {
                *size = (*size as f64 * l.enlarged()).round().min(3276.0) as u16;
            }
            if let Some(mark) = &l.bullet {
                level.format = "bullet";
                level.text = format!("{}{}{}", l.prefix, self.bullet(mark, &mut look), l.suffix);
            }
            level.suffix = Some(l.follow).filter(|f| *f != "tab");
            (level.para.left, level.para.first) = (Some(l.left), Some(l.first));
            if let Some(at) = l.tab.filter(|at| *at != l.left && l.follow == "tab" && *at > l.left + l.first) {
                level.para.tabs.push(Tab { kind: "left", at, leader: "none" });
            }
            level.chars = look;
            out.levels.push(level);
        }
        let at = self.doc.definitions.len();
        self.doc.definitions.push(out);
        self.lists.levels.push(all);
        self.lists.definitions.insert(style, at);
        at
    }

    /// A mark that other computers have too, and its font.
    fn bullet(&self, mark: &str, look: &mut Chars) -> String {
        let own = look.font.as_deref().is_some_and(|f| matches!(f, "OpenSymbol" | "StarSymbol"));
        match plain_bullet(mark) {
            // Word's Symbol has the same dot.
            Some(plain) if own || look.font.as_deref() == Some("Symbol") && plain == "•" => {
                (look.font, look.font_asian, look.font_complex) = (None, None, None);
                plain.into()
            }
            _ => mark.chars().take(8).collect(),
        }
    }

    /// The list of a style, `level` deep, starting again or going on from another.
    fn start_list(&mut self, style: &'a str, goes_on: Option<u32>) -> u32 {
        let Some(e) = self.scope.styles.named("text:list-style", style) else { return 0 };
        let definition = self.define(e);
        if let Some(number) = goes_on.filter(|n| self.doc.lists.get(*n as usize - 1).is_some_and(|l| l.definition == definition)) {
            return number;
        }
        let used = self.lists.first.get(&definition).copied();
        let marks_only = self.lists.levels[definition].iter().flatten().all(|l| l.bullet.is_some());
        if let Some(number) = used.filter(|_| marks_only) {
            return number;
        }
        let starts =
            if used.is_some() { (0..9).filter_map(|n| Some((n, self.lists.level(definition, n)?.start))).collect() } else { Vec::new() };
        self.new_list(definition, starts).unwrap_or(0)
    }

    pub fn list(&mut self, e: &'a Element, outer: Option<&InList<'a>>, out: &mut Vec<Block>) {
        let id = e.attr("xml:id").or_else(|| e.attr("text:id"));
        let named = e.attr("text:style-name").filter(|n| !n.is_empty());
        let mut here = match outer {
            // Deeper in the same list, or in one of another style that starts here.
            Some(outer) => {
                let level = (outer.level + 1).min(8);
                match named.filter(|n| *n != outer.style) {
                    Some(style) => InList { style, number: self.start_list(style, None), level, marked: false },
                    None => InList { level, marked: false, ..outer.clone() },
                }
            }
            None => {
                // One without a style has that of its first paragraph.
                let style = named.or_else(|| first_paragraph(e).and_then(|p| self.list_of(p))).unwrap_or("");
                let before = match e.attr("text:continue-list") {
                    Some(id) => self.lists.by_id.get(id).copied(),
                    None if e.attr("text:continue-numbering") == Some("true") => self.lists.last.get(style).copied(),
                    None => None,
                };
                InList { style, number: self.start_list(style, before), level: 0, marked: false }
            }
        };
        for item in e.elements() {
            here.marked = item.name == "text:list-item";
            if !here.marked && item.name != "text:list-header" {
                self.block(item, out);
                continue;
            }
            if let Some(start) = item.attr("text:start-value").and_then(|v| v.parse::<u32>().ok()).filter(|_| here.number > 0) {
                let definition = self.doc.lists[here.number as usize - 1].definition;
                here.number = self.new_list(definition, vec![(here.level, start.min(32_767))]).unwrap_or(here.number);
            }
            for child in item.elements() {
                match child.name.as_str() {
                    "text:p" | "text:h" => {
                        self.paragraph(child, Some(&here), out);
                        here.marked = false;
                    }
                    "text:list" => self.list(child, Some(&here), out),
                    _ => self.block(child, out),
                }
            }
        }
        if outer.is_none() && here.number > 0 {
            self.lists.last.insert(here.style, here.number);
            if let Some(id) = id {
                self.lists.by_id.insert(id, here.number);
            }
        }
    }

    fn list_of(&mut self, p: &'a Element) -> Option<&'a str> {
        let styles = self.scope.styles.clone();
        styles.chain("paragraph", p.attr("text:style-name")?).into_iter().find_map(super::style::list_name)
    }

    /// `text:numbered-paragraph`, which says itself which list it's in.
    pub fn numbered(&mut self, e: &'a Element, out: &mut Vec<Block>) {
        let id = e.attr("text:list-id").unwrap_or("");
        let style = e.attr("text:style-name").unwrap_or("");
        let before = self.lists.by_id.get(id).copied();
        let mut number = self.start_list(style, before);
        let level = e.attr("text:level").and_then(|v| v.parse::<u8>().ok()).unwrap_or(1).clamp(1, 9) - 1;
        if let Some(start) = e.attr("text:start-value").and_then(|v| v.parse::<u32>().ok()).filter(|_| number > 0) {
            let definition = self.doc.lists[number as usize - 1].definition;
            number = self.new_list(definition, vec![(level, start.min(32_767))]).unwrap_or(number);
        }
        if number > 0 {
            self.lists.by_id.insert(id, number);
        }
        for p in e.elements().filter(|p| matches!(p.name.as_str(), "text:p" | "text:h")) {
            self.paragraph(p, Some(&InList { style, number, level, marked: true }), out);
        }
    }

    /// Numbers a heading from here on, starting at a number of its own.
    pub fn outline_from(&mut self, level: u8, start: u32) -> Option<u32> {
        let definition = self.lists.outline?;
        self.new_list(definition, vec![(level, start.min(32_767))])
    }

    pub fn list_level(&self, here: &InList) -> Option<&ListLevel<'a>> {
        let list = self.doc.lists.get((here.number as usize).checked_sub(1)?)?;
        self.lists.level(list.definition, here.level)
    }
}

fn first_paragraph(e: &Element) -> Option<&Element> {
    e.elements().find_map(|e| match e.name.as_str() {
        "text:p" | "text:h" => Some(e),
        "text:list-item" | "text:list-header" | "text:list" => first_paragraph(e),
        _ => None,
    })
}
