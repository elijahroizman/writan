//! Styles: the named ones become Word's, and each paragraph's automatic one its direct formatting.

use std::collections::HashSet;
use std::rc::Rc;

use crate::odf::text::{chars, para};
use crate::odf::Element;
use crate::word::model::{Chars, Ink, Para, Shade, Style, StyleKind, Tab};

use super::Odt;

/// A paragraph style, resolved.
#[derive(Default)]
pub struct ParaStyle {
    /// The Word style, all it comes to, and what the automatic style adds.
    pub id: Option<String>,
    pub base: Para,
    pub base_chars: Chars,
    pub own: Para,
    pub own_chars: Chars,
    /// What it says itself, without the default.
    pub said: Para,
    pub said_chars: Chars,
    /// All of it together.
    pub para: Para,
    pub chars: Chars,
    pub tabs: Vec<Tab>,
    pub base_tabs: Vec<Tab>,
    /// The page style that starts with it, and the page number.
    pub page: Option<String>,
    pub page_number: Option<u32>,
    pub break_before: &'static str,
    pub break_after: &'static str,
    /// The list its style has, unless its own properties are nearer; and an empty one that takes it out.
    pub list: Option<String>,
    /// Whether the indents are set nearer than the list (left, first line).
    pub indents_win: (bool, bool),
    pub outline: Option<u8>,
    pub drop_cap: Option<(u8, usize, i32)>,
}

/// Where text is in styles: a character style and what's set besides.
#[derive(Clone, Default)]
pub struct TextStyle {
    pub id: Option<String>,
    /// All that the character style says.
    pub named: Chars,
    pub direct: Chars,
}

/// The name Word has for one of LibreOffice's styles, for those it knows.
fn word_name(name: &str) -> Option<String> {
    let numbered = |prefix: &str, word: &str| {
        let n: u8 = name.strip_prefix(prefix)?.parse().ok().filter(|n| (1..=9).contains(n))?;
        Some(format!("{word} {n}"))
    };
    if let Some(name) = numbered("Heading ", "heading").or_else(|| numbered("heading ", "heading")).or_else(|| numbered("Contents ", "toc"))
    {
        return Some(name);
    }
    Some(
        match name {
            "Standard" | "Default Paragraph Style" => "Normal",
            "Text body" => "Body Text",
            "Text body indent" => "Body Text Indent",
            "Header" => "header",
            "Footer" => "footer",
            "Footnote" => "footnote text",
            "Endnote" => "endnote text",
            "Footnote anchor" | "Footnote Anchor" => "footnote reference",
            "Endnote anchor" | "Endnote Anchor" => "endnote reference",
            "Caption" => "caption",
            "Title" | "Subtitle" | "List" | "Signature" | "Emphasis" | "Quote" => name,
            "Quotations" => "Quote",
            "Salutation" | "Complimentary close" => return None,
            "Contents Heading" => "TOC Heading",
            "Internet link" | "Internet Link" => "Hyperlink",
            "Visited Internet Link" => "FollowedHyperlink",
            "Strong Emphasis" => "Strong",
            "Page Number" => "page number",
            "Line numbering" => "line number",
            "Preformatted Text" => "HTML Preformatted",
            _ => return None,
        }
        .to_string(),
    )
}

/// Every name's id is its letters and digits: `heading 1` is `Heading1`, as Word has it.
fn id_of(name: &str) -> String {
    if let Some(n) = name.strip_prefix("toc ") {
        return format!("TOC{n}");
    }
    let words = name.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty());
    words.map(|w| w[..1].to_ascii_uppercase() + &w[1..]).collect()
}

/// `Text_20_body` as Text body.
fn plain_name(e: &Element) -> String {
    if let Some(name) = e.attr("style:display-name") {
        return name.to_string();
    }
    let mut out = String::new();
    let mut rest = e.attr("style:name").unwrap_or("");
    while let Some((before, after)) = rest.split_once('_') {
        let code = after.split_once('_').and_then(|(hex, after)| Some((char::from_u32(u32::from_str_radix(hex, 16).ok()?)?, after)));
        out.push_str(before);
        match code {
            Some((c, after)) => {
                out.push(c);
                rest = after;
            }
            None => {
                out.push('_');
                rest = after;
            }
        }
    }
    out + rest
}

pub fn list_name(e: &Element) -> Option<&str> {
    e.attr("style:list-style-name").or_else(|| e.child("style:paragraph-properties")?.attr("style:list-style-name"))
}

impl<'a> Odt<'a> {
    pub fn write_styles(&mut self) {
        let styles = self.scope.styles.clone();
        // Space after a paragraph adds to the next one's before it. Word takes the larger unless it's told.
        if super::setting(&self.file.settings, "AddParaTableSpacing") != Some("false") {
            self.doc.compat = "<w:doNotUseHTMLParagraphAutoSpacing/>".into();
        }
        // What a document that says nothing starts from.
        let plain = Chars { font: Some("Liberation Serif".into()), size: Some(24), ..Chars::default() };
        let default = styles.family_default("paragraph");
        let group = |name| default.and_then(|d| d.child(name));
        self.doc.default_chars = group("style:text-properties").map(|p| chars(p, &self.fonts, 24)).unwrap_or_default().over(&plain);
        self.doc.default_para = group("style:paragraph-properties").map(para).unwrap_or_default();
        self.doc.default_para.tabs.clear();
        // Word keeps lines together unless it's told not to.
        self.doc.default_para.widow_control.get_or_insert(false);
        self.doc.default_tab = group("style:paragraph-properties")
            .and_then(|p| p.attr("style:tab-stop-distance"))
            .and_then(crate::odf::twips)
            .filter(|v| *v > 0)
            .or(Some(709));
        let hyphens = |e: &Element| e.child("style:text-properties").and_then(|p| p.attr("fo:hyphenate")).map(|v| v == "true");
        self.doc.default_para.no_hyphens = Some(!default.and_then(hyphens).unwrap_or(false));

        let named: Vec<&'a Element> = self.file.styles.child("office:styles").map(|s| s.all("style:style").collect()).unwrap_or_default();
        let automatic = [&self.file.styles, &self.file.content].into_iter().filter_map(|p| p.child("office:automatic-styles"));
        self.doc.hyphenate =
            automatic.flat_map(|a| a.all("style:style")).chain(named.iter().copied()).chain(default).any(|s| hyphens(s) == Some(true));

        let (mut ids, mut names) = (HashSet::new(), HashSet::new());
        let mut list = Vec::new();
        for e in named {
            let kind = match e.attr("style:family") {
                Some("paragraph") => StyleKind::Paragraph,
                Some("text") => StyleKind::Character,
                _ => continue,
            };
            // The same style can be in the file twice, and the last counts.
            if styles.style(e.attr("style:family").unwrap_or(""), e.attr("style:name").unwrap_or("")).is_none_or(|s| !std::ptr::eq(s, e)) {
                continue;
            }
            let plain = plain_name(e);
            let mut name = word_name(&plain).filter(|n| !names.contains(&n.to_lowercase())).unwrap_or(plain);
            if name.is_empty() {
                name = "Style".into();
            }
            // Word's names have no commas, and differ by more than case.
            let base: String = name.chars().filter(|c| !matches!(c, ',' | ';')).take(200).collect();
            let mut name = base.clone();
            let mut n = 1;
            while !names.insert(name.to_lowercase()) {
                n += 1;
                name = format!("{base} {n}");
            }
            let base = Some(id_of(&name)).filter(|i| !i.is_empty()).unwrap_or_else(|| "Style".into());
            let mut id = base.clone();
            let mut n = 1;
            while !ids.insert(id.to_lowercase()) {
                n += 1;
                id = format!("{base}{n}");
            }
            self.ids.insert(e, id.clone());
            list.push((e, kind, name, id));
        }
        let outline = self.outline_list();
        for (e, kind, name, id) in list {
            let family = e.attr("style:family").unwrap_or("");
            let own = e.attr("style:name").unwrap_or("");
            let based_on = e.attr("style:parent-style-name").and_then(|p| styles.style(family, p)).filter(|p| !std::ptr::eq(*p, e));
            let mut style = Style {
                kind,
                default: id == "Normal",
                based_on: based_on.and_then(|p| self.ids.get(&(p as *const Element)).cloned()),
                ..Style::default()
            };
            if kind == StyleKind::Paragraph {
                let all = self.para_style(own);
                let size = based_on.and_then(|b| b.attr("style:name")).and_then(|b| self.para_style(b).chars.size);
                style.chars = self.own_chars(e, size.unwrap_or(self.doc.default_chars.size.unwrap_or(24)));
                style.para = e.child("style:paragraph-properties").map(para).unwrap_or_default();
                let before = based_on.and_then(|b| b.attr("style:name")).map(|b| self.para_style(b));
                let before = before.map(|b| b.base_tabs.clone()).unwrap_or_default();
                style.para.shade = style.para.shade.map(|s| seen_through(e, s));
                style.para.tabs = tab_changes(&before, &all.base_tabs);
                if all.para.rtl == Some(true) {
                    style.para.align = Some(from_right(all.para.align));
                }
                style.para.no_hyphens = hyphens(e).map(|v| !v);
                if style.para.page_break_before == Some(true) && all.break_before != "page" {
                    style.para.page_break_before = None;
                }
                let next = e.attr("style:next-style-name").and_then(|n| styles.style(family, n));
                style.next = next.and_then(|p| self.ids.get(&(p as *const Element)).cloned());
                let level = e.attr("style:default-outline-level").map(|v| v.parse::<u8>().unwrap_or(0));
                style.para.outline = level.map(|n| if (1..=9).contains(&n) { n - 1 } else { 9 });
                if let Some(n) = level.filter(|n| (1..=9).contains(n)) {
                    if let Some(list) = outline.filter(|_| list_name(e) != Some("")) {
                        if self.lists.outline_numbered(n - 1) {
                            style.para.list = Some((list, n - 1));
                            self.doc.definitions[0].levels[n as usize - 1].style.get_or_insert(id.clone());
                        }
                    }
                }
            } else {
                let size = self.doc.default_chars.size.unwrap_or(24);
                style.chars = self.own_chars(e, size);
            }
            (style.id, style.name) = (id, name);
            self.style_at.insert(style.id.clone(), self.doc.styles.len());
            self.doc.styles.push(style);
        }
        if !self.doc.styles.iter().any(|s| s.default) {
            self.doc.styles.push(Style { id: "Normal".into(), name: "Normal".into(), default: true, ..Style::default() });
        }
    }

    fn own_chars(&self, e: &Element, size: u16) -> Chars {
        e.child("style:text-properties").map(|p| chars(p, &self.fonts, size)).unwrap_or_default()
    }

    /// Everything about a paragraph style, named or automatic.
    pub fn para_style(&mut self, name: &'a str) -> Rc<ParaStyle> {
        let key = (self.scope.header, name);
        if let Some(done) = self.looks.get(&key) {
            return done.clone();
        }
        let styles = self.scope.styles.clone();
        let chain = styles.chain("paragraph", name);
        let mut out = ParaStyle { break_before: "", break_after: "", ..ParaStyle::default() };
        let (mut para_all, mut chars_all) = (self.doc.default_para.clone(), self.doc.default_chars.clone());
        // From the one everything's based on.
        for e in chain.iter().rev() {
            let id = self.ids.get(&(*e as *const Element));
            let group = e.child("style:paragraph-properties");
            let mut own = group.map(para).unwrap_or_default();
            let own_chars = self.own_chars(e, chars_all.size.unwrap_or(24));
            own.no_hyphens = e.child("style:text-properties").and_then(|p| p.attr("fo:hyphenate")).map(|v| v != "true");
            own.no_line_numbers = group.and_then(|g| g.attr("text:number-lines")).map(|v| v == "false");
            if group.is_some_and(|g| g.child("style:tab-stops").is_some()) {
                out.tabs = std::mem::take(&mut own.tabs);
            }
            own.tabs.clear();
            own.shade = own.shade.map(|s| seen_through(e, s));
            let level = e.attr("style:default-outline-level").map(|v| v.parse::<u8>().unwrap_or(0));
            if let Some(level) = level {
                out.outline = Some(level).filter(|n| (1..=9).contains(n)).map(|n| n - 1);
            }
            if let Some(list) = list_name(e) {
                out.list = Some(list.to_string());
                out.indents_win = (false, false);
            }
            out.indents_win.0 |= own.left.is_some();
            out.indents_win.1 |= own.first.is_some();
            if let Some(page) = e.attr("style:master-page-name") {
                out.page = Some(page.to_string()).filter(|p| !p.is_empty());
            }
            if let Some(g) = group {
                let kind = |v: Option<&str>| match v {
                    Some("page" | "even-page" | "odd-page") => Some("page"),
                    Some("column") => Some("column"),
                    Some(_) => Some(""),
                    None => None,
                };
                out.break_before = kind(g.attr("fo:break-before")).unwrap_or(out.break_before);
                out.break_after = kind(g.attr("fo:break-after")).unwrap_or(out.break_after);
                if let Some(n) = g.attr("style:page-number") {
                    out.page_number = n.parse().ok();
                }
                if let Some(cap) = g.child("style:drop-cap") {
                    let number = |name: &str| cap.attr(name).and_then(|v| v.parse::<usize>().ok());
                    let lines = number("style:lines").unwrap_or(1).min(10) as u8;
                    // A whole word is 0.
                    let length = if cap.attr("style:length") == Some("word") { 0 } else { number("style:length").unwrap_or(1).clamp(1, 9) };
                    let distance = cap.attr("style:distance").and_then(crate::odf::twips).unwrap_or(0);
                    out.drop_cap = (lines > 1).then_some((lines, length, distance));
                }
            }
            out.said = own.clone().over(&out.said);
            out.said_chars = own_chars.clone().over(&out.said_chars);
            para_all = own.clone().over(&para_all);
            chars_all = own_chars.clone().over(&chars_all);
            if let Some(id) = id {
                out.id = Some(id.clone());
                (out.base, out.base_chars) = (para_all.clone(), chars_all.clone());
                out.base_tabs = self.placed_tabs(&out.tabs, para_all.left);
                (out.own, out.own_chars) = Default::default();
            } else {
                out.own = own.over(&out.own);
                out.own_chars = own_chars.over(&out.own_chars);
            }
        }
        if out.id.is_none() {
            // Based on nothing: Word has it on its own first style.
            if let Some(standard) = styles.style("paragraph", "Standard").filter(|_| name != "Standard" && chain.len() < 64) {
                let id = self.ids.get(&(standard as *const Element)).cloned();
                let base = self.para_style("Standard");
                (out.base, out.base_chars, out.base_tabs) = (base.para.clone(), base.chars.clone(), base.base_tabs.clone());
                out.id = id;
                // What that says and this doesn't goes back to the default.
                out.own = para_all.clone().unlike(&out.base);
                out.own_chars = chars_all.clone().unlike(&out.base_chars);
            } else {
                (out.base, out.base_chars) = (self.doc.default_para.clone(), self.doc.default_chars.clone());
            }
        }
        out.para = para_all;
        out.chars = chars_all;
        let out = Rc::new(out);
        self.looks.insert(key, out.clone());
        out
    }

    /// Tab stops where Word measures them from: the margin, not the paragraph's indent.
    pub fn placed_tabs(&self, tabs: &[Tab], left: Option<i32>) -> Vec<Tab> {
        let shift = if self.tabs_from_indent { left.unwrap_or(0) } else { 0 };
        tabs.iter().map(|t| Tab { at: t.at.saturating_add(shift), ..*t }).collect()
    }

    /// The text style inside a span of this style.
    pub fn text_style(&self, name: &str, outer: &TextStyle, size: u16) -> TextStyle {
        let chain = self.scope.styles.chain("text", name);
        let named = chain.iter().position(|e| self.ids.contains_key(&(*e as *const Element)));
        let size = outer.direct.size.or(outer.named.size).unwrap_or(size);
        let mut out = outer.clone();
        if let Some(at) = named {
            let mut all = Chars::default();
            for e in chain[at..].iter().rev() {
                all = self.own_chars(e, all.size.unwrap_or(size)).over(&all);
            }
            // The one around it counts still where this says nothing.
            out.direct = out.direct.over(&out.named).without(&all);
            out.id = self.ids.get(&(chain[at] as *const Element)).cloned();
            out.named = all;
        }
        for e in chain[..named.unwrap_or(chain.len())].iter().rev() {
            out.direct = self.own_chars(e, size).over(&out.direct);
        }
        out
    }
}

/// A paragraph's color as it looks on white paper, when it's partly clear. Word's can't be.
fn seen_through(e: &Element, shade: Shade) -> Shade {
    let clear = e.child("loext:graphic-properties").and_then(|g| g.attr("draw:opacity")).and_then(crate::odf::percent);
    match (clear, shade.fill) {
        (Some(p), Ink::Rgb(r, g, b)) if p < 100.0 => {
            let mix = |c: u8| (255.0 - (255.0 - c as f64) * p.max(0.0) / 100.0).round() as u8;
            Shade::fill(Ink::Rgb(mix(r), mix(g), mix(b)))
        }
        _ => shade,
    }
}

/// Where text that runs from the right is aligned: OpenDocument says the side, and Word whether that's
/// where its lines start.
pub fn from_right(side: Option<&'static str>) -> &'static str {
    match side.unwrap_or("left") {
        "left" => "right",
        "right" => "left",
        other => other,
    }
}

/// What a style's tab stops add to those it's based on, and take out.
pub fn tab_changes(before: &[Tab], now: &[Tab]) -> Vec<Tab> {
    let gone = before.iter().filter(|b| !now.iter().any(|n| n.at == b.at)).map(|b| Tab { kind: "clear", at: b.at, leader: "none" });
    let mut out: Vec<Tab> = gone.chain(now.iter().filter(|n| !before.contains(n)).copied()).collect();
    out.sort_by_key(|t| t.at);
    out
}
