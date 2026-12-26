//! Writes a [`Doc`] as a `.docx`, each element's children in the order the schema wants.

use std::collections::HashSet;
use std::fmt::Write;

use office_legacy::package::{Package, Relations, LARGEST_PART};
use office_legacy::xml::escape;

use super::model::*;

pub const MAIN: &str = "word/document.xml";
const TYPE: &str = "officedocument.wordprocessingml.";
const NAMESPACES: &str = "xmlns:w=\"http://schemas.openxmlformats.org/wordprocessingml/2006/main\" \
     xmlns:r=\"http://schemas.openxmlformats.org/officeDocument/2006/relationships\" \
     xmlns:wp=\"http://schemas.openxmlformats.org/drawingml/2006/wordprocessingDrawing\" \
     xmlns:a=\"http://schemas.openxmlformats.org/drawingml/2006/main\" \
     xmlns:pic=\"http://schemas.openxmlformats.org/drawingml/2006/picture\" \
     xmlns:m=\"http://schemas.openxmlformats.org/officeDocument/2006/math\" \
     xmlns:mc=\"http://schemas.openxmlformats.org/markup-compatibility/2006\" \
     xmlns:wps=\"http://schemas.microsoft.com/office/word/2010/wordprocessingShape\" \
     xmlns:wpg=\"http://schemas.microsoft.com/office/word/2010/wordprocessingGroup\"";
/// Pages, tables and indents larger than this don't open in Word.
const FAR: i32 = 31_680;

type Result<T> = std::result::Result<T, String>;

macro_rules! put {
    ($out:expr, $($arg:tt)*) => { let _ = write!($out, $($arg)*); };
}

struct Writer<'a> {
    package: &'a mut Package,
    main: Relations,
    /// Numbers for drawings and for changes, both unique in the file.
    drawings: u32,
    changes: u32,
    headers: u32,
    /// Bookmarks in the text with both a start and an end. One alone makes a file Word has to repair.
    bookmarks: HashSet<u32>,
    /// Fields that go on over paragraphs all have both ends too.
    fields: bool,
}

/// Writes the document into `package`, which already has its pictures (`word/media`).
pub fn write(doc: &Doc, mut package: Package) -> Result<Vec<u8>> {
    let mut w = Writer {
        package: &mut package,
        main: Relations::default(),
        drawings: 0,
        changes: 0,
        headers: 0,
        bookmarks: HashSet::new(),
        fields: true,
    };
    w.main.to("styles", "styles.xml");
    w.main.to("settings", "settings.xml");
    if !doc.lists.is_empty() {
        w.main.to("numbering", "numbering.xml");
    }
    w.pairs(&doc.blocks);
    let mut body = String::new();
    // The body's relationships are the main part's, which the sections' headers add to as well.
    let mut relations = std::mem::take(&mut w.main);
    w.blocks(&mut body, &doc.blocks, &mut relations, false)?;
    w.section(&mut body, &doc.section, &mut relations)?;
    w.notes("footnote", &doc.footnotes, &mut relations)?;
    w.notes("endnote", &doc.endnotes, &mut relations)?;
    w.comments(&doc.comments, &mut relations)?;
    if !doc.fonts.is_empty() {
        relations.to("fontTable", "fontTable.xml");
        let mut xml = format!("<w:fonts {NAMESPACES}>");
        let mut written = std::collections::HashSet::new();
        for f in doc.fonts.iter().filter(|f| !f.name.is_empty() && written.insert(&f.name)) {
            put!(xml, "<w:font w:name=\"{}\">", escape(&f.name));
            if let Some(other) = &f.other {
                put!(xml, "<w:altName w:val=\"{}\"/>", escape(other));
            }
            put!(xml, "<w:charset w:val=\"{}\"/><w:family w:val=\"{}\"/>", if f.symbol { "02" } else { "00" }, f.family.unwrap_or("auto"));
            put!(xml, "<w:pitch w:val=\"{}\"/></w:font>", if f.fixed { "fixed" } else { "variable" });
        }
        xml.push_str("</w:fonts>");
        w.package.part("word/fontTable.xml", &format!("{TYPE}fontTable"), &xml, &Relations::default())?;
    }
    let background = match doc.background {
        Some(color @ Ink::Rgb(..)) => format!("<w:background w:color=\"{}\"/>", ink(color)),
        _ => String::new(),
    };
    let xml = format!("<w:document {NAMESPACES}>{background}<w:body>{body}</w:body></w:document>");
    w.package.part(MAIN, &format!("{TYPE}document.main"), &xml, &relations)?;
    let none = Relations::default();
    w.package.part("word/styles.xml", &format!("{TYPE}styles"), &styles(doc), &none)?;
    w.package.part("word/settings.xml", &format!("{TYPE}settings"), &settings(doc), &none)?;
    if !doc.lists.is_empty() {
        w.package.part("word/numbering.xml", &format!("{TYPE}numbering"), &numbering(doc), &none)?;
    }
    package.properties(doc.title.as_deref(), doc.author.as_deref())?;
    package.finish()
}

fn far(v: i32) -> i32 {
    v.clamp(-FAR, FAR)
}

fn ink(c: Ink) -> String {
    match c {
        Ink::Auto => "auto".into(),
        Ink::Rgb(r, g, b) => format!("{r:02X}{g:02X}{b:02X}"),
    }
}

fn on(out: &mut String, tag: &str, v: Option<bool>) {
    match v {
        Some(true) => {
            put!(out, "<w:{tag}/>");
        }
        Some(false) => {
            put!(out, "<w:{tag} w:val=\"0\"/>");
        }
        None => {}
    }
}

fn border(out: &mut String, tag: &str, b: &Option<Border>) {
    let Some(b) = b else { return };
    if matches!(b.style, "nil" | "none") {
        put!(out, "<w:{tag} w:val=\"{}\"/>", b.style);
        return;
    }
    let shadow = if b.shadow { " w:shadow=\"1\"" } else { "" };
    put!(
        out,
        "<w:{tag} w:val=\"{}\" w:sz=\"{}\" w:space=\"{}\" w:color=\"{}\"{shadow}/>",
        b.style,
        b.size.clamp(1, 96),
        b.space.min(31),
        ink(b.color)
    );
}

fn shade(out: &mut String, s: &Option<Shade>) {
    if let Some(s) = s {
        put!(out, "<w:shd w:val=\"{}\" w:color=\"{}\" w:fill=\"{}\"/>", s.pattern, ink(s.color), ink(s.fill));
    }
}

/// A run's properties, without the element around them. Changes aren't among them.
fn chars(out: &mut String, c: &Chars) {
    if let Some(style) = &c.style {
        put!(out, "<w:rStyle w:val=\"{}\"/>", escape(style));
    }
    if c.font.is_some() || c.font_asian.is_some() || c.font_complex.is_some() {
        out.push_str("<w:rFonts");
        if let Some(f) = &c.font {
            let f = escape(f);
            put!(out, " w:ascii=\"{f}\" w:hAnsi=\"{f}\"");
        }
        if let Some(f) = &c.font_asian {
            put!(out, " w:eastAsia=\"{}\"", escape(f));
        }
        if let Some(f) = &c.font_complex {
            put!(out, " w:cs=\"{}\"", escape(f));
        }
        out.push_str("/>");
    }
    on(out, "b", c.bold);
    on(out, "bCs", c.bold_complex);
    on(out, "i", c.italic);
    on(out, "iCs", c.italic_complex);
    on(out, "caps", c.caps);
    on(out, "smallCaps", c.small_caps);
    on(out, "strike", c.strike);
    on(out, "dstrike", c.double_strike);
    on(out, "outline", c.outline);
    on(out, "shadow", c.shadow);
    on(out, "emboss", c.emboss);
    on(out, "imprint", c.imprint);
    on(out, "noProof", c.no_proof);
    on(out, "vanish", c.hidden);
    if let Some(color) = c.color {
        put!(out, "<w:color w:val=\"{}\"/>", ink(color));
    }
    if let Some(v) = c.spacing {
        put!(out, "<w:spacing w:val=\"{}\"/>", far(v));
    }
    if let Some(v) = c.scale {
        put!(out, "<w:w w:val=\"{}\"/>", v.clamp(1, 600));
    }
    if let Some(v) = c.kern {
        put!(out, "<w:kern w:val=\"{}\"/>", v.min(3276));
    }
    if let Some(v) = c.position {
        put!(out, "<w:position w:val=\"{}\"/>", v.clamp(-3168, 3168));
    }
    if let Some(v) = c.size {
        put!(out, "<w:sz w:val=\"{}\"/>", v.clamp(2, 3276));
    }
    if let Some(v) = c.size_complex {
        put!(out, "<w:szCs w:val=\"{}\"/>", v.clamp(2, 3276));
    }
    if let Some(v) = c.highlight {
        put!(out, "<w:highlight w:val=\"{v}\"/>");
    }
    if let Some(u) = &c.underline {
        let color = u.color.map(|c| format!(" w:color=\"{}\"", ink(c))).unwrap_or_default();
        put!(out, "<w:u w:val=\"{}\"{color}/>", u.style);
    }
    border(out, "bdr", &c.border);
    shade(out, &c.shade);
    if let Some(v) = c.vertical {
        put!(out, "<w:vertAlign w:val=\"{v}\"/>");
    }
    on(out, "rtl", c.rtl);
    on(out, "cs", c.complex);
    if let Some(v) = c.emphasis {
        put!(out, "<w:em w:val=\"{v}\"/>");
    }
    if c.lang.is_some() || c.lang_asian.is_some() || c.lang_complex.is_some() {
        out.push_str("<w:lang");
        for (name, v) in [("val", &c.lang), ("eastAsia", &c.lang_asian), ("bidi", &c.lang_complex)] {
            if let Some(v) = v {
                put!(out, " w:{name}=\"{}\"", escape(v));
            }
        }
        out.push_str("/>");
    }
}

fn wrapped(out: &mut String, tag: &str, inner: &str) {
    if !inner.is_empty() {
        put!(out, "<w:{tag}>{inner}</w:{tag}>");
    }
}

fn frame(out: &mut String, f: &Frame) {
    out.push_str("<w:framePr");
    let mut name = |k: &str, v: Option<&str>| {
        if let Some(v) = v {
            put!(out, " w:{k}=\"{v}\"");
        }
    };
    let number = |v: Option<i32>| v.map(|v| far(v).to_string());
    name("dropCap", f.drop_cap);
    name("lines", f.lines.map(|l| l.clamp(1, 10).to_string()).as_deref());
    name("w", number(f.width).as_deref());
    name("h", number(f.height).as_deref());
    name("vSpace", number(f.v_space).as_deref());
    name("hSpace", number(f.h_space).as_deref());
    name("wrap", f.wrap);
    name("vAnchor", f.v_anchor);
    name("hAnchor", f.h_anchor);
    name("x", number(f.x).as_deref());
    name("xAlign", f.x_align);
    name("y", number(f.y).as_deref());
    name("yAlign", f.y_align);
    name("hRule", f.height.map(|_| if f.exact_height { "exact" } else { "atLeast" }));
    out.push_str("/>");
}

/// A paragraph's properties, without the element around them, its mark's or its section's.
fn para(out: &mut String, p: &Para) {
    if let Some(style) = &p.style {
        put!(out, "<w:pStyle w:val=\"{}\"/>", escape(style));
    }
    on(out, "keepNext", p.keep_next);
    on(out, "keepLines", p.keep_lines);
    on(out, "pageBreakBefore", p.page_break_before);
    if let Some(f) = &p.frame {
        frame(out, f);
    }
    on(out, "widowControl", p.widow_control);
    if let Some((list, level)) = p.list {
        put!(out, "<w:numPr><w:ilvl w:val=\"{}\"/><w:numId w:val=\"{list}\"/></w:numPr>", level.min(8));
    }
    on(out, "suppressLineNumbers", p.no_line_numbers);
    let mut inner = String::new();
    for (tag, b) in [
        ("top", &p.top),
        ("left", &p.left_border),
        ("bottom", &p.bottom),
        ("right", &p.right_border),
        ("between", &p.between),
        ("bar", &p.bar),
    ] {
        border(&mut inner, tag, b);
    }
    wrapped(out, "pBdr", &inner);
    shade(out, &p.shade);
    if !p.tabs.is_empty() {
        out.push_str("<w:tabs>");
        // Word reads no more than 64.
        for t in p.tabs.iter().take(64) {
            let leader = if matches!(t.leader, "" | "none") { String::new() } else { format!(" w:leader=\"{}\"", t.leader) };
            put!(out, "<w:tab w:val=\"{}\"{leader} w:pos=\"{}\"/>", t.kind, far(t.at));
        }
        out.push_str("</w:tabs>");
    }
    on(out, "suppressAutoHyphens", p.no_hyphens);
    on(out, "bidi", p.rtl);
    if p.before.is_some() || p.after.is_some() || p.before_auto.is_some() || p.after_auto.is_some() || p.line.is_some() {
        out.push_str("<w:spacing");
        for (name, auto_name, v, auto) in
            [("before", "beforeAutospacing", p.before, p.before_auto), ("after", "afterAutospacing", p.after, p.after_auto)]
        {
            if let Some(v) = v {
                put!(out, " w:{name}=\"{}\"", v.clamp(0, FAR));
            }
            if let Some(v) = auto {
                put!(out, " w:{auto_name}=\"{}\"", v as u8);
            }
        }
        if let Some(line) = p.line {
            let (v, rule) = match line {
                LineHeight::Lines(v) => (v, "auto"),
                LineHeight::AtLeast(v) => (v, "atLeast"),
                LineHeight::Exactly(v) => (v, "exact"),
            };
            put!(out, " w:line=\"{}\" w:lineRule=\"{rule}\"", v.clamp(1, FAR));
        }
        out.push_str("/>");
    }
    if p.left.is_some() || p.right.is_some() || p.first.is_some() {
        out.push_str("<w:ind");
        for (name, v) in [("left", p.left), ("right", p.right)] {
            if let Some(v) = v {
                put!(out, " w:{name}=\"{}\"", far(v));
            }
        }
        match p.first.map(far) {
            Some(v) if v < 0 => {
                put!(out, " w:hanging=\"{}\"", -v);
            }
            Some(v) => {
                put!(out, " w:firstLine=\"{v}\"");
            }
            None => {}
        }
        out.push_str("/>");
    }
    on(out, "contextualSpacing", p.contextual);
    if let Some(v) = p.align {
        put!(out, "<w:jc w:val=\"{v}\"/>");
    }
    if let Some(v) = p.outline {
        put!(out, "<w:outlineLvl w:val=\"{}\"/>", v.min(9));
    }
}

fn sides<T>(out: &mut String, s: &Sides<T>, mut each: impl FnMut(&mut String, &str, &Option<T>)) {
    each(out, "top", &s.top);
    each(out, "left", &s.left);
    each(out, "bottom", &s.bottom);
    each(out, "right", &s.right);
}

fn padding(out: &mut String, tag: &str, s: &Sides<i32>) {
    let mut inner = String::new();
    sides(&mut inner, s, |out, tag, v| {
        if let Some(v) = v {
            put!(out, "<w:{tag} w:w=\"{}\" w:type=\"dxa\"/>", v.clamp(&0, &FAR));
        }
    });
    wrapped(out, tag, &inner);
}

fn width(out: &mut String, tag: &str, w: Width) {
    let (v, kind) = match w {
        Width::Auto => (0, "auto"),
        Width::Twips(v) => (v.clamp(0, FAR), "dxa"),
        Width::Percent(v) => (v.clamp(0, 50_000), "pct"),
    };
    put!(out, "<w:{tag} w:w=\"{v}\" w:type=\"{kind}\"/>");
}

fn note_format(out: &mut String, tag: &str, f: &NoteFormat, separators: bool) {
    let mut inner = String::new();
    if let Some(v) = f.place {
        put!(inner, "<w:pos w:val=\"{v}\"/>");
    }
    if let Some(v) = f.format {
        put!(inner, "<w:numFmt w:val=\"{v}\"/>");
    }
    if let Some(v) = f.start {
        put!(inner, "<w:numStart w:val=\"{v}\"/>");
    }
    if let Some(v) = f.restart {
        put!(inner, "<w:numRestart w:val=\"{v}\"/>");
    }
    if separators {
        let note = tag.trim_end_matches("Pr");
        put!(inner, "<w:{note} w:id=\"-1\"/><w:{note} w:id=\"0\"/>");
    }
    wrapped(out, tag, &inner);
}

fn styles(doc: &Doc) -> String {
    let mut out = format!("<w:styles {NAMESPACES}><w:docDefaults><w:rPrDefault>");
    let mut inner = String::new();
    chars(&mut inner, &doc.default_chars);
    wrapped(&mut out, "rPr", &inner);
    out.push_str("</w:rPrDefault><w:pPrDefault>");
    inner.clear();
    para(&mut inner, &doc.default_para);
    wrapped(&mut out, "pPr", &inner);
    out.push_str("</w:pPrDefault></w:docDefaults>");
    for s in &doc.styles {
        let kind = match s.kind {
            StyleKind::Paragraph => "paragraph",
            StyleKind::Character => "character",
            StyleKind::Table => "table",
        };
        let default = if s.default { " w:default=\"1\"" } else { "" };
        put!(out, "<w:style w:type=\"{kind}\"{default} w:styleId=\"{}\"><w:name w:val=\"{}\"/>", escape(&s.id), escape(&s.name));
        for (tag, v) in [("basedOn", &s.based_on), ("next", &s.next)] {
            if let Some(v) = v {
                put!(out, "<w:{tag} w:val=\"{}\"/>", escape(v));
            }
        }
        if s.hidden {
            out.push_str("<w:semiHidden/>");
        }
        out.push_str("<w:qFormat/>");
        inner.clear();
        para(&mut inner, &s.para);
        wrapped(&mut out, "pPr", &inner);
        inner.clear();
        chars(&mut inner, &s.chars);
        wrapped(&mut out, "rPr", &inner);
        out.push_str("</w:style>");
    }
    out.push_str("</w:styles>");
    out
}

fn settings(doc: &Doc) -> String {
    let mut out = format!("<w:settings {NAMESPACES}>");
    let flag = |out: &mut String, tag: &str, v: bool| {
        if v {
            put!(out, "<w:{tag}/>");
        }
    };
    flag(&mut out, "displayBackgroundShape", doc.background.is_some());
    flag(&mut out, "mirrorMargins", doc.mirror_margins);
    flag(&mut out, "gutterAtTop", doc.gutter_at_top);
    if doc.hide_changes {
        out.push_str("<w:revisionView w:markup=\"0\"/>");
    }
    flag(&mut out, "trackRevisions", doc.track_changes);
    if let Some(v) = doc.default_tab {
        put!(out, "<w:defaultTabStop w:val=\"{}\"/>", v.clamp(1, FAR));
    }
    flag(&mut out, "autoHyphenation", doc.hyphenate);
    flag(&mut out, "evenAndOddHeaders", doc.even_and_odd);
    note_format(&mut out, "footnotePr", &doc.footnote_format, !doc.footnotes.is_empty());
    note_format(&mut out, "endnotePr", &doc.endnote_format, !doc.endnotes.is_empty());
    // Word 2013's layout, so it doesn't say "Compatibility Mode".
    put!(
        out,
        "<w:compat>{}<w:compatSetting w:name=\"compatibilityMode\" w:uri=\"http://schemas.microsoft.com/office/word\" w:val=\"15\"/></w:compat></w:settings>",
        doc.compat
    );
    out
}

fn level(out: &mut String, number: usize, l: &Level) {
    put!(out, "<w:lvl w:ilvl=\"{number}\"><w:start w:val=\"{}\"/>", l.start.min(32_767));
    put!(out, "<w:numFmt w:val=\"{}\"/>", if l.format.is_empty() { "none" } else { l.format });
    if let Some(v) = l.restart {
        put!(out, "<w:lvlRestart w:val=\"{v}\"/>");
    }
    if let Some(style) = &l.style {
        put!(out, "<w:pStyle w:val=\"{}\"/>", escape(style));
    }
    if l.legal {
        out.push_str("<w:isLgl/>");
    }
    if let Some(v) = l.suffix {
        put!(out, "<w:suff w:val=\"{v}\"/>");
    }
    put!(out, "<w:lvlText w:val=\"{}\"/><w:lvlJc w:val=\"{}\"/>", escape(&l.text), l.align.unwrap_or("left"));
    let mut inner = String::new();
    para(&mut inner, &l.para);
    wrapped(out, "pPr", &inner);
    inner.clear();
    chars(&mut inner, &l.chars);
    wrapped(out, "rPr", &inner);
    out.push_str("</w:lvl>");
}

fn numbering(doc: &Doc) -> String {
    let mut out = format!("<w:numbering {NAMESPACES}>");
    for (i, d) in doc.definitions.iter().enumerate() {
        put!(
            out,
            "<w:abstractNum w:abstractNumId=\"{i}\"><w:multiLevelType w:val=\"{}\"/>",
            if d.levels.len() > 1 { "multilevel" } else { "singleLevel" }
        );
        for (n, l) in d.levels.iter().take(9).enumerate() {
            level(&mut out, n, l);
        }
        out.push_str("</w:abstractNum>");
    }
    for (i, l) in doc.lists.iter().enumerate() {
        put!(out, "<w:num w:numId=\"{}\"><w:abstractNumId w:val=\"{}\"/>", i + 1, l.definition);
        for n in 0..9u8 {
            let start = l.starts.iter().find(|s| s.0 == n);
            let own = l.levels.iter().find(|s| s.0 == n);
            if start.is_none() && own.is_none() {
                continue;
            }
            put!(out, "<w:lvlOverride w:ilvl=\"{n}\">");
            if let Some((_, start)) = start {
                put!(out, "<w:startOverride w:val=\"{}\"/>", start.min(&32_767));
            }
            if let Some((_, own)) = own {
                level(&mut out, n as usize, own);
            }
            out.push_str("</w:lvlOverride>");
        }
        out.push_str("</w:num>");
    }
    out.push_str("</w:numbering>");
    out
}

impl Writer<'_> {
    /// Finds the marks in the text that come in pairs.
    fn pairs(&mut self, blocks: &[Block]) {
        fn go(blocks: &[Block], starts: &mut HashSet<u32>, ends: &mut HashSet<u32>, open: &mut i64, fine: &mut bool) {
            for b in blocks {
                match b {
                    Block::Paragraph(p) => {
                        for i in &p.content {
                            match i {
                                Inline::BookmarkStart(id, _) => _ = starts.insert(*id),
                                Inline::BookmarkEnd(id) if starts.contains(id) => _ = ends.insert(*id),
                                Inline::FieldStart(..) => *open += 1,
                                Inline::FieldEnd(..) => *open -= 1,
                                _ => {}
                            }
                            *fine &= *open >= 0;
                        }
                    }
                    Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).for_each(|c| go(&c.blocks, starts, ends, open, fine)),
                }
            }
        }
        let (mut open, mut fine) = (0, true);
        go(blocks, &mut HashSet::new(), &mut self.bookmarks, &mut open, &mut fine);
        self.fields = fine && open == 0;
    }

    fn change(&mut self, tag: &str, c: &Change) -> String {
        self.changes += 1;
        let date = c.date.as_ref().map(|d| format!(" w:date=\"{}\"", escape(d))).unwrap_or_default();
        format!("<w:{tag} w:id=\"{}\" w:author=\"{}\"{date}", self.changes, escape(&c.author))
    }

    fn blocks(&mut self, out: &mut String, blocks: &[Block], relations: &mut Relations, must_end: bool) -> Result<()> {
        for (i, b) in blocks.iter().enumerate() {
            match b {
                Block::Paragraph(p) => self.paragraph(out, p, relations)?,
                Block::Table(t) => {
                    self.table(out, t, relations)?;
                    // Two tables that touch become one in Word.
                    if matches!(blocks.get(i + 1), Some(Block::Table(_))) {
                        out.push_str("<w:p><w:pPr><w:spacing w:before=\"0\" w:after=\"0\" w:line=\"20\" w:lineRule=\"exact\"/><w:rPr><w:sz w:val=\"2\"/></w:rPr></w:pPr></w:p>");
                    }
                }
            }
            if out.len() > LARGEST_PART {
                return Err("couldn't convert this file: it's too large".into());
            }
        }
        // A cell, note, header or text box ends with a paragraph.
        if must_end && !matches!(blocks.last(), Some(Block::Paragraph(_))) {
            out.push_str("<w:p/>");
        }
        Ok(())
    }

    fn paragraph(&mut self, out: &mut String, p: &Paragraph, relations: &mut Relations) -> Result<()> {
        out.push_str("<w:p>");
        let mut inner = String::new();
        para(&mut inner, &p.para);
        let mut mark = String::new();
        for (tag, c) in [("ins", &p.mark.inserted), ("del", &p.mark.deleted)] {
            if let Some(c) = c {
                mark.push_str(&self.change(tag, c));
                mark.push_str("/>");
            }
        }
        chars(&mut mark, &p.mark);
        wrapped(&mut inner, "rPr", &mark);
        if let Some(s) = &p.section {
            self.section(&mut inner, s, relations)?;
        }
        wrapped(out, "pPr", &inner);
        for i in &p.content {
            self.inline(out, i, relations)?;
        }
        out.push_str("</w:p>");
        Ok(())
    }

    /// A run around `inner`, and what says it was inserted or deleted.
    fn run(&mut self, out: &mut String, c: &Chars, inner: &str) {
        let mut close = String::new();
        for (tag, change) in [("ins", &c.inserted), ("del", &c.deleted)] {
            if let Some(change) = change {
                out.push_str(&self.change(tag, change));
                out.push('>');
                close.insert_str(0, &format!("</w:{tag}>"));
            }
        }
        out.push_str("<w:r>");
        let mut props = String::new();
        chars(&mut props, c);
        wrapped(out, "rPr", &props);
        out.push_str(inner);
        out.push_str("</w:r>");
        out.push_str(&close);
    }

    fn field_mark(&mut self, out: &mut String, c: &Chars, kind: &str) {
        self.run(out, c, &format!("<w:fldChar w:fldCharType=\"{kind}\"/>"));
    }

    fn field_start(&mut self, out: &mut String, c: &Chars, code: &str) {
        self.field_mark(out, c, "begin");
        let tag = if c.deleted.is_some() { "delInstrText" } else { "instrText" };
        self.run(out, c, &format!("<w:{tag} xml:space=\"preserve\"> {} </w:{tag}>", escape(code.trim())));
    }

    fn inline(&mut self, out: &mut String, i: &Inline, relations: &mut Relations) -> Result<()> {
        match i {
            Inline::Text(c, text) => {
                let inner = text_xml(text, c.deleted.is_some());
                if !inner.is_empty() {
                    self.run(out, c, &inner);
                }
            }
            Inline::PageBreak(c) => self.run(out, c, "<w:br w:type=\"page\"/>"),
            Inline::ColumnBreak(c) => self.run(out, c, "<w:br w:type=\"column\"/>"),
            Inline::Symbol(c, font, char) => {
                self.run(out, c, &format!("<w:sym w:font=\"{}\" w:char=\"{char:04X}\"/>", escape(font)));
            }
            Inline::Field(c, code, shown) => {
                self.field_start(out, c, code);
                self.field_mark(out, c, "separate");
                for i in shown {
                    self.inline(out, i, relations)?;
                }
                self.field_mark(out, c, "end");
            }
            Inline::FieldStart(..) | Inline::FieldShown(_) | Inline::FieldEnd(_) if !self.fields => {}
            Inline::BookmarkStart(id, _) | Inline::BookmarkEnd(id) if !self.bookmarks.contains(id) => {}
            Inline::FieldStart(c, code) => self.field_start(out, c, code),
            Inline::FieldShown(c) => self.field_mark(out, c, "separate"),
            Inline::FieldEnd(c) => self.field_mark(out, c, "end"),
            Inline::Link { address, anchor, tip, content } => {
                out.push_str("<w:hyperlink");
                if let Some(address) = address {
                    put!(out, " r:id=\"{}\"", relations.web(address));
                }
                if let Some(anchor) = anchor {
                    put!(out, " w:anchor=\"{}\"", escape(anchor));
                }
                if let Some(tip) = tip {
                    put!(out, " w:tooltip=\"{}\"", escape(tip));
                }
                out.push('>');
                for i in content {
                    self.inline(out, i, relations)?;
                }
                out.push_str("</w:hyperlink>");
            }
            Inline::BookmarkStart(id, name) => {
                // Word's longest name.
                let name: String = name.chars().take(40).collect();
                put!(out, "<w:bookmarkStart w:id=\"{id}\" w:name=\"{}\"/>", escape(&name));
            }
            Inline::BookmarkEnd(id) => {
                put!(out, "<w:bookmarkEnd w:id=\"{id}\"/>");
            }
            Inline::Footnote(c, n, mark) | Inline::Endnote(c, n, mark) => {
                let tag = if matches!(i, Inline::Footnote(..)) { "footnote" } else { "endnote" };
                let custom = if mark.is_some() { " w:customMarkFollows=\"1\"" } else { "" };
                let mark = mark.as_deref().map(|m| text_xml(m, c.deleted.is_some())).unwrap_or_default();
                self.run(out, c, &format!("<w:{tag}Reference{custom} w:id=\"{}\"/>{mark}", n + 1));
            }
            Inline::NoteNumber(c, endnote) => self.run(out, c, if *endnote { "<w:endnoteRef/>" } else { "<w:footnoteRef/>" }),
            Inline::CommentStart(n) => {
                put!(out, "<w:commentRangeStart w:id=\"{n}\"/>");
            }
            Inline::CommentEnd(n) => {
                put!(out, "<w:commentRangeEnd w:id=\"{n}\"/><w:r><w:commentReference w:id=\"{n}\"/></w:r>");
            }
            Inline::Drawing(c, d) => {
                let inner = self.drawing(d, relations)?;
                self.run(out, c, &inner);
            }
            Inline::Math(c, inner) => {
                for (tag, change) in [("ins", &c.inserted), ("del", &c.deleted)] {
                    if let Some(change) = change {
                        out.push_str(&self.change(tag, change));
                        out.push('>');
                    }
                }
                put!(out, "<m:oMath>{inner}</m:oMath>");
                for (tag, change) in [("del", &c.deleted), ("ins", &c.inserted)] {
                    if change.is_some() {
                        put!(out, "</w:{tag}>");
                    }
                }
            }
        }
        Ok(())
    }

    fn drawing(&mut self, d: &Drawing, relations: &mut Relations) -> Result<String> {
        self.drawings += 1;
        let id = self.drawings;
        let (w, h) = (size(d.width), size(d.height));
        let mut out = String::from("<w:drawing>");
        let tag = match &d.anchor {
            None => {
                out.push_str("<wp:inline distT=\"0\" distB=\"0\" distL=\"0\" distR=\"0\">");
                "inline"
            }
            Some(a) => {
                let [t, b, l, r] = a.distance.map(|v| v.clamp(0, u32::MAX as i64));
                put!(
                    out,
                    "<wp:anchor distT=\"{t}\" distB=\"{b}\" distL=\"{l}\" distR=\"{r}\" simplePos=\"0\" relativeHeight=\"{}\" behindDoc=\"{}\" locked=\"0\" layoutInCell=\"{}\" allowOverlap=\"{}\"><wp:simplePos x=\"0\" y=\"0\"/>",
                    a.order, a.behind as u8, a.in_cell as u8, a.overlap as u8
                );
                for (tag, from, place) in [("positionH", a.h_from, a.h), ("positionV", a.v_from, a.v)] {
                    put!(out, "<wp:{tag} relativeFrom=\"{from}\">");
                    match place {
                        Place::At(v) => {
                            put!(out, "<wp:posOffset>{}</wp:posOffset>", v.clamp(i32::MIN as i64, i32::MAX as i64));
                        }
                        Place::Align(v) => {
                            put!(out, "<wp:align>{v}</wp:align>");
                        }
                    }
                    put!(out, "</wp:{tag}>");
                }
                "anchor"
            }
        };
        put!(out, "<wp:extent cx=\"{w}\" cy=\"{h}\"/><wp:effectExtent l=\"0\" t=\"0\" r=\"0\" b=\"0\"/>");
        if let Some(a) = &d.anchor {
            const POLYGON: &str = "<wp:wrapPolygon edited=\"0\"><wp:start x=\"0\" y=\"0\"/><wp:lineTo x=\"0\" y=\"21600\"/><wp:lineTo x=\"21600\" y=\"21600\"/><wp:lineTo x=\"21600\" y=\"0\"/><wp:lineTo x=\"0\" y=\"0\"/></wp:wrapPolygon>";
            match a.wrap {
                Wrap::None => out.push_str("<wp:wrapNone/>"),
                Wrap::TopAndBottom => out.push_str("<wp:wrapTopAndBottom/>"),
                Wrap::Square(side) => {
                    put!(out, "<wp:wrapSquare wrapText=\"{side}\"/>");
                }
                Wrap::Tight(side) => {
                    put!(out, "<wp:wrapTight wrapText=\"{side}\">{POLYGON}</wp:wrapTight>");
                }
                Wrap::Through(side) => {
                    put!(out, "<wp:wrapThrough wrapText=\"{side}\">{POLYGON}</wp:wrapThrough>");
                }
            }
        }
        let name = if d.name.is_empty() { format!("Drawing {id}") } else { d.name.clone() };
        let link = d.link.as_ref().map(|l| format!("<a:hlinkClick r:id=\"{}\"/>", relations.web(l))).unwrap_or_default();
        put!(
            out,
            "<wp:docPr id=\"{id}\" name=\"{}\" descr=\"{}\">{link}</wp:docPr><wp:cNvGraphicFramePr/>",
            escape(&name),
            escape(&d.description)
        );
        let kind = match d.content {
            Shown::Picture(_) => "http://schemas.openxmlformats.org/drawingml/2006/picture",
            Shown::Shape(_) => "http://schemas.microsoft.com/office/word/2010/wordprocessingShape",
            Shown::Group { .. } => "http://schemas.microsoft.com/office/word/2010/wordprocessingGroup",
        };
        put!(out, "<a:graphic><a:graphicData uri=\"{kind}\">");
        self.shown(&mut out, &d.content, [0, 0, w, h], &name, true, relations)?;
        put!(out, "</a:graphicData></a:graphic></wp:{tag}></w:drawing>");
        // Only a picture may stand outside the choice between newer and older markup.
        if !matches!(d.content, Shown::Picture(_)) {
            let needs = if matches!(d.content, Shown::Shape(_)) { "wps" } else { "wpg" };
            out = format!("<mc:AlternateContent><mc:Choice Requires=\"{needs}\">{out}</mc:Choice></mc:AlternateContent>");
        }
        Ok(out)
    }

    fn shown(
        &mut self,
        out: &mut String,
        s: &Shown,
        [x, y, w, h]: [i64; 4],
        name: &str,
        top: bool,
        relations: &mut Relations,
    ) -> Result<()> {
        let placed = |rotation: f64, (across, down): (bool, bool)| {
            let turn = (rotation.rem_euclid(360.0) * 60_000.0).round() as i64 % 21_600_000;
            let mut out = String::from("<a:xfrm");
            if turn != 0 {
                put!(out, " rot=\"{turn}\"");
            }
            if across {
                out.push_str(" flipH=\"1\"");
            }
            if down {
                out.push_str(" flipV=\"1\"");
            }
            put!(out, "><a:off x=\"{x}\" y=\"{y}\"/><a:ext cx=\"{}\" cy=\"{}\"/>", size(w), size(h));
            out
        };
        // In a group, each shape has a number of its own.
        let mut number = || {
            self.drawings += 1;
            self.drawings
        };
        match s {
            Shown::Picture(p) => {
                let id = number();
                let relation = relations.to("image", &format!("media/{}", p.file));
                put!(
                    out,
                    "<pic:pic><pic:nvPicPr><pic:cNvPr id=\"{id}\" name=\"{}\"/><pic:cNvPicPr/></pic:nvPicPr><pic:blipFill><a:blip r:embed=\"{relation}\">{}</a:blip>",
                    escape(name),
                    p.colors
                );
                if p.crop != [0; 4] {
                    let [l, t, r, b] = p.crop;
                    put!(out, "<a:srcRect l=\"{l}\" t=\"{t}\" r=\"{r}\" b=\"{b}\"/>");
                }
                put!(
                    out,
                    "<a:stretch><a:fillRect/></a:stretch></pic:blipFill><pic:spPr>{}</a:xfrm><a:prstGeom prst=\"rect\"><a:avLst/></a:prstGeom>{}</pic:spPr></pic:pic>",
                    placed(p.rotation, p.flip),
                    relations.embed(&p.line, "media/")
                );
            }
            Shown::Shape(s) => {
                let named = if top { String::new() } else { format!("<wps:cNvPr id=\"{}\" name=\"{}\"/>", number(), escape(name)) };
                let text_box = if s.text.is_some() { " txBox=\"1\"" } else { "" };
                put!(
                    out,
                    "<wps:wsp>{named}<wps:cNvSpPr{text_box}/><wps:spPr>{}</a:xfrm>{}{}</wps:spPr>",
                    placed(s.rotation, s.flip),
                    s.geometry,
                    relations.embed(&s.look, "media/")
                );
                if let Some(text) = &s.text {
                    out.push_str("<wps:txbx><w:txbxContent>");
                    self.blocks(out, text, relations, true)?;
                    out.push_str("</w:txbxContent></wps:txbx>");
                }
                let space = if s.body.is_empty() { "" } else { " " };
                put!(out, "<wps:bodyPr{space}{}>{}</wps:bodyPr></wps:wsp>", s.body, s.body_inner);
            }
            Shown::Group { x: cx, y: cy, width: cw, height: ch, members } => {
                let (tag, named) = if top {
                    ("wgp", String::new())
                } else {
                    ("grpSp", format!("<wpg:cNvPr id=\"{}\" name=\"{}\"/>", number(), escape(name)))
                };
                put!(
                    out,
                    "<wpg:{tag}>{named}<wpg:cNvGrpSpPr/><wpg:grpSpPr>{}<a:chOff x=\"{cx}\" y=\"{cy}\"/><a:chExt cx=\"{}\" cy=\"{}\"/></a:xfrm></wpg:grpSpPr>",
                    placed(0.0, (false, false)),
                    size(*cw),
                    size(*ch)
                );
                for m in members {
                    self.shown(out, &m.content, [m.x, m.y, m.width, m.height], &m.name, false, relations)?;
                }
                put!(out, "</wpg:{tag}>");
            }
        }
        Ok(())
    }

    fn table(&mut self, out: &mut String, t: &Table, relations: &mut Relations) -> Result<()> {
        if t.rows.iter().all(|r| r.cells.is_empty()) {
            return Ok(());
        }
        out.push_str("<w:tbl><w:tblPr>");
        if let Some(style) = &t.style {
            put!(out, "<w:tblStyle w:val=\"{}\"/>", escape(style));
        }
        if let Some(p) = &t.place {
            let [l, r, top, b] = p.distance.map(|v| v.clamp(0, FAR));
            put!(
                out,
                "<w:tblpPr w:leftFromText=\"{l}\" w:rightFromText=\"{r}\" w:topFromText=\"{top}\" w:bottomFromText=\"{b}\" w:vertAnchor=\"{}\" w:horzAnchor=\"{}\"",
                p.v_anchor, p.h_anchor
            );
            for (name, align, at) in [("X", p.x_align, p.x), ("Y", p.y_align, p.y)] {
                match align {
                    Some(v) => {
                        put!(out, " w:tblp{name}Spec=\"{v}\"");
                    }
                    None => {
                        put!(out, " w:tblp{name}=\"{}\"", far(at));
                    }
                }
            }
            out.push_str("/>");
        }
        if t.rtl {
            out.push_str("<w:bidiVisual/>");
        }
        width(out, "tblW", t.width.unwrap_or(Width::Auto));
        if let Some(v) = t.align {
            put!(out, "<w:jc w:val=\"{v}\"/>");
        }
        if let Some(v) = t.spacing {
            put!(out, "<w:tblCellSpacing w:w=\"{}\" w:type=\"dxa\"/>", v.clamp(0, FAR));
        }
        if let Some(v) = t.indent {
            put!(out, "<w:tblInd w:w=\"{}\" w:type=\"dxa\"/>", far(v));
        }
        let mut inner = String::new();
        sides(&mut inner, &t.borders, border);
        border(&mut inner, "insideH", &t.inside_h);
        border(&mut inner, "insideV", &t.inside_v);
        wrapped(out, "tblBorders", &inner);
        if t.fixed {
            out.push_str("<w:tblLayout w:type=\"fixed\"/>");
        }
        padding(out, "tblCellMar", &t.padding);
        out.push_str("</w:tblPr><w:tblGrid>");
        for w in &t.grid {
            put!(out, "<w:gridCol w:w=\"{}\"/>", w.clamp(&0, &FAR));
        }
        out.push_str("</w:tblGrid>");
        for r in t.rows.iter().filter(|r| !r.cells.is_empty()) {
            self.row(out, r, relations)?;
        }
        out.push_str("</w:tbl>");
        Ok(())
    }

    fn row(&mut self, out: &mut String, r: &Row, relations: &mut Relations) -> Result<()> {
        let mut inner = String::new();
        for (tag, v) in [("gridBefore", r.before), ("gridAfter", r.after)] {
            if v > 0 {
                put!(inner, "<w:{tag} w:val=\"{v}\"/>");
            }
        }
        if r.cant_split {
            inner.push_str("<w:cantSplit/>");
        }
        if let Some(h) = r.height {
            put!(inner, "<w:trHeight w:val=\"{}\" w:hRule=\"{}\"/>", h.clamp(0, FAR), if r.exact_height { "exact" } else { "atLeast" });
        }
        if r.header {
            inner.push_str("<w:tblHeader/>");
        }
        for (tag, c) in [("ins", &r.inserted), ("del", &r.deleted)] {
            if let Some(c) = c {
                inner.push_str(&self.change(tag, c));
                inner.push_str("/>");
            }
        }
        out.push_str("<w:tr>");
        wrapped(out, "trPr", &inner);
        for c in &r.cells {
            out.push_str("<w:tc>");
            inner.clear();
            if let Some(w) = c.width {
                width(&mut inner, "tcW", w);
            }
            if c.span > 1 {
                put!(inner, "<w:gridSpan w:val=\"{}\"/>", c.span);
            }
            match c.down {
                Merge::No => {}
                Merge::Start => inner.push_str("<w:vMerge w:val=\"restart\"/>"),
                Merge::Continue => inner.push_str("<w:vMerge/>"),
            }
            let mut lines = String::new();
            sides(&mut lines, &c.borders, border);
            border(&mut lines, "tl2br", &c.diagonal_down);
            border(&mut lines, "tr2bl", &c.diagonal_up);
            wrapped(&mut inner, "tcBorders", &lines);
            shade(&mut inner, &c.shade);
            if c.no_wrap {
                inner.push_str("<w:noWrap/>");
            }
            padding(&mut inner, "tcMar", &c.padding);
            if let Some(v) = c.direction {
                put!(inner, "<w:textDirection w:val=\"{v}\"/>");
            }
            if let Some(v) = c.align {
                put!(inner, "<w:vAlign w:val=\"{v}\"/>");
            }
            wrapped(out, "tcPr", &inner);
            self.blocks(out, &c.blocks, relations, true)?;
            out.push_str("</w:tc>");
        }
        out.push_str("</w:tr>");
        Ok(())
    }

    fn section(&mut self, out: &mut String, s: &Section, relations: &mut Relations) -> Result<()> {
        out.push_str("<w:sectPr>");
        for (tag, short, all) in [("header", "hdr", &s.headers), ("footer", "ftr", &s.footers)] {
            for (which, blocks) in all {
                self.headers += 1;
                let file = format!("{tag}{}.xml", self.headers);
                let mut own = Relations::default();
                let mut xml = format!("<w:{short} {NAMESPACES}>");
                self.blocks(&mut xml, blocks, &mut own, true)?;
                put!(xml, "</w:{short}>");
                self.package.part(&format!("word/{file}"), &format!("{TYPE}{tag}"), &xml, &own)?;
                let which = match which {
                    Which::Default => "default",
                    Which::First => "first",
                    Which::Even => "even",
                };
                put!(out, "<w:{tag}Reference w:type=\"{which}\" r:id=\"{}\"/>", relations.to(tag, &file));
            }
        }
        put!(out, "<w:type w:val=\"{}\"/>", s.start);
        let landscape = if s.landscape { " w:orient=\"landscape\"" } else { "" };
        put!(out, "<w:pgSz w:w=\"{}\" w:h=\"{}\"{landscape}/>", s.width.clamp(144, FAR), s.height.clamp(144, FAR));
        let side = |v: i32| v.clamp(0, FAR);
        put!(
            out,
            "<w:pgMar w:top=\"{}\" w:right=\"{}\" w:bottom=\"{}\" w:left=\"{}\" w:header=\"{}\" w:footer=\"{}\" w:gutter=\"{}\"/>",
            far(s.top),
            side(s.right),
            far(s.bottom),
            side(s.left),
            side(s.header),
            side(s.footer),
            side(s.gutter)
        );
        let mut inner = String::new();
        sides(&mut inner, &s.borders, border);
        if !inner.is_empty() {
            let from = if s.borders_from_page { " w:offsetFrom=\"page\"" } else { "" };
            put!(out, "<w:pgBorders{from}>{inner}</w:pgBorders>");
        }
        if let Some((by, start, distance, restart)) = s.line_numbers {
            put!(out, "<w:lnNumType w:countBy=\"{by}\" w:start=\"{start}\" w:distance=\"{}\" w:restart=\"{restart}\"/>", side(distance));
        }
        if s.page_start.is_some() || s.page_format.is_some() {
            out.push_str("<w:pgNumType");
            if let Some(v) = s.page_format {
                put!(out, " w:fmt=\"{v}\"");
            }
            if let Some(v) = s.page_start {
                put!(out, " w:start=\"{v}\"");
            }
            out.push_str("/>");
        }
        let line = if s.column_line { " w:sep=\"1\"" } else { "" };
        if s.column_widths.is_empty() {
            let count = if s.columns > 1 { format!(" w:num=\"{}\"", s.columns.min(45)) } else { String::new() };
            put!(out, "<w:cols{count}{line} w:space=\"{}\"/>", side(s.column_gap));
        } else {
            put!(out, "<w:cols w:num=\"{}\"{line} w:equalWidth=\"0\">", s.column_widths.len().min(45));
            for (w, gap) in s.column_widths.iter().take(45) {
                put!(out, "<w:col w:w=\"{}\" w:space=\"{}\"/>", side(*w), side(*gap));
            }
            out.push_str("</w:cols>");
        }
        if let Some(v) = s.vertical {
            put!(out, "<w:vAlign w:val=\"{v}\"/>");
        }
        if s.title_page {
            out.push_str("<w:titlePg/>");
        }
        if let Some(v) = s.direction {
            put!(out, "<w:textDirection w:val=\"{v}\"/>");
        }
        if s.rtl {
            out.push_str("<w:bidi/>");
        }
        if let Some((kind, pitch)) = s.grid {
            put!(out, "<w:docGrid w:type=\"{kind}\" w:linePitch=\"{pitch}\"/>");
        }
        out.push_str("</w:sectPr>");
        Ok(())
    }

    fn notes(&mut self, tag: &'static str, notes: &[Note], main: &mut Relations) -> Result<()> {
        if notes.is_empty() {
            return Ok(());
        }
        let kind = if tag == "footnote" { "footnotes" } else { "endnotes" };
        let mut xml = format!(
            "<w:{kind} {NAMESPACES}><w:{tag} w:type=\"separator\" w:id=\"-1\"><w:p><w:r><w:separator/></w:r></w:p></w:{tag}>\
             <w:{tag} w:type=\"continuationSeparator\" w:id=\"0\"><w:p><w:r><w:continuationSeparator/></w:r></w:p></w:{tag}>"
        );
        let mut own = Relations::default();
        for (i, n) in notes.iter().enumerate() {
            put!(xml, "<w:{tag} w:id=\"{}\">", i + 1);
            self.blocks(&mut xml, &n.blocks, &mut own, true)?;
            put!(xml, "</w:{tag}>");
        }
        put!(xml, "</w:{kind}>");
        main.to(kind, if tag == "footnote" { "footnotes.xml" } else { "endnotes.xml" });
        self.package.part(&format!("word/{kind}.xml"), &format!("{TYPE}{kind}"), &xml, &own)
    }

    fn comments(&mut self, comments: &[Comment], main: &mut Relations) -> Result<()> {
        if comments.is_empty() {
            return Ok(());
        }
        let mut xml = format!("<w:comments {NAMESPACES}>");
        let mut own = Relations::default();
        for (i, c) in comments.iter().enumerate() {
            let date = c.date.as_ref().map(|d| format!(" w:date=\"{}\"", escape(d))).unwrap_or_default();
            put!(xml, "<w:comment w:id=\"{i}\" w:author=\"{}\"{date} w:initials=\"{}\">", escape(&c.author), escape(&c.initials));
            self.blocks(&mut xml, &c.blocks, &mut own, true)?;
            xml.push_str("</w:comment>");
        }
        xml.push_str("</w:comments>");
        main.to("comments", "comments.xml");
        self.package.part("word/comments.xml", &format!("{TYPE}comments"), &xml, &own)
    }
}

/// A drawing's side, which can't be nothing.
fn size(v: i64) -> i64 {
    v.clamp(1, 27_273_042_316_900)
}

fn text_xml(text: &str, deleted: bool) -> String {
    let tag = if deleted { "delText" } else { "t" };
    let mut out = String::new();
    for part in text.split_inclusive(['\t', '\n', '\u{1E}', '\u{AD}']) {
        let (words, end) = match part.char_indices().next_back() {
            Some((at, '\t')) => (&part[..at], "<w:tab/>"),
            Some((at, '\n')) => (&part[..at], "<w:br/>"),
            Some((at, '\u{1E}')) => (&part[..at], "<w:noBreakHyphen/>"),
            Some((at, '\u{AD}')) => (&part[..at], "<w:softHyphen/>"),
            _ => (part, ""),
        };
        let words = escape(words);
        if !words.is_empty() {
            put!(out, "<w:{tag} xml:space=\"preserve\">{words}</w:{tag}>");
        }
        out.push_str(end);
    }
    out
}
