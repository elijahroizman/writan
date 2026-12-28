//! Following what a document lets people do with it ([`Restriction`]), and changing that.
//!
//! An edit is made and then looked at: what the blocks it touched say outside the parts that are left open has to be as it
//! was. So typing, pasting, deleting, formatting and what agents do all go by the same rule. Parts left open are what
//! `w:permStart` gives everyone, and in a form, what's in its controls and fields and in sections that aren't protected.
//! Exceptions for named people are kept, and give nobody anything here.

use std::hash::{Hash, Hasher};

use office_core::formats::docx::controls as marks;
use office_core::model::{Block, Cell, Inline, Origin, Paragraph, RunProps};
use office_core::xml::{ns, Element};
use office_engine::edit::Splice;
use office_engine::pos::{self, Pos, Selection};
use office_engine::text;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};

use super::controls::ControlKind;
use super::section_edit::ends_section;
use super::{on_demand, StoryId, WStep, WordView};
use crate::restriction::{protection, restriction, set_protection, Restriction};

/// What the page has to know of a restriction.
#[derive(Clone, Debug, Serialize)]
pub struct RestrictionState {
    pub kind: Restriction,
    /// Whether it takes a password to change it.
    pub password: bool,
    /// Whether the text at the caret can be changed.
    pub open: bool,
}

/// A restriction to put on the document, or with no `kind` the end of the one there is.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct RestrictionDraft {
    pub kind: Option<Restriction>,
    /// The new password's, in base64. (The page checks the old one: it's the page that knows what was typed.)
    pub hash: String,
    pub salt: String,
    pub spins: u32,
    /// Leaves the selected text open for everyone.
    pub except: bool,
}

/// What's open at some place, going through a story from its start.
#[derive(Clone, Debug, Default, PartialEq)]
struct Open {
    /// In a form, where what's in controls and fields is.
    form: bool,
    /// The ranges everyone may edit that have started, by id.
    ranges: Vec<String>,
    /// The controls and fields, and whether each lets something be typed in it.
    inside: Vec<(String, bool)>,
}

impl Open {
    fn now(&self) -> bool {
        !self.ranges.is_empty() || self.form && self.inside.last().is_some_and(|i| i.1)
    }

    /// Goes past the start or the end of a range. Answers whether that's what `el` is.
    fn range(&mut self, el: &Element) -> bool {
        let id = el.attr_ns(ns::W, "id").unwrap_or("");
        if el.is(ns::W, "permStart") {
            if el.attr_ns(ns::W, "edGrp") == Some("everyone") {
                self.ranges.push(id.to_string());
            }
            return true;
        }
        if el.is(ns::W, "permEnd") {
            self.ranges.retain(|r| r != id);
            return true;
        }
        false
    }

    fn enter(&mut self, control: &Element) {
        self.inside.push((marks::key(control).unwrap_or("").to_string(), ControlKind::of(control) != ControlKind::Other));
    }

    /// Goes past an inline that isn't text. Answers what it is when it stays, whatever's open: the edge of something.
    fn past(&mut self, i: &Inline) -> Option<String> {
        if let Some(control) = marks::starts(i) {
            self.enter(control);
            return Some(format!("[{}", marks::key(control).unwrap_or("")));
        }
        if let Some(key) = marks::ends(i) {
            if let Some(at) = self.inside.iter().rposition(|k| k.0 == key) {
                self.inside.truncate(at);
            }
            return Some(format!("]{key}"));
        }
        let Inline::Raw { xml } = i else { return None };
        if self.range(xml) {
            return Some(xml.to_xml_string());
        }
        let mark = xml.child(ns::W, "fldChar").filter(|_| self.form)?;
        match mark.attr_ns(ns::W, "fldCharType") {
            Some("begin") => self.inside.push((String::new(), false)),
            // (What an old text field says can be typed over.)
            Some("separate") => {}
            _ => drop(self.inside.pop()),
        }
        Some(xml.to_xml_string())
    }
}

/// What some blocks say that can't be changed, and how: everything outside what's open.
struct Closed(super::Fnv);

impl Closed {
    fn add(&mut self, what: &str) {
        what.hash(&mut self.0);
    }

    fn origin(&mut self, o: &Origin, props: &str) {
        if let Some(el) = o.get().and_then(|o| o.child(ns::W, props)) {
            self.add(&el.to_xml_string());
        }
    }

    fn look(&mut self, props: &RunProps) {
        super::fingerprint::run_props(&mut self.0, props);
    }

    fn blocks(&mut self, blocks: &[Block], open: &mut Open) {
        // The controls around the block before, so that one around several counts once.
        let mut around: Vec<String> = Vec::new();
        for b in blocks {
            let outside = open.inside.len();
            let now: Vec<String> = marks::held(b).filter_map(marks::key).map(str::to_string).collect();
            for (i, control) in marks::held(b).enumerate() {
                open.enter(control);
                if around.get(i) != now.get(i) {
                    self.add(&now[i]);
                }
            }
            around = now;
            match b {
                Block::Paragraph(p) => self.paragraph(p, open),
                Block::Table(t) => {
                    let closed = !open.now();
                    if closed {
                        self.add(&format!("{}x{}{:?}{:?}", t.rows.len(), t.columns.len(), t.columns, t.style));
                        self.origin(&t.origin, "tblPr");
                    }
                    for row in &t.rows {
                        if closed {
                            self.add(&format!("{:?}{}", row.height, row.header));
                            self.origin(&row.origin, "trPr");
                        }
                        row.cells.iter().for_each(|c| self.cell(c, open, closed));
                    }
                }
                Block::Raw { xml, .. } => {
                    if open.range(xml) || !open.now() {
                        self.add(&xml.to_xml_string());
                    }
                }
            }
            open.inside.truncate(outside);
        }
    }

    fn cell(&mut self, c: &Cell, open: &mut Open, closed: bool) {
        if closed {
            self.add(&format!("{}{}{}{:?}", c.col_span, c.row_span, c.covered, c.fill));
            self.origin(&c.origin, "tcPr");
        }
        let outside = open.inside.len();
        for control in marks::around(c) {
            open.enter(control);
            self.add(marks::key(control).unwrap_or(""));
        }
        self.blocks(&c.blocks, open);
        open.inside.truncate(outside);
    }

    fn paragraph(&mut self, p: &Paragraph, open: &mut Open) {
        let outside = open.inside.len();
        for i in &p.content {
            if let Some(edge) = open.past(i) {
                self.add(&edge);
                field(i, open);
                continue;
            }
            if open.now() {
                continue;
            }
            match i {
                // Letter by letter, as an edit beside it can split a run.
                Inline::Text(r) => {
                    let mut look = super::Fnv::default();
                    std::mem::swap(&mut look, &mut self.0);
                    self.look(&r.props);
                    (&r.link.as_ref().map(|l| (&l.url, &l.anchor)), r.tracked.inserted.is_some(), r.tracked.deleted.is_some())
                        .hash(&mut self.0);
                    std::mem::swap(&mut look, &mut self.0);
                    let look = look.finish();
                    r.text.chars().for_each(|c| (c, look).hash(&mut self.0));
                }
                Inline::Image(i) => {
                    self.add(&format!("{}{}x{}{:?}{}", i.media, i.width.0, i.height.0, i.description, i.decorative));
                    if let Some(o) = i.origin.get() {
                        self.add(&o.to_xml_string());
                    }
                }
                Inline::Break { kind, .. } => self.add(&format!("{kind:?}")),
                Inline::Raw { xml } => self.add(&xml.to_xml_string()),
            }
        }
        open.inside.truncate(outside);
        // Its end, which has how it looks.
        if !open.now() {
            super::fingerprint::para_props(&mut self.0, &p.props);
            if let Some(mark) = &p.mark {
                self.look(mark);
            }
            self.origin(&p.origin, "pPr");
            self.add("\n");
        }
    }
}

/// Opens what an old text field says, once past its code.
fn field(i: &Inline, open: &mut Open) {
    let Inline::Raw { xml } = i else { return };
    let Some(mark) = xml.child(ns::W, "fldChar").filter(|_| open.form) else { return };
    let Some(field) = open.inside.last_mut() else { return };
    if mark.path(ns::W, &["ffData", "textInput"]).is_some() {
        field.0 = "text".into();
    } else if mark.attr_ns(ns::W, "fldCharType") == Some("separate") && field.0 == "text" {
        field.1 = true;
    }
}

/// Goes past some blocks, for the ranges that start and end in them. (Controls and fields end where they start.)
fn pass(blocks: &[Block], open: &mut Open) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                for i in &p.content {
                    if let Inline::Raw { xml } = i {
                        open.range(xml);
                    }
                }
            }
            Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).for_each(|c| pass(&c.blocks, open)),
            Block::Raw { xml, .. } => _ = open.range(xml),
        }
    }
}

/// The ids of the ranges in some blocks, everyone's and others'.
fn range_ids(blocks: &[Block], out: &mut Vec<String>) {
    let mut add = |xml: &Element| {
        if xml.is(ns::W, "permStart") {
            out.extend(xml.attr_ns(ns::W, "id").map(str::to_string));
        }
    };
    let mut cells = Vec::new();
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                p.content.iter().filter_map(|i| if let Inline::Raw { xml } = i { Some(xml) } else { None }).for_each(&mut add)
            }
            Block::Table(t) => cells.extend(t.rows.iter().flat_map(|r| &r.cells).map(|c| &c.blocks)),
            Block::Raw { xml, .. } => add(xml),
        }
    }
    cells.into_iter().for_each(|c| range_ids(c, out));
}

impl WordView {
    /// What the document restricts, if anything.
    pub fn restriction(&self) -> Option<Restriction> {
        restriction(&self.doc)
    }

    /// Whether the text, or most of it, can't be changed.
    pub(super) fn closed(&self) -> bool {
        self.restriction().is_some_and(|r| r != Restriction::TrackedChanges)
    }

    pub(super) fn restriction_state(&self) -> Option<RestrictionState> {
        let kind = self.restriction()?;
        let has = |name: &str| protection(&self.doc).is_some_and(|p| p.attr_ns(ns::W, name).is_some_and(|h| !h.is_empty()));
        let open = !self.closed() || on_demand::may_edit(self, &self.sel.focus);
        Some(RestrictionState { kind, password: has("hash") || has("hashValue"), open })
    }

    /// Whether comments can be made, answered and deleted: not where only reading or filling in is allowed.
    pub fn may_comment(&self) -> bool {
        !matches!(self.restriction(), Some(Restriction::ReadOnly | Restriction::Forms))
    }

    /// Takes back steps that aren't edits to text, such as a style's, where only some of the text may be changed.
    /// Answers whether it did.
    pub(super) fn refuse_steps(&mut self, steps: &[WStep]) -> bool {
        if !self.closed() || steps.is_empty() {
            return false;
        }
        steps.iter().rev().for_each(|s| self.undo_step(s));
        self.refused += 1;
        true
    }

    /// Whether something that needs more than an edit to text isn't allowed, which is noted.
    pub(super) fn refused_here(&mut self) -> bool {
        self.closed() && {
            self.refused += 1;
            true
        }
    }

    /// Moves the caret past marks that don't show into text that can be changed, if it's right beside some.
    pub(super) fn step_into_open(&mut self) {
        if self.closed() && self.sel.is_collapsed() {
            if let Some(at) = on_demand::open_beside(self) {
                self.sel = Selection::caret(at);
            }
        }
    }

    /// What's open where the blocks at `index` of a list in a story start.
    fn open_at(&self, story: StoryId, container: &[u32], index: u32) -> Open {
        /// Goes through what's before the place. Answers whether it got there.
        fn walk(blocks: &[Block], to: &[u32], open: &mut Open) -> bool {
            let (at, inner) = to.split_first().map_or((u32::MAX, to), |(at, rest)| (*at, rest));
            for (i, b) in blocks.iter().enumerate() {
                if i as u32 == at {
                    let ([row, col, rest @ ..], Block::Table(t)) = (inner, b) else { return true };
                    marks::held(b).for_each(|c| open.enter(c));
                    let cells =
                        t.rows.iter().enumerate().flat_map(|(r, row)| row.cells.iter().enumerate().map(move |(c, cell)| (r, c, cell)));
                    for (r, c, cell) in cells {
                        if (r as u32, c as u32) == (*row, *col) {
                            marks::around(cell).for_each(|c| open.enter(c));
                            return walk(&cell.blocks, rest, open);
                        }
                        pass(&cell.blocks, open);
                    }
                    return true;
                }
                pass(std::slice::from_ref(b), open);
            }
            true
        }
        let mut open = Open { form: self.restriction() == Some(Restriction::Forms), ..Default::default() };
        walk(self.blocks(story), &[container, &[index]].concat(), &mut open);
        // A form can leave out a section. (Its settings are where it ends.)
        if open.form && story == StoryId::Body {
            let top = container.first().copied().unwrap_or(index) as usize;
            let end = self.blocks(story).get(top..).into_iter().flatten().find_map(ends_section).or(self.last_section());
            let left_out = |s: &Element| s.child(ns::W, "formProt").is_some_and(|f| !crate::on_off(f));
            if end.is_some_and(left_out) {
                open.ranges.push("section".into());
            }
        }
        open
    }

    /// Whether some changes left everything that can't be changed as it was.
    pub(super) fn restriction_allows(&self, story: StoryId, splices: &[Splice]) -> bool {
        splices.iter().all(|s| {
            let open = self.open_at(story, &s.container, s.index);
            let says = |blocks: &[Block]| {
                let (mut open, mut closed) = (open.clone(), Closed(super::Fnv::default()));
                closed.blocks(blocks, &mut open);
                (closed.0.finish(), open.ranges)
            };
            says(&s.removed) == says(&s.inserted)
        })
    }

    pub(super) fn may_edit(&self, at: &Pos) -> bool {
        let mut open = self.open_at(self.story, at.path.container(), at.path.block());
        let blocks = pos::blocks_at(self.blocks(self.story), at.path.container()).unwrap_or(&[]);
        let Some(b @ Block::Paragraph(p)) = blocks.get(at.path.block() as usize) else { return false };
        marks::held(b).for_each(|c| open.enter(c));
        let mut offset = 0;
        for i in &p.content {
            offset += text::inline_len(i);
            if offset > at.offset {
                break;
            }
            open.past(i);
            field(i, &mut open);
        }
        open.now()
    }

    /// The nearest place beside the caret, with only marks between, whose text can be changed.
    pub(super) fn open_beside(&self) -> Option<Pos> {
        let at = &self.sel.focus;
        if self.may_edit(at) {
            return None;
        }
        let p = pos::para(self.blocks(self.story), &at.path)?;
        let spans = text::flat(p).spans;
        [false, true].into_iter().find_map(|forward| {
            let mut to = at.offset;
            loop {
                let i = spans.iter().position(|s| if forward { s.0 == to && s.1 > to } else { s.1 == to && s.0 < to })?;
                let mark = matches!(&p.content[i], Inline::Raw { xml } if xml.is(ns::W, "permStart") || xml.is(ns::W, "permEnd"));
                if !mark && !super::fields::is_mark(&p.content[i]) {
                    return None;
                }
                to = if forward { spans[i].1 } else { spans[i].0 };
                let there = Pos::new(at.path.clone(), to);
                if self.may_edit(&there) {
                    return Some(there);
                }
            }
        })
    }

    /// Restricts the document, or stops that. It's a setting, as tracking is: shared, and not among what undo takes back.
    pub(super) fn restrict(&mut self, draft: &RestrictionDraft) -> bool {
        if draft.except && draft.kind.is_some() && !self.sel.is_collapsed() {
            // (Not by the rules there are now, which this is changing.)
            set_protection(&mut self.doc, None);
            self.leave_open();
        }
        let to = draft.kind.map(|kind| {
            let mut el =
                Element::new(ns::W, "documentProtection").with_attr(ns::W, "edit", kind.name()).with_attr(ns::W, "enforcement", "1");
            if !draft.hash.is_empty() {
                // As Word 2010 and later write it. 14 is SHA-512.
                let spins = draft.spins.to_string();
                for (name, value) in [
                    ("cryptProviderType", "rsaAES"),
                    ("cryptAlgorithmClass", "hash"),
                    ("cryptAlgorithmType", "typeAny"),
                    ("cryptAlgorithmSid", "14"),
                    ("cryptSpinCount", &spins),
                    ("hash", &draft.hash),
                    ("salt", &draft.salt),
                ] {
                    el.set_attr(ns::W, name, value);
                }
            }
            el
        });
        self.shared_extra(json!({ "protect": to.as_ref().map(Element::to_xml_string) }));
        self.take_restriction(to);
        true
    }

    /// Puts a range everyone may edit around the selected text.
    fn leave_open(&mut self) {
        let (from, to) = self.sel.ordered();
        let mut there = Vec::new();
        self.stories().for_each(|story| range_ids(self.blocks(story), &mut there));
        let id = std::iter::repeat_with(|| self.spare_id()).find(|id| !there.contains(id)).unwrap();
        let start = Element::new(ns::W, "permStart").with_attr(ns::W, "id", &id).with_attr(ns::W, "edGrp", "everyone");
        let end = Element::new(ns::W, "permEnd").with_attr(ns::W, "id", &id);
        let root = self.blocks_mut(self.story);
        let mut splices = Vec::new();
        for (at, xml) in [(&to, end), (&from, start)] {
            if let Some(s) = office_engine::edit::change_para(root, &at.path, |p| text::insert_inline(p, at.offset, Inline::Raw { xml })) {
                office_engine::edit::push(&mut splices, s);
            }
        }
        self.record(splices, None, None);
    }

    /// Another copy did that.
    pub(super) fn take_restriction(&mut self, to: Option<Element>) {
        set_protection(&mut self.doc, to);
        self.settings_changed = true;
        self.history.seal();
        self.revision += 1;
    }

    /// The restriction as the document has it, with what its password is checked with, for the page.
    pub fn password_check(&self) -> Option<Value> {
        let p = protection(&self.doc)?;
        let get = |name: &str| p.attr_ns(ns::W, name).unwrap_or("");
        // Of the two ways to write one, Word goes by the older when both are there.
        let (hash, salt, spins, algorithm) = if get("hash").is_empty() {
            (get("hashValue"), get("saltValue"), get("spinCount"), get("algorithmName"))
        } else {
            let sid = match get("cryptAlgorithmSid") {
                "4" => "SHA-1",
                "12" => "SHA-256",
                "13" => "SHA-384",
                "14" => "SHA-512",
                other => other,
            };
            (get("hash"), get("salt"), get("cryptSpinCount"), sid)
        };
        (!hash.is_empty())
            .then(|| json!({ "hash": hash, "salt": salt, "spins": spins.parse::<u32>().unwrap_or(0), "algorithm": algorithm }))
    }
}
