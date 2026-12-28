//! Content controls while the text in them is edited: which one the caret is in, what its settings allow, and its
//! placeholder. In Word's second file (`on_demand`), and only asked for where there is a control (`controls`).

use super::controls::{has_marks, keys, marked, own_prompt, ControlKind, ControlState, PROMPT, PROMPT_STYLE};
use super::{StoryId, WordView};
use office_core::formats::docx::{controls as marks, read_run_props, val};
use office_core::model::{Block, Inline, Paragraph, Run, RunProps};
use office_core::xml::{ns, Element};
use office_engine::edit::{self, Edit, Splice};
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;

/// Where a control is.
#[derive(Clone, Debug)]
pub(super) enum Site {
    /// Between two offsets in a paragraph, without its marks.
    Line(Path, u32, u32),
    /// Around the block at a path and those next to it that are in it too.
    Blocks(Path),
    /// Around a cell, which these are the paragraphs of.
    Cell(Path),
}

#[derive(Clone, Debug)]
pub(super) struct Found {
    pub key: String,
    pub control: Element,
    pub site: Site,
}

fn lock(control: &Element) -> &str {
    control.path(ns::W, &["sdtPr", "lock"]).and_then(val).unwrap_or("")
}

/// Its content can't be edited.
pub(super) fn no_edit(control: &Element) -> bool {
    matches!(lock(control), "contentLocked" | "sdtContentLocked")
}

/// It can't be deleted.
pub(super) fn no_delete(control: &Element) -> bool {
    matches!(lock(control), "sdtLocked" | "sdtContentLocked")
}

/// It shows its placeholder.
pub(super) fn prompts(control: &Element) -> bool {
    control.path(ns::W, &["sdtPr", "showingPlcHdr"]).is_some_and(crate::on_off)
}

/// Says whether it does.
pub(super) fn set_prompts(control: &mut Element, on: bool) {
    let pr = control.child_or_insert(ns::W, "sdtPr");
    pr.remove_children(ns::W, "showingPlcHdr");
    if on {
        pr.place(Element::new(ns::W, "showingPlcHdr"), SDT_PR);
    }
}

/// The children of `w:sdtPr` that come before what kind it is. (ISO 29500's transitional schema takes them in any order, and
/// this is the one Word writes them in.)
pub(super) const SDT_PR: &[&[&str]] =
    &[&["rPr"], &["alias"], &["tag"], &["id"], &["lock"], &["placeholder"], &["temporary"], &["showingPlcHdr"], &["dataBinding"]];

pub(super) fn set_own_prompt(control: &mut Element, prompt: &str) {
    control.set_attr(marks::OWN, PROMPT, prompt);
}

/// The marks in a paragraph: each control's start and where it is, with where it ends once its end is found.
pub(super) fn lines(p: &Paragraph) -> Vec<(&Element, u32, u32)> {
    let mut out: Vec<(&Element, u32, Option<u32>)> = Vec::new();
    let mut at = 0;
    for inline in &p.content {
        let start = at;
        at += text::inline_len(inline);
        if let Some(control) = marks::starts(inline) {
            out.push((control, at, None));
        } else if let Some(key) = marks::ends(inline) {
            if let Some(open) = out.iter_mut().rev().find(|o| o.2.is_none() && marks::key(o.0) == Some(key)) {
                open.2 = Some(start);
            }
        }
    }
    out.into_iter().map(|(control, from, to)| (control, from, to.unwrap_or(at))).collect()
}

/// Each control in some blocks with what it says there, with or without what a tracked change `deleted`.
pub(super) fn said<'a>(blocks: &'a [Block], open: &mut Vec<usize>, out: &mut Vec<(&'a Element, String)>, deleted: bool) {
    fn enter<'a>(control: &'a Element, out: &mut Vec<(&'a Element, String)>) -> usize {
        let there = out.iter().position(|(c, _)| marks::key(c) == marks::key(control));
        there.unwrap_or_else(|| {
            out.push((control, String::new()));
            out.len() - 1
        })
    }
    for b in blocks {
        let outside = open.len();
        open.extend(marks::held(b).map(|c| enter(c, out)).collect::<Vec<_>>());
        match b {
            Block::Paragraph(p) => {
                let inside = open.len();
                for inline in &p.content {
                    if let Some(control) = marks::starts(inline) {
                        open.push(enter(control, out));
                    } else if let Some(key) = marks::ends(inline) {
                        if let Some(at) = open[inside..].iter().rposition(|&i| marks::key(out[i].0) == Some(key)) {
                            open.remove(inside + at);
                        }
                    } else {
                        let says = match inline {
                            Inline::Text(r) if r.tracked.deleted.is_some() && !deleted => "",
                            Inline::Text(r) => &r.text,
                            _ if super::fields::is_mark(inline) => "",
                            _ => "\u{FFFC}",
                        };
                        open.iter().for_each(|&i| out[i].1.push_str(says));
                    }
                }
                open.truncate(inside);
                open.iter().for_each(|&i| out[i].1.push('\n'));
            }
            Block::Table(t) => {
                for cell in t.rows.iter().flat_map(|r| &r.cells) {
                    let outside = open.len();
                    open.extend(marks::around(cell).map(|c| enter(c, out)).collect::<Vec<_>>());
                    said(&cell.blocks, open, out, deleted);
                    open.truncate(outside);
                }
            }
            Block::Raw { .. } => {}
        }
        open.truncate(outside);
    }
}

/// The controls around all of some blocks.
pub(super) fn shared<'a>(blocks: impl Iterator<Item = &'a Block>) -> Vec<&'a Element> {
    let mut out: Option<Vec<&Element>> = None;
    for b in blocks {
        out = Some(match out {
            None => marks::held(b).collect(),
            Some(all) => all.into_iter().zip(marks::held(b)).take_while(|(a, b)| marks::key(a) == marks::key(b)).map(|(a, _)| a).collect(),
        });
    }
    out.unwrap_or_default()
}

impl WordView {
    /// The controls a place in the story being edited is in, the innermost first.
    pub(super) fn controls_at(&self, at: &Pos) -> Vec<Found> {
        let blocks = self.blocks(self.story);
        let found = |control: &Element, site: Site| Found { key: marks::key(control).unwrap_or("").into(), control: control.clone(), site };
        let mut out = Vec::new();
        if let Some(p) = pos::para(blocks, &at.path).filter(|p| has_marks(p)) {
            let around = lines(p).into_iter().filter(|&(_, from, to)| from <= at.offset && at.offset <= to);
            out.extend(around.map(|(c, from, to)| found(c, Site::Line(at.path.clone(), from, to))));
            out.reverse();
        }
        let mut path = at.path.clone();
        loop {
            if let Some(b) = pos::blocks_at(blocks, path.container()).and_then(|b| b.get(path.block() as usize)) {
                let mut held: Vec<Found> = marks::held(b).map(|c| found(c, Site::Blocks(path.clone()))).collect();
                held.reverse();
                out.append(&mut held);
            }
            let Some((table, row, col)) = path.cell() else { break };
            if let Some(Block::Table(t)) = pos::blocks_at(blocks, table.container()).and_then(|b| b.get(table.block() as usize)) {
                if let Some(cell) = t.rows.get(row as usize).and_then(|r| r.cells.get(col as usize)) {
                    let mut around: Vec<Found> = marks::around(cell).map(|c| found(c, Site::Cell(path.clone()))).collect();
                    around.reverse();
                    out.append(&mut around);
                }
            }
            path = table;
        }
        out.retain(|f| f.control.local == "sdt");
        out
    }

    /// The one the selection is in, if it's all in one.
    pub(super) fn control_here(&self) -> Option<Found> {
        let (from, to) = self.sel.ordered();
        let there = self.controls_at(&to);
        if from == to {
            return there.into_iter().next();
        }
        let keys: Vec<String> = self.controls_at(&from).into_iter().map(|f| f.key).collect();
        there.into_iter().find(|f| keys.contains(&f.key))
    }

    pub(super) fn control_said_here(&self) -> Option<ControlState> {
        let here = self.control_here()?;
        let kind = ControlKind::of(&here.control);
        Some(ControlState { kind, locked: no_edit(&here.control), key: here.key })
    }

    /// The blocks a control is around: the list they're in, and the first and last.
    pub(super) fn blocks_of(&self, key: &str, path: &Path) -> (Vec<u32>, u32, u32) {
        let list = pos::blocks_at(self.blocks(self.story), path.container()).unwrap_or(&[]);
        let at = path.block() as usize;
        let inside = |b: &Block| marks::held(b).any(|c| marks::key(c) == Some(key));
        let first = at - list[..at.min(list.len())].iter().rev().take_while(|b| inside(b)).count();
        let last = at + list[(at + 1).min(list.len())..].iter().take_while(|b| inside(b)).count();
        (path.container().to_vec(), first as u32, last as u32)
    }

    /// Everything in a control.
    pub(super) fn control_range(&self, f: &Found) -> Selection {
        let blocks = self.blocks(self.story);
        let within = |container: &[u32], first: u32, last: u32| {
            let end = |path: &Path| pos::para(blocks, path).map_or(0, text::len);
            let from = pos::first_para_from(blocks, container, first).unwrap_or_default();
            let to = pos::last_para_upto(blocks, container, last).unwrap_or_default();
            let offset = end(&to);
            Selection { anchor: Pos::new(from, 0), focus: Pos::new(to, offset) }
        };
        match &f.site {
            Site::Line(path, from, to) => Selection { anchor: Pos::new(path.clone(), *from), focus: Pos::new(path.clone(), *to) },
            Site::Blocks(path) => {
                let (container, first, last) = self.blocks_of(&f.key, path);
                within(&container, first, last)
            }
            Site::Cell(path) => {
                let last = pos::blocks_at(blocks, path.container()).map_or(0, |b| b.len().saturating_sub(1));
                within(path.container(), 0, last as u32)
            }
        }
    }

    /// What the control the caret is in takes up, to outline it, and whether that's whole paragraphs. A long one, such
    /// as one around a whole document, has no outline.
    pub(super) fn control_outline(&self) -> Option<(Selection, bool)> {
        const MOST: u32 = 40;
        let f = self.control_here().filter(|_| self.story == StoryId::Body)?;
        if let Site::Blocks(path) = &f.site {
            let (_, first, last) = self.blocks_of(&f.key, path);
            if last - first > MOST {
                return None;
            }
        }
        Some((self.control_range(&f), !matches!(f.site, Site::Line(..))))
    }

    /// Changes a control's settings, or with `None` takes the control away and leaves what's in it.
    pub(super) fn put_control(&mut self, f: &Found, to: Option<&Element>) -> Vec<Splice> {
        let swap = |all: Vec<Element>| -> Vec<Element> {
            all.into_iter().filter_map(|c| if marks::key(&c) == Some(&f.key) { to.cloned() } else { Some(c) }).collect()
        };
        match &f.site {
            Site::Line(path, ..) => {
                let root = self.blocks_mut(self.story);
                let own = |i: &Inline| marks::starts(i).and_then(marks::key).or(marks::ends(i)) == Some(&f.key);
                let change = edit::change_para(root, path, |p| match to {
                    None => p.content.retain(|i| !own(i)),
                    Some(to) => {
                        for i in p.content.iter_mut().filter(|i| marks::starts(i).is_some() && own(i)) {
                            *i = Inline::Raw { xml: to.clone() };
                        }
                    }
                });
                change.into_iter().collect()
            }
            Site::Blocks(path) => {
                let (container, first, last) = self.blocks_of(&f.key, path);
                let root = self.blocks_mut(self.story);
                let list = pos::blocks_at(root, &container).unwrap_or(&[]);
                let mut now = list[first as usize..=(last as usize).min(list.len() - 1)].to_vec();
                for b in &mut now {
                    let held = marks::held(b).cloned().collect();
                    marks::hold(b, swap(held));
                }
                one_by_one(root, &container, first, now)
            }
            Site::Cell(path) => {
                let Some((table, row, col)) = path.cell() else { return Vec::new() };
                let root = self.blocks_mut(self.story);
                let Some(Block::Table(t)) = pos::blocks_at(root, table.container()).and_then(|b| b.get(table.block() as usize)) else {
                    return Vec::new();
                };
                let mut t = t.clone();
                let cell = &mut t.rows[row as usize].cells[col as usize];
                let around = marks::around(cell).cloned().collect();
                marks::put_around(cell, swap(around));
                vec![edit::replace(root, table.container(), table.block(), 1, vec![Block::Table(t)])]
            }
        }
    }

    /// Puts `content` in place of what's in a control, and gives it the settings `to`. What was there is tracked, unless
    /// it's the placeholder, and so is `content`, unless that is.
    pub(super) fn fill_control(&mut self, f: &Found, content: Vec<Inline>, mut to: Element) -> Edit {
        let range = self.control_range(f);
        let mut e = if prompts(&f.control) { self.delete_exactly(&range) } else { self.delete_sel_to(&range, true) };
        let at = e.selection.as_ref().map_or_else(|| range.anchor.clone(), |s| s.focus.clone());
        let mut end = at.clone();
        let root = self.blocks_mut(self.story);
        let mut shown = Element::new(ns::W, "sdtContent");
        for inline in content {
            if let Inline::Text(r) = &inline {
                shown.push(Element::new(ns::W, "t").with_text(&r.text));
            }
            let offset = end.offset;
            end.offset += text::inline_len(&inline);
            if let Some(s) = edit::change_para(root, &at.path, |p| text::insert_inline(p, offset, inline)) {
                edit::push(&mut e.splices, s);
            }
        }
        e.selection = Some(Selection::caret(end));
        if !prompts(&to) {
            self.mark_new(&mut e, &at);
        } else if let Site::Blocks(_) | Site::Cell(_) = f.site {
            shown = Element::new(ns::W, "sdtContent").with_child(Element::new(ns::W, "p").with_child(shown));
        }
        if !(prompts(&f.control) && prompts(&to)) {
            marks::unbind(&mut to);
        }
        marks::says(&mut to, &shown);
        for s in self.put_control(f, Some(&to)) {
            edit::push(&mut e.splices, s);
        }
        e
    }

    /// How text that fills a control looks: as the control says, as what it had, or as the text before it.
    pub(super) fn control_props(&self, f: &Found) -> RunProps {
        let range = self.control_range(f);
        let p = pos::para(self.blocks(self.story), &range.anchor.path);
        if let Some(own) = f.control.path(ns::W, &["sdtPr", "rPr"]) {
            return read_run_props(own);
        }
        let there = p.and_then(|p| text::run_at(p, range.anchor.offset + 1)).filter(|_| !prompts(&f.control));
        let mark = text::OBJECT.len_utf8() as u32;
        let before = || match f.site {
            Site::Line(..) if range.anchor.offset > mark => text::run_at(p?, range.anchor.offset - mark),
            _ => None,
        };
        let mut props = there.or_else(before).map(|r| r.props.clone()).or_else(|| p?.mark.as_deref().cloned()).unwrap_or_default();
        props.style = props.style.filter(|s| s != PROMPT_STYLE);
        props
    }

    /// What a control asks for while it's empty.
    pub(super) fn prompt_of(&self, control: &Element) -> String {
        if let Some(own) = own_prompt(control) {
            return own.to_string();
        }
        let name = control.path(ns::W, &["sdtPr", "placeholder", "docPart"]).and_then(val);
        let said = name.and_then(|name| {
            let glossary = crate::glossary::read(&self.doc)?;
            crate::glossary::text(&glossary, name)
        });
        said.filter(|s| !s.is_empty()).unwrap_or_else(|| {
            match ControlKind::of(control) {
                ControlKind::DropDown | ControlKind::ComboBox => "Choose an item",
                ControlKind::Date => "Enter a date",
                _ => "Enter text",
            }
            .into()
        })
    }

    pub(super) fn prompt_run(&self, control: &Element) -> Inline {
        let props = RunProps { style: Some(PROMPT_STYLE.into()), ..Default::default() };
        Inline::Text(Run { text: self.prompt_of(control), props, ..Default::default() })
    }

    /// Before something goes in at the selection: takes away the placeholder that's there. Answers whether it did,
    /// which begins a group of changes for the caller to end.
    pub(super) fn drop_prompt(&mut self) -> bool {
        let Some(f) = self.control_here().filter(|f| prompts(&f.control)) else { return false };
        if self.shut(&f) || ControlKind::of(&f.control).picked() {
            return false;
        }
        let props = self.control_props(&f);
        let mut to = f.control.clone();
        set_prompts(&mut to, false);
        self.history.seal();
        self.begin_group();
        self.filling = true;
        let e = self.fill_control(&f, Vec::new(), to);
        self.record(e.splices, e.selection, None);
        self.filling = false;
        self.pending = Some(self.pending.take().unwrap_or(props));
        true
    }

    /// What Enter, or a new line in what's pasted, comes to in the control the caret is in: nothing special (`None`), a
    /// line break (`true`), or nothing at all.
    pub(super) fn line_ends(&self) -> Option<bool> {
        let f = self.control_here()?;
        let text = f.control.path(ns::W, &["sdtPr", "text"]);
        let one = text.is_some() || matches!(ControlKind::of(&f.control), ControlKind::Date | ControlKind::ComboBox);
        let inline = matches!(f.site, Site::Line(..));
        (one || inline)
            .then(|| !one || text.and_then(|t| t.attr_ns(ns::W, "multiLine")).is_some_and(|v| !matches!(v, "0" | "false" | "off")))
    }

    /// Selects the placeholder the caret is in, which goes as one when something's typed.
    pub(super) fn select_prompt(&mut self) {
        if let Some(f) = self.control_here().filter(|f| prompts(&f.control)) {
            let all = self.control_range(&f);
            self.set_selection(all);
        }
    }

    /// `p`, from a version of the document, with the controls it still has going by the keys those have in `now`.
    pub(super) fn rekey_version(&self, p: &Paragraph, now: &Paragraph) -> Paragraph {
        let mut p = p.clone();
        let id = |c: &Element| c.path(ns::W, &["sdtPr", "id"]).and_then(val).map(str::to_string);
        let (there, salt, mut n) = (lines(now), self.new_control_key(), 0);
        rekey(&mut p, &mut |control| {
            let same = there.iter().find(|(c, ..)| id(control).is_some() && id(c) == id(control));
            n += 1;
            same.and_then(|s| marks::key(s.0)).map_or_else(|| format!("{salt}.{n}"), str::to_string)
        });
        p
    }

    /// A key for a control that's made here, which no other copy gives one of its own. One that recovery put back can
    /// have the next: it was made before the count began again.
    pub(super) fn new_control_key(&self) -> String {
        let mut there = Vec::new();
        self.stories().for_each(|story| said(self.blocks(story), &mut Vec::new(), &mut there, false));
        loop {
            let key = format!("n{}", self.spare_id());
            let taken = |c: &Element| marks::key(c).and_then(|k| k.split('.').next()) == Some(&key);
            if !there.iter().any(|(c, _)| taken(c)) {
                return key;
            }
        }
    }

    /// The controls a control is in, and first itself.
    fn around(&self, f: &Found) -> Vec<Found> {
        self.controls_at(&self.control_range(f).anchor).into_iter().skip_while(|o| o.key != f.key).collect()
    }

    /// Whether what a control is in keeps anything there from changing.
    pub(super) fn locked_in(&self, f: &Found) -> bool {
        self.around(f).iter().skip(1).any(|o| no_edit(&o.control))
    }

    /// Whether a lock keeps a control from being filled in: its own, that of one it's in, or that of one in it. That one
    /// goes, but for one in a line when it's tracked, which stays with its text deleted.
    pub(super) fn shut(&self, f: &Found) -> bool {
        let (all, around) = (self.control_range(f), self.around(f));
        let tracked = self.tracking() && !prompts(&f.control);
        let inside = |o: &Found| {
            let own = self.control_range(o);
            own.anchor >= all.anchor && own.focus <= all.focus && !around.iter().any(|a| a.key == o.key)
        };
        let holds = |o: &Found| if tracked && matches!(o.site, Site::Line(..)) { no_edit(&o.control) } else { no_delete(&o.control) };
        no_edit(&f.control) || self.locked_in(f) || self.all_controls().iter().any(|o| holds(o) && inside(o))
    }

    /// A number no other copy gives something of its own. It's one of those for tracked changes, but no change to sign.
    pub(super) fn spare_id(&self) -> String {
        let id = self.change_ids().take().id;
        self.next_change_id.set(id.parse::<u64>().unwrap_or(0) + 1);
        id
    }

    /// Gives the controls in blocks that are pasted keys of their own, as what they were copied from can still be there.
    pub(super) fn rekey_pasted(&self, blocks: &mut [Block]) {
        let (salt, mut n) = (self.new_control_key(), 0);
        rekey_all(blocks, &mut |_| {
            n += 1;
            format!("{salt}.{n}")
        });
    }

    // ---- what edits do to controls ----

    /// Whether the controls some changes were made in don't allow them. If they do, the changes keep the controls right.
    pub(super) fn guard_controls(&mut self, story: StoryId, splices: &mut Vec<Splice>) -> bool {
        let allowed = self.controls_allow(story, splices);
        if allowed {
            self.settle_controls(story, splices);
        }
        !allowed
    }

    /// Whether the controls some changes were made in allow them. (What a control says is locked, not how it looks.)
    pub(super) fn controls_allow(&self, story: StoryId, splices: &[Splice]) -> bool {
        if self.filling {
            return true;
        }
        let fixed = |c: &Element| no_edit(c) || c.local == "sdt" && ControlKind::of(c).picked();
        splices.iter().all(|s| {
            // The cells it's in, and the blocks those are in.
            let mut path = Path([&s.container[..], &[s.index]].concat());
            let blocks = self.blocks(story);
            let mut around: Vec<&Element> = Vec::new();
            while let Some((table, row, col)) = path.cell() {
                if let Some(b @ Block::Table(t)) = pos::blocks_at(blocks, table.container()).and_then(|b| b.get(table.block() as usize)) {
                    around.extend(marks::held(b));
                    around.extend(t.rows.get(row as usize).and_then(|r| r.cells.get(col as usize)).into_iter().flat_map(marks::around));
                }
                path = table;
            }
            let locked = around.into_iter().any(fixed);
            // (A paragraph that's put in or split off will be in what's around it.)
            if s.removed.len() != s.inserted.len()
                && taking_in(pos::blocks_at(blocks, &s.container).unwrap_or(&[]), s).into_iter().any(fixed)
            {
                return false;
            }
            if !locked && !s.removed.iter().any(marked) && !s.inserted.iter().any(marked) {
                return true;
            }
            let of = |blocks| {
                let mut out = Vec::new();
                said(blocks, &mut Vec::new(), &mut out, false);
                out
            };
            if locked && plain(&s.removed) != plain(&s.inserted) {
                return false;
            }
            let (was, now) = (of(&s.removed), of(&s.inserted));
            let list = pos::blocks_at(blocks, &s.container).unwrap_or(&[]);
            let beside = [(s.index as usize).checked_sub(1), Some(s.index as usize + s.inserted.len())];
            let goes_on = |key: Option<&str>| {
                beside.iter().flatten().filter_map(|&i| list.get(i)).any(|b| marks::held(b).any(|c| marks::key(c) == key))
            };
            was.iter().all(|(control, said)| {
                let key = marks::key(control);
                match now.iter().find(|(c, _)| marks::key(c) == key) {
                    Some((_, now)) => now == said || !fixed(control),
                    None if goes_on(key) => !fixed(control),
                    None => !no_delete(control),
                }
            })
        })
    }

    /// Keeps the controls right after `splices` were made: a paragraph that was split off stays in its control, a mark
    /// that lost the other goes, and a control that was emptied asks for something again.
    pub(super) fn settle_controls(&mut self, story: StoryId, splices: &mut Vec<Splice>) {
        for i in 0..splices.len() {
            let s = &splices[i];
            let (container, index, len) = (s.container.clone(), s.index, s.inserted.len());
            let blocks = self.blocks(story);
            let list = pos::blocks_at(blocks, &container).unwrap_or(&[]);
            let last = (index as usize + len).min(list.len());
            let there = &list[(index as usize).min(last)..last];
            let around: Vec<Element> = taking_in(list, s).into_iter().cloned().collect();
            let mut changes: Vec<(u32, Block)> = Vec::new();
            for (k, b) in there.iter().enumerate() {
                let outside = !around.is_empty() && keys(b).is_empty();
                let broken = matches!(b, Block::Paragraph(p) if !balanced(p));
                if outside || broken {
                    let mut b = b.clone();
                    if outside {
                        marks::hold(&mut b, around.clone());
                    }
                    if let Block::Paragraph(p) = &mut b {
                        balance(p);
                    }
                    changes.push((index + k as u32, b));
                }
            }
            for (at, b) in changes {
                let s = edit::replace(self.blocks_mut(story), &container, at, 1, vec![b]);
                edit::push(splices, s);
            }
            if !self.filling && story == self.story {
                self.ask_again(&container, index, len, splices);
            }
        }
    }

    /// Puts the placeholder back in the controls that `len` blocks at `index` are in and that nothing's left in.
    fn ask_again(&mut self, container: &[u32], index: u32, len: usize, splices: &mut Vec<Splice>) {
        for k in 0..len as u32 {
            let path = Path([container, &[index + k]].concat());
            let Some(p) = pos::para(self.blocks(self.story), &path) else { continue };
            let mut empty: Vec<u32> = lines(p).iter().filter(|&&(_, from, to)| blank(p, from, to)).map(|l| l.1).collect();
            let all = text::len(p);
            if empty.is_empty() && blank(p, 0, all) {
                empty.push(all);
            }
            for from in empty.into_iter().rev() {
                let Some(f) = self.controls_at(&Pos::new(path.clone(), from)).into_iter().next() else { continue };
                let range = self.control_range(&f);
                let alone = range.anchor.path == range.focus.path
                    && matches!(ControlKind::of(&f.control), ControlKind::Text | ControlKind::ComboBox | ControlKind::Date);
                if !alone || no_edit(&f.control) {
                    continue;
                }
                let mut to = f.control.clone();
                set_prompts(&mut to, true);
                let caret = self.sel.clone();
                let run = self.prompt_run(&to);
                let e = self.fill_control(&f, vec![run], to);
                e.splices.into_iter().for_each(|s| edit::push(splices, s));
                let inside = |p: &Pos| p.path == range.anchor.path && (range.anchor.offset..=range.focus.offset).contains(&p.offset);
                self.sel = if inside(&caret.focus) { Selection::caret(range.anchor) } else { caret };
            }
        }
    }

    /// Puts back where `e` leaves the caret the marks it took out of controls whose other mark is still there.
    pub(super) fn put_marks_back(&mut self, mut e: Edit) -> Edit {
        let mut lost: Vec<Inline> = Vec::new();
        for s in &e.splices {
            let of = |blocks: &[Block]| -> Vec<Inline> {
                let paras = blocks.iter().filter_map(|b| if let Block::Paragraph(p) = b { Some(&p.content) } else { None });
                paras.flatten().filter(|i| marks::starts(i).is_some() || marks::ends(i).is_some()).cloned().collect()
            };
            let key = |i: &Inline| marks::starts(i).and_then(marks::key).or(marks::ends(i)).map(str::to_string);
            let left = of(&s.inserted);
            let gone = of(&s.removed).into_iter().filter(|i| {
                let half = |l: &&Inline| key(l) == key(i);
                left.iter().filter(half).count() == 1
                    && !left.iter().filter(half).any(|l| marks::starts(l).is_some() == marks::starts(i).is_some())
            });
            lost.extend(gone);
        }
        let Some(at) = e.selection.as_ref().map(|s| s.focus.clone()).filter(|_| !lost.is_empty()) else { return e };
        let root = self.blocks_mut(self.story);
        if let Some(s) = edit::change_para(root, &at.path, |p| lost.into_iter().rev().for_each(|i| text::insert_inline(p, at.offset, i))) {
            edit::push(&mut e.splices, s);
        }
        e
    }
}

/// The controls that blocks a change put in a list go in: those around all it took out, or around both its neighbors.
/// None for one that put as many in as it took out, which says for each.
fn taking_in<'a>(list: &'a [Block], s: &'a Splice) -> Vec<&'a Element> {
    let at = s.index as usize;
    if s.removed.len() == s.inserted.len() {
        return Vec::new();
    }
    if !s.removed.is_empty() {
        return shared(s.removed.iter());
    }
    match [at.checked_sub(1), Some(at + s.inserted.len())].map(|i| i.and_then(|i| list.get(i))) {
        [Some(a), Some(b)] => shared([a, b].into_iter()),
        _ => Vec::new(),
    }
}

/// Replaces blocks each on its own, so that what someone else changes in one of them at once goes with it.
pub(super) fn one_by_one(root: &mut Vec<Block>, container: &[u32], first: u32, now: Vec<Block>) -> Vec<Splice> {
    now.into_iter().enumerate().map(|(i, b)| edit::replace(root, container, first + i as u32, 1, vec![b])).collect()
}

/// What some blocks say, for telling whether an edit changed that.
fn plain(blocks: &[Block]) -> String {
    let mut out = String::new();
    for b in blocks {
        match b {
            Block::Paragraph(p) => {
                p.runs().filter(|r| r.tracked.deleted.is_none()).for_each(|r| out.push_str(&r.text));
                p.content.iter().filter(|i| !matches!(i, Inline::Text(_)) && !super::fields::is_mark(i)).for_each(|_| out.push('\u{FFFC}'));
            }
            Block::Table(t) => t.rows.iter().flat_map(|r| &r.cells).for_each(|c| out.push_str(&plain(&c.blocks))),
            Block::Raw { .. } => out.push('\u{FFFC}'),
        }
        out.push('\n');
    }
    out
}

/// Whether nothing's left between two offsets of a paragraph.
pub(super) fn blank(p: &Paragraph, from: u32, to: u32) -> bool {
    let mut at = 0;
    p.content.iter().all(|i| {
        let start = at;
        at += text::inline_len(i);
        start < from || start >= to || super::fields::is_mark(i) || matches!(i, Inline::Text(r) if r.text.is_empty())
    })
}

/// Whether each control that starts in a paragraph ends in it, and the other way round.
fn balanced(p: &Paragraph) -> bool {
    let mut open: Vec<Option<&str>> = Vec::new();
    for i in &p.content {
        if let Some(control) = marks::starts(i) {
            open.push(marks::key(control));
        } else if let Some(key) = marks::ends(i) {
            if open.pop() != Some(Some(key)) {
                return false;
            }
        }
    }
    open.is_empty()
}

/// Makes it so: a control that goes on past the paragraph ends with it, and an end alone goes.
pub(super) fn balance(p: &mut Paragraph) {
    if balanced(p) {
        return;
    }
    let mut open: Vec<Element> = Vec::new();
    let mut out = Vec::with_capacity(p.content.len());
    let close = |open: &mut Vec<Element>, out: &mut Vec<Inline>| {
        let [_, end] = marks::marks(open.pop().unwrap());
        out.push(end);
    };
    for i in std::mem::take(&mut p.content) {
        if let Some(control) = marks::starts(&i) {
            open.push(control.clone());
        } else if let Some(key) = marks::ends(&i) {
            if let Some(at) = open.iter().rposition(|c| marks::key(c) == Some(key)) {
                (at..open.len()).for_each(|_| close(&mut open, &mut out));
            }
            continue;
        }
        out.push(i);
    }
    (0..open.len()).for_each(|_| close(&mut open, &mut out));
    p.content = out;
}

/// Gives the controls in a paragraph that's pasted or put back other keys, as what it was copied from can still be
/// there. `new` says one's from the control.
pub(super) fn rekey(p: &mut Paragraph, new: &mut dyn FnMut(&Element) -> String) {
    balance(p);
    let mut keys: Vec<(String, String)> = Vec::new();
    for i in &mut p.content {
        if let Some((control, was)) = marks::starts(i).and_then(|c| Some((c, marks::key(c)?.to_string()))) {
            keys.push((was, new(control)));
        }
        let was = marks::starts(i).and_then(marks::key).or(marks::ends(i));
        let to = was.and_then(|was| keys.iter().rev().find(|k| k.0 == was)).map(|k| k.1.clone());
        if let (Some(to), Inline::Raw { xml }) = (to, i) {
            marks::set_key(xml, &to);
        }
    }
}

/// Changes the controls in some blocks. `f` says whether it did. (Not a `dyn`, whose code every start would download.)
pub(super) fn change_all<F: Fn(&mut Element) -> bool>(blocks: &mut [Block], f: &F) {
    let change = |all: Vec<Element>| {
        let mut all = all;
        let changed = all.iter_mut().map(f).filter(|changed| *changed).count();
        (changed > 0).then_some(all)
    };
    for b in blocks {
        if let Some(held) = change(marks::held(b).cloned().collect()) {
            marks::hold(b, held);
        }
        match b {
            Block::Paragraph(p) => {
                for i in p.content.iter_mut().filter(|i| marks::starts(i).is_some()) {
                    if let Inline::Raw { xml } = i {
                        f(xml);
                    }
                }
            }
            Block::Table(t) => {
                for c in t.rows.iter_mut().flat_map(|r| &mut r.cells) {
                    if let Some(around) = change(marks::around(c).cloned().collect()) {
                        marks::put_around(c, around);
                    }
                    change_all(&mut c.blocks, f);
                }
            }
            Block::Raw { .. } => {}
        }
    }
}

/// [`rekey`] for all the paragraphs in some blocks.
pub(super) fn rekey_all(blocks: &mut [Block], new: &mut dyn FnMut(&Element) -> String) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => rekey(p, new),
            Block::Table(t) => t.rows.iter_mut().flat_map(|r| &mut r.cells).for_each(|c| rekey_all(&mut c.blocks, new)),
            Block::Raw { .. } => {}
        }
    }
}
