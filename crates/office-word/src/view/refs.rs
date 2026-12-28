//! Captions, cross-references, bookmarks and tables of figures: putting them in, changing them, taking them out,
//! and what there is to refer to. fields.rs works out what they say. The app loads this when it's asked for (see
//! [`super::on_demand`]).
//!
//! All of it is Word's own: a caption is a paragraph with a `SEQ` field in it, and a cross-reference is a `REF`,
//! `PAGEREF` or `NOTEREF` field that names a bookmark around what it's to (`_Ref` and a number).

use office_core::model::{Inline, Origin, ParaProps, Paragraph, Run, RunProps};
use office_core::xml::{ns, Element};
use office_engine::edit::{self, Edit};
use office_engine::measure::Measurer;
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;
use serde::{Deserialize, Serialize};

use super::box_text::BoxPlace;
use super::cites::{CitedDraft, SourceDraft};
use super::drawing_edit::DrawingId;
use super::fields::{self, chapter_field, fields, same_sequence, sequence, FieldsUpdated, Reference, Shows, Spot};
use super::index::{EntryAt, EntryDraft, IndexLook};
use super::para_make::ParaFormat;
use super::section_edit::ends_section;
use super::toc::{el, for_raw, next_free, shown_at, tables};
use super::{StoryId, WordView};
use crate::{word, NoteKind};

/// What stands between a caption's number and its text.
pub(super) const BETWEEN: &[char] = &[' ', '\u{a0}', '\t', ':', '.', ',', '-', '\u{2013}', '\u{2014}'];

/// Word's own labels.
const LABELS: [&str; 3] = ["Figure", "Table", "Equation"];

/// The most letters a bookmark's name has.
const MOST_NAME: usize = 40;

/// The numbers a caption can have, by Word's name for the format and by its field's.
const FORMATS: [(&str, &str); 5] =
    [("decimal", "ARABIC"), ("lowerLetter", "alphabetic"), ("upperLetter", "ALPHABETIC"), ("lowerRoman", "roman"), ("upperRoman", "ROMAN")];

/// A change to a document's references, as the app asks for it.
#[derive(Debug, Deserialize)]
#[serde(tag = "do", rename_all = "camelCase", rename_all_fields = "camelCase")]
pub enum RefDraft {
    /// A caption for what's selected, or with `change`, the caret's caption.
    Caption {
        label: String,
        #[serde(default)]
        text: String,
        /// Above what it's for, rather than below.
        #[serde(default)]
        above: bool,
        /// Only the number, without the label.
        #[serde(default)]
        bare: bool,
        /// How every caption with this label is numbered. Without it, as they are.
        numbers: Option<Numbers>,
        #[serde(default)]
        change: bool,
    },
    RemoveCaption,
    /// A cross-reference at the caret, or with `change`, in place of the one there.
    Reference {
        to: Target,
        #[serde(default)]
        part: Part,
        show: Shows,
        #[serde(default)]
        place: bool,
        #[serde(default)]
        link: bool,
        between: Option<String>,
        #[serde(default)]
        change: bool,
    },
    RemoveReference,
    /// A bookmark on what's selected. One of that name elsewhere moves here.
    Bookmark {
        name: String,
    },
    RemoveBookmark {
        name: String,
    },
    /// A table of the captions with a label, or with `change`, how the caret's is.
    Figures {
        label: String,
        #[serde(flatten)]
        look: FiguresLook,
        #[serde(default)]
        change: bool,
    },
    RemoveFigures,
    /// An entry for an index, at what's selected, and with `all`, at the first of it in every paragraph.
    IndexEntry {
        #[serde(flatten)]
        entry: EntryDraft,
        #[serde(default)]
        all: bool,
        /// One that's there, to change.
        change: Option<EntryAt>,
    },
    RemoveIndexEntry {
        entry: EntryAt,
    },
    /// An index, or with `change`, how the caret's is.
    Index {
        #[serde(flatten)]
        look: IndexLook,
        #[serde(default)]
        change: bool,
    },
    RemoveIndex,
    /// A citation at the caret, or with `change`, in place of the one there. `source` is one to add first, which the
    /// cited one without a tag is.
    Cite {
        cited: Vec<CitedDraft>,
        source: Option<SourceDraft>,
        /// The style to write them all in from now on.
        style: Option<String>,
        #[serde(default)]
        change: bool,
    },
    RemoveCitation,
    /// A source, or with `change`, how the one with that tag is.
    Source {
        source: SourceDraft,
        change: Option<String>,
    },
    RemoveSource {
        tag: String,
    },
    CiteStyle {
        name: String,
    },
    Bibliography {
        #[serde(default)]
        title: String,
        style: Option<String>,
    },
    RemoveBibliography,
}

/// How a label's captions are numbered.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Numbers {
    /// Word's name for it, like `decimal`.
    pub format: String,
    /// The level of heading whose number goes in front, and starts the count again.
    pub chapter: Option<u8>,
    /// What goes between the two.
    #[serde(default)]
    pub between: String,
}

impl PartialEq for Numbers {
    fn eq(&self, other: &Self) -> bool {
        // (Without a chapter there's nothing for what's between to be between.)
        self.format == other.format && self.chapter == other.chapter && (self.chapter.is_none() || self.between == other.between)
    }
}

impl Default for Numbers {
    fn default() -> Self {
        Numbers { format: "decimal".into(), chapter: None, between: "-".into() }
    }
}

/// What a cross-reference is to.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Target {
    /// A paragraph of the body, by its Word id.
    Para(String),
    /// Or by where it is.
    Path(Vec<u32>),
    /// A bookmark.
    Mark(String),
    Note(NoteKind, String),
    /// A paragraph in a text box: the box's own paragraph and place there, and the one in it.
    Boxed(Vec<u32>, [usize; 3], Vec<u32>),
}

/// Which part of a caption a cross-reference is to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum Part {
    #[default]
    Whole,
    /// The label and number.
    Label,
    Text,
}

/// How a table of figures looks.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct FiguresLook {
    /// The captions go without their label and number.
    pub bare: bool,
    pub links: bool,
    pub pages: bool,
    /// The page numbers are at the right margin.
    pub right: bool,
}

impl Default for FiguresLook {
    fn default() -> Self {
        FiguresLook { bare: false, links: true, pages: true, right: true }
    }
}

/// Something to refer to.
#[derive(Debug, Serialize)]
struct Item {
    to: Target,
    text: String,
    #[serde(skip_serializing_if = "Option::is_none")]
    number: Option<String>,
    /// Its paragraph in the body, for one that's one.
    #[serde(skip_serializing_if = "Option::is_none")]
    path: Option<Vec<u32>>,
}

/// A label, with how its captions are numbered.
#[derive(Debug, Serialize)]
struct Label {
    label: String,
    numbers: Numbers,
    captions: Vec<Item>,
}

/// What there is to refer to, and what the caret is in ([`WordView::references`]).
#[derive(Debug, Default, Serialize)]
#[serde(rename_all = "camelCase")]
struct References {
    labels: Vec<Label>,
    headings: Vec<Item>,
    numbered: Vec<Item>,
    bookmarks: Vec<Item>,
    footnotes: Vec<Item>,
    endnotes: Vec<Item>,
    /// What a caption would be for: `picture`, `table`, `equation`, or `null` for the text. Not there where none can go.
    #[serde(skip_serializing_if = "Option::is_none")]
    item: Option<Option<&'static str>>,
    caption: Option<serde_json::Value>,
    reference: Option<serde_json::Value>,
    figures: Option<serde_json::Value>,
    /// What's marked for an index, and which of it the caret is at.
    entries: Vec<EntryDraft>,
    entry: Option<usize>,
    index: Option<serde_json::Value>,
    /// The text that's selected.
    selected: String,
    /// The sources, and how they're cited.
    cites: serde_json::Value,
}

/// Where a caption's label, number and text are in its paragraph.
struct CaptionParts {
    /// The sequence that numbers it.
    name: String,
    label: String,
    /// Where the label starts, or the number for one without.
    from: u32,
    number: (u32, u32),
    text: u32,
    bare: bool,
    numbers: Numbers,
    /// It can be changed without what's around it.
    alone: bool,
}

fn caption_in(p: &Paragraph) -> Option<CaptionParts> {
    if !p.content.iter().any(|i| matches!(i, Inline::Raw { .. })) {
        return None;
    }
    let found = fields(p);
    let (at, seq) = found.iter().enumerate().find_map(|(i, f)| Some((i, sequence(&f.instr).filter(|s| !s.again)?)))?;
    let field = &found[at];
    let flat = text::flat(p).text;
    let before = at.checked_sub(1).map(|i| &found[i]).and_then(|f| Some((f, chapter_field(&f.instr)?)));
    let numbers = Numbers {
        format: seq.format.unwrap_or("decimal").into(),
        chapter: before.as_ref().map(|(_, level)| *level as u8),
        // (Both are in one place in a tracked change that holds them.)
        between: before
            .as_ref()
            .and_then(|(f, _)| flat.get(f.end as usize..field.begin as usize))
            .map_or("-".into(), |s| s.replace(text::OBJECT, "").replace('\u{2011}', "-")),
    };
    let alone = field.alone(p) && before.as_ref().is_none_or(|(f, _)| f.alone(p));
    let start = before.map_or(field.begin, |(f, _)| f.begin);
    // The label is what's right before the number, as the sequence is called.
    let label = seq.name.replace('_', " ");
    let ahead = flat[..start as usize].trim_end_matches([' ', '\u{a0}', text::OBJECT]);
    let same = ahead.len().checked_sub(label.len()).and_then(|i| ahead.get(i..)).filter(|s| s.to_lowercase() == label.to_lowercase());
    let from = same.map(|_| (ahead.len() - label.len()) as u32);
    let rest = &flat[field.end as usize..];
    let text = field.end
        + (rest.len() - rest.trim_start_matches(BETWEEN).trim_start_matches(text::OBJECT).trim_start_matches(BETWEEN).len()) as u32;
    Some(CaptionParts {
        label: same.map_or_else(|| label.clone(), str::to_string),
        name: seq.name,
        from: from.unwrap_or(start),
        number: (start, field.end),
        text,
        bare: from.is_none(),
        numbers,
        alone,
    })
}

/// What a stretch of a paragraph says, its tracked deletions left out.
fn says(p: &Paragraph, from: u32, to: u32) -> String {
    let mut content = text::slice(p, from.min(to), to);
    content.retain(|i| !matches!(i, Inline::Text(r) if r.tracked.deleted.is_some()));
    super::resolve::text_with_page_fields(&Paragraph { content, ..Default::default() }).replace(text::OBJECT, "").replace(['\n', '\t'], " ")
}

/// What a label is called in its field: a letter first, and no spaces.
fn sequence_name(label: &str) -> Option<String> {
    let name: String = label.trim().chars().map(|c| if c.is_alphanumeric() { c } else { '_' }).take(MOST_NAME).collect();
    name.starts_with(char::is_alphabetic).then_some(name)
}

fn plain(s: &str) -> Inline {
    Inline::Text(Run { text: s.into(), ..Default::default() })
}

impl WordView {
    /// Makes the change `draft` says, as one change. Says whether it could.
    pub(super) fn change_references(&mut self, host: &mut dyn Measurer, draft: &RefDraft) -> bool {
        self.pending = None;
        self.history.seal();
        self.layout(host);
        self.begin_group();
        let done = match draft {
            RefDraft::Caption { label, text, above, bare, numbers, change } => {
                self.save_caption(label, text, *above, *bare, numbers.as_ref(), *change)
            }
            RefDraft::RemoveCaption => self.remove_caption(),
            RefDraft::Reference { to, part, show, place, link, between, change } => {
                let want = Reference { shows: *show, place: *place, link: *link, between: between.clone(), ..Default::default() };
                self.save_reference(host, to, *part, want, *change)
            }
            RefDraft::RemoveReference => self.remove_reference(),
            RefDraft::Bookmark { name } => self.add_bookmark(name),
            RefDraft::RemoveBookmark { name } => self.take_bookmark(name),
            RefDraft::Figures { label, look, change } => self.save_figures(host, label, look, *change),
            RefDraft::RemoveFigures => self.figures_here().and_then(|nth| self.take_table(host, nth)),
            RefDraft::IndexEntry { entry, change: Some(at), .. } => self.change_entry(at, Some(entry)),
            RefDraft::IndexEntry { entry, all, change: None } => self.add_entry(entry, *all),
            RefDraft::RemoveIndexEntry { entry } => self.change_entry(entry, None),
            RefDraft::Index { look, change } => self.save_index(host, look, *change),
            RefDraft::Cite { cited, source, style, change } => {
                let named = style.as_ref().map(|s| super::cites::named(s));
                let known = !matches!(named, Some(None));
                known.then(|| self.save_citation(host, cited, source.as_ref(), named.flatten(), *change)).flatten()
            }
            RefDraft::RemoveCitation => self.remove_citation(host),
            RefDraft::Source { source, change } => self.save_source(host, source, change.as_deref()),
            RefDraft::RemoveSource { tag } => self.remove_source(host, tag),
            RefDraft::CiteStyle { name } => self.set_cite_style(host, name),
            RefDraft::Bibliography { title, style } => self.add_bibliography(host, title, style.as_deref()),
            RefDraft::RemoveBibliography => self.bibliography_here().and_then(|nth| self.take_table(host, nth)),
            RefDraft::RemoveIndex => self.index_here().and_then(|nth| self.take_table(host, nth)),
        };
        // Where the caret ends up, for redo.
        self.history.group_goes_to((self.story, self.sel.clone()));
        self.end_group();
        self.history.seal();
        self.stale = true;
        done.is_some()
    }

    fn take_table(&mut self, host: &mut dyn Measurer, nth: usize) -> Option<()> {
        let block = tables(self.blocks(StoryId::Body))[nth].block();
        self.remove_table(host, block).then_some(())
    }

    // ---- captions ----

    /// A field's inlines, to put in. A tracked one goes in whole, as someone's insertion holds it.
    fn field_inlines(&self, instr: &str, says: &str, props: &RunProps) -> Vec<Inline> {
        if !self.tracking() {
            return fields::written(instr, says, props).into();
        }
        let mut run = Element::new(ns::W, "r");
        if !props.is_empty() {
            let mut rpr = Element::new(ns::W, "rPr");
            let theme = self.doc.theme.clone().unwrap_or_else(office_core::drawing::Theme::office);
            office_core::formats::docx::patch_run_props(props, &mut rpr, &theme);
            run.push(rpr);
        }
        run.push(Element::new(ns::W, "t").with_attr(ns::XML, "space", "preserve").with_text(says));
        vec![Inline::Raw { xml: Element::new(ns::W, "fldSimple").with_attr(ns::W, "instr", instr).with_child(run) }]
    }

    /// A caption's number, still to be counted.
    fn number_inlines(&self, name: &str, numbers: &Numbers) -> Vec<Inline> {
        let format = FORMATS.iter().find(|(f, _)| *f == numbers.format).unwrap_or(&FORMATS[0]).1;
        let none = RunProps::default();
        let Some(level) = numbers.chapter.filter(|l| (1..=9).contains(l)) else {
            return self.field_inlines(&format!(" SEQ {name} \\* {format} "), "1", &none);
        };
        let mut out = self.field_inlines(&format!(" STYLEREF {level} \\s "), "0", &none);
        // (A hyphen that a line doesn't end at, as Word has it.)
        out.push(plain(&numbers.between.replace('-', "\u{2011}")));
        out.extend(self.field_inlines(&format!(" SEQ {name} \\* {format} \\s {level} "), "1", &none));
        out
    }

    /// A caption's label and number, and its text after them.
    fn caption_inlines(&self, label: &str, name: &str, bare: bool, numbers: &Numbers) -> Vec<Inline> {
        let mut out = if bare { Vec::new() } else { vec![plain(&format!("{} ", label.trim()))] };
        out.extend(self.number_inlines(name, numbers));
        out
    }

    /// Every caption in the body, and in the text boxes anchored there.
    fn captions(&self) -> Vec<(Spot, CaptionParts, Paragraph)> {
        let mut out = Vec::new();
        for (path, p, raw) in self.body_paras().0 {
            if raw {
                continue;
            }
            let own = |p: &Paragraph, spot: Spot| caption_in(p).map(|c| (spot, c, p.clone()));
            out.extend(own(p, Spot { boxed: None, path: path.clone() }));
            for (place, blocks) in self.boxes_of(StoryId::Body, &path, p, "instrText") {
                fields::each_para(&blocks, &mut Vec::new(), &mut |at, q| {
                    out.extend(own(q, Spot { boxed: Some(place.clone()), path: at.clone() }));
                });
            }
        }
        out
    }

    /// The caption the caret is in.
    fn caption_here(&self) -> Option<CaptionParts> {
        if !matches!(self.story, StoryId::Body | StoryId::Box(_)) {
            return None;
        }
        caption_in(pos::para(self.blocks(self.story), &self.sel.focus.path)?).filter(|c| c.alone)
    }

    /// What a caption put in now would be for, and the block that is.
    fn item_here(&self) -> (Path, Option<&'static str>) {
        let at = self.sel.start().path.clone();
        if self.selected_math().is_some() {
            (at, Some("equation"))
        } else if self.selected_image().is_some() || self.selected_drawing().is_some() {
            (at, Some("picture"))
        } else if let Some((table, ..)) = self.table_at_caret() {
            (table, Some("table"))
        } else {
            (at, None)
        }
    }

    fn save_caption(&mut self, label: &str, text: &str, above: bool, bare: bool, numbers: Option<&Numbers>, change: bool) -> Option<()> {
        if !matches!(self.story, StoryId::Body | StoryId::Box(_)) {
            return None;
        }
        let name = sequence_name(label)?;
        let others: Vec<CaptionParts> = self.captions().into_iter().map(|c| c.1).filter(|c| same_sequence(&c.name, &name)).collect();
        // One it has already keeps its own way of writing it.
        let name = others.first().map_or(name, |c| c.name.clone());
        let numbers = numbers.cloned().or_else(|| others.first().map(|c| c.numbers.clone())).unwrap_or_default();
        if change {
            self.change_caption(label, &name, text, bare, &numbers)?;
        } else {
            self.add_caption(label, &name, text, above, bare, &numbers);
        }
        self.count_captions(Some((&name, &numbers)));
        Some(())
    }

    /// Numbers all captions with a label alike, and counts them all again.
    fn count_captions(&mut self, alike: Option<(&str, &Numbers)>) {
        let mut kept = (self.story, self.sel.clone());
        if let Some((name, numbers)) = alike {
            for (spot, c, _) in self.captions().into_iter().rev() {
                if !same_sequence(&c.name, name) || c.numbers == *numbers || !c.alone || !self.go_in(&spot) {
                    continue;
                }
                let new = self.number_inlines(&c.name, numbers);
                let story = self.story;
                for s in self.swap(&spot.path, c.number, new) {
                    if kept.0 == story {
                        super::collab::map_pos(&mut kept.1.anchor, &s);
                        super::collab::map_pos(&mut kept.1.focus, &s);
                    }
                }
            }
        }
        // (A heading's number, which a caption can start with, is known once it's laid out.)
        self.update_captions(&mut FieldsUpdated::default(), &mut kept);
        self.go_back(kept);
    }

    /// Puts `new` in place of a stretch of a paragraph of the open story. The bookmarks in it stay around what's new.
    pub(super) fn swap(&mut self, path: &Path, (from, to): (u32, u32), new: Vec<Inline>) -> Vec<edit::Splice> {
        let mut content = new;
        // (Tracked, they stay where they are.)
        if !self.tracking() {
            if let Some(p) = pos::para(self.blocks(self.story), path) {
                let mark = |i: &Inline, local: &str| matches!(i, Inline::Raw { xml } if xml.is(ns::W, local));
                let had = text::slice(p, from, to);
                let of = |local: &str| had.iter().filter(|i| mark(i, local)).cloned().collect::<Vec<_>>();
                content.splice(0..0, of("bookmarkStart"));
                content.extend(of("bookmarkEnd"));
            }
        }
        let sel = Selection { anchor: Pos::new(path.clone(), from), focus: Pos::new(path.clone(), to) };
        self.sel = sel.clone();
        let e = self.replace_exactly(&sel, |root, at| {
            let (path, mut offset) = (at.focus.path.clone(), at.focus.offset);
            let splice = edit::change_para(root, &path, |p| {
                for inline in content {
                    let n = text::inline_len(&inline);
                    text::insert_inline(p, offset, inline);
                    offset += n;
                }
            });
            Edit { splices: splice.into_iter().collect(), selection: Some(Selection::caret(Pos::new(path, offset))) }
        });
        let made = e.splices.clone();
        self.record(e.splices, e.selection, None);
        made
    }

    /// What comes after a caption's number: text set apart from it, unless it starts with something that does so.
    fn after_number(text: &str) -> String {
        let text = text.trim_end().replace(['\n', '\r'], " ");
        match text.chars().next() {
            None => text,
            Some(c) if BETWEEN.contains(&c) => text,
            Some(_) => format!(" {text}"),
        }
    }

    fn add_caption(&mut self, label: &str, name: &str, text: &str, above: bool, bare: bool, numbers: &Numbers) {
        let style = self.style_named("caption", "Caption");
        let story = self.story;
        let (at, item) = self.item_here();
        let mut content = self.caption_inlines(label, name, bare, numbers);
        let after = Self::after_number(text);
        if !after.is_empty() {
            content.push(plain(&after));
        }
        let beside = pos::para(self.blocks(story), &at).cloned();
        let last = pos::blocks_at(self.blocks(story), at.container())
            .and_then(|b| b.get(at.block() as usize))
            .is_some_and(|b| ends_section(b).is_some());
        let empty = item.is_none() && beside.as_ref().is_some_and(|p| text::len(p) == 0);
        if empty || (last && !above) {
            // In the empty paragraph itself, or one made at the end of the section.
            let end = beside.as_ref().map_or(0, text::len);
            self.set_selection(Selection::caret(Pos::new(at.clone(), end)));
            if !empty {
                self.enter();
            }
            self.set_style(&style);
            self.put_inline(Paragraph { content, ..Default::default() }, true);
        } else {
            let mut p = Paragraph {
                props: ParaProps {
                    style: Some(style),
                    // In line with the picture.
                    align: beside.as_ref().filter(|_| item.is_some()).and_then(|p| p.props.align),
                    rtl: beside.as_ref().and_then(|p| p.props.rtl),
                    ..Default::default()
                },
                content,
                ..Default::default()
            };
            if above && item.is_some() {
                p.origin = Origin::new(el("p", &[]).with_child(el("pPr", &[]).with_child(el("keepNext", &[]))));
            }
            if self.tracking() {
                self.mark_new_paragraph(&mut p);
            }
            let to = at.sibling(at.block() + u32::from(!above));
            let caret = Selection::caret(Pos::new(to.clone(), text::len(&p)));
            let s = edit::replace(self.blocks_mut(story), to.container(), to.block(), 0, vec![office_core::model::Block::Paragraph(p)]);
            self.record(vec![s], Some(caret), None);
        }
        // A picture stays on the page its caption is on.
        if !above && matches!(item, Some("picture" | "equation")) {
            let caret = self.sel.clone();
            self.sel = Selection::caret(Pos::new(at, 0));
            self.set_para_format(&ParaFormat { keep_next: Some(true), ..Default::default() });
            self.sel = caret;
        }
    }

    fn change_caption(&mut self, label: &str, name: &str, text: &str, bare: bool, numbers: &Numbers) -> Option<()> {
        let c = self.caption_here()?;
        let path = self.sel.focus.path.clone();
        let p = pos::para(self.blocks(self.story), &path)?;
        let len = text::len(p);
        let was = says(p, c.number.1, len);
        let new = Self::after_number(text);
        // What's written there stays as it looks, unless it says something else.
        if was.trim_start_matches(BETWEEN).trim_end() != new.trim_start_matches(BETWEEN) {
            // (As it was set apart from the number before.)
            let gap: String = was.chars().take_while(|c| BETWEEN.contains(c)).collect();
            let new = if new.starts_with(' ') && !gap.is_empty() { gap + new.trim_start() } else { new };
            self.swap(&path, (c.number.1, len), if new.is_empty() { Vec::new() } else { vec![plain(&new)] });
        }
        if !same_sequence(&c.name, name) || c.label != label.trim() && !bare || c.bare != bare || c.numbers != *numbers {
            let new = self.caption_inlines(label, name, bare, numbers);
            self.swap(&path, (c.from, c.number.1), new);
        }
        let end = pos::para(self.blocks(self.story), &path).map_or(0, text::len);
        self.sel = Selection::caret(Pos::new(path, end));
        Some(())
    }

    fn remove_caption(&mut self) -> Option<()> {
        self.caption_here()?;
        let path = self.sel.focus.path.clone();
        self.remove_paragraph(&path);
        self.count_captions(None);
        Some(())
    }

    /// Takes a paragraph out, tracked with tracking on. All there is in a cell or before the end of a section
    /// is emptied instead.
    fn remove_paragraph(&mut self, path: &Path) {
        let story = self.story;
        let Some(list) = pos::blocks_at(self.blocks(story), path.container()) else { return };
        let i = path.block() as usize;
        let beside = |i: Option<usize>| i.and_then(|i| list.get(i)).is_some_and(|b| matches!(b, office_core::model::Block::Paragraph(_)));
        let stays = ends_section(&list[i]).is_some() || !(beside(Some(i + 1)) || i + 1 < list.len() || beside(i.checked_sub(1)));
        let len = pos::para(self.blocks(story), path).map_or(0, text::len);
        if self.tracking() || stays {
            let next = !stays && beside(Some(i + 1));
            let to = if next { Pos::new(path.sibling(path.block() + 1), 0) } else { Pos::new(path.clone(), len) };
            let sel = Selection { anchor: Pos::new(path.clone(), 0), focus: to };
            let e = self.delete_sel(&sel);
            self.record(e.splices, e.selection, None);
            return;
        }
        let s = edit::replace(self.blocks_mut(story), path.container(), path.block(), 1, Vec::new());
        self.record(vec![s], None, None);
        self.sel = self.clamp(Selection::caret(Pos::new(path.clone(), 0)));
    }

    // ---- cross-references ----

    /// Where something to refer to is: its paragraph, and the stretch of it.
    fn target_range(&self, to: &Target, part: Part) -> Option<(Spot, (u32, u32))> {
        let body = |path: Path| Spot { boxed: None, path };
        let spot = match to {
            Target::Mark(_) => return None,
            Target::Note(kind, id) => {
                let note = self.note_index(*kind, id)?;
                let after = self.after_note_ref(note)?;
                let one = text::OBJECT.len_utf8() as u32;
                return Some((body(after.path), (after.offset - one, after.offset)));
            }
            Target::Para(id) => body(self.para_path_in(StoryId::Body, id)?),
            Target::Path(path) => body(Path(path.clone())),
            Target::Boxed(host, [inline, nth, text], path) => {
                let id = DrawingId { path: Path(host.clone()), inline: *inline, nth: *nth };
                Spot { boxed: Some(BoxPlace { story: StoryId::Body, id, text: *text }), path: Path(path.clone()) }
            }
        };
        let read;
        let p = match &spot.boxed {
            None => pos::para(self.blocks(StoryId::Body), &spot.path)?,
            Some(place) => {
                let host = pos::para(self.blocks(StoryId::Body), &place.id.path)?;
                read = self.boxes_of(StoryId::Body, &place.id.path, host, "p").into_iter().find(|(b, _)| b == place)?.1;
                pos::para(&read, &spot.path)?
            }
        };
        let len = text::len(p);
        let range = match (part, caption_in(p)) {
            (Part::Label, Some(c)) => (c.from, c.number.1),
            (Part::Text, Some(c)) => (c.text.min(len), len),
            (Part::Whole, Some(c)) => (c.from, len),
            (_, None) => (0, len),
        };
        Some((spot, range))
    }

    /// The bookmark Word made around just this stretch of a paragraph for another reference.
    fn mark_around(p: &Paragraph, (from, to): (u32, u32)) -> Option<String> {
        let spans = text::flat(p).spans;
        // Marks beside each other are at one place.
        let place =
            |at: u32| spans.iter().zip(&p.content).filter(|(s, i)| s.1 <= at && !fields::is_mark(i)).map(|(s, _)| s.1).max().unwrap_or(0);
        p.content.iter().enumerate().find_map(|(i, inline)| {
            let Inline::Raw { xml } = inline else { return None };
            let name = xml.attr_ns(ns::W, "name").filter(|n| n.starts_with("_Ref"))?;
            let end = fields::mark_end(p, i, xml)?;
            (place(spans[i].0) == place(from) && place(spans[end].0) == place(to)).then(|| name.to_string())
        })
    }

    /// The bookmark for a reference to something: the one it has, or a new one, and whether it's that. The caret
    /// stays on its text.
    fn mark_for(&mut self, to: &Target, part: Part) -> Option<(String, bool)> {
        if let Target::Mark(name) = to {
            return self.targets().mark(name).is_some().then(|| (name.clone(), false));
        }
        let (spot, range) = self.target_range(to, part)?;
        let mut kept = (self.story, self.sel.clone());
        if !self.go_in(&spot) {
            return None;
        }
        let story = self.story;
        let there = pos::para(self.blocks(story), &spot.path).and_then(|p| Self::mark_around(p, range));
        let new = there.is_none();
        let name = there.unwrap_or_else(|| {
            let mut taken: Vec<u32> = Vec::new();
            for_raw(self.blocks(StoryId::Body), &mut |e| {
                let name = e.attr_ns(ns::W, "name").filter(|_| e.is(ns::W, "bookmarkStart"));
                taken.extend(name.and_then(|n| n.strip_prefix("_Ref")?.parse::<u32>().ok()));
            });
            let name = format!("_Ref{}", next_free(&taken, self.numbers_from(&taken, 200_000_000)));
            for s in self.put_marks(vec![(range, spot.path.clone(), name.clone())]) {
                if kept.0 == story {
                    super::collab::map_pos(&mut kept.1.anchor, &s);
                    super::collab::map_pos(&mut kept.1.focus, &s);
                }
            }
            name
        });
        self.go_back(kept);
        Some((name, new))
    }

    /// The cross-reference the caret is in, or right after.
    fn reference_here(&self) -> Option<(fields::Field, Reference)> {
        let (from, to) = self.sel.ordered();
        let p = pos::para(self.blocks(self.story), &from.path).filter(|_| from.path == to.path)?;
        let found = fields(p).into_iter().rev().filter(|f| f.begin <= from.offset && to.offset <= f.end);
        found.filter_map(|f| Some((Reference::parse(&f.instr)?.1?, f))).map(|(r, f)| (f, r)).next()
    }

    fn save_reference(&mut self, host: &mut dyn Measurer, to: &Target, part: Part, mut want: Reference, change: bool) -> Option<()> {
        let (mark, new) = self.mark_for(to, part)?;
        want.mark = mark;
        // (With text or a note's number, the field would say only the place.)
        want.place &= matches!(want.shows, Shows::Number | Shows::FullNumber | Shows::RelativeNumber | Shows::Page);
        self.layout(host);
        let targets = self.targets();
        let story = self.story;
        let mut at = self.sel.start().clone();
        if change {
            at.offset = self.reference_here()?.0.begin;
        }
        let number = matches!(want.shows, Shows::Number | Shows::FullNumber | Shows::RelativeNumber);
        let says = Some(()).filter(|()| !number || targets.numbered(&want.mark));
        let Some(says) = says.and_then(|()| self.reference_text(host, &targets, &want, (story, &at.path, at.offset))) else {
            // It has nothing like that to show: everything stays as it was.
            if new {
                self.take_bookmark(&want.mark);
            }
            return None;
        };
        if change {
            self.remove_reference()?;
        } else if !self.sel.is_collapsed() {
            let sel = self.sel.clone();
            let e = self.delete_sel(&sel);
            self.record(e.splices, e.selection, None);
        }
        let at = self.sel.focus.clone();
        let mut props = pos::para(self.blocks(story), &at.path).map(|p| text::typing_props(p, at.offset)).unwrap_or_default();
        if let (Shows::RaisedNote, Target::Note(kind, _)) = (want.shows, to) {
            let (name, id) = match kind {
                NoteKind::Footnote => ("footnote reference", "FootnoteReference"),
                NoteKind::Endnote => ("endnote reference", "EndnoteReference"),
            };
            props.style = Some(self.style_named(name, id));
        }
        let content = self.field_inlines(&want.instruction(), &says, &props);
        self.put_inline(Paragraph { content, ..Default::default() }, true);
        Some(())
    }

    fn remove_reference(&mut self) -> Option<()> {
        let (field, _) = self.reference_here()?;
        let path = self.sel.focus.path.clone();
        let sel = Selection { anchor: Pos::new(path.clone(), field.begin), focus: Pos::new(path, field.end) };
        let e = self.delete_sel(&sel);
        self.record(e.splices, e.selection, None);
        Some(())
    }

    // ---- bookmarks ----

    fn add_bookmark(&mut self, name: &str) -> Option<()> {
        let letters = |c: char| c.is_alphanumeric() || c == '_';
        let known = name.starts_with(char::is_alphabetic) && name.chars().all(letters) && name.chars().count() <= MOST_NAME;
        if !known || !matches!(self.story, StoryId::Body | StoryId::Box(_)) {
            return None;
        }
        self.take_bookmark(name);
        let (from, to) = self.sel.ordered();
        let story = self.story;
        let id = self.new_mark_id().to_string();
        let mut splices = Vec::new();
        // (The end first: the start moves it when they're in one paragraph.)
        for (at, xml) in [(&to, el("bookmarkEnd", &[("id", &id)])), (&from, el("bookmarkStart", &[("id", &id), ("name", name)]))] {
            splices.extend(edit::change_para(self.blocks_mut(story), &at.path, |p| text::insert_inline(p, at.offset, Inline::Raw { xml })));
        }
        let mut sel = self.sel.clone();
        for s in &splices {
            super::collab::map_pos(&mut sel.anchor, s);
            super::collab::map_pos(&mut sel.focus, s);
        }
        self.record(splices, Some(sel), None);
        Some(())
    }

    /// Takes a bookmark out, and leaves the text it's on.
    fn take_bookmark(&mut self, name: &str) -> Option<()> {
        let mut kept = (self.story, self.sel.clone());
        let spots = {
            let mut spots = vec![None];
            fields::each_para(self.blocks(StoryId::Body), &mut Vec::new(), &mut |path, p| {
                spots.extend(self.boxes_of(StoryId::Body, path, p, "bookmarkStart").into_iter().map(|(b, _)| Some(b)));
            });
            spots
        };
        let mut done = None;
        for boxed in spots {
            if !self.go_in(&Spot { boxed, path: Path::top(0) }) {
                continue;
            }
            let story = self.story;
            let is = |e: &Element| {
                e.is(ns::W, "bookmarkStart") && e.attr_ns(ns::W, "name").is_some_and(|n| n.to_lowercase() == name.to_lowercase())
            };
            let mut id = None;
            for_raw(self.blocks(story), &mut |e| {
                if is(e) {
                    id = e.attr_ns(ns::W, "id").map(str::to_string);
                }
            });
            let Some(id) = id else { continue };
            let mark = |e: &Element| (e.is(ns::W, "bookmarkStart") || e.is(ns::W, "bookmarkEnd")) && e.attr_ns(ns::W, "id") == Some(&id);
            let mut at = pos::story_start(self.blocks(story)).map(|p| p.path);
            let mut splices = Vec::new();
            while let Some(path) = at {
                let has = |p: &Paragraph| p.content.iter().any(|i| matches!(i, Inline::Raw { xml } if mark(xml)));
                if pos::para(self.blocks(story), &path).is_some_and(has) {
                    splices.extend(edit::change_para(self.blocks_mut(story), &path, |p| {
                        p.content.retain(|i| !matches!(i, Inline::Raw { xml } if mark(xml)));
                    }));
                }
                at = pos::next_para(self.blocks(story), &path);
            }
            // One between paragraphs is a block of its own.
            let between = |b: &office_core::model::Block| matches!(b, office_core::model::Block::Raw { xml, .. } if mark(xml));
            while let Some(i) = self.blocks(story).iter().position(between) {
                splices.push(edit::replace(self.blocks_mut(story), &[], i as u32, 1, Vec::new()));
            }
            // It's in a drawing in this text: the box there comes next.
            if splices.is_empty() {
                continue;
            }
            for s in splices.iter().filter(|_| kept.0 == story) {
                super::collab::map_pos(&mut kept.1.anchor, s);
                super::collab::map_pos(&mut kept.1.focus, s);
            }
            self.sel = self.clamp(Selection::caret(Pos::start()));
            self.record(splices, None, None);
            done = Some(());
            break;
        }
        self.go_back(kept);
        done
    }

    // ---- tables of figures ----

    fn save_figures(&mut self, host: &mut dyn Measurer, label: &str, look: &FiguresLook, change: bool) -> Option<()> {
        if self.story != StoryId::Body {
            return None;
        }
        let label = label.trim().replace('"', "");
        let instr = format!(
            " TOC {}\\z {}{}{} \"{label}\" ",
            if look.links { "\\h " } else { "" },
            if look.pages { "" } else { "\\n " },
            if look.right { "" } else { "\\p \" \" " },
            if look.bare { "\\a" } else { "\\c" },
        );
        if change {
            let nth = self.figures_here()?;
            let block = tables(self.blocks(StoryId::Body))[nth].block();
            self.recode_table(nth, &instr)?;
            self.start_tables(host);
            self.update_tables(host, Some(block), false, &mut FieldsUpdated::default());
            self.tables_done();
            return Some(());
        }
        let code = Element::new(ns::W, "instrText").with_attr(ns::XML, "space", "preserve").with_text(&instr);
        let run = |child: Element| el("r", &[]).with_child(child);
        let mark = |kind: &str| run(el("fldChar", &[("fldCharType", kind)]));
        let first = el("p", &[]).with_child(mark("begin")).with_child(run(code)).with_child(mark("separate"));
        let holder = Element::new(ns::W, "body").with_child(first).with_child(el("p", &[]).with_child(mark("end")));
        let mut blocks = self.read_markup(&holder)?;
        let caret = blocks.len() as u32;
        self.put_contents(host, &mut blocks, caret, |_, _| {});
        Some(())
    }

    /// Which of the body's tables is the table of figures the caret is in.
    fn figures_here(&self) -> Option<usize> {
        let all = tables(self.blocks(StoryId::Body));
        let at = &self.sel.focus.path;
        let nth = shown_at(&all, *at.0.first()? as usize).filter(|_| self.story == StoryId::Body)?;
        (all[nth].has(at) && all[nth].lists.as_ref()?.captions.is_some()).then_some(nth)
    }

    // ---- what there is ----

    /// What there is to refer to and to caption, and what the caret is in, as JSON.
    pub(super) fn references(&self) -> Option<String> {
        let body = self.blocks(StoryId::Body);
        let clip = |s: String| s.trim().chars().take(200).collect::<String>();
        let id = |path: &Path| pos::para(body, path).and_then(super::history::para_id).map(|id| Target::Para(id.into()));
        let para = |path: &Path| id(path).unwrap_or_else(|| Target::Path(path.0.clone()));
        let item = |path: &Path, text: String, number: Option<String>| Item {
            to: para(path),
            text: clip(text),
            number,
            path: Some(path.0.clone()),
        };
        let mut out = References::default();
        for label in LABELS {
            out.labels.push(Label { label: label.into(), numbers: Numbers::default(), captions: Vec::new() });
        }
        for (spot, c, p) in self.captions() {
            let path = spot.boxed.is_none().then(|| spot.path.0.clone());
            let to = match &spot.boxed {
                None => para(&spot.path),
                Some(b) => Target::Boxed(b.id.path.0.clone(), [b.id.inline, b.id.nth, b.text], spot.path.0.clone()),
            };
            let caption = Item { to, text: clip(says(&p, c.from, text::len(&p))), number: None, path };
            match out.labels.iter_mut().find(|l| same_sequence(&l.label, &c.name)) {
                Some(l) => {
                    if l.captions.is_empty() {
                        (l.label, l.numbers) = (c.label, c.numbers);
                    }
                    l.captions.push(caption);
                }
                None => out.labels.push(Label { label: c.label, numbers: c.numbers, captions: vec![caption] }),
            }
        }
        let number = |path: &Path| self.labels.get(path).map(|l| l.trim().to_string()).filter(|l| !l.is_empty());
        let contents = tables(body);
        for (text, _, path) in self.outline() {
            // (A heading in a content control has no place for a bookmark.)
            if pos::para(body, &path).is_some() && !text.trim().is_empty() && !contents.iter().any(|t| t.has(&path)) {
                out.headings.push(item(&path, text, number(&path)));
            }
        }
        if let Some(w) = word(&self.doc) {
            fields::each_para(body, &mut Vec::new(), &mut |path, p| {
                let Some((num, level)) = crate::list_of(&self.doc, p).filter(|_| p.content.len() < 10_000) else { return };
                let numbered = w.numbering.levels(&num).and_then(|l| l.get(level as usize)).is_some_and(|l| l.format != "bullet");
                if let Some(n) = number(path).filter(|_| numbered) {
                    out.numbered.push(item(path, says(p, 0, text::len(p)), Some(n)));
                }
            });
            for (kind, list) in [(NoteKind::Footnote, &mut out.footnotes), (NoteKind::Endnote, &mut out.endnotes)] {
                for id in super::notes::referenced(body, kind) {
                    let Some(note) = self.note_index(kind, &id).and_then(|i| w.notes.get(i)) else { continue };
                    let said = office_core::model::blocks_text(&note.blocks).replace(['\n', text::OBJECT], " ");
                    let number = Some(self.extras.note_label(kind, &id)).filter(|n| !n.is_empty());
                    list.push(Item { to: Target::Note(kind, id), text: clip(said), number, path: None });
                }
            }
        }
        let targets = self.targets();
        let mut names = Vec::new();
        for_raw(body, &mut |e| {
            if e.is(ns::W, "bookmarkStart") {
                names.extend(e.attr_ns(ns::W, "name").filter(|n| !n.starts_with('_')).map(str::to_string));
            }
        });
        for name in names {
            // (The version of a drawing for older Words has the same ones again.)
            if out.bookmarks.iter().all(|b| b.to != Target::Mark(name.clone())) {
                let text = targets.mark(&name).and_then(|m| m.text.clone()).unwrap_or_default().replace(text::OBJECT, "");
                out.bookmarks.push(Item { to: Target::Mark(name), text: clip(text), number: None, path: None });
            }
        }
        if matches!(self.story, StoryId::Body | StoryId::Box(_)) {
            out.item = Some(self.item_here().1);
        }
        if let Some((c, p)) = self.caption_here().zip(pos::para(self.blocks(self.story), &self.sel.focus.path)) {
            let text = says(p, c.number.1, text::len(p));
            out.caption = Some(serde_json::json!({ "label": c.label, "bare": c.bare, "text": text.trim() }));
        }
        if let Some((_, r)) = self.reference_here() {
            let to = self.target_of(&r.mark, &targets);
            let (to, part) = to.map_or((None, Part::Whole), |(to, part)| (Some(to), part));
            out.reference = Some(
                serde_json::json!({ "to": to, "part": part, "show": r.shows, "place": r.place, "link": r.link, "between": r.between }),
            );
        }
        if let Some((toc, lists)) = self.figures_here().and_then(|nth| {
            let toc = tables(body).swap_remove(nth);
            let lists = toc.lists.clone()?;
            Some((toc, lists))
        }) {
            let look =
                FiguresLook { bare: lists.bare, links: lists.links, pages: lists.unnumbered.is_none(), right: lists.separator.is_none() };
            out.figures = Some(serde_json::json!({ "label": lists.captions, "look": look, "block": toc.block() }));
        }
        out.entries = self.entries_said();
        out.entry = self.entry_here();
        out.selected = self.selected_words();
        out.cites = self.sources_said();
        out.index = self.index_look().map(|(look, block)| serde_json::json!({ "look": look, "block": block }));
        serde_json::to_string(&out).ok()
    }

    /// What a bookmark's reference is to, as [`WordView::references`] lists it, and which part of it.
    fn target_of(&self, mark: &str, targets: &fields::Targets) -> Option<(Target, Part)> {
        let found = targets.mark(mark)?;
        if !mark.starts_with('_') {
            return Some((Target::Mark(mark.into()), Part::Whole));
        }
        if let Some((kind, id)) = &found.note {
            return Some((Target::Note(*kind, id.clone()), Part::Whole));
        }
        let host = pos::para(self.blocks(StoryId::Body), &found.path)?;
        let holds = |p: &Paragraph| p.content.iter().any(|i| matches!(i, Inline::Raw { xml } if xml.attr_ns(ns::W, "name") == Some(mark)));
        let part = |p: &Paragraph| {
            let Some(c) = caption_in(p) else { return Part::Whole };
            let spans = text::flat(p).spans;
            let at = |local: &str, attr: &str, v: &str| {
                p.content
                    .iter()
                    .position(|i| matches!(i, Inline::Raw { xml } if xml.is(ns::W, local) && xml.attr_ns(ns::W, attr) == Some(v)))
            };
            let start = at("bookmarkStart", "name", mark);
            let id = start.and_then(|i| if let Inline::Raw { xml } = &p.content[i] { xml.attr_ns(ns::W, "id") } else { None });
            let end = id.and_then(|id| at("bookmarkEnd", "id", id));
            match (start, end) {
                (Some(a), _) if spans[a].0 >= c.number.1 => Part::Text,
                (_, Some(b)) if says(p, c.number.1, spans[b].0).trim_matches(BETWEEN).is_empty() && c.text < text::len(p) => Part::Label,
                _ => Part::Whole,
            }
        };
        if holds(host) {
            let id = super::history::para_id(host).map(|id| Target::Para(id.into()));
            return Some((id.unwrap_or_else(|| Target::Path(found.path.0.clone())), part(host)));
        }
        let mut out = None;
        for (b, blocks) in self.boxes_of(StoryId::Body, &found.path, host, "bookmarkStart") {
            fields::each_para(&blocks, &mut Vec::new(), &mut |path, p| {
                if holds(p) {
                    out = Some((Target::Boxed(b.id.path.0.clone(), [b.id.inline, b.id.nth, b.text], path.0.clone()), part(p)));
                }
            });
        }
        out
    }
}
