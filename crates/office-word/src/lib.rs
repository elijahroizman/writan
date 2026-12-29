//! The office compiler's Word layer: what only Word documents have, on top of `office-core`'s
//! paragraphs and tables.
//!
//! - **Styles**: what text really looks like once its style, the document defaults and its
//!   own formatting are put together ([`resolved_para`], [`resolved_run`]), and Word's
//!   built-in styles added when a document uses one it doesn't define.
//! - **Lists**: which list a paragraph is in, its label ([`list_labels`]), and new lists.
//! - **Sections**: page size, orientation, margins and columns ([`sections`]).
//! - **Headers, footers, footnotes, endnotes and comments**, as the core's blocks.
//! - **Tracked changes**: listing, accepting and rejecting them ([`revisions`]).
//!
//! Add [`Words`] to a compiler to have it read and write all this.

mod cells;
pub mod cite;
mod collate;
mod glossary;
pub mod numbering;
pub mod restriction;
pub mod revisions;
pub mod sections;
mod sources;
pub mod stories;
pub mod styles;
pub mod view;

use office_core::formats::docx::{default_styles, val};
use office_core::model::{Block, Body, Document, Inline, Kind, Origin, ParaProps, Paragraph, Run, RunProps};
use office_core::opc::{content_types::types, rels::kind, Package};
use office_core::xml::{ns, Element, Node, XmlDoc};
use office_core::{Layer, Result};

pub use numbering::{ListKind, Numbering};
pub use restriction::Restriction;
pub use revisions::{Revision, RevisionKind};
pub use sections::Section;
pub use stories::{Comment, Note, NoteKind, Story, StoryKind};
pub use styles::{Style, StyleKind, Styles};

/// The layer: add it to a [`office_core::Compiler`].
pub struct Words;

/// What the layer keeps on a document (in its extensions).
#[derive(Clone, Debug, Default)]
pub struct Word {
    pub styles: Styles,
    /// The style sheet with built-in styles added during editing.
    styles_xml: Option<XmlDoc>,
    pub numbering: Numbering,
    /// The numbering part as read, with any lists added since.
    numbering_xml: Option<XmlDoc>,
    numbering_changed: bool,
    pub headers: Vec<Story>,
    pub notes: Vec<Note>,
    pub comments: Vec<Comment>,
    /// The stories as read, to tell which changed.
    read: (Vec<Story>, Vec<Note>, Vec<Comment>),
    /// Edits are recorded as tracked changes (`w:trackRevisions` in the settings).
    track_revisions: bool,
    /// [`Word::track_revisions`] was changed, so the settings are written again.
    track_changed: bool,
    /// Pictures nothing shows any more are saved too: the document is shared, and another copy's undo can need them.
    pub(crate) keep_pictures: bool,
    /// What people may do with the document (`w:documentProtection`, see [`restriction`]).
    protection: Option<Element>,
    /// It was changed, so the settings are written again.
    protection_changed: bool,
    /// Even pages have headers and footers of their own, once that's changed here.
    pub(crate) even_headers: Option<bool>,
    /// The sources citations are made from (`b:Sources`), once they're changed here.
    pub(crate) sources: Option<Element>,
}

/// Where `w:trackRevisions` goes among the settings: before everything in the second list.
const SETTINGS_ORDER: &[&[&str]] = &[
    &["trackRevisions"],
    &[
        "doNotTrackMoves",
        "doNotTrackFormatting",
        "documentProtection",
        "autoFormatOverride",
        "styleLockTheme",
        "styleLockQFSet",
        "defaultTabStop",
        "autoHyphenation",
        "consecutiveHyphenLimit",
        "hyphenationZone",
        "doNotHyphenateCaps",
        "showEnvelope",
        "summaryLength",
        "clickAndTypeStyle",
        "defaultTableStyle",
        "evenAndOddHeaders",
        "bookFoldRevPrinting",
        "bookFoldPrinting",
        "bookFoldPrintingSheets",
        "drawingGridHorizontalSpacing",
        "drawingGridVerticalSpacing",
        "displayHorizontalDrawingGridEvery",
        "displayVerticalDrawingGridEvery",
        "doNotUseMarginsForDrawingGridOrigin",
        "drawingGridHorizontalOrigin",
        "drawingGridVerticalOrigin",
        "doNotShadeFormData",
        "noPunctuationKerning",
        "characterSpacingControl",
        "printTwoOnOne",
        "strictFirstAndLastChars",
        "noLineBreaksAfter",
        "noLineBreaksBefore",
        "savePreviewPicture",
        "doNotValidateAgainstSchema",
        "saveInvalidXml",
        "ignoreMixedContent",
        "alwaysShowPlaceholderText",
        "doNotDemarcateInvalidXml",
        "saveXmlDataOnly",
        "useXSLTWhenSaving",
        "saveThroughXslt",
        "showXMLTags",
        "alwaysMergeEmptyNamespace",
        "updateFields",
        "hdrShapeDefaults",
        "footnotePr",
        "endnotePr",
        "compat",
        "docVars",
        "rsids",
        "mathPr",
        "attachedSchema",
        "themeFontLang",
        "clrSchemeMapping",
        "doNotIncludeSubdocsInStats",
        "doNotAutoCompressPictures",
        "forceUpgrade",
        "captions",
        "readModeInkLockDown",
        "smartTagType",
        "schemaLibrary",
        "shapeDefaults",
        "doNotEmbedSmartTags",
        "decimalSymbol",
        "listSeparator",
    ],
];

impl Word {
    /// Whether edits are recorded as tracked changes: the document's own setting.
    pub fn track_revisions(&self) -> bool {
        self.track_revisions
    }

    pub fn set_track_revisions(&mut self, on: bool) {
        if self.track_revisions != on {
            self.track_revisions = on;
            self.track_changed = true;
        }
    }
}

const NUMBERING_TYPE: &str = "application/vnd.openxmlformats-officedocument.wordprocessingml.numbering+xml";

impl Layer for Words {
    fn name(&self) -> &'static str {
        "Word"
    }

    fn kinds(&self) -> &[Kind] {
        &[Kind::Word]
    }

    // before_write is the default no-op, so saving needn't copy the document for it.
    fn edits_before_write(&self, _: Kind) -> bool {
        false
    }

    fn after_read(&self, doc: &mut Document) -> Result<()> {
        let mut word = Word::default();
        if let Some(pkg) = &doc.package {
            let main = pkg.main_part()?;
            let part = |rel: &str| -> Result<Option<std::sync::Arc<XmlDoc>>> {
                match pkg.related(&main, rel)?.into_iter().next() {
                    Some((_, p)) if pkg.has(&p) => Ok(Some(pkg.xml_shared(&p)?)),
                    _ => Ok(None),
                }
            };
            word.styles = match part(kind::STYLES)? {
                Some(s) => Styles::parse(&s),
                None => Styles::parse(&default_styles()),
            };
            word.numbering_xml = part(kind::NUMBERING)?.map(|n| (*n).clone());
            word.numbering = word.numbering_xml.as_ref().map(Numbering::parse).unwrap_or_default();
            if let Some(settings) = part(kind::SETTINGS)? {
                word.track_revisions = settings.root.child(ns::W, "trackRevisions").is_some_and(on_off);
                word.protection = settings.root.child(ns::W, "documentProtection").cloned();
            }
        } else {
            word.styles = Styles::parse(&default_styles());
        }
        word.headers = stories::read_headers(doc)?;
        word.notes = stories::read_notes(doc)?;
        word.comments = stories::read_comments(doc)?;
        word.read = (word.headers.clone(), word.notes.clone(), word.comments.clone());
        doc.extensions.insert(word);
        Ok(())
    }

    fn write_parts(&self, doc: &Document, pkg: &mut Package, _to: Kind) -> Result<()> {
        let main = pkg.main_part()?;
        if let Some(sheet) = word(doc).and_then(|w| w.styles_xml.as_ref()) {
            let part = pkg.related(&main, kind::STYLES)?.into_iter().next().map(|(_, p)| p).unwrap_or_else(|| "word/styles.xml".into());
            pkg.put_xml(&part, sheet, types::DOCX_STYLES);
            pkg.relate(&main, kind::STYLES, &part)?;
        }
        // Built-in styles the document uses and its style sheet doesn't have.
        let used = used_styles(doc);
        // A file's style sheet was parsed on reading it; going back to the part (Word's runs to
        // hundreds of kilobytes) is only worth it when one of those is missing from it.
        let sheet_has = |id: &String| doc.package.is_some() && word(doc).is_some_and(|w| w.styles.get(id).is_some());
        let missing = used.iter().any(|id| !sheet_has(id) && styles::builtin(id).is_some());
        if let Some((_, part)) = pkg.related(&main, kind::STYLES)?.into_iter().next().filter(|_| missing) {
            let mut sheet = pkg.xml(&part)?;
            if styles::add_missing(&mut sheet, &used) {
                pkg.put_xml(&part, &sheet, types::DOCX_STYLES);
            }
        }
        if made_before_compat(pkg, &main)? {
            edit_settings(pkg, &main, &mut |settings| place_setting(settings, office_core::formats::docx::compat()))?;
        }
        let Some(word) = doc.extensions.get::<Word>() else { return Ok(()) };
        if word.numbering_changed {
            if let Some(xml) = &word.numbering_xml {
                let part = pkg
                    .related(&main, kind::NUMBERING)?
                    .into_iter()
                    .next()
                    .map(|(_, p)| p)
                    .unwrap_or_else(|| "word/numbering.xml".to_string());
                pkg.put_xml(&part, xml, NUMBERING_TYPE);
                pkg.relate(&main, kind::NUMBERING, &part)?;
            }
        }
        if word.track_changed {
            edit_settings(pkg, &main, &mut |settings| {
                settings.clear(ns::W, &["trackRevisions"]);
                if word.track_revisions {
                    settings.place(Element::new(ns::W, "trackRevisions"), SETTINGS_ORDER);
                }
            })?;
        }
        if word.protection_changed {
            edit_settings(pkg, &main, &mut |settings| {
                settings.clear(ns::W, &["documentProtection"]);
                if let Some(el) = &word.protection {
                    place_setting(settings, el.clone());
                }
            })?;
        }
        if let Some(on) = word.even_headers {
            edit_settings(pkg, &main, &mut |settings| {
                settings.clear(ns::W, &["evenAndOddHeaders"]);
                if on {
                    place_setting(settings, Element::new(ns::W, "evenAndOddHeaders"));
                }
            })?;
        }
        sources::write(doc, pkg)?;
        glossary::write(doc, pkg)?;
        // Word wants each revision element's id to be its own. Copies sharing a document can
        // happen on the same id, and text and links split one change in two elements.
        if !revisions::list(doc).is_empty() {
            let mut xml = pkg.xml(&main)?;
            if revisions::unique_ids(&mut xml.root) {
                let ty = pkg.content_type(&main).unwrap_or(types::DOCX_MAIN).to_string();
                pkg.put_xml(&main, &xml, &ty);
            }
        }
        stories::write_headers(doc, pkg, &word.headers, &word.read.0)?;
        stories::write_notes(doc, pkg, &word.notes, &word.read.1)?;
        stories::lower_note_ids(pkg)?;
        stories::write_comments(doc, pkg, &word.comments, &word.read.2)?;
        if !word.keep_pictures {
            let parts: Vec<String> =
                pkg.part_names().filter(|p| p.starts_with("word/") && p.ends_with(".xml")).map(str::to_string).collect();
            office_core::formats::pptx::drop_unused(pkg, &parts, added_picture)?;
        }
        Ok(())
    }
}

/// Whether a part is a picture put in for markup to show, which the part's name says: `picture`, and what's in it as a
/// number (`WordView::picture_part`).
fn added_picture(part: &str) -> bool {
    let hash = part.strip_prefix("word/media/picture").and_then(|f| f.split_once('.')).map(|(hash, _)| hash);
    hash.is_some_and(|h| (9..=16).contains(&h.len()) && h.bytes().all(|b| b.is_ascii_hexdigit()))
}

/// Whether Writan made the document before it said which Word a new one is for, so that Word opens it in Compatibility
/// Mode. Another app's file that doesn't say keeps the layout that gives it.
fn made_before_compat(pkg: &Package, main: &str) -> Result<bool> {
    // Office and most other apps say which app made a file, in here.
    if pkg.has("docProps/app.xml") {
        return Ok(false);
    }
    let part = |rel: &str| -> Result<Option<std::sync::Arc<XmlDoc>>> {
        let part = pkg.related(main, rel)?.into_iter().next().map(|(_, p)| p).filter(|p| pkg.has(p));
        part.map(|p| pkg.xml_shared(&p)).transpose()
    };
    if part(kind::SETTINGS)?.is_some_and(|s| s.root.child(ns::W, "compat").is_some()) {
        return Ok(false);
    }
    let defaults = |sheet: &XmlDoc| sheet.root.child(ns::W, "docDefaults").cloned();
    let own = defaults(&default_styles());
    Ok(part(kind::STYLES)?.and_then(|s| defaults(&s)).zip(own).is_some_and(|(a, b)| a.same_content(&b)))
}

/// Changes the document's settings, making the part if there's none.
pub(crate) fn edit_settings(pkg: &mut Package, main: &str, f: &mut dyn FnMut(&mut Element)) -> Result<()> {
    let part = pkg.related(main, kind::SETTINGS)?.into_iter().next().map(|(_, p)| p).filter(|p| pkg.has(p));
    let mut xml = match &part {
        Some(p) => pkg.xml(p)?,
        None => XmlDoc::new(Element::new(ns::W, "settings")),
    };
    f(&mut xml.root);
    let part = part.unwrap_or_else(|| "word/settings.xml".to_string());
    pkg.put_xml(&part, &xml, types::DOCX_SETTINGS);
    pkg.relate(main, kind::SETTINGS, &part)?;
    Ok(())
}

/// Puts a setting in its place among the others.
pub(crate) fn place_setting(settings: &mut Element, el: Element) {
    let names: Vec<&str> = SETTINGS_ORDER.concat();
    let at = names.iter().position(|n| *n == el.local).expect("a setting in the order");
    let name = [names[at]];
    settings.place(el, &[&names[..at], &name, &names[at + 1..]]);
}

/// An on/off setting: on unless its `w:val` says off.
fn on_off(el: &Element) -> bool {
    val(el).is_none_or(|v| !matches!(v, "0" | "false" | "off"))
}

/// The layer's data on a document, if it was read with the layer.
pub fn word(doc: &Document) -> Option<&Word> {
    doc.extensions.get::<Word>()
}

/// The layer's data on a document, made (with a new document's styles) if it has none.
pub fn word_mut(doc: &mut Document) -> &mut Word {
    if doc.extensions.get::<Word>().is_none() {
        doc.extensions.insert(Word { styles: Styles::parse(&default_styles()), ..Default::default() });
    }
    doc.extensions.get_mut::<Word>().unwrap()
}

pub(crate) fn ensure_style(doc: &mut Document, id: &str) -> bool {
    if word(doc).is_some_and(|w| w.styles.get(id).is_some()) || styles::builtin(id).is_none() {
        return false;
    }
    let mut sheet = take_style_sheet(doc);
    styles::add_missing(&mut sheet, &[id.to_string()]);
    set_style_sheet(doc, sheet);
    true
}

/// The style sheet as the file has it, or a new document's.
fn read_style_sheet(doc: &Document) -> std::sync::Arc<XmlDoc> {
    let read = || {
        let pkg = doc.package.as_ref()?;
        let (_, part) = pkg.related(&pkg.main_part().ok()?, kind::STYLES).ok()?.into_iter().next()?;
        pkg.xml_shared(&part).ok()
    };
    read().unwrap_or_else(|| default_styles().into())
}

/// The style sheet's markup, for what [`Styles`] doesn't read.
pub(crate) fn style_sheet(doc: &Document) -> XmlDoc {
    word(doc).and_then(|w| w.styles_xml.clone()).unwrap_or_else(|| (*read_style_sheet(doc)).clone())
}

/// The style sheet as it's now, for changing.
fn take_style_sheet(doc: &mut Document) -> XmlDoc {
    let edited = doc.extensions.get_mut::<Word>().and_then(|w| w.styles_xml.take());
    edited.unwrap_or_else(|| (*read_style_sheet(doc)).clone())
}

fn set_style_sheet(doc: &mut Document, sheet: XmlDoc) {
    let w = word_mut(doc);
    w.styles = Styles::parse(&sheet);
    w.styles_xml = Some(sheet);
}

fn style_place(sheet: &XmlDoc, id: &str) -> Option<usize> {
    sheet
        .root
        .children
        .iter()
        .position(|n| matches!(n, Node::Element(e) if e.is(ns::W, "style") && e.attr_ns(ns::W, "styleId") == Some(id)))
}

/// What a list's id starts with where styles' ids go too: `\0abstractNum:3` is a definition, `\0num:5`
/// a list that uses one. XML can't have the character, so no style has an id like it.
const LIST: char = '\0';

/// The setting that even pages have headers and footers of their own, which is changed as a style is.
pub(crate) const EVEN_HEADERS: &str = "\0setting:evenAndOddHeaders";

/// Whether they do.
pub(crate) fn even_headers(doc: &Document) -> bool {
    let read = || {
        let pkg = doc.package.as_ref()?;
        let (_, part) = pkg.related(&pkg.main_part().ok()?, kind::SETTINGS).ok()?.into_iter().next()?;
        pkg.xml_shared(&part).ok()?.root.child(ns::W, "evenAndOddHeaders").map(on_off)
    };
    word(doc).and_then(|w| w.even_headers).unwrap_or_else(|| read().unwrap_or(false))
}

/// What the document's last section goes by, which is changed as a style is too.
pub(crate) const SECTION: &str = "\0section:last";

/// The name of a list's element and its id, from an id as [`LIST`] says.
fn list_id(id: &str) -> Option<(&str, &str)> {
    id.strip_prefix(LIST)?.split_once(':')
}

/// The id a list's element goes by among the styles.
pub(crate) fn list_step_id(el: &Element) -> Option<String> {
    let id = el.attr_ns(ns::W, &format!("{}Id", el.local))?;
    Some(format!("{LIST}{}:{id}", el.local))
}

/// Whether `el` is the style or list `id` names.
pub(crate) fn is_named(el: &Element, id: &str) -> bool {
    match id {
        EVEN_HEADERS => return el.is(ns::W, "evenAndOddHeaders"),
        SECTION => return el.is(ns::W, "sectPr"),
        _ if id.starts_with(sources::SOURCE) => return sources::is_named(el, id),
        _ => {}
    }
    match list_id(id) {
        Some((local, _)) => el.is(ns::W, local) && list_step_id(el).as_deref() == Some(id),
        None => el.is(ns::W, "style") && el.attr_ns(ns::W, "styleId") == Some(id),
    }
}

/// The markup of a style, or of a list, and where it is among the others.
pub(crate) fn style_markup(doc: &Document, id: &str) -> Option<(usize, Element)> {
    let w = word(doc)?;
    match id {
        EVEN_HEADERS => return even_headers(doc).then(|| (0, Element::new(ns::W, "evenAndOddHeaders"))),
        SECTION => {
            let sect = doc.origin.get().and_then(|o| o.path(ns::W, &["body", "sectPr"])).cloned();
            return Some((0, styles::plain(sect.unwrap_or_else(|| Element::new(ns::W, "sectPr")))));
        }
        _ if id.starts_with(sources::SOURCE) => return sources::source_markup(doc, id),
        _ => {}
    }
    if list_id(id).is_some() {
        let mut all = w.numbering_xml.as_ref()?.root.children.iter().enumerate();
        return all.find_map(|(i, n)| if let Node::Element(e) = n { is_named(e, id).then(|| (i, styles::plain(e.clone()))) } else { None });
    }
    w.styles.get(id)?;
    let read = w.styles_xml.is_none().then(|| read_style_sheet(doc));
    let sheet = w.styles_xml.as_ref().or(read.as_deref())?;
    let at = style_place(sheet, id)?;
    if let Node::Element(e) = &sheet.root.children[at] {
        Some((at, styles::plain(e.clone())))
    } else {
        None
    }
}

/// What the document's defaults say of paragraphs.
pub(crate) fn para_defaults(doc: &Document) -> Option<Element> {
    let w = word(doc)?;
    let read = w.styles_xml.is_none().then(|| read_style_sheet(doc));
    w.styles_xml.as_ref().or(read.as_deref())?.root.path(ns::W, &["docDefaults", "pPrDefault", "pPr"]).cloned()
}

/// Puts a style in the style sheet as `markup` has it, or takes it out. A new one goes at `at`, or
/// at the end.
///
/// A list is only changed: [`add_list`] makes one, and nothing takes it out.
pub(crate) fn put_style(doc: &mut Document, id: &str, at: usize, markup: Option<&Element>) {
    match id {
        EVEN_HEADERS => {
            word_mut(doc).even_headers = Some(markup.is_some());
            return;
        }
        SECTION => {
            let mut o = doc.origin.get().cloned().filter(|o| o.is(ns::W, "document")).unwrap_or_else(|| Element::new(ns::W, "document"));
            if let Some(sect) = markup {
                *o.child_or_insert(ns::W, "body").child_or_insert(ns::W, "sectPr") = sect.clone();
            }
            doc.origin = Origin::new(o);
            return;
        }
        _ if id.starts_with(sources::SOURCE) => return sources::put_source(doc, id, at, markup),
        _ => {}
    }
    if list_id(id).is_some() {
        let (Some((at, _)), Some(to)) = (style_markup(doc, id), markup) else { return };
        let w = word_mut(doc);
        let Some(xml) = &mut w.numbering_xml else { return };
        xml.root.children[at] = Node::Element(to.clone());
        w.numbering = Numbering::parse(xml);
        w.numbering_changed = true;
        return;
    }
    let mut sheet = take_style_sheet(doc);
    let there = style_place(&sheet, id);
    let list = &mut sheet.root.children;
    match (there, markup) {
        (Some(i), Some(m)) => list[i] = Node::Element(m.clone()),
        (Some(i), None) => drop(list.remove(i)),
        (None, Some(m)) => list.insert(at.min(list.len()), Node::Element(m.clone())),
        (None, None) => {}
    }
    set_style_sheet(doc, sheet);
}

fn blocks(doc: &Document) -> &[Block] {
    match &doc.body {
        Body::Flow { blocks } => blocks,
        _ => &[],
    }
}

/// Every paragraph in the body, in reading order, tables included.
pub fn paragraphs(doc: &Document) -> Vec<&Paragraph> {
    fn walk<'a>(blocks: &'a [Block], out: &mut Vec<&'a Paragraph>) {
        for b in blocks {
            match b {
                Block::Paragraph(p) => out.push(p),
                Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).filter(|c| !c.covered).for_each(|c| walk(&c.blocks, out)),
                Block::Raw { .. } => {}
            }
        }
    }
    let mut out = Vec::new();
    walk(blocks(doc), &mut out);
    out
}

fn used_styles(doc: &Document) -> Vec<String> {
    let mut ids: Vec<String> = Vec::new();
    for p in paragraphs(doc) {
        ids.extend(p.props.style.clone());
        ids.extend(p.runs().filter_map(|r| r.props.style.clone()));
    }
    office_core::sort::sort_by(&mut ids, Ord::cmp);
    ids.dedup();
    ids
}

// ---- styles ----

/// A paragraph's formatting with its style and the document defaults filled in.
pub fn resolved_para(doc: &Document, p: &Paragraph) -> ParaProps {
    match word(doc) {
        Some(w) => w.styles.resolve_para(&p.props),
        None => p.props.clone(),
    }
}

/// A run's formatting as it shows (see [`Styles::resolve_run`]).
pub fn resolved_run(doc: &Document, p: &Paragraph, r: &Run) -> RunProps {
    match word(doc) {
        Some(w) => w.styles.resolve_run(&p.props, &r.props, doc.theme.as_ref()),
        None => r.props.clone(),
    }
}

/// Full Word run formatting, including outline, shadow, emboss, imprint and vanish.
pub fn resolved_word_run(doc: &Document, p: &Paragraph, r: &Run) -> styles::ResolvedRun {
    match word(doc) {
        Some(w) => {
            w.styles.resolve_run_with_toggles(&p.props, &r.props, r.origin.get().and_then(|o| o.child(ns::W, "rPr")), doc.theme.as_ref())
        }
        None => styles::ResolvedRun { props: r.props.clone(), ..Default::default() },
    }
}

// ---- lists ----

/// The list a paragraph is in and its level: its own `w:numPr`, or its style's.
pub fn list_of(doc: &Document, p: &Paragraph) -> Option<(String, u8)> {
    let own = p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "numPr", "numId"])).and_then(val).map(str::to_string);
    let style_num = || {
        let w = word(doc)?;
        let id = p.props.style.clone().or_else(|| w.styles.default_of(StyleKind::Paragraph).map(|s| s.id.clone()))?;
        w.styles.chain(&id).iter().rev().find_map(|s| s.num_id.clone())
    };
    let num = own.or_else(style_num)?;
    let level = p
        .props
        .level
        .or_else(|| {
            let w = word(doc)?;
            let style = p.props.style.as_deref().or_else(|| w.styles.default_of(StyleKind::Paragraph).map(|s| s.id.as_str()))?;
            let levels = w.numbering.levels(&num)?;
            // The level its style is numbered at, or the nearest style that one builds on.
            let level = |s: &Style| levels.iter().position(|l| l.paragraph_style.as_ref() == Some(&s.id)).map(|i| i as u8);
            w.styles.chain(style).into_iter().rev().find_map(|s| level(s).or(s.para.level))
        })
        .unwrap_or(0);
    Some((num, level))
}

/// Whether a paragraph has a tracked deletion on its mark, so it's joined to the next one once accepted.
pub(crate) fn mark_gone(p: &Paragraph) -> bool {
    let mark = p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "rPr"]));
    mark.is_some_and(|m| m.child(ns::W, "del").is_some() || m.child(ns::W, "moveFrom").is_some())
}

/// [`list_of`]'s answer as [`Numbering::labels`] and [`Numbering::places`] take it: a paragraph with a tracked
/// deletion on its mark has a number, but the ones after it are counted without it, as in Word.
pub(crate) fn counted(p: &Paragraph, list: Option<(String, u8)>) -> Option<(String, u8)> {
    list.map(|(num, level)| (num, if mark_gone(p) { level | numbering::GONE } else { level }))
}

/// Each body paragraph's list label ("1.", "a)", "•"), in [`paragraphs`] order; `None` for
/// paragraphs not in a list.
pub fn list_labels(doc: &Document) -> Vec<Option<String>> {
    let Some(w) = word(doc) else { return paragraphs(doc).iter().map(|_| None).collect() };
    w.numbering.labels(paragraphs(doc).into_iter().map(|p| counted(p, list_of(doc, p))).collect::<Vec<_>>())
}

/// Makes a new list and returns its id, for [`set_list`].
pub fn add_list(doc: &mut Document, kind: ListKind) -> String {
    add_list_from(doc, kind, None).1.to_string()
}

/// The same, with the first ids free from the ones in `from`; returns the definition's and the list's.
pub(crate) fn add_list_from(doc: &mut Document, kind: ListKind, from: Option<(u32, u32)>) -> (u32, u32) {
    let w = word_mut(doc);
    let xml = w.numbering_xml.get_or_insert_with(numbering::empty);
    let id = numbering::add_list(xml, kind, from);
    w.numbering = Numbering::parse(xml);
    w.numbering_changed = true;
    id
}

/// Adds a list or a picture for bullets as its markup has it, unless there's one by its id.
pub(crate) fn add_numbering(doc: &mut Document, el: Element) -> bool {
    let w = word_mut(doc);
    let xml = w.numbering_xml.get_or_insert_with(numbering::empty);
    if !numbering::add(xml, styles::plain(el)) {
        return false;
    }
    w.numbering = Numbering::parse(xml);
    w.numbering_changed = true;
    true
}

/// The part lists are in, or will be.
pub(crate) fn numbering_part(doc: &Document) -> String {
    let there = || {
        let pkg = doc.package.as_ref()?;
        Some(pkg.related(&pkg.main_part().ok()?, kind::NUMBERING).ok()?.into_iter().next()?.1)
    };
    there().unwrap_or_else(|| "word/numbering.xml".to_string())
}

/// Puts body block `index` (a paragraph) in list `num_id` at `level`, or takes it out of any
/// list for `None`.
pub fn set_list(doc: &mut Document, index: usize, list: Option<(&str, u8)>) {
    let base_style = list_paragraph_base(doc);
    let Body::Flow { blocks } = &mut doc.body else { return };
    let Some(Block::Paragraph(p)) = blocks.get_mut(index) else { return };
    set_paragraph_list(p, base_style, list);
}

/// [`set_list`] on a paragraph in the one cell of the table at `index`.
pub fn set_list_in_box(doc: &mut Document, index: usize, inside: usize, list: Option<(&str, u8)>) {
    let base_style = list_paragraph_base(doc);
    let Body::Flow { blocks } = &mut doc.body else { return };
    let Some(Block::Table(t)) = blocks.get_mut(index) else { return };
    let Some(Block::Paragraph(p)) = t.rows.first_mut().and_then(|r| r.cells.first_mut()).and_then(|c| c.blocks.get_mut(inside)) else {
        return;
    };
    set_paragraph_list(p, base_style, list);
}

/// The style a paragraph taken out of a list goes back to: what `ListParagraph` is based on.
pub(crate) fn list_paragraph_base(doc: &Document) -> Option<String> {
    word(doc).and_then(|w| w.styles.get("ListParagraph")).and_then(|s| s.based_on.clone())
}

/// [`set_list`] on a paragraph anywhere (in a table cell too), given [`list_paragraph_base`].
pub(crate) fn set_paragraph_list(p: &mut Paragraph, base_style: Option<String>, list: Option<(&str, u8)>) {
    let mut o = p.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "p"));
    let ppr = o.child_or_insert(ns::W, "pPr");
    ppr.remove_children(ns::W, "numPr");
    if let Some((num, level)) = list {
        let num_pr = Element::new(ns::W, "numPr")
            .with_child(Element::new(ns::W, "ilvl").with_attr(ns::W, "val", level.to_string()))
            .with_child(Element::new(ns::W, "numId").with_attr(ns::W, "val", num));
        ppr.place(num_pr, office_core::formats::docx::PPR);
        p.props.level = Some(level);
        if p.props.style.is_none() {
            p.props.style = Some("ListParagraph".into());
        }
    } else {
        ppr.place(
            Element::new(ns::W, "numPr").with_child(Element::new(ns::W, "numId").with_attr(ns::W, "val", "0")),
            office_core::formats::docx::PPR,
        );
        p.props.level = None;
        p.props.indent_start = None;
        p.props.indent_first_line = None;
        if p.props.style.as_deref() == Some("ListParagraph") {
            p.props.style = base_style;
        }
        if let Some(ind) = ppr.child_mut(ns::W, "ind") {
            for name in ["left", "start", "hanging", "firstLine", "leftChars", "startChars", "hangingChars", "firstLineChars"] {
                ind.remove_attr(ns::W, name);
            }
        }
    }
    // The core writes pPr from the origin, patching only what the model changes.
    p.origin = Origin::new(o);
}

// ---- sections ----

/// Where each section's properties are: a paragraph (by its index among the body's blocks)
/// or the end of the body.
pub(crate) fn section_places(doc: &Document) -> Vec<Option<usize>> {
    let mut out: Vec<Option<usize>> = blocks(doc)
        .iter()
        .enumerate()
        .filter(|(_, b)| matches!(b, Block::Paragraph(p) if p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "sectPr"])).is_some()))
        .map(|(i, _)| Some(i))
        .collect();
    out.push(None);
    out
}

/// The document's sections, first to last.
pub fn sections(doc: &Document) -> Vec<Section> {
    section_places(doc)
        .into_iter()
        .map(|place| {
            let sect = match place {
                Some(i) => match &blocks(doc)[i] {
                    Block::Paragraph(p) => p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "sectPr"])).cloned(),
                    _ => None,
                },
                None => doc.origin.get().and_then(|o| o.path(ns::W, &["body", "sectPr"])).cloned(),
            };
            sect.map(|s| Section::parse(&s)).unwrap_or_default()
        })
        .collect()
}

/// Changes section `index`'s page setup.
pub fn set_section(doc: &mut Document, index: usize, section: &Section) {
    let Some(place) = section_places(doc).get(index).copied() else { return };
    let patch = |root: &mut Element, path: &[&str]| {
        let mut el = root;
        for (i, name) in path.iter().enumerate() {
            if el.child(ns::W, name).is_none() && i + 1 == path.len() {
                el.push(Element::new(ns::W, name));
            }
            el = el.child_or_insert(ns::W, name);
        }
        section.patch(el);
    };
    match place {
        Some(i) => {
            let Body::Flow { blocks } = &mut doc.body else { return };
            if let Block::Paragraph(p) = &mut blocks[i] {
                let mut o = p.origin.get().cloned().unwrap();
                patch(&mut o, &["pPr", "sectPr"]);
                p.origin = Origin::new(o);
            }
        }
        None => {
            let mut o = doc.origin.get().cloned().filter(|o| o.is(ns::W, "document")).unwrap_or_else(|| Element::new(ns::W, "document"));
            patch(&mut o, &["body", "sectPr"]);
            doc.origin = Origin::new(o);
        }
    }
}

// ---- comments ----

fn raw(el: Element) -> Inline {
    Inline::Raw { xml: el }
}

/// Adds a comment on body block `index` (a paragraph) and returns its id. `date` is a W3C
/// date-time, or `None`.
pub fn add_comment(
    doc: &mut Document,
    index: usize,
    author: &str,
    initials: Option<&str>,
    date: Option<&str>,
    text: &str,
) -> Option<String> {
    let w = word_mut(doc);
    let id = (0..).map(|n: u32| n.to_string()).find(|id| !w.comments.iter().any(|c| &c.id == id)).unwrap();
    let Body::Flow { blocks } = &mut doc.body else { return None };
    let Some(Block::Paragraph(p)) = blocks.get_mut(index) else { return None };
    let marker = |local: &str| Element::new(ns::W, local).with_attr(ns::W, "id", &id);
    p.content.insert(0, raw(marker("commentRangeStart")));
    p.content.push(raw(marker("commentRangeEnd")));
    p.content.push(raw(Element::new(ns::W, "r")
        .with_child(Element::new(ns::W, "rPr").with_child(Element::new(ns::W, "rStyle").with_attr(ns::W, "val", "CommentReference")))
        .with_child(marker("commentReference"))));
    word_mut(doc).comments.push(Comment {
        id: id.clone(),
        author: author.to_string(),
        initials: initials.map(str::to_string),
        date: date.map(str::to_string),
        blocks: vec![Block::Paragraph(Paragraph::text(text))],
    });
    Some(id)
}

// ---- tracked changes ----

/// The tracked changes in the body.
pub fn revisions(doc: &Document) -> Vec<Revision> {
    revisions::list(doc)
}

/// Accepts every tracked change in the body; returns how many there were.
pub fn accept_all(doc: &mut Document) -> Result<usize> {
    revisions::resolve_all(doc, true)
}

/// Rejects every tracked change in the body; returns how many there were.
pub fn reject_all(doc: &mut Document) -> Result<usize> {
    revisions::resolve_all(doc, false)
}

#[cfg(test)]
mod tests;
