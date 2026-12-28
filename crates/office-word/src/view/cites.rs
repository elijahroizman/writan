//! Citations and bibliographies: `CITATION` fields in the text, and the list made of a document's sources
//! (`BIBLIOGRAPHY`). cite/ works out what they say, and sources.rs keeps what they're made from.
//!
//! toc.rs finds a bibliography among the tables of contents, and updates it with them.

use std::collections::BTreeMap;

use office_core::formats::docx::read_run_props;
use office_core::model::{Inline, Paragraph};
use office_core::xml::{ns, word_markup, Element, Node};
use office_engine::measure::Measurer;
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;
use serde::{Deserialize, Serialize};

use super::fields::{self, fields, tokens, Field, FieldsUpdated};
use super::toc::{el, shown_at, tables, words, Span};
use super::{StoryId, WordView};
use crate::cite::{Cited, Listed, Names, Person, Rich, Source, Style, BOLD, ITALIC, STYLES, UNDERLINE};
use crate::sources::{self, SOURCE};

/// A source a citation cites, and how.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CitedDraft {
    pub tag: String,
    pub pages: String,
    pub volume: String,
    /// Text before and after it.
    pub prefix: String,
    pub suffix: String,
    pub no_author: bool,
    pub no_year: bool,
    pub no_title: bool,
}

/// A source as the app has it. Without a tag, it's a new one.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct SourceDraft {
    pub tag: String,
    pub kind: String,
    /// By Word's names for them.
    pub fields: BTreeMap<String, String>,
    pub names: BTreeMap<String, NamesDraft>,
}

/// People, each with a last, first and middle name, or an organization.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(untagged)]
pub enum NamesDraft {
    People(Vec<[String; 3]>),
    Group(String),
}

/// The kinds of source Word has.
const KINDS: [&str; 17] = [
    "Book",
    "BookSection",
    "JournalArticle",
    "ArticleInAPeriodical",
    "ConferenceProceedings",
    "Report",
    "InternetSite",
    "DocumentFromInternetSite",
    "ElectronicSource",
    "Art",
    "SoundRecording",
    "Performance",
    "Film",
    "Interview",
    "Patent",
    "Case",
    "Misc",
];

/// A `CITATION` field.
struct Citation {
    cited: Vec<CitedDraft>,
    /// The language it's written for (`\l`).
    language: Option<String>,
}

impl Citation {
    /// `None` for another field.
    fn parse(instr: &str) -> Option<Citation> {
        let mut words = tokens(instr).into_iter();
        if !words.next()?.eq_ignore_ascii_case("CITATION") {
            return None;
        }
        let of = |tag: String| CitedDraft { tag, ..Default::default() };
        let mut out = Citation { cited: vec![of(words.next()?)], language: None };
        while let Some(switch) = words.next() {
            let last = out.cited.last_mut()?;
            match switch.to_ascii_lowercase().as_str() {
                "\\m" => out.cited.push(of(words.next()?)),
                "\\l" => out.language = words.next(),
                "\\p" => last.pages = words.next()?,
                "\\v" => last.volume = words.next()?,
                "\\f" => last.prefix = words.next()?,
                "\\s" => last.suffix = words.next()?,
                "\\n" => last.no_author = true,
                "\\y" => last.no_year = true,
                "\\t" => last.no_title = true,
                _ => {}
            }
        }
        Some(out)
    }

    fn instruction(&self) -> String {
        let quoted = |s: &str| {
            let s = s.replace(['"', '\\'], "");
            if s.contains(char::is_whitespace) {
                format!("\"{s}\"")
            } else {
                s
            }
        };
        let mut out = String::from(" CITATION ");
        for (i, c) in self.cited.iter().enumerate() {
            out.push_str(&format!("{}{} ", if i > 0 { "\\m " } else { "" }, c.tag));
            for (switch, value) in [("p", &c.pages), ("v", &c.volume), ("f", &c.prefix), ("s", &c.suffix)] {
                let value = quoted(value);
                if !value.trim_matches(['"', ' ']).is_empty() {
                    out.push_str(&format!("\\{switch} {value} "));
                }
            }
            for (switch, on) in [("n", c.no_author), ("y", c.no_year), ("t", c.no_title)] {
                out.push_str(&if on { format!("\\{switch} ") } else { String::new() });
            }
            if let Some(language) = self.language.as_ref().filter(|_| i == 0) {
                out.push_str(&format!("\\l {language} "));
            }
        }
        out
    }
}

fn cited(c: &CitedDraft) -> Cited<'_> {
    Cited {
        tag: &c.tag,
        pages: &c.pages,
        volume: &c.volume,
        prefix: &c.prefix,
        suffix: &c.suffix,
        no_author: c.no_author,
        no_year: c.no_year,
        no_title: c.no_title,
    }
}

/// Text as runs of markup, its line breaks as Word marks them.
fn runs(said: &Rich) -> Vec<Element> {
    let mut out = Vec::new();
    for (part, look) in &said.0 {
        let mut props = el("rPr", &[]);
        for (on, names) in [(BOLD, ["b", "bCs"]), (ITALIC, ["i", "iCs"])] {
            if look & on != 0 {
                names.into_iter().for_each(|n| _ = props.push(el(n, &[])));
            }
        }
        props.push(el("noProof", &[]));
        if look & UNDERLINE != 0 {
            props.push(el("u", &[("val", "single")]));
        }
        super::toc::says(&props, part, &mut out);
    }
    out
}

/// What some markup says and how, paragraph by paragraph, to tell whether it's what it should be.
fn gist(e: &Element, out: &mut Vec<Vec<(u8, String)>>) {
    if e.is(ns::W, "p") {
        out.push(Vec::new());
    }
    if e.is(ns::W, "r") {
        let props = e.child(ns::W, "rPr").map(read_run_props).unwrap_or_default();
        let on = |b: Option<bool>, flag: u8| if b == Some(true) { flag } else { 0 };
        let look = on(props.bold, BOLD) | on(props.italic, ITALIC) | on(props.underline.as_deref().map(|u| u != "none"), UNDERLINE);
        let said: String = e
            .elements()
            .map(|c| match c.local.as_str() {
                "t" => c.text(),
                "br" => "\n".into(),
                "tab" => "\t".into(),
                "noBreakHyphen" => "\u{2011}".into(),
                _ => String::new(),
            })
            .collect();
        let Some(p) = out.last_mut().filter(|_| !said.is_empty()) else { return };
        match p.last_mut() {
            Some((last, text)) if *last == look => text.push_str(&said),
            _ => p.push((look, said)),
        }
        return;
    }
    e.elements().filter(|c| !c.is(ns::W, "pPr")).for_each(|c| gist(c, out));
}

impl WordView {
    // ---- citations ----

    /// Every citation that can be changed, and where it counts as being in the text.
    fn citation_sites(&mut self) -> Vec<(StoryId, Path, usize, Citation)> {
        let mut out = Vec::new();
        let was = self.story;
        for story in self.field_stories() {
            if !self.go_to(story) {
                continue;
            }
            fields::each_para(self.blocks(story), &mut Vec::new(), &mut |path, p| {
                if !p.content.iter().any(|i| matches!(i, Inline::Raw { .. })) {
                    return;
                }
                for (nth, field) in fields(p).iter().enumerate() {
                    if let Some(citation) = Citation::parse(&field.instr) {
                        let at = self.body_place(story, path, field.begin);
                        out.push((at, (story, path.clone(), nth, citation)));
                    }
                }
            });
        }
        self.go_to(was);
        // (One in a header comes after the text.)
        out.sort_by(|a, b| match (&a.0, &b.0) {
            (Some(a), Some(b)) => a.cmp(b),
            (a, b) => b.is_some().cmp(&a.is_some()),
        });
        out.into_iter().map(|(_, site)| site).collect()
    }

    /// The tags of all the sources that are cited, or would be if a tracked deletion is rejected.
    fn cited_tags(&self) -> Vec<String> {
        let mut out = Vec::new();
        let mut add = |p: &Paragraph| {
            let all = fields(p).into_iter().filter_map(|f| Citation::parse(&f.instr));
            let mut deleted = Vec::new();
            for i in &p.content {
                if let Inline::Raw { xml } = i {
                    deleted_code(xml, &mut deleted);
                }
            }
            let deleted = deleted.iter().filter_map(|code| Citation::parse(code));
            out.extend(all.chain(deleted).flat_map(|c| c.cited).map(|c| c.tag));
        };
        for story in self.stories() {
            fields::each_para(self.blocks(story), &mut Vec::new(), &mut |path, p| {
                add(p);
                for (_, blocks) in self.boxes_of(story, path, p, "instrText") {
                    fields::each_para(&blocks, &mut Vec::new(), &mut |_, q| add(q));
                }
            });
        }
        out
    }

    /// Writes the citations again, for the sources and style there are now. A bibliography comes with the tables.
    pub(super) fn update_citations(&mut self, out: &mut FieldsUpdated, kept: &mut (StoryId, Selection)) {
        let sites = self.citation_sites();
        let Some(style) = sources::style(&self.doc).filter(|_| !sites.is_empty()) else {
            out.skipped += sites.len();
            return;
        };
        let all = sources::sources(&self.doc);
        let order: Vec<String> = sites.iter().flat_map(|s| &s.3.cited).map(|c| c.tag.clone()).collect();
        // The last first: changing one leaves those before it where they are.
        for (story, path, nth, citation) in sites.iter().rev() {
            if !self.go_to(*story) {
                continue;
            }
            let Some(field) = pos::para(self.blocks(*story), path).and_then(|p| fields(p).into_iter().nth(*nth)) else { continue };
            if field.locked {
                continue;
            }
            // One to a source that isn't here, which is in a list of the person's own, keeps what it says.
            let known = citation.cited.iter().all(|c| all.iter().any(|s| s.tag.eq_ignore_ascii_case(&c.tag)));
            let (true, Some(old)) = (known, &field.text) else {
                out.skipped += 1;
                continue;
            };
            let new = style.citation(&all, &citation.cited.iter().map(cited).collect::<Vec<_>>(), &order).text();
            if new == *old {
                continue;
            }
            out.citations += 1;
            for s in self.set_result(*story, path, &field, &new) {
                if kept.0 == *story {
                    super::collab::map_pos(&mut kept.1.anchor, &s);
                    super::collab::map_pos(&mut kept.1.focus, &s);
                }
            }
        }
    }

    /// Everything that's made from the sources, after they changed.
    fn follow_sources(&mut self, host: &mut dyn Measurer) {
        let mut kept = (self.story, self.sel.clone());
        self.update_citations(&mut FieldsUpdated::default(), &mut kept);
        self.story = StoryId::Body;
        self.sel = if kept.0 == StoryId::Body { kept.1.clone() } else { Selection::caret(Pos::start()) };
        for nth in 0..tables(self.blocks(StoryId::Body)).len() {
            let all = tables(self.blocks(StoryId::Body));
            if all.get(nth).and_then(|t| t.lists.as_ref()).is_some_and(|l| l.bibliography) {
                self.rebuild_bibliography(nth);
            }
        }
        if kept.0 == StoryId::Body {
            kept.1 = self.sel.clone();
        }
        self.go_back(kept);
        self.layout(host);
    }

    /// The citation the caret is in, or right after.
    fn citation_here(&self) -> Option<(Field, Citation)> {
        let (from, to) = self.sel.ordered();
        let p = pos::para(self.blocks(self.story), &from.path).filter(|_| from.path == to.path)?;
        let found = fields(p).into_iter().rev().filter(|f| f.begin <= from.offset && to.offset <= f.end && f.alone(p));
        found.filter_map(|f| Some((Citation::parse(&f.instr)?, f))).map(|(c, f)| (f, c)).next()
    }

    /// Cites some sources at the caret, or with `change`, instead of the ones cited there. `new` is a source to add
    /// first, which the one without a tag is.
    pub(super) fn save_citation(
        &mut self,
        host: &mut dyn Measurer,
        draft: &[CitedDraft],
        new: Option<&SourceDraft>,
        style: Option<&Style>,
        change: bool,
    ) -> Option<()> {
        // All of it is checked before anything changes.
        let old = if change { Some(self.citation_here()?) } else { None };
        let style = style.or_else(|| sources::style(&self.doc))?;
        let new = match new {
            Some(new) => Some(self.source_of(new, None)?),
            None => None,
        };
        let all = sources::sources(&self.doc);
        let known = |c: &CitedDraft| if c.tag.is_empty() { new.is_some() } else { all.iter().any(|s| s.tag == c.tag) };
        if draft.is_empty() || !draft.iter().all(known) {
            return None;
        }
        self.cite_in(style);
        let mut draft = draft.to_vec();
        if let Some(new) = new {
            draft.iter_mut().filter(|c| c.tag.is_empty()).for_each(|c| c.tag.clone_from(&new.tag));
            self.put_source(&new);
        }
        let language = old.as_ref().map_or(Some("1033".into()), |(_, c)| c.language.clone());
        let citation = Citation { cited: draft, language };
        if let Some((field, _)) = old {
            let path = self.sel.focus.path.clone();
            self.sel = Selection { anchor: Pos::new(path.clone(), field.begin), focus: Pos::new(path, field.end) };
        }
        let at = self.sel.start().clone();
        let mut props = pos::para(self.blocks(self.story), &at.path).map(|p| text::typing_props(p, at.offset)).unwrap_or_default();
        props.style = None;
        let mut rpr = el("rPr", &[]);
        let theme = self.doc.theme.clone().unwrap_or_else(office_core::drawing::Theme::office);
        office_core::formats::docx::patch_run_props(&props, &mut rpr, &theme);
        let run = |child: Element| {
            let run = el("r", &[]);
            (if rpr.children.is_empty() { run } else { run.with_child(rpr.clone()) }).with_child(child)
        };
        let mark = |kind: &str| run(el("fldChar", &[("fldCharType", kind)]));
        let content = el("sdtContent", &[])
            .with_child(mark("begin"))
            .with_child(run(words("instrText", &citation.instruction())))
            .with_child(mark("separate"))
            .with_child(run(words("t", "()")))
            .with_child(mark("end"));
        let xml = el("sdt", &[]).with_child(el("sdtPr", &[]).with_child(el("citation", &[]))).with_child(content);
        self.put_inline(Paragraph { content: vec![Inline::Raw { xml }], ..Default::default() }, true);
        self.follow_sources(host);
        Some(())
    }

    pub(super) fn remove_citation(&mut self, host: &mut dyn Measurer) -> Option<()> {
        let (field, _) = self.citation_here()?;
        let path = self.sel.focus.path.clone();
        let sel = Selection { anchor: Pos::new(path.clone(), field.begin), focus: Pos::new(path, field.end) };
        let e = self.delete_sel(&sel);
        self.record(e.splices, e.selection, None);
        self.follow_sources(host);
        Some(())
    }

    // ---- sources ----

    /// A new source, or the one with the tag `change` as it's to be. `None` when it can't be one.
    fn source_of(&self, draft: &SourceDraft, change: Option<&str>) -> Option<Source> {
        let all = sources::sources(&self.doc);
        if !KINDS.contains(&draft.kind.as_str()) || change.is_some_and(|tag| !all.iter().any(|s| s.tag == tag)) {
            return None;
        }
        let person = |[last, first, middle]: &[String; 3]| {
            let of = |s: &String| s.trim().to_string();
            Person { last: of(last), first: of(first), middle: of(middle) }
        };
        let names = draft.names.iter().filter_map(|(role, names)| {
            let names = match names {
                NamesDraft::Group(name) => (!name.trim().is_empty()).then(|| Names::Group(name.trim().into())),
                NamesDraft::People(all) => {
                    let all: Vec<Person> = all.iter().map(person).filter(|p| *p != Person::default()).collect();
                    (!all.is_empty()).then_some(Names::People(all))
                }
            };
            Some((role.clone(), names?))
        });
        let mut source = Source { tag: String::new(), kind: draft.kind.clone(), fields: Default::default(), names: names.collect() };
        let fields = draft.fields.iter().map(|(name, v)| (name.clone(), v.trim().to_string()));
        source.fields = fields.filter(|(_, v)| !v.is_empty()).collect();
        if source.fields.is_empty() && source.names.is_empty() {
            return None;
        }
        let known = |name: &String| {
            let own = ["Tag", "SourceType", "Author"].contains(&name.as_str()) && source.fields.contains_key(name);
            !own && name.starts_with(|c: char| c.is_ascii_alphabetic()) && name.chars().all(|c| c.is_ascii_alphanumeric())
        };
        if !source.fields.keys().chain(source.names.keys()).all(known) {
            return None;
        }
        source.tag = change.map_or_else(|| new_tag(&source, &all, self.replica.is_some()), str::to_string);
        Some(source)
    }

    fn put_source(&mut self, source: &Source) {
        let id = format!("{SOURCE}{}", source.tag);
        let old = sources::source_markup(&self.doc, &id).map(|(_, e)| e);
        self.change_style(&id, Some(sources::write_source(source, old.as_ref())));
    }

    /// Has the list of sources say what style they're cited in, unless it does. (Word's older files for a style stay.)
    fn cite_in(&mut self, style: &Style) {
        let same = sources::style(&self.doc).is_some_and(|now| now.name == style.name);
        if !same || sources::source_markup(&self.doc, SOURCE).is_none() {
            self.change_style(SOURCE, Some(sources::styled(&self.doc, style)));
        }
    }

    pub(super) fn save_source(&mut self, host: &mut dyn Measurer, draft: &SourceDraft, change: Option<&str>) -> Option<()> {
        let source = self.source_of(draft, change)?;
        if let Some(style) = sources::style(&self.doc) {
            self.cite_in(style);
        }
        self.put_source(&source);
        self.follow_sources(host);
        Some(())
    }

    /// Takes a source out. One that's cited stays.
    pub(super) fn remove_source(&mut self, host: &mut dyn Measurer, tag: &str) -> Option<()> {
        let id = format!("{SOURCE}{tag}");
        sources::source_markup(&self.doc, &id)?;
        if self.cited_tags().iter().any(|t| t.eq_ignore_ascii_case(tag)) {
            return None;
        }
        self.change_style(&id, None);
        self.follow_sources(host);
        Some(())
    }

    /// Writes the citations and bibliography in another style.
    pub(super) fn set_cite_style(&mut self, host: &mut dyn Measurer, name: &str) -> Option<()> {
        let style = named(name)?;
        self.cite_in(style);
        self.follow_sources(host);
        Some(())
    }

    // ---- the bibliography ----

    /// The paragraphs of a bibliography, or the paragraph and table of one that's numbered.
    fn bibliography_markup(&mut self, style: &Style) -> Vec<Element> {
        let order: Vec<String> = self.citation_sites().into_iter().flat_map(|s| s.3.cited).map(|c| c.tag).collect();
        let id = self.style_named("bibliography", "Bibliography");
        let para = |said: &Rich, hanging: bool| {
            let mut ppr = el("pPr", &[]).with_child(el("pStyle", &[("val", &id)]));
            if hanging {
                ppr.push(el("ind", &[("left", "720"), ("hanging", "720")]));
            }
            ppr.push(el("rPr", &[]).with_child(el("noProof", &[])));
            runs(said).into_iter().fold(el("p", &[]).with_child(ppr), Element::with_child)
        };
        match style.bibliography(&sources::sources(&self.doc), &order) {
            Listed::Paragraphs { hanging, entries } => entries.iter().map(|e| para(e, hanging)).collect(),
            Listed::Table(rows) if rows.is_empty() => Vec::new(),
            Listed::Table(rows) => {
                // As Word has it, with a little space around each cell and as much of the width as the number needs.
                let table = word_markup(concat!(
                    r#"<w:tbl><w:tblPr><w:tblW w:w="5000" w:type="pct"/><w:tblCellSpacing w:w="15" w:type="dxa"/><w:tblCellMar>"#,
                    r#"<w:top w:w="15" w:type="dxa"/><w:left w:w="15" w:type="dxa"/><w:bottom w:w="15" w:type="dxa"/><w:right w:w="15" w:type="dxa"/>"#,
                    r#"</w:tblCellMar><w:tblLook w:val="04A0" w:firstRow="1" w:lastRow="0" w:firstColumn="1" w:lastColumn="0" w:noHBand="0" w:noVBand="1"/></w:tblPr>"#,
                    r#"<w:tblGrid><w:gridCol w:w="500"/><w:gridCol w:w="8850"/></w:tblGrid></w:tbl>"#,
                ));
                let row = |(number, entry): &(Rich, Rich)| {
                    let cell = |width: &str, kind: &str, said: &Rich| {
                        let props = el("tcPr", &[]).with_child(el("tcW", &[("w", width), ("type", kind)]));
                        el("tc", &[]).with_child(props).with_child(para(said, false))
                    };
                    let props = el("trPr", &[]).with_child(el("tblCellSpacing", &[("w", "15"), ("type", "dxa")]));
                    el("tr", &[]).with_child(props).with_child(cell("50", "pct", number)).with_child(cell("0", "auto", entry))
                };
                vec![rows.iter().map(row).fold(table, Element::with_child)]
            }
        }
    }

    /// Makes the body's `nth` table again, which is a bibliography. Says whether it changed, or `None` when its
    /// style isn't followed.
    pub(super) fn rebuild_bibliography(&mut self, nth: usize) -> Option<bool> {
        let toc = tables(self.blocks(StoryId::Body)).into_iter().nth(nth)?;
        let style = sources::style(&self.doc)?;
        let mut markup = self.table_markup(&toc)?;
        let Span { first, last, start, end, .. } = Span::find(&markup)?;
        let is_ppr = |n: &Node| matches!(n, Node::Element(e) if e.is(ns::W, "pPr"));
        let mut entries = self.bibliography_markup(style);
        if entries.is_empty() {
            let bold = el("rPr", &[]).with_child(el("b", &[])).with_child(el("bCs", &[])).with_child(el("noProof", &[]));
            let says = el("r", &[]).with_child(bold).with_child(words("t", "There are no sources in the current document."));
            entries.push(el("p", &[]).with_child(says));
        }
        let mut old = markup[first..=last].to_vec();
        old[last - first].children.truncate(end);
        old[0].children.drain(..start).for_each(drop);
        let said = |all: &[Element]| {
            let mut out = Vec::new();
            all.iter().for_each(|e| gist(e, &mut out));
            out.retain(|p| !p.is_empty());
            out
        };
        if said(&old) == said(&entries) {
            return Some(false);
        }
        let head: Vec<Node> = markup[first].children[..start].iter().filter(|n| !is_ppr(n)).cloned().collect();
        let tail: Vec<Node> = markup[last].children[end..].to_vec();
        let ends_section = markup[last].path(ns::W, &["pPr", "sectPr"]).is_some();
        let into = |p: &mut Element, nodes: Vec<Node>| {
            let at = p.children.iter().take_while(|n| is_ppr(n)).count();
            p.children.splice(at..at, nodes);
        };
        // The field starts in the first entry, or before the table. It ends in a paragraph of its own.
        if entries[0].is(ns::W, "p") {
            into(&mut entries[0], head);
        } else {
            let mut p = el("p", &[]);
            into(&mut p, head);
            entries.insert(0, p);
        }
        let mut p = if last > first || ends_section { markup[last].clone() } else { el("p", &[]) };
        p.children.retain(is_ppr);
        p.children.extend(tail);
        entries.push(p);
        markup.splice(first..=last, entries);
        self.put_table(&toc, markup);
        Some(true)
    }

    /// Puts a bibliography in at the caret, as Word's own are, under `title` if it has one.
    pub(super) fn add_bibliography(&mut self, host: &mut dyn Measurer, title: &str, style: Option<&str>) -> Option<()> {
        if self.story != StoryId::Body || (style.is_none() && sources::style(&self.doc).is_none()) {
            return None;
        }
        if let Some(style) = style {
            self.set_cite_style(host, style)?;
        }
        let list = word_markup(concat!(
            r#"<w:sdt><w:sdtPr><w:bibliography/></w:sdtPr><w:sdtContent>"#,
            r#"<w:p><w:r><w:fldChar w:fldCharType="begin"/></w:r><w:r><w:instrText xml:space="preserve"> BIBLIOGRAPHY </w:instrText></w:r>"#,
            r#"<w:r><w:fldChar w:fldCharType="separate"/></w:r></w:p><w:p><w:r><w:fldChar w:fldCharType="end"/></w:r></w:p></w:sdtContent></w:sdt>"#,
        ));
        let control = if title.trim().is_empty() {
            list
        } else {
            let heading = self.style_named("heading 1", "Heading1");
            let title = el("p", &[])
                .with_child(el("pPr", &[]).with_child(el("pStyle", &[("val", &heading)])))
                .with_child(el("r", &[]).with_child(words("t", title.trim())));
            let kind = word_markup(r#"<w:docPartObj><w:docPartGallery w:val="Bibliographies"/><w:docPartUnique/></w:docPartObj>"#);
            let content = el("sdtContent", &[]).with_child(title).with_child(list);
            el("sdt", &[]).with_child(el("sdtPr", &[]).with_child(kind)).with_child(content)
        };
        let mut blocks = self.read_markup(&Element::new(ns::W, "body").with_child(control))?;
        self.put_contents(host, &mut blocks, 1, |_, _| {});
        Some(())
    }

    /// Which of the body's tables is the bibliography the caret is in, or right after.
    pub(super) fn bibliography_here(&self) -> Option<usize> {
        let all = tables(self.blocks(StoryId::Body));
        let at = *self.sel.focus.path.0.first()? as usize;
        shown_at(&all, at).filter(|n| self.story == StoryId::Body && all[*n].lists.as_ref().is_some_and(|l| l.bibliography))
    }

    // ---- what there is ----

    /// The sources, how they're cited, and the citation the caret is in, for the app.
    pub(super) fn sources_said(&self) -> serde_json::Value {
        let all = sources::sources(&self.doc);
        let order = self.cited_tags();
        let style = sources::style(&self.doc);
        let listed = |s: &Source| style.unwrap_or(&STYLES[0]).entry(s).text().trim().to_string();
        let names = |s: &Source| -> BTreeMap<String, NamesDraft> {
            let of = |n: &Names| match n {
                Names::Group(name) => NamesDraft::Group(name.clone()),
                Names::People(all) => NamesDraft::People(all.iter().map(|p| [p.last.clone(), p.first.clone(), p.middle.clone()]).collect()),
            };
            s.names.iter().map(|(role, n)| (role.clone(), of(n))).collect()
        };
        let sources: Vec<_> = all
            .iter()
            .map(|s| {
                let cited = order.iter().any(|t| t.eq_ignore_ascii_case(&s.tag));
                let said = listed(s);
                serde_json::json!({ "tag": s.tag, "kind": s.kind, "fields": s.fields, "names": names(s), "cited": cited, "text": said })
            })
            .collect();
        // (With their tags as the sources have them: a field's can be written in other letters.)
        let cited = self.citation_here().map(|(_, mut c)| {
            for one in &mut c.cited {
                if let Some(s) = all.iter().find(|s| s.tag.eq_ignore_ascii_case(&one.tag)) {
                    one.tag.clone_from(&s.tag);
                }
            }
            c.cited
        });
        serde_json::json!({
            "sources": sources,
            "style": style.map(|s| s.name),
            "styles": STYLES.iter().map(|s| s.name).collect::<Vec<_>>(),
            "citation": cited,
            "bibliography": self.bibliography_here().is_some(),
        })
    }
}

/// One of Word's citation styles.
pub(super) fn named(style: &str) -> Option<&'static Style> {
    let all: &'static [Style] = &STYLES;
    all.iter().find(|s| s.name == style)
}

/// The codes of the fields that are deleted in some markup. One can be in several runs.
fn deleted_code(e: &Element, out: &mut Vec<String>) {
    for c in e.elements() {
        if c.is(ns::W, "fldChar") {
            out.push(String::new());
        } else if c.is(ns::W, "delInstrText") {
            if out.is_empty() {
                out.push(String::new());
            }
            out.iter_mut().next_back().into_iter().for_each(|code| code.push_str(&c.text()));
        } else {
            deleted_code(c, out);
        }
    }
}

/// A tag for a new source, as Word makes them: the start of a name and the end of a year, like `Bak10`. While
/// `shared`, it also says which source it is, since someone else can be adding another like it.
fn new_tag(s: &Source, all: &[Source], shared: bool) -> String {
    let name = s.names.values().find_map(|n| match n {
        Names::People(p) => p.first().map(|p| if p.last.is_empty() { p.first.as_str() } else { p.last.as_str() }),
        Names::Group(name) => Some(name.as_str()),
    });
    let name = name.or_else(|| s.fields.get("Title").map(String::as_str)).unwrap_or("Source");
    let start: String = name.chars().filter(|c| c.is_ascii_alphanumeric()).take(3).collect();
    let year: String = s.fields.get("Year").map(|y| y.chars().filter(char::is_ascii_digit).collect()).unwrap_or_default();
    let tag = format!("{}{}", if start.is_empty() { "Src" } else { &start }, &year[year.len().saturating_sub(2)..]);
    let all_of_it = format!("{}{:?}{:?}", s.kind, s.fields, s.names);
    let tag = if shared { format!("{tag}x{:04x}", super::drawing_edit::sum(all_of_it.as_bytes()) as u16) } else { tag };
    let taken = |t: &str| all.iter().any(|s| s.tag.eq_ignore_ascii_case(t));
    if !taken(&tag) {
        return tag;
    }
    (1..).map(|n| format!("{tag}{n}")).find(|t| !taken(t)).unwrap_or(tag)
}
