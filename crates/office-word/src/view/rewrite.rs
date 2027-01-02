//! Rewriting paragraphs for an agent, which gives the whole new text of each and says nothing of how it looks. Only
//! the words that differ are replaced, each stretch of them as a step of its own. So the rest keeps its formatting,
//! tracked changes show the words, and what someone else does elsewhere in the paragraph merges.
//!
//! The text is compared as the agent read it, where a footnote is `[footnote 1]` and a field is what it says. What an
//! agent can't see (bookmarks, a field's marks, text that's deleted already) stays. What it can see but left out stays
//! too where its place is certain, or goes with the text around it. Otherwise nothing is changed and the agent is told.

use std::ops::Range;

use office_core::formats::docx::controls as marks;
use office_core::model::{Block, BreakKind, Inline, Link, Origin, Paragraph, Run, RunProps};
use office_core::sort::sort_by;
use office_core::xml::{ns, Element};
use office_engine::edit::{self, Edit, Splice};
use office_engine::para::words;
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;
use serde_json::Value;

use super::control_edit::prompts;
use super::fields::{self, Kept};
use super::{StoryId, WordView};

/// The most pairs of words compared. Longer texts are compared by sentence.
const MAX_PAIRS: usize = 4_000_000;
/// What keeping something that isn't text counts for, in words.
const THING: u32 = 4096;

/// What an agent reads for a break.
const PAGE_BREAK: &str = "[page break]";
const COLUMN_BREAK: &str = "[column break]";

/// What to rewrite: paragraphs `from` to `to` of the list of blocks at `container`.
#[derive(Clone, Debug, Default)]
pub struct Rewrite {
    pub container: Vec<u32>,
    pub from: u32,
    pub to: u32,
    /// For each of them, what the agent read for each object character in its text, without the marks nothing shows.
    pub shown: Vec<Vec<String>>,
    pub lines: Vec<Line>,
}

/// A paragraph of the new text.
#[derive(Clone, Debug, Default)]
pub struct Line {
    pub text: String,
    /// It gets a style of its own.
    pub styled: bool,
}

/// What came of it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Rewritten {
    /// For each new line, the blocks it's in, first and last, and whether that's a new paragraph. `None` for one
    /// that's after a line break in the paragraph before it.
    pub lines: Vec<Option<(u32, u32, bool)>>,
    /// The last block.
    pub end: u32,
    /// What the new text left out and that stays anyway.
    pub kept: Vec<String>,
    /// The same for floating drawings, which never go with text.
    pub floating: Vec<String>,
    /// What went with the text it was in.
    pub gone: Vec<String>,
}

/// Why nothing was changed, and what it's about.
#[derive(Clone, Debug, PartialEq)]
pub enum Refusal {
    /// The paragraphs aren't there as the agent read them.
    Missing,
    /// The new text doesn't say where this goes.
    Place(String),
    /// Its words are made by Word, or can't be changed in part.
    Words(String),
    /// It's a link or a form control, and the new text has none of its words.
    Within(String),
    /// It can't go elsewhere, or be there twice.
    Moved(String),
    /// A footnote, picture or break that the paragraphs don't have.
    Unknown(String),
    /// A form control that isn't filled in yet.
    Prompt(String),
    /// A form control in a line, which has no paragraphs in it.
    Line,
    Long,
}

// By hand, as what's derived for these is 6 KB.
impl Rewrite {
    pub fn read(draft: &Value) -> Option<Rewrite> {
        let index = |v: &Value| u32::try_from(v.as_u64()?).ok();
        let text = |v: &Value| v.as_str().map(str::to_string);
        let mut out = Rewrite { from: index(&draft["from"])?, to: index(&draft["to"])?, ..Default::default() };
        for v in draft["container"].as_array()? {
            out.container.push(index(v)?);
        }
        for v in draft["shown"].as_array()? {
            out.shown.push(v.as_array()?.iter().map(text).collect::<Option<_>>()?);
        }
        for v in draft["lines"].as_array()? {
            out.lines.push(Line { text: text(&v["text"])?, styled: v["styled"] == true });
        }
        Some(out)
    }
}

/// What came of it, for the page: what was done, or `why` not and about `what`.
pub fn answer(done: &Result<Rewritten, Refusal>) -> Value {
    let mut out = serde_json::Map::new();
    match done {
        Ok(done) => {
            let line =
                |l: &Option<(u32, u32, bool)>| l.map_or(Value::Null, |(a, b, new)| Value::Array(vec![a.into(), b.into(), new.into()]));
            out.insert("lines".into(), Value::Array(done.lines.iter().map(line).collect()));
            out.insert("end".into(), done.end.into());
            for (name, all) in [("kept", &done.kept), ("floating", &done.floating), ("gone", &done.gone)] {
                out.insert(name.into(), Value::Array(all.iter().map(|t| Value::String(t.clone())).collect()));
            }
        }
        Err(refusal) => {
            let (why, what) = match refusal {
                Refusal::Missing => ("missing", None),
                Refusal::Place(t) => ("place", Some(t)),
                Refusal::Words(t) => ("words", Some(t)),
                Refusal::Within(t) => ("within", Some(t)),
                Refusal::Moved(t) => ("moved", Some(t)),
                Refusal::Unknown(t) => ("unknown", Some(t)),
                Refusal::Prompt(t) => ("prompt", Some(t)),
                Refusal::Line => ("line", None),
                Refusal::Long => ("long", None),
            };
            out.insert("why".into(), why.into());
            what.into_iter().for_each(|t| _ = out.insert("what".into(), Value::String(t.clone())));
        }
    }
    Value::Object(out)
}

/// Something in the text that stays or goes as a whole.
struct Thing {
    /// What the agent reads for it.
    says: String,
    /// It has words, which are read as text: a field. Or else it's a picture, a note's number or a break.
    words: bool,
    /// It stays whatever becomes of the text: a floating drawing, or a setting.
    floats: bool,
    /// Where it is, with its marks.
    at: Range<u32>,
}

/// What's around some text, which can be changed.
struct Holder {
    /// The text in it.
    at: Range<u32>,
    /// That with its marks.
    whole: Range<u32>,
    link: Option<Box<Link>>,
    prompts: bool,
}

/// A word, or another piece of text. Places are in the paragraphs' text laid end to end, a character between them.
#[derive(Clone)]
struct Token {
    text: String,
    at: Range<u32>,
    thing: Option<usize>,
    /// A line break in a paragraph, rather than one's end.
    soft: bool,
}

impl Token {
    fn letters(&self) -> usize {
        if self.thing.is_some() {
            0
        } else {
            letters(&self.text)
        }
    }
}

fn letters(text: &str) -> usize {
    text.chars().filter(|c| c.is_alphanumeric()).count()
}

/// The paragraphs as they're read.
#[derive(Default)]
struct Old {
    /// Where each paragraph starts, and where the last one ends.
    starts: Vec<u32>,
    end: u32,
    tokens: Vec<Token>,
    things: Vec<Thing>,
    holders: Vec<Holder>,
    /// How text typed in each looks when it's empty.
    marks: Vec<Option<Box<RunProps>>>,
    /// What an agent doesn't see, in order.
    hidden: Vec<(Range<u32>, Hidden)>,
    /// The text's runs.
    runs: Vec<(Range<u32>, Run)>,
    /// One is a control that isn't filled in yet.
    unfilled: bool,
    /// Words that something starts or ends in, and where.
    cut: Vec<(String, Vec<usize>)>,
}

#[derive(Clone, Copy, PartialEq)]
enum Hidden {
    BookmarkStart,
    BookmarkEnd,
    /// The end of a field or a control.
    Closes,
    Other,
}

/// What goes and what comes at one place: old tokens and new ones.
#[derive(Clone, Debug, PartialEq)]
struct Hunk {
    old: Range<usize>,
    new: Range<usize>,
}

/// What a hunk does to the document.
struct Change {
    /// What goes, in order.
    pieces: Vec<Range<u32>>,
    /// Where the text goes, and after which of the pieces.
    at: u32,
    after: Option<usize>,
    text: Vec<Run>,
    /// It takes paragraphs out from the start of the first, so what's left is the one with this number.
    leaves: Option<usize>,
    /// It puts paragraphs in before one, which stays what it is.
    before: bool,
    /// They go in after what says that a page starts there, so now it's the first of them that starts it.
    paged: bool,
}

/// Whether an agent doesn't see something in a paragraph's content: a mark, or what's deleted already.
pub(super) fn unseen(i: &Inline) -> bool {
    match i {
        Inline::Text(r) => r.tracked.deleted.is_some(),
        Inline::Raw { xml } => {
            let deleted = |e: &Element| e.in_ns(ns::W) && matches!(&*e.local, "del" | "moveFrom");
            fields::is_mark(i) || deleted(xml) || xml.is(ns::W, "ins") && xml.elements().next().is_some() && xml.elements().all(deleted)
        }
        _ => crate::revisions::object_deletion(i).is_some(),
    }
}

fn hides(i: &Inline) -> Hidden {
    let Inline::Raw { xml } = i else { return Hidden::Other };
    let ends = |f: &Element| f.attr_ns(ns::W, "fldCharType") == Some("end");
    match &*xml.local {
        "bookmarkStart" => Hidden::BookmarkStart,
        "bookmarkEnd" => Hidden::BookmarkEnd,
        "sdtEnd" => Hidden::Closes,
        "r" if xml.child(ns::W, "fldChar").is_some_and(ends) => Hidden::Closes,
        _ => Hidden::Other,
    }
}

fn holds(all: &Range<u32>, some: &Range<u32>) -> bool {
    all.start <= some.start && some.end <= all.end
}

fn meets(a: &Range<u32>, b: &Range<u32>) -> bool {
    a.start < b.end && b.start < a.end
}

impl WordView {
    /// Makes the paragraphs `draft` names say its lines, as one change, and leaves alone what both say.
    pub(super) fn rewrite(&mut self, draft: &Rewrite) -> Result<Rewritten, Refusal> {
        self.exit_header_footer();
        self.pending = None;
        let old = self.read_old(draft).ok_or(Refusal::Missing)?;
        if old.unfilled {
            return Err(Refusal::Prompt(old.tokens.iter().map(|t| t.text.as_str()).collect()));
        }
        let (new, hunks) = compare(&old, &draft.lines)?;
        let (first_new, ends) = old.ends(&new, &hunks);
        let mut out = Rewritten::default();
        let plan = old.plan(&new, hunks, &mut out)?;
        for c in plan.iter().filter(|c| c.text.iter().any(|r| r.text.contains('\n'))) {
            self.sel = Selection::caret(old.pos(draft, c.at));
            if self.breaks_line().is_some() {
                return Err(Refusal::Line);
            }
        }

        let list = |v: &WordView| pos::blocks_at(v.blocks(StoryId::Body), &draft.container).map_or(0, <[Block]>::len) as u32;
        let (count, refused) = (list(self), self.refused);
        self.history.seal();
        self.begin_group();
        let steps = self.history.grouped();
        if old.tokens.is_empty() && old.starts.len() == 1 && old.runs.is_empty() {
            // Nothing to keep: as typed.
            self.sel = Selection::caret(old.pos(draft, old.end));
            self.insert_text(&draft.lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n"));
        } else {
            // From the end, so that what's before stays where it is.
            for c in plan.iter().rev() {
                self.make(draft, &old, c);
            }
        }
        let made = self.history.grouped() > steps;
        self.end_group();
        self.history.seal();
        if self.refused > refused {
            // All of it or nothing. (With nothing made, undo would take back what was done before.)
            if made {
                self.undo();
            }
            return Ok(out);
        }

        // Which blocks the lines are in now. A paragraph whose end was deleted with tracking on goes on in the next.
        out.end = (draft.to + list(self)).saturating_sub(count).max(draft.from);
        let mut at = draft.from;
        let mut now = 0;
        out.lines.push(Some((at, at, first_new)));
        for end in ends {
            match end {
                End::Soft => out.lines.push(None),
                End::Gone => {
                    let p = pos::para(self.blocks(StoryId::Body), &Path([&draft.container[..], &[at]].concat()));
                    at += u32::from(at < out.end && p.is_some_and(super::track::mark_deleted));
                }
                End::Kept | End::New => {
                    at = out.end.min(at + 1);
                    now = out.lines.len();
                    out.lines.push(Some((at, at, end == End::New)));
                }
            }
            if let Some(line) = &mut out.lines[now] {
                line.1 = at;
            }
        }
        Ok(out)
    }

    fn read_old(&self, draft: &Rewrite) -> Option<Old> {
        let blocks = pos::blocks_at(self.blocks(StoryId::Body), &draft.container)?;
        let mut old = Old::default();
        // What's read, and for each stretch of it where it starts and what it's of.
        let mut read = String::new();
        let mut stretches: Vec<(usize, u32, Option<usize>)> = Vec::new();
        let paras = blocks.get(draft.from as usize..=draft.to as usize)?;
        if paras.len() != draft.shown.len() {
            return None;
        }
        for (b, shown) in paras.iter().zip(&draft.shown) {
            let Block::Paragraph(p) = b else { return None };
            old.unfilled |= marks::held(b).any(prompts);
            if !old.starts.is_empty() {
                stretches.push((read.len(), old.end, None));
                read.push('\n');
                old.end += 1;
            }
            old.starts.push(old.end);
            old.marks.push(p.mark.clone());
            if self.starts_page(p) {
                // That it starts a page is a setting, which reads like a break in its text.
                let at = old.end..old.end;
                stretches.push((read.len(), old.end, Some(old.things.len())));
                read.push_str(PAGE_BREAK);
                old.things.push(Thing { says: PAGE_BREAK.into(), words: false, floats: true, at });
            }
            self.read_para(p, shown, &mut old, &mut read, &mut stretches)?;
        }
        old.tokenize(&read, &stretches);
        Some(old)
    }

    fn read_para(
        &self,
        p: &Paragraph,
        shown: &[String],
        old: &mut Old,
        read: &mut String,
        stretches: &mut Vec<(usize, u32, Option<usize>)>,
    ) -> Option<()> {
        let base = old.end;
        let flat = text::flat(p);
        let mut shown = shown.iter();
        let mut controls: Vec<(&Element, Range<u32>)> = Vec::new();
        let mut open_fields: Vec<(u32, usize)> = Vec::new();
        // (A field that's a link says what someone wrote.)
        let links = |f: &fields::Field| f.instr.trim_start().to_ascii_uppercase().starts_with("HYPERLINK");
        for f in fields::fields(p).into_iter().filter(|f| f.kept == Kept::Runs) {
            if links(&f) {
                let whole = base + f.begin..base + f.end;
                old.holders.push(Holder { at: base + f.from..base + f.to, whole, link: None, prompts: false });
            } else {
                open_fields.push((base + f.begin, old.things.len()));
                let at = base + f.begin..base + f.end;
                old.things.push(Thing { says: String::new(), words: true, floats: false, at });
            }
        }
        for (i, &(a, b)) in p.content.iter().zip(&flat.spans) {
            let at = base + a..base + b;
            let field = open_fields.iter().map(|f| f.1).find(|&t| holds(&old.things[t].at, &at));
            if let Some(control) = marks::starts(i) {
                controls.push((control, at.clone()));
            } else if let Some((c, start)) = marks::ends(i).and_then(|key| {
                let k = controls.iter().rposition(|(c, _)| marks::key(c) == Some(key))?;
                Some(controls.remove(k))
            }) {
                old.holders.push(Holder { at: start.end..at.start, whole: start.start..at.end, link: None, prompts: prompts(c) });
            }
            if unseen(i) {
                old.hidden.push((at, hides(i)));
                continue;
            }
            let mut put = |says: &str, old: &mut Old, thing: Option<usize>| {
                stretches.push((read.len(), at.start, thing));
                read.push_str(says);
                if let Some(t) = field {
                    old.things[t].says.push_str(says);
                }
            };
            let (says, words) = match i {
                Inline::Text(r) => {
                    if r.text.is_empty() {
                        continue;
                    }
                    // (An object character that's only a character.)
                    for _ in r.text.matches(text::OBJECT) {
                        shown.next()?;
                    }
                    put(&r.text, old, field);
                    if let Some(link) = &r.link {
                        match old.holders.iter_mut().rev().find(|h| h.at.end == at.start && h.link.as_ref() == Some(link)) {
                            Some(h) => (h.at.end, h.whole.end) = (at.end, at.end),
                            None => {
                                old.holders.push(Holder { at: at.clone(), whole: at.clone(), link: Some(link.clone()), prompts: false })
                            }
                        }
                    }
                    old.runs.push((at, r.clone()));
                    continue;
                }
                Inline::Break { kind: BreakKind::Page, .. } => (PAGE_BREAK, false),
                Inline::Break { kind: BreakKind::Column, .. } => (COLUMN_BREAK, false),
                Inline::Image(_) => (shown.next()?.as_str(), false),
                Inline::Raw { xml } => {
                    let says = shown.next()?.as_str();
                    (says, super::notes::note_ref(xml).is_none() && self.object_says(xml).is_some())
                }
            };
            if says.is_empty() {
                old.hidden.push((at, Hidden::Other));
                continue;
            }
            let thing = field.unwrap_or_else(|| {
                old.things.push(Thing { says: says.to_string(), words, floats: super::drawings::floating(i), at: at.clone() });
                old.things.len() - 1
            });
            put(says, old, Some(thing));
        }
        old.end = base + text::len(p);
        shown.next().is_none().then_some(())
    }

    /// Makes one of the changes.
    fn make(&mut self, draft: &Rewrite, old: &Old, c: &Change) {
        let mut e = Edit::default();
        let mut caret = old.pos(draft, c.at);
        let was = |v: &WordView, path: &Path| pos::para(v.blocks(StoryId::Body), path).cloned().unwrap_or_default();
        let first = old.pos(draft, c.pieces.first().map_or(c.at, |p| p.start)).path;
        let own = was(self, &c.leaves.map_or(first.clone(), |i| old.pos(draft, old.starts[i]).path));
        for (k, piece) in c.pieces.iter().enumerate().rev() {
            let sel = Selection { anchor: old.pos(draft, piece.start), focus: old.pos(draft, piece.end) };
            self.sel = Selection::caret(sel.anchor.clone());
            let gone = self.delete_sel_to(&sel, true);
            fold(&mut e.splices, gone.splices);
            if c.after == Some(k) {
                caret = gone.selection.map_or(sel.anchor, |s| s.focus);
                caret = self.put_runs(caret, &c.text, &mut e.splices);
            }
        }
        if c.after.is_none() {
            caret = self.put_runs(caret, &c.text, &mut e.splices);
        }
        if e.splices.is_empty() {
            return;
        }
        // Joining and splitting leave a paragraph's own look with the text that's first.
        let like = |to: &mut Paragraph, p: &Paragraph| (to.props, to.mark, to.origin) = (p.props.clone(), p.mark.clone(), p.origin.clone());
        let tracking = self.tracking();
        if c.leaves.is_some() && !tracking {
            let s = edit::change_para(self.blocks_mut(StoryId::Body), &first, |p| like(p, &own));
            fold(&mut e.splices, s.into_iter().collect());
        } else if c.before && caret.path != first {
            let new = was(self, &caret.path);
            let root = self.blocks_mut(StoryId::Body);
            let a = edit::change_para(root, &first, |p| {
                let inserted = super::track::mark_changes(p).0;
                // (With what starts a page it's the one that stays when this is rejected, so it has all of it.)
                like(p, if tracking && c.paged { &own } else { &new });
                if let Some(mut o) = p.origin.get().filter(|_| tracking && c.paged).cloned() {
                    o.remove_attr(ns::W14, "paraId");
                    p.origin = Origin::new(o);
                }
                super::section_edit::set_section_end(p, None);
                if let Some(c) = &inserted {
                    super::track::set_mark_change(p, Some(("ins", c)));
                }
                set_starts_page(p, starts_page(&own) && c.paged);
            });
            let b = edit::change_para(root, &caret.path, |p| {
                like(p, &own);
                set_starts_page(p, starts_page(&own) && !c.paged);
            });
            fold(&mut e.splices, a.into_iter().chain(b).collect());
        }
        // A step of its own: with the others it would be one from the first to the last.
        self.history.part();
        if let Some(r) = &mut self.replica {
            r.part();
        }
        // (What went before it in the paragraph can have left that shorter.)
        let caret = self.clamp(Selection::caret(caret));
        self.record(e.splices, Some(caret), None);
    }

    /// Puts text in, where a line feed starts a new paragraph as Enter does. Answers where it ends.
    fn put_runs(&mut self, mut at: Pos, runs: &[Run], splices: &mut Vec<Splice>) -> Pos {
        for r in runs {
            for (k, line) in r.text.split('\n').enumerate() {
                if k > 0 {
                    self.sel = Selection::caret(at.clone());
                    let split = self.split_here(None);
                    at = split.selection.map_or(at, |s| s.focus);
                    fold(splices, split.splices);
                }
                if line.is_empty() {
                    continue;
                }
                let end = Pos::new(at.path.clone(), at.offset + line.len() as u32);
                let run = Inline::Text(Run { text: line.to_string(), ..r.clone() });
                let root = self.blocks_mut(StoryId::Body);
                let put = edit::change_para(root, &at.path, |p| {
                    text::insert_inline(p, at.offset, run);
                    // (Joins it with what it looks like.)
                    text::change_runs(p, at.offset, end.offset, &|_| {});
                });
                let mut e = Edit { splices: put.into_iter().collect(), selection: Some(Selection::caret(end.clone())) };
                self.mark_new(&mut e, &at);
                fold(splices, e.splices);
                at = end;
            }
        }
        at
    }
}

fn starts_page(p: &Paragraph) -> bool {
    p.origin.get().is_some_and(|o| o.path(ns::W, &["pPr", "pageBreakBefore"]).is_some_and(crate::on_off))
}

fn set_starts_page(p: &mut Paragraph, on: bool) {
    if starts_page(p) == on {
        return;
    }
    let mut o = p.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "p"));
    let pr = o.child_or_insert(ns::W, "pPr");
    pr.remove_children(ns::W, "pageBreakBefore");
    if on {
        pr.place(Element::new(ns::W, "pageBreakBefore"), office_core::formats::docx::PPR);
    }
    p.origin = Origin::new(o);
}

fn cut_of(cut: &[(String, Vec<usize>)], word: &str) -> Option<Vec<usize>> {
    cut.iter().find(|(w, _)| w == word).map(|(_, at)| at.clone())
}

/// Adds splices to the ones of the same change, as one where they're in the same place.
fn fold(splices: &mut Vec<Splice>, more: Vec<Splice>) {
    for s in more {
        if !splices.last_mut().is_some_and(|last| last.take_in(&s)) {
            splices.push(s);
        }
    }
}

/// What comes of the end of a line.
#[derive(Clone, Copy, PartialEq)]
enum End {
    Kept,
    New,
    Gone,
    /// It's a line break in a paragraph.
    Soft,
}

impl Old {
    /// The ends of the lines there are and were, in order, and whether the first line is a new paragraph.
    fn ends(&self, new: &[Token], hunks: &[Hunk]) -> (bool, Vec<End>) {
        let ends = |t: &[Token], what: End| {
            let all = t.iter().filter(|t| t.text == "\n" && !(what == End::Gone && t.soft));
            all.map(|t| if t.soft { End::Soft } else { what }).collect::<Vec<_>>()
        };
        let mut out = Vec::new();
        let mut first_new = false;
        let mut at = 0;
        for h in hunks {
            out.extend(ends(&new[at..h.new.start], End::Kept));
            out.extend(ends(&self.tokens[h.old.clone()], End::Gone));
            let mut come = ends(&new[h.new.clone()], End::New);
            if self.goes_before(h, &new[h.new.clone()]) {
                // The line these start in is the new one, and the one after them was there.
                match out.iter_mut().rev().find(|e| matches!(e, End::Kept | End::New)) {
                    Some(end) => *end = End::New,
                    None => first_new = true,
                }
                come.last_mut().into_iter().for_each(|end| *end = End::Kept);
            }
            out.extend(come);
            at = h.new.end;
        }
        out.extend(ends(&new[at..], End::Kept));
        (first_new, out)
    }

    /// Whether nothing an agent reads as text is before a token in its paragraph.
    fn first_in_line(&self, token: usize) -> bool {
        let before = self.tokens[..token].iter().rev().find(|t| !t.at.is_empty());
        before.is_none_or(|t| t.text == "\n" && !t.soft)
    }

    /// Whether a hunk puts whole paragraphs in before one that stays.
    fn goes_before(&self, h: &Hunk, new: &[Token]) -> bool {
        let stays = self.tokens.get(h.old.end).is_some_and(|t| t.text != "\n");
        h.old.is_empty() && stays && new.last().is_some_and(|t| t.text == "\n") && self.first_in_line(h.old.start)
    }

    /// For a hunk that takes whole paragraphs out, or all there is before some text in another: which one that leaves.
    fn leaves(&self, h: &Hunk, stays: &[bool]) -> Option<usize> {
        let old = &self.tokens[h.old.clone()];
        let whole = old.last().is_some_and(|t| t.text == "\n" && !t.soft) || self.tokens.get(h.old.end).is_some_and(|t| t.text != "\n");
        let all = h.new.is_empty() && old.iter().zip(stays).all(|(t, stays)| !stays || t.at.is_empty());
        let end = self.starts.partition_point(|&s| s <= old.last().map_or(0, |t| t.at.end)) - 1;
        let joins = old.iter().any(|t| t.text == "\n" && !t.soft);
        (joins && whole && all && self.first_in_line(h.old.start)).then_some(end)
    }

    fn pos(&self, draft: &Rewrite, at: u32) -> Pos {
        let i = self.starts.partition_point(|&s| s <= at).max(1) - 1;
        Pos::new(Path([&draft.container[..], &[draft.from + i as u32]].concat()), at - self.starts[i])
    }

    fn tokenize(&mut self, read: &str, stretches: &[(usize, u32, Option<usize>)]) {
        let stretch = |at: usize| stretches[stretches.partition_point(|s| s.0 <= at) - 1];
        // Where a place in what's read is, as the end of what's before it or the start of what's after.
        let start = |at: usize| {
            let (from, place, thing) = stretch(at);
            thing.map_or(place + (at - from) as u32, |t| self.things[t].at.start)
        };
        let end = |at: usize| {
            let (from, place, thing) = stretch(at - 1);
            thing.map_or(place + (at - from) as u32, |t| self.things[t].at.end)
        };
        // Where something starts or ends, or what's around the text does.
        let around = |k: usize| {
            let (_, place, thing) = stretches[k];
            let held = |h: &Holder| h.at.start <= place && place < h.at.end;
            (thing, self.holders.iter().map(held).collect::<Vec<_>>())
        };
        let edges: Vec<usize> = (1..stretches.len()).filter(|&k| around(k - 1) != around(k)).map(|k| stretches[k].0).collect();
        let mut cut: Vec<(String, Vec<usize>)> = Vec::new();
        let mut at = 0;
        let mut found = Vec::new();
        for word in words(read) {
            let to = at + word.len();
            let inside: Vec<usize> = edges.iter().filter(|&&e| at < e && e < to).map(|e| e - at).collect();
            if !inside.is_empty() {
                // (Of the same word twice, the last counts.)
                cut.retain(|(w, _)| w != word);
                cut.push((word.to_string(), inside.clone()));
            }
            found.push((word, inside));
            at = to;
        }
        let mut tokens: Vec<Token> = Vec::new();
        let mut from = 0;
        for (word, inside) in found {
            // (The same word elsewhere comes apart the same way, as it does in the new text.)
            let inside = if inside.is_empty() { cut_of(&cut, word).unwrap_or_default() } else { inside };
            let mut at = from;
            for to in inside.into_iter().chain([word.len()]).map(|i| from + i) {
                let thing = stretch(at).2;
                match tokens.last_mut().filter(|last| thing.is_some() && last.thing == thing) {
                    Some(last) => last.text.push_str(&read[at..to]),
                    None => {
                        let place = start(at)..end(to);
                        let soft = &read[at..to] == "\n" && !self.starts.contains(&place.end);
                        tokens.push(Token { text: read[at..to].to_string(), at: place, thing, soft });
                    }
                }
                at = to;
            }
            from += word.len();
        }
        self.cut = cut;
        let whole = self.sequences();
        self.tokens = merged(tokens, &whole);
    }

    /// Where a word of the new text comes apart: as in the old text, or like "Jones's" there, when only the name is a link.
    fn cuts(&self, word: &str) -> Vec<usize> {
        if let Some(cut) = cut_of(&self.cut, word) {
            return cut;
        }
        if self.tokens.iter().any(|t| t.text == word) {
            return Vec::new();
        }
        // (Or like "3.1", when only the 3 is a field.)
        let alone = |rest: &str| rest.chars().next().is_some_and(|c| !c.is_alphanumeric());
        let heads = self.cut.iter().filter_map(|(w, at)| at.first().map(|&at| &w[..at]));
        if let Some(head) = heads.filter(|head| word.strip_prefix(head).is_some_and(alone)).max_by_key(|head| head.len()) {
            return vec![head.len()];
        }
        let tail = self
            .cut
            .iter()
            .filter_map(|(w, at)| at.last().map(|&at| &w[at..]))
            .find(|tail| tail.starts_with(['\'', '’']) && word.len() > tail.len() && word.ends_with(tail));
        tail.map(|tail| word.len() - tail.len()).into_iter().collect()
    }

    /// What each thing says, in the pieces that other text comes apart in.
    fn sequences(&self) -> Vec<Vec<String>> {
        let mut out: Vec<Vec<String>> = self.things.iter().map(|t| words(&t.says).into_iter().map(str::to_string).collect()).collect();
        out.retain(|s| s.len() > 1);
        sort_by(&mut out, |a, b| b.len().cmp(&a.len()));
        out.dedup();
        out
    }

    /// Whether all the words a hunk takes out are in something.
    fn all_in(&self, h: &Hunk, within: &Holder) -> bool {
        self.tokens[h.old.clone()].iter().all(|t| t.letters() == 0 || holds(&within.at, &t.at))
    }

    fn plan(&self, new: &[Token], mut hunks: Vec<Hunk>, out: &mut Rewritten) -> Result<Vec<Change>, Refusal> {
        let mut matched = vec![true; self.tokens.len()];
        hunks.iter().for_each(|h| matched[h.old.clone()].fill(false));
        let text = |h: &Hunk| new[h.new.clone()].iter().map(|t| t.text.as_str()).collect::<String>();
        let coming: Vec<String> = hunks.iter().map(text).collect();
        for t in &self.things {
            if hunks.iter().any(|h| new[h.new.clone()].iter().any(|n| n.text == t.says)) {
                let lost = self.tokens.iter().zip(&matched).any(|(o, m)| !m && o.thing.is_some_and(|k| self.things[k].says == t.says));
                if lost || !t.words {
                    return Err(Refusal::Moved(t.says.clone()));
                }
            }
        }
        // (It can be there as text someone wrote.)
        let written: String = self.tokens.iter().filter(|t| t.thing.is_none()).map(|t| t.text.as_str()).collect();
        for text in &coming {
            for kind in ["[footnote ", "[endnote ", "[picture]", "[picture, ", PAGE_BREAK, COLUMN_BREAK] {
                if let Some(at) = text.find(kind).filter(|_| !written.contains(kind)) {
                    let to = text[at..].find(']').map_or(text.len(), |n| at + n + 1);
                    return Err(Refusal::Unknown(text[at..to].to_string()));
                }
            }
        }
        // Leaving out only what isn't text takes it out.
        let missing = |h: &Hunk| self.tokens[h.old.clone()].iter().any(|t| t.thing.is_some_and(|t| !self.things[t].floats));
        let nothing_else = |t: &Token| t.thing.is_some() || t.text.trim().is_empty();
        let only =
            hunks.iter().any(missing) && hunks.iter().all(|h| h.new.is_empty() && self.tokens[h.old.clone()].iter().all(nothing_else));

        // Links whose words the new text has somewhere else go along with them.
        let mut moved: Vec<(usize, Range<usize>, &Holder)> = Vec::new();
        for h in &self.holders {
            let mut inside = self.tokens.iter().zip(&matched).filter(|(t, _)| holds(&h.at, &t.at)).peekable();
            if inside.peek().is_none() || inside.any(|(t, m)| *m && (t.letters() > 0 || t.thing.is_some())) {
                continue;
            }
            let says: String = self.tokens.iter().filter(|t| holds(&h.at, &t.at)).map(|t| t.text.as_str()).collect();
            let found = coming.iter().enumerate().filter(|_| h.link.is_some()).find_map(|(k, text)| Some((k, word_in(text, &says)?)));
            if let Some((k, at)) = found {
                moved.push((k, at..at + says.len(), h));
                continue;
            }
            let met = || hunks.iter().filter(|k| self.tokens[k.old.clone()].iter().any(|t| meets(&h.at, &t.at)));
            if met().any(|k| !k.new.is_empty()) && !met().all(|k| self.all_in(k, h)) {
                return Err(Refusal::Within(says));
            }
        }

        let mut changes = Vec::new();
        for (k, h) in hunks.iter_mut().enumerate() {
            let old = &self.tokens[h.old.clone()];
            if let Some(held) = self.holders.iter().find(|c| c.prompts && old.iter().any(|t| meets(&c.whole, &t.at))) {
                let says = self.tokens.iter().filter(|t| holds(&held.at, &t.at)).map(|t| t.text.as_str()).collect();
                return Err(Refusal::Prompt(says));
            }
            let deletes = h.new.is_empty();
            let has_text = |r: &[Token]| r.iter().any(|t| t.letters() > 0);
            // Its paragraph goes on in another, so only a word beside it says where it is.
            let joins = old.iter().any(|t| t.text == "\n" && !t.soft);
            let mut stays = vec![false; old.len()];
            for (i, t) in old.iter().enumerate() {
                let Some(thing) = t.thing.map(|t| &self.things[t]) else { continue };
                let line = self.line_of(t);
                let beside = |i: usize| self.tokens.get(i).is_some_and(|t| t.text != "\n" && holds(&line, &t.at));
                let alone = deletes && !self.tokens.iter().zip(&matched).any(|(t, m)| *m && holds(&line, &t.at));
                stays[i] = if thing.floats {
                    true
                } else if only || alone {
                    false
                } else if thing.words {
                    if !deletes {
                        return Err(Refusal::Words(thing.says.clone()));
                    }
                    false
                } else if !has_text(&old[..i]) && (!joins || beside(h.old.start.wrapping_sub(1))) {
                    true
                } else if deletes {
                    false
                } else if !has_text(&old[i + 1..]) && (!joins || beside(h.old.end)) {
                    true
                } else {
                    return Err(Refusal::Place(thing.says.clone()));
                };
                let said = match stays[i] {
                    _ if thing.at.is_empty() => continue,
                    _ if thing.floats => &mut out.floating,
                    true => &mut out.kept,
                    false => &mut out.gone,
                };
                said.push(thing.says.clone());
            }
            // (The space beside what stays was there for it.)
            let space = |t: &Token| t.text.chars().all(|c| matches!(c, ' ' | '\u{A0}'));
            let stay = |(t, stays): (&Token, &bool)| *stays && !t.at.is_empty();
            let spaces = old.iter().all(|t| t.thing.is_some() || space(t));
            if deletes && !only && spaces && old.iter().zip(&stays).any(stay) {
                continue;
            }
            let pieces = self.pieces(h, &stays);
            let (at, after) = self.place(h, &pieces, &coming[k]);
            let links: Vec<_> = moved.iter().filter(|m| m.0 == k).map(|m| (m.1.clone(), m.2)).collect();
            let (leaves, before) = (self.leaves(h, &stays), self.goes_before(h, &new[h.new.clone()]));
            let paged = h.old.start.checked_sub(1).is_some_and(|i| self.tokens[i].at.is_empty());
            let mut text = self.looking(h, &coming[k], links);
            // New paragraphs after one that's all new aren't in a bookmark that's around it.
            let rest = pieces.last().and_then(|p| self.past_bookmark(h, p.end)).map(|to| (to, cut_line(&mut text)));
            changes.push(Change { leaves, before, paged, text, pieces, at, after });
            if let Some((at, text)) = rest.filter(|(_, text)| !text.is_empty()) {
                changes.push(Change { leaves: None, before: false, paged: false, text, pieces: Vec::new(), at, after: None });
            }
        }
        Ok(changes)
    }

    /// Where the last bookmark ends that's between a place and the end of its paragraph, if a hunk reaches that.
    fn past_bookmark(&self, h: &Hunk, from: u32) -> Option<u32> {
        let ends = self.tokens.get(h.old.end).is_none_or(|t| t.text == "\n" && !t.soft);
        let to = self.tokens.get(h.old.end).map_or(self.end, |t| t.at.start);
        let marks = self.hidden.iter().rev().filter(|(m, kind)| *kind == Hidden::BookmarkEnd && holds(&(from..to), m));
        marks.map(|(m, _)| m.end).next().filter(|_| ends)
    }

    /// The paragraph a token is in.
    fn line_of(&self, t: &Token) -> Range<u32> {
        let i = self.starts.partition_point(|&s| s <= t.at.start);
        self.starts[i.max(1) - 1]..self.starts.get(i).map_or(self.end, |s| s - 1)
    }

    /// What goes of a hunk's text: not what an agent doesn't see, unless it's of something that goes whole.
    fn pieces(&self, h: &Hunk, stays: &[bool]) -> Vec<Range<u32>> {
        let gone = || self.tokens[h.old.clone()].iter().zip(stays).filter(|(_, stays)| !**stays).map(|(t, _)| t);
        let mut whole: Vec<Range<u32>> = Vec::new();
        for c in self.holders.iter().filter(|c| c.link.is_none() && h.new.is_empty() && !h.old.is_empty()) {
            let within = || self.tokens.iter().filter(|t| holds(&c.at, &t.at));
            let only_it = self.tokens[h.old.clone()].iter().all(|t| t.text.trim().is_empty() || holds(&c.at, &t.at));
            if !only_it && within().next().is_some() && within().all(|t| gone().any(|g| g.at == t.at)) {
                whole.push(c.whole.clone());
            }
        }
        whole.extend(gone().filter_map(|t| t.thing).map(|t| self.things[t].at.clone()));
        let mut all = whole.clone();
        all.extend(gone().map(|t| t.at.clone()));
        sort_by(&mut all, |a, b| a.start.cmp(&b.start));
        let mut out: Vec<Range<u32>> = Vec::new();
        for r in all {
            match out.last_mut().filter(|last| r.start <= last.end) {
                Some(last) => last.end = last.end.max(r.end),
                None => out.push(r),
            }
        }
        for (mark, _) in self.hidden.iter().filter(|(m, _)| !whole.iter().any(|w| holds(w, m))) {
            let mut i = 0;
            while i < out.len() {
                if meets(&out[i], mark) {
                    let rest = mark.end.min(out[i].end)..out[i].end;
                    out[i].end = mark.start.max(out[i].start);
                    out.insert(i + 1, rest);
                    i += 1;
                }
                i += 1;
            }
            out.retain(|r| r.start < r.end);
        }
        out
    }

    /// Where a hunk's new text goes, and after which of `pieces`.
    fn place(&self, h: &Hunk, pieces: &[Range<u32>], text: &str) -> (u32, Option<usize>) {
        // (After what stays, when that's all there is.)
        let before = if pieces.is_empty() { h.old.end } else { h.old.start };
        let lo = before.checked_sub(1).map_or(0, |i| self.tokens[i].at.end);
        if text.is_empty() {
            return (pieces.first().map_or(lo, |p| p.start), None);
        }
        if !pieces.is_empty() {
            let size = |p: &Range<u32>| self.tokens[h.old.clone()].iter().filter(|t| holds(p, &t.at)).map(Token::letters).sum::<usize>();
            // In the control it's all in, or else out of any. And in a bookmark that would be left with nothing.
            let fits = |p: &Range<u32>| self.holders.iter().filter(|c| c.link.is_none()).all(|c| !meets(&c.at, p) || self.all_in(h, c));
            let marked = |p: &Range<u32>| {
                let opens =
                    self.hidden.iter().any(|(m, kind)| *kind == Hidden::BookmarkStart && m.end == p.start && m.start >= pieces[0].start);
                opens && self.hidden.iter().any(|(m, kind)| *kind == Hidden::BookmarkEnd && m.start == p.end)
            };
            let best = (0..pieces.len()).rev().max_by_key(|&i| (fits(&pieces[i]), marked(&pieces[i]), size(&pieces[i])));
            return (pieces[best.unwrap_or(0)].start, best);
        }
        // Between two words: after the end of what the first is in, but in a bookmark that reaches the paragraph's. (A new
        // paragraph isn't in the one it had.)
        let line = !text.contains('\n');
        let hi = self.tokens.get(h.old.end).map_or(self.end, |t| t.at.start);
        let (starts, ends) = (self.starts.contains(&lo), self.starts.contains(&(hi + 1)) || hi == self.end);
        let between = self.hidden.iter().filter(|(m, _)| holds(&(lo..hi), m));
        let mut at = lo;
        for (m, kind) in between {
            match kind {
                Hidden::BookmarkStart if line && starts && m.start == at => at = m.end,
                Hidden::BookmarkEnd if !line || !ends => at = m.end,
                Hidden::Closes => at = m.end,
                _ => {}
            }
        }
        (at, None)
    }

    /// A hunk's new text, looking like what it replaces or is put in between. `links` go on parts of it.
    fn looking(&self, h: &Hunk, text: &str, mut links: Vec<(Range<usize>, &Holder)>) -> Vec<Run> {
        if text.is_empty() {
            return Vec::new();
        }
        let like = self.sample(h);
        let run = |text: &str, like: &Run| Run { text: text.to_string(), tracked: Default::default(), ..like.clone() };
        sort_by(&mut links, |a, b| a.0.start.cmp(&b.0.start));
        let mut out = Vec::new();
        let mut at = 0;
        for (r, held) in links {
            let Some((_, first)) = self.runs.iter().find(|(at, _)| meets(at, &held.at)).filter(|_| at <= r.start) else { continue };
            out.extend((at < r.start).then(|| run(&text[at..r.start], &like)));
            out.push(run(&text[r.clone()], &plain(first)));
            at = r.end;
        }
        out.extend((at < text.len()).then(|| run(&text[at..], &like)));
        out
    }

    /// The run that a hunk's new text looks like.
    fn sample(&self, h: &Hunk) -> Run {
        let old = &self.tokens[h.old.clone()];
        let letters_of = |at: &Range<u32>, r: &(Range<u32>, Run)| {
            let (a, b) = (at.start.max(r.0.start), at.end.min(r.0.end));
            if a < b {
                1 + letters(r.1.text.get((a - r.0.start) as usize..(b - r.0.start) as usize).unwrap_or("")) * 8
            } else {
                0
            }
        };
        let alike = |a: &Run, b: &Run| a.props == b.props && a.link == b.link;
        // The look that most of some text has.
        let most = |places: &[Range<u32>], linked: bool| {
            let mut tally: Vec<(&Run, usize)> = Vec::new();
            for r in self.runs.iter().filter(|r| linked || r.1.link.is_none()) {
                let n: usize = places.iter().map(|at| letters_of(at, r)).sum();
                match tally.iter_mut().find(|t| alike(t.0, &r.1)) {
                    Some(t) => t.1 += n,
                    None => tally.push((&r.1, n)),
                }
            }
            let mut best: Option<(&Run, usize)> = None;
            for t in tally {
                if t.1 > best.map_or(0, |b| b.1) {
                    best = Some(t);
                }
            }
            best.map(|b| b.0)
        };
        let in_link = old.iter().any(|t| t.letters() > 0) && self.holders.iter().any(|c| c.link.is_some() && self.all_in(h, c));
        let places: Vec<Range<u32>> = old.iter().filter(|t| t.thing.is_none() && t.text != "\n").map(|t| t.at.clone()).collect();
        if let Some(r) = most(&places, in_link) {
            return plain(r);
        }
        let lo = h.old.start.checked_sub(1).map_or(0, |i| self.tokens[i].at.end);
        let hi = self.tokens.get(h.old.end).map_or(self.end, |t| t.at.start);
        let line = self.line_of(&Token { text: String::new(), at: lo..lo, thing: None, soft: false });
        if !self.runs.iter().any(|r| r.0.start >= line.start && r.0.end <= line.end) {
            let mark = &self.marks[self.starts.partition_point(|&s| s <= lo).max(1) - 1];
            return Run { props: mark.as_deref().cloned().unwrap_or_default(), ..Default::default() };
        }
        // (A thing between says nothing of how text beside it looks.)
        let before = self.runs.iter().rev().find(|r| r.0.start < lo && r.0.end > line.start).map(|r| &r.1);
        let after = self.runs.iter().find(|r| r.0.end > hi && r.0.start < line.end).map(|r| &r.1);
        match (before, after) {
            (Some(a), Some(b)) if alike(a, b) || a.link.is_some() && a.link == b.link => plain(a),
            (a, b) => {
                let usual = most(std::slice::from_ref(&line), false);
                let beside: Vec<&Run> = [a, b].into_iter().flatten().filter(|r| r.link.is_none()).collect();
                let like = beside.iter().copied().find(|r| usual.is_some_and(|u| u.props == r.props));
                // (At the end of a paragraph nothing says that the last words' look goes on.)
                let like = like.or(usual.filter(|_| a.is_none() || b.is_none()));
                match like.or(beside.first().copied()).or(usual) {
                    Some(r) => plain(r),
                    // Only links: as they'd look without one.
                    None => a.or(b).map_or_else(Run::default, |r| {
                        let mut props = r.props.clone();
                        (props.color, props.underline) = (None, None);
                        props.style = props.style.filter(|s| s != "Hyperlink");
                        Run { props, ..Default::default() }
                    }),
                }
            }
        }
    }
}

/// Where `text` has `words`, not in the middle of others.
fn word_in(text: &str, words: &str) -> Option<usize> {
    let apart = |c: Option<char>| c.is_none_or(|c| !c.is_alphanumeric());
    let found = text.match_indices(words).map(|(at, _)| at);
    found.into_iter().find(|&at| apart(text[..at].chars().next_back()) && apart(text[at + words.len()..].chars().next()))
}

/// Takes the text from the first line feed on out of some runs.
fn cut_line(text: &mut Vec<Run>) -> Vec<Run> {
    let Some((i, at)) = text.iter().enumerate().find_map(|(i, r)| Some((i, r.text.find('\n')?))) else { return Vec::new() };
    let mut rest = text.split_off(i);
    if at > 0 {
        let line = Run { text: rest[0].text[..at].to_string(), ..rest[0].clone() };
        rest[0].text.drain(..at);
        text.push(line);
    }
    rest
}

/// How a run looks, with the markup of it that isn't read, but not that it's a change.
fn plain(r: &Run) -> Run {
    let origin = match r.origin.get() {
        Some(o) if o.path(ns::W, &["rPr", "rPrChange"]).is_some() => {
            let mut o = o.clone();
            if let Some(pr) = o.child_mut(ns::W, "rPr") {
                pr.remove_children(ns::W, "rPrChange");
            }
            Origin::new(o)
        }
        _ => r.origin.clone(),
    };
    Run { text: String::new(), props: r.props.clone(), link: r.link.clone(), tracked: Default::default(), origin }
}

/// Joins tokens that say what something that isn't text does, one after the other.
fn merged(tokens: Vec<Token>, whole: &[Vec<String>]) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::with_capacity(tokens.len());
    let mut i = 0;
    while i < tokens.len() {
        let fits =
            |s: &&Vec<String>| tokens.len() - i >= s.len() && s.iter().zip(&tokens[i..]).all(|(s, t)| *s == t.text && t.thing.is_none());
        let n = whole.iter().find(fits).map_or(1, Vec::len);
        let mut t = tokens[i].clone();
        for more in &tokens[i + 1..i + n] {
            t.text.push_str(&more.text);
            t.at.end = more.at.end;
        }
        out.push(t);
        i += n;
    }
    out
}

/// Joins the tokens of each sentence that are only text.
fn by_sentence(tokens: &[Token]) -> Vec<Token> {
    let mut out: Vec<Token> = Vec::new();
    for t in tokens {
        let alone = |t: &Token| t.thing.is_some() || t.text == "\n" || t.text.starts_with('[') && t.text.len() > 1;
        let over = |last: &Token| last.text.trim_end_matches(' ').ends_with(['.', '!', '?', '。']) && !t.text.starts_with(' ');
        match out.last_mut().filter(|last| !alone(last) && !alone(t) && !over(last)) {
            Some(last) => {
                last.text.push_str(&t.text);
                last.at.end = t.at.end;
            }
            None => out.push(t.clone()),
        }
    }
    out
}

/// The new text's tokens, and what differs.
fn compare(old: &Old, lines: &[Line]) -> Result<(Vec<Token>, Vec<Hunk>), Refusal> {
    let whole = old.sequences();
    let mut new = Vec::new();
    for (k, line) in lines.iter().enumerate() {
        let token = |text: &str| Token { text: text.to_string(), at: 0..0, thing: None, soft: false };
        if k > 0 {
            // (`soft` says here that it can be a line break.)
            new.push(Token { soft: !line.styled, ..token("\n") });
        }
        let mut of_line = Vec::new();
        for word in words(&line.text) {
            let mut from = 0;
            for to in old.cuts(word).into_iter().chain([word.len()]) {
                of_line.push(token(&word[from..to]));
                from = to;
            }
        }
        new.extend(merged(of_line, &whole));
    }
    let pairs = |a: &[Token], b: &[Token]| {
        let prefix = a.iter().zip(b).take_while(|(a, b)| same(a, b)).count();
        let suffix = a[prefix..].iter().rev().zip(b[prefix..].iter().rev()).take_while(|(a, b)| same(a, b)).count();
        (prefix, suffix, (a.len() - prefix - suffix).saturating_mul(b.len() - prefix - suffix))
    };
    let mut kept;
    if pairs(&old.tokens, &new).2 <= MAX_PAIRS {
        kept = common(&old.tokens, &new);
    } else {
        // Sentences that are the same, then the words of what's between them.
        let (a, b) = (by_sentence(&old.tokens), by_sentence(&new));
        if pairs(&a, &b).2 > MAX_PAIRS {
            return Err(Refusal::Long);
        }
        let starts = |coarse: &[Token], fine: &[Token]| {
            let mut out = vec![0];
            let mut i = 0;
            for t in coarse {
                let mut len = 0;
                while len < t.text.len() {
                    len += fine[i].text.len();
                    i += 1;
                }
                out.push(i);
            }
            out
        };
        let (fa, fb) = (starts(&a, &old.tokens), starts(&b, &new));
        kept = Vec::new();
        let (mut i, mut j) = (0, 0);
        for (x, y) in common(&a, &b).into_iter().chain([(a.len(), b.len())]) {
            let (gap_a, gap_b) = (&old.tokens[i..fa[x]], &new[j..fb[y]]);
            if pairs(gap_a, gap_b).2 <= MAX_PAIRS {
                kept.extend(common(gap_a, gap_b).into_iter().map(|(p, q)| (p + i, q + j)));
            }
            if x < a.len() {
                kept.extend((0..fa[x + 1] - fa[x]).map(|n| (fa[x] + n, fb[y] + n)));
                (i, j) = (fa[x + 1], fb[y + 1]);
            }
        }
    }
    let mut hunks = tidied(old, &new, kept);
    slide(old, &new, &mut hunks);
    let mut i = 0;
    let mut j = 0;
    for h in hunks.iter().chain([&Hunk { old: old.tokens.len()..old.tokens.len(), new: new.len()..new.len() }]) {
        while j < h.new.start {
            new[j].soft = old.tokens[i].soft;
            (i, j) = (i + 1, j + 1);
        }
        new[h.new.clone()].iter_mut().for_each(|t| t.soft = false);
        (i, j) = (h.old.end, h.new.end);
    }
    Ok((new, hunks))
}

fn same(a: &Token, b: &Token) -> bool {
    a.text == b.text && (!a.soft || b.soft)
}

/// The tokens both have, in order, that say the most.
fn common(a: &[Token], b: &[Token]) -> Vec<(usize, usize)> {
    let prefix = a.iter().zip(b).take_while(|(a, b)| same(a, b)).count();
    let suffix = a[prefix..].iter().rev().zip(b[prefix..].iter().rev()).take_while(|(a, b)| same(a, b)).count();
    // (A plain word at either end can be the twin of a thing in the middle, which has to win.)
    let things = a.iter().any(|t| t.thing.is_some());
    let (prefix, suffix) = if things && a.len().saturating_mul(b.len()) <= MAX_PAIRS { (0, 0) } else { (prefix, suffix) };
    let (x, y) = (&a[prefix..a.len() - suffix], &b[prefix..b.len() - suffix]);
    let (n, m) = (x.len(), y.len());
    // (A field's words can be somewhere else in the text as well. What's around them says which are meant.)
    let marks = |t: &Token| t.thing.is_some() && t.text.starts_with('[');
    let weight = |t: &Token| match t {
        t if marks(t) => THING,
        t if t.text == "\n" => 24,
        t => 1 + 2 * (letters(&t.text) as u32).min(64),
    };
    // Which way the best goes from each pair: past the old one, past the new one, or both.
    let mut way = vec![0u8; n * m];
    let mut below = vec![0u32; m + 1];
    let mut row = vec![0u32; m + 1];
    for i in (0..n).rev() {
        row[m] = 0;
        let w = weight(&x[i]);
        for j in (0..m).rev() {
            let (mut best, mut to) = (below[j], 0);
            if row[j + 1] > best {
                (best, to) = (row[j + 1], 1);
            }
            if same(&x[i], &y[j]) && below[j + 1] + w >= best {
                (best, to) = (below[j + 1] + w, 2);
            }
            row[j] = best;
            way[i * m + j] = to;
        }
        std::mem::swap(&mut row, &mut below);
    }
    let mut out: Vec<(usize, usize)> = (0..prefix).map(|i| (i, i)).collect();
    let (mut i, mut j) = (0, 0);
    while i < n && j < m {
        match way[i * m + j] {
            0 => i += 1,
            1 => j += 1,
            _ => {
                out.push((prefix + i, prefix + j));
                (i, j) = (i + 1, j + 1);
            }
        }
    }
    out.extend((0..suffix).map(|k| (a.len() - suffix + k, b.len() - suffix + k)));
    out
}

/// What's between the tokens in `kept`, without the ones in it that only look kept: spaces between two changes, and
/// the few small words that a text and a new one have in common.
fn tidied(old: &Old, new: &[Token], kept: Vec<(usize, usize)>) -> Vec<Hunk> {
    let (n, m) = (old.tokens.len(), new.len());
    let mut hunks: Vec<Hunk> = Vec::new();
    let (mut i, mut j) = (0, 0);
    for (x, y) in kept.into_iter().chain([(n, m)]) {
        if (i, j) != (x, y) {
            hunks.push(Hunk { old: i..x, new: j..y });
        }
        (i, j) = (x + 1, y + 1);
    }
    let sum = |t: &[Token]| t.iter().map(Token::letters).sum::<usize>();
    let usual = old.sample(&Hunk { old: 0..n, new: 0..0 }).props;
    // Words with a look of their own hold on to it. What's beside something that isn't text says where that goes.
    let stands_out = |t: &Token| {
        t.thing.is_some()
            || t.text == "\n"
            || t.letters() >= 4 && old.runs.iter().any(|(at, r)| meets(at, &t.at) && (r.link.is_some() || r.props != usual))
    };
    let odd = |h: &Hunk| old.tokens[h.old.clone()].iter().any(|t| t.thing.is_some());
    // How much of each stretch between line ends is kept.
    let share = |at: usize| {
        let ends = |t: &&Token| t.text == "\n";
        let from = old.tokens[..at].iter().rposition(|t| ends(&t)).map_or(0, |i| i + 1);
        let to = old.tokens[at..].iter().position(|t| ends(&t)).map_or(n, |i| at + i);
        let all = sum(&old.tokens[from..to]);
        let (mut went, mut came) = (0, 0);
        for h in hunks.iter().filter(|h| h.old.start <= to && h.old.end >= from) {
            went += sum(&old.tokens[h.old.start.max(from)..h.old.end.min(to)]);
            came += sum(&new[h.new.clone()]);
        }
        let left = all.saturating_sub(went);
        left as f64 / (left + went.max(came)).max(1) as f64
    };
    let mut out: Vec<Hunk> = Vec::new();
    for h in &hunks {
        let Some(last) = out.last_mut() else {
            out.push(h.clone());
            continue;
        };
        let between = &old.tokens[last.old.end..h.old.start];
        let size = sum(between);
        let small = |h: &Hunk| size <= sum(&old.tokens[h.old.clone()]).max(sum(&new[h.new.clone()]));
        let share = share(last.old.end);
        // (Words in a link are told by what stays on both sides of them, so they don't go with others' changes.)
        let apart = old.holders.iter().any(|c| {
            let within = |h: &Hunk| !h.old.is_empty() && old.tokens[h.old.clone()].iter().all(|t| holds(&c.at, &t.at));
            within(last) != within(h)
        });
        let few = share < 0.3 || share < 0.5 && small(last) && small(h) && !odd(last) && !odd(h) && !apart;
        let joins = !between.iter().any(stands_out) && (size == 0 || few);
        if joins {
            (last.old.end, last.new.end) = (h.old.end, h.new.end);
        } else {
            out.push(h.clone());
        }
    }
    out
}

/// Text that's only put in or taken out can often be read at more than one place: `b ` or ` b` of `a b c`. It's taken
/// with the line feed before it, so that the paragraphs around it stay whole, or else with the space after it.
fn slide(old: &Old, new: &[Token], hunks: &mut [Hunk]) {
    for k in 0..hunks.len() {
        let h = hunks[k].clone();
        let low = k.checked_sub(1).map_or(0, |k| hunks[k].old.end);
        let high = hunks.get(k + 1).map_or(old.tokens.len(), |h| h.old.start);
        let adds = h.old.is_empty();
        if !adds && !h.new.is_empty() {
            continue;
        }
        let side = |h: &Hunk| if adds { &new[h.new.clone()] } else { &old.tokens[h.old.clone()] };
        let moved = |h: &Hunk, by: isize| Hunk {
            old: h.old.start.wrapping_add_signed(by)..h.old.end.wrapping_add_signed(by),
            new: h.new.start.wrapping_add_signed(by)..h.new.end.wrapping_add_signed(by),
        };
        let alike = |t: &Token, o: &Token| same(o, t) && (adds || o.soft == t.soft) && o.thing.is_none() && t.thing.is_none();
        let back = |h: &Hunk| h.old.start > low && side(h).last().is_some_and(|t| alike(t, &old.tokens[h.old.start - 1]));
        let on = |h: &Hunk| h.old.end < high && side(h).first().is_some_and(|t| alike(t, &old.tokens[h.old.end]));
        let starts = |h: &Hunk, what: fn(&str) -> bool| side(h).first().is_some_and(|t| what(&t.text));
        let mut best = h.clone();
        while back(&best) {
            best = moved(&best, -1);
        }
        let mut all = vec![best.clone()];
        while on(&best) {
            best = moved(&best, 1);
            all.push(best.clone());
        }
        let found = all.iter().find(|h| starts(h, |t| t == "\n")).or_else(|| {
            let ends = |h: &&Hunk| side(h).last().is_some_and(|t| t.text.starts_with(' ')) && !starts(h, |t| t.starts_with(' '));
            all.iter().find(ends)
        });
        if let Some(found) = found {
            hunks[k] = found.clone();
        }
    }
}

#[cfg(test)]
#[path = "rewrite_tests.rs"]
mod tests;
