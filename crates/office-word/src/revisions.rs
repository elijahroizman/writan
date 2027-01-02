//! Tracked changes: listing them, and accepting or rejecting them all.
//!
//! The core keeps Word's revision marks as raw markup: an inserted run sits in `w:ins`, a
//! deleted one in `w:del` (its text as `w:delText`), moved text in `w:moveFrom` and
//! `w:moveTo`, and formatting changes as `w:rPrChange` and `w:pPrChange` holding the old
//! formatting. Accepting keeps the new and drops the marks; rejecting puts the old back.

use crate::view::StoryId;
use office_core::formats::docx::{cell_width, read_inlines_in, read_para_props, read_run_props, CELL_MARKS, SET_ASIDE};
use office_core::model::{Block, Change, Document, Inline, Origin, Paragraph, Table};
use office_core::xml::{ns, Element, Node};
use office_core::Result;
use serde::{Deserialize, Serialize};

#[derive(Copy, Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum RevisionKind {
    Insertion,
    Deletion,
    MovedFrom,
    MovedTo,
    /// Formatting changed (a run's, a paragraph's, a table's).
    Formatting,
    /// A paragraph mark inserted or deleted: paragraphs split or joined.
    Paragraph,
    /// A table row inserted or deleted.
    Row,
    /// Table columns inserted or deleted.
    Column,
    /// Table cells merged, split, inserted or deleted.
    Cells,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct Revision {
    /// Word's revision id (`w:id`), unique in a valid document.
    pub id: String,
    pub kind: RevisionKind,
    pub author: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub date: Option<String>,
    /// The text inserted, deleted or moved (empty for formatting).
    pub text: String,
}

fn kind_of(el: &Element) -> Option<RevisionKind> {
    if !el.in_ns(ns::W) {
        return None;
    }
    Some(match el.local.as_str() {
        "ins" => RevisionKind::Insertion,
        "del" => RevisionKind::Deletion,
        "moveFrom" => RevisionKind::MovedFrom,
        "moveTo" => RevisionKind::MovedTo,
        "rPrChange" | "pPrChange" | "tblPrChange" | "trPrChange" | "tcPrChange" | "sectPrChange" | "numberingChange" => {
            RevisionKind::Formatting
        }
        _ => return None,
    })
}

fn revision(el: &Element, kind: RevisionKind) -> Revision {
    let mut text = if kind == RevisionKind::Formatting { String::new() } else { deleted_text(el) };
    if text.is_empty() && kind != RevisionKind::Formatting && crate::view::has_drawing(el) {
        text = "Drawing".into();
    }
    Revision {
        id: el.attr_ns(ns::W, "id").unwrap_or("").to_string(),
        kind,
        author: el.attr_ns(ns::W, "author").unwrap_or("").to_string(),
        date: el.attr_ns(ns::W, "date").map(str::to_string),
        text,
    }
}

/// Text, counting deleted text as text.
pub(crate) fn deleted_text(el: &Element) -> String {
    let mut s = String::new();
    for n in &el.children {
        match n {
            Node::Element(e) if e.in_ns(ns::W) && (e.local == "t" || e.local == "delText") => s.push_str(&e.text()),
            Node::Element(e) if e.is(ns::W, "tab") => s.push('\t'),
            // Of a drawing's versions for newer and older Words, the first.
            Node::Element(e) if e.local == "AlternateContent" => s.extend(e.elements().next().map(deleted_text)),
            Node::Element(e) => s.push_str(&deleted_text(e)),
            _ => {}
        }
    }
    s
}

/// Where a revision is in the body: a paragraph's path and a stretch of its flat text (see
/// `office_engine::text`). A paragraph mark's is the paragraph's end; a table's, its first
/// paragraph.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Place {
    pub path: Vec<u32>,
    pub from: u32,
    pub to: u32,
}

/// A revision found in the body, where it is, and whether it's on model runs (text inserted or
/// deleted as [`office_core::model::Tracked`]) rather than in markup.
struct Found {
    revision: Revision,
    place: Option<Place>,
    run: bool,
    /// What makes it up, for one to a table that's in several places.
    group: Option<crate::cells::Group>,
}

impl Found {
    fn mark(revision: Revision, place: Option<Place>) -> Found {
        Found { revision, place, run: false, group: None }
    }
}

/// Every revision in the document's body, in order.
pub fn list(doc: &Document) -> Vec<Revision> {
    collect(doc).into_iter().map(|f| f.revision).chain(last_section(doc).and_then(section_change)).collect()
}

/// Every revision in some blocks, in order.
pub fn list_in(blocks: &[Block]) -> Vec<Revision> {
    collect_in(blocks).into_iter().map(|f| f.revision).collect()
}

pub(crate) fn placed_in(blocks: &[Block]) -> Vec<(Revision, Option<Place>)> {
    collect_in(blocks).into_iter().map(|f| (f.revision, f.place)).collect()
}

fn collect(doc: &Document) -> Vec<Found> {
    let office_core::model::Body::Flow { blocks } = &doc.body else { return Vec::new() };
    collect_in(blocks)
}

fn collect_in(blocks: &[Block]) -> Vec<Found> {
    let mut out = Vec::new();
    list_blocks(blocks, &mut Vec::new(), &mut out);
    out
}

fn push_marks(el: &Element, top: bool, place: Option<Place>, out: &mut Vec<Found>) {
    let mut found = Vec::new();
    find_marks(el, &mut found, top);
    out.extend(found.into_iter().map(|revision| Found::mark(revision, place.clone())));
}

/// The first paragraph at or inside `blocks[i]`, for placing a table's revisions.
fn first_para_place(blocks: &[Block], prefix: &[u32]) -> Option<Place> {
    for (k, b) in blocks.iter().enumerate() {
        let mut path = prefix.to_vec();
        path.push(k as u32);
        match b {
            Block::Paragraph(_) => return Some(Place { path, from: 0, to: 0 }),
            Block::Table(t) => {
                if let Some(cell) = t.rows.first().and_then(|r| r.cells.first()) {
                    path.extend([0, 0]);
                    return first_para_place(&cell.blocks, &path);
                }
            }
            Block::Raw { .. } => {}
        }
    }
    None
}

fn list_blocks(blocks: &[Block], prefix: &mut Vec<u32>, out: &mut Vec<Found>) {
    for (i, b) in blocks.iter().enumerate() {
        prefix.push(i as u32);
        match b {
            Block::Paragraph(p) => list_paragraph(p, prefix, out),
            Block::Table(t) => {
                let start = out.len();
                for g in crate::cells::groups(t) {
                    let (r, c) = g.at;
                    let cell = t.rows.get(r).and_then(|row| row.cells.get(c));
                    let place = cell.and_then(|cell| first_para_place(&cell.blocks, &[prefix.as_slice(), &[r as u32, c as u32]].concat()));
                    let Change { id, author, date } = g.change.clone();
                    let revision = Revision { id, kind: g.kind, author, date, text: g.text.into() };
                    out.push(Found { group: Some(g), ..Found::mark(revision, place) });
                }
                for (r, row) in t.rows.iter().enumerate() {
                    let row_place = {
                        let mut place = prefix.clone();
                        place.extend([r as u32, 0]);
                        row.cells.first().and_then(|c| first_para_place(&c.blocks, &place))
                    };
                    if let Some(o) = row.origin.get() {
                        if let Some(trpr) = o.child(ns::W, "trPr") {
                            for m in trpr.elements().filter(|e| e.is(ns::W, "ins") || e.is(ns::W, "del")) {
                                let mut revision = revision(m, RevisionKind::Row);
                                revision.text = if m.is(ns::W, "ins") { "Inserted" } else { "Deleted" }.into();
                                let group = crate::cells::row_group(row, m, (r, 0));
                                out.push(Found { group, ..Found::mark(revision, row_place.clone()) });
                            }
                        }
                    }
                    for (c, cell) in row.cells.iter().enumerate() {
                        prefix.extend([r as u32, c as u32]);
                        list_blocks(&cell.blocks, prefix, out);
                        prefix.truncate(prefix.len() - 2);
                    }
                }
                // The text a merge moved goes with the merge.
                let mut found = out.split_off(start);
                let part = |f: &Found, r: &Revision| f.group.as_ref().is_some_and(|g| g.has(&r.id, &r.author, r.date.as_deref()));
                let whole: Vec<bool> = found.iter().map(|f| f.group.is_some() || !found.iter().any(|g| part(g, &f.revision))).collect();
                let mut whole = whole.into_iter();
                found.retain(|_| whole.next() == Some(true));
                out.append(&mut found);
            }
            Block::Raw { xml, .. } => push_marks(xml, true, None, out),
        }
        prefix.pop();
    }
}

fn object_origin(i: &Inline) -> Option<&Element> {
    match i {
        Inline::Image(img) => img.origin.get(),
        Inline::Break { origin, .. } => origin.get(),
        _ => None,
    }
}

/// The markup that says a picture or a break was deleted.
pub(crate) fn object_deletion(i: &Inline) -> Option<&Element> {
    let origin = object_origin(i)?;
    if origin.is(ns::W, "del") {
        Some(origin)
    } else {
        origin.child(ns::W, "del")
    }
}

/// The markup that says one was inserted.
pub(crate) fn object_insertion(i: &Inline) -> Option<&Element> {
    object_origin(i).filter(|o| o.is(ns::W, "ins"))
}

fn list_paragraph(p: &Paragraph, path: &[u32], out: &mut Vec<Found>) {
    let len = office_engine::text::len(p);
    let place = |from: u32, to: u32| Some(Place { path: path.to_vec(), from, to });
    if let Some(ppr) = p.origin.get().and_then(|o| o.child(ns::W, "pPr")) {
        if let Some(rpr) = ppr.child(ns::W, "rPr") {
            for m in rpr.elements().filter(|e| e.is(ns::W, "ins") || e.is(ns::W, "del")) {
                out.push(Found::mark(revision(m, RevisionKind::Paragraph), place(len, len)));
            }
        }
        push_marks(ppr, false, place(0, len), out);
    }
    // The revision each of a run's two marks is extending, if the run before had the same.
    let mut open: [Option<usize>; 2] = [None, None];
    let mut at = 0;
    for i in &p.content {
        let n = office_engine::text::inline_len(i);
        match i {
            Inline::Raw { xml } => {
                open = [None, None];
                push_marks(xml, true, place(at, at + n), out);
                let mut inside = Vec::new();
                in_boxes(xml, &mut |content| box_marks(content, "", &mut inside));
                out.extend(inside.into_iter().map(|revision| Found::mark(revision, place(at, at + n))));
            }
            Inline::Text(r) => {
                for (slot, kind, change) in
                    [(0, RevisionKind::Insertion, &r.tracked.inserted), (1, RevisionKind::Deletion, &r.tracked.deleted)]
                {
                    let Some(c) = change else {
                        open[slot] = None;
                        continue;
                    };
                    let same = |f: &Found| f.revision.id == c.id && f.revision.author == c.author && f.revision.date == c.date;
                    match open[slot].filter(|&k| same(&out[k])) {
                        Some(k) => {
                            out[k].revision.text.push_str(&r.text);
                            if let Some(pl) = &mut out[k].place {
                                pl.to = at + n;
                            }
                        }
                        None => {
                            open[slot] = Some(out.len());
                            out.push(Found {
                                revision: Revision {
                                    id: c.id.clone(),
                                    kind,
                                    author: c.author.clone(),
                                    date: c.date.clone(),
                                    text: r.text.clone(),
                                },
                                place: place(at, at + n),
                                run: true,
                                group: None,
                            });
                        }
                    }
                }
                if let Some(o) = r.origin.get() {
                    push_marks(o, false, place(at, at + n), out);
                }
            }
            _ => {
                open = [None, None];
                let what = match i {
                    Inline::Image(_) => "Picture",
                    Inline::Break { kind: office_core::model::BreakKind::Page, .. } => "Page break",
                    _ => "Column break",
                };
                for (el, kind) in [(object_insertion(i), RevisionKind::Insertion), (object_deletion(i), RevisionKind::Deletion)] {
                    if let Some(el) = el {
                        out.push(Found::mark(Revision { text: what.into(), ..revision(el, kind) }, place(at, at + n)));
                    }
                }
            }
        }
        at += n;
    }
}

/// Calls `f` with the text of each text box in some markup: of its versions for newer and older Words,
/// the first.
fn in_boxes(el: &Element, f: &mut dyn FnMut(&Element)) {
    if el.is(ns::W, "txbxContent") {
        return f(el);
    }
    let most = if el.local == "AlternateContent" { 1 } else { usize::MAX };
    el.elements().take(most).for_each(|e| in_boxes(e, f));
}

/// The revision marks in a text box's text, in order. `parent` is the name of the element around `el`.
fn box_marks(el: &Element, parent: &str, out: &mut Vec<Revision>) {
    for e in el.elements() {
        if let Some(kind) = kind_of(e) {
            let kind = match (&*el.local, parent) {
                ("rPr", "pPr") if kind != RevisionKind::Formatting => RevisionKind::Paragraph,
                ("trPr", _) if kind != RevisionKind::Formatting => RevisionKind::Row,
                _ => kind,
            };
            let mut found = revision(e, kind);
            if kind == RevisionKind::Row {
                found.text = if e.is(ns::W, "ins") { "Inserted" } else { "Deleted" }.into();
            }
            out.push(found);
            if kind == RevisionKind::Formatting {
                continue;
            }
        }
        if e.local == "AlternateContent" {
            e.elements().take(1).for_each(|e| box_marks(e, &el.local, out));
        } else {
            box_marks(e, &el.local, out);
        }
    }
}

/// Accepts or rejects the changes in the text of the boxes in some markup, in every version of it. Counts
/// those of the first.
fn resolve_boxes(doc: &mut Document, part: &str, el: &mut Element, accept: bool, count: &mut usize) -> Result<()> {
    if el.is(ns::W, "txbxContent") {
        let mut marks = Vec::new();
        box_marks(el, "", &mut marks);
        if marks.is_empty() {
            return Ok(());
        }
        let mut blocks = office_core::formats::docx::read_blocks_in(doc, part, el)?;
        for_each_para(&mut blocks, &mut |p| *count += resolve_runs(p, accept, None));
        resolve_blocks(doc, part, &mut blocks, accept, count, &mut Vec::new())?;
        if let Some(mut pkg) = doc.package.clone() {
            let written = office_core::formats::docx::write_blocks(doc, &mut pkg, part, &blocks)?;
            el.children = written.into_iter().map(Node::Element).collect();
        }
        return Ok(());
    }
    let versions = el.local == "AlternateContent";
    for (k, e) in el.elements_mut().enumerate() {
        let mut others = 0;
        resolve_boxes(doc, part, e, accept, if versions && k > 0 { &mut others } else { count })?;
    }
    Ok(())
}

/// Revision marks in `el`: `el` itself if it's one, and formatting changes inside.
fn find_marks(el: &Element, out: &mut Vec<Revision>, top: bool) {
    if let Some(k) = kind_of(el).filter(|k| top || *k == RevisionKind::Formatting) {
        out.push(revision(el, k));
        if k != RevisionKind::Formatting {
            // Formatting changes inside an insertion count too.
            for e in el.elements() {
                find_marks(e, out, false);
            }
        }
        return;
    }
    for e in el.elements() {
        if e.is(ns::W, "rPr")
            || e.is(ns::W, "pPr")
            || e.is(ns::W, "r")
            || e.is(ns::W, "trPr")
            || e.is(ns::W, "tcPr")
            || e.is(ns::W, "tblPr")
            || e.is(ns::W, "sectPr")
            || e.is(ns::W, "hyperlink")
        {
            find_marks(e, out, false);
        } else if kind_of(e).is_some_and(|k| k == RevisionKind::Formatting) {
            out.push(revision(e, RevisionKind::Formatting));
        }
    }
}

const HIDDEN: &str = SET_ASIDE;

/// What came of accepting or rejecting changes.
#[derive(Default)]
pub(crate) struct Resolved {
    pub count: usize,
    /// The section breaks that went after the last one in the blocks, in order: the section that ends next goes on
    /// with what they said (see [`crate::sections::take_over`]).
    pub breaks: Vec<Element>,
}

/// Resolve a story in its own part, so restored links and pictures use that part's relationships.
///
/// Word gives every revision a document-wide id. The selective resolver hides every other
/// revision element under a temporary name, runs the whole-document resolver (so accepting a
/// paragraph mark or table row keeps exactly the same structural rules), then restores the
/// names it hid. Valid Word files have unique ids; a duplicate id resolves together, as one
/// change split across several places.
pub(crate) fn resolve_in(
    doc: &mut Document,
    story: StoryId,
    blocks: &mut Vec<Block>,
    index: Option<usize>,
    accept: bool,
) -> Result<Resolved> {
    let mut count = 0;
    let mut breaks = Vec::new();
    let mut saved = Saved::new();
    if let Some(index) = index {
        let Some(Found { revision, run, group, .. }) = collect_in(blocks).into_iter().nth(index) else { return Ok(Resolved::default()) };
        if run {
            let change = Change { id: revision.id, author: revision.author, date: revision.date };
            let deleted = revision.kind == RevisionKind::Deletion;
            for_each_para(blocks, &mut |p| count += resolve_runs(p, accept, Some((deleted, &change))));
            return Ok(Resolved { count: count.min(1), ..Default::default() });
        }
        if revision.id.is_empty() {
            return Ok(Resolved::default());
        }
        let moves = if matches!(revision.kind, RevisionKind::MovedFrom | RevisionKind::MovedTo) {
            let Some(pair) = move_pair(blocks, &revision) else { return Ok(Resolved::default()) };
            Some(pair)
        } else {
            None
        };
        if let Some(g) = &group {
            for (deleted, change) in &g.runs {
                for_each_para(blocks, &mut |p| count += resolve_runs(p, accept, Some((*deleted, change))));
            }
        }
        let target = Target { revision: &revision, moves, group: group.map(|g| g.marks) };
        let mut found = false;
        retag_blocks(blocks, &target, &mut found, &mut saved);
        if !found {
            restore_blocks(blocks, &mut saved);
            return Ok(Resolved::default());
        }
    } else {
        for_each_para(blocks, &mut |p| count += resolve_runs(p, accept, None));
    }
    let part = match story {
        StoryId::Body => doc.package.as_ref().map(|pkg| pkg.main_part()).transpose()?,
        StoryId::Story(i) => crate::word(doc).map(|w| w.headers[i].part.clone()),
        StoryId::Note(i) => {
            let rel = match crate::word(doc).map(|w| w.notes[i].kind) {
                Some(crate::NoteKind::Footnote) => crate::stories::FOOTNOTES,
                _ => crate::stories::ENDNOTES,
            };
            crate::stories::related_part(doc, rel)?
        }
        StoryId::Box(_) => None,
    };
    let result = if let Some(part) = part { resolve_blocks(doc, &part, blocks, accept, &mut count, &mut breaks) } else { Ok(()) };
    if index.is_some() {
        restore_blocks(blocks, &mut saved);
    }
    result.map(|_| Resolved { count, breaks })
}

/// Calls `f` on every paragraph in `blocks`, tables' included. (Not as `dyn`: what a closure like that calls can't
/// load on demand.)
fn for_each_para<F: FnMut(&mut Paragraph)>(blocks: &mut [Block], f: &mut F) {
    for b in blocks {
        match b {
            Block::Paragraph(p) => f(p),
            Block::Table(t) => t.rows.iter_mut().flat_map(|r| &mut r.cells).for_each(|c| for_each_para(&mut c.blocks, f)),
            Block::Raw { .. } => {}
        }
    }
}

/// Accepts or rejects the inserted and deleted text in a paragraph's runs: all of it, or with
/// `only`, one change (deleted or inserted, and which). Returns how many changes there were.
fn resolve_runs(p: &mut Paragraph, accept: bool, only: Option<(bool, &Change)>) -> usize {
    let hit = |r: &office_core::model::Run| match only {
        None => !r.tracked.is_empty(),
        Some((true, c)) => r.tracked.deleted.as_deref() == Some(c),
        Some((false, c)) => r.tracked.inserted.as_deref() == Some(c),
    };
    if !p.runs().any(hit) {
        return 0;
    }
    let mut count = 0;
    let mut matched = false;
    let mut last: (Option<Box<Change>>, Option<Box<Change>>) = (None, None);
    let mut out = Vec::with_capacity(p.content.len());
    for inline in std::mem::take(&mut p.content) {
        let Inline::Text(mut run) = inline else {
            last = (None, None);
            out.push(inline);
            continue;
        };
        let now = (run.tracked.inserted.clone(), run.tracked.deleted.clone());
        if (now.0.is_some() && now.0 != last.0) || (now.1.is_some() && now.1 != last.1) {
            count += 1;
        }
        last = now;
        let ins = match only {
            None => run.tracked.inserted.is_some(),
            Some((deleted, c)) => !deleted && run.tracked.inserted.as_deref() == Some(c),
        };
        let del = match only {
            None => run.tracked.deleted.is_some(),
            Some((deleted, c)) => deleted && run.tracked.deleted.as_deref() == Some(c),
        };
        matched |= ins || del;
        // Inserted text rejected, or deleted text accepted, goes; the rest loses the mark.
        if (ins && !accept) || (del && accept) {
            continue;
        }
        if ins {
            run.tracked.inserted = None;
        }
        if del {
            run.tracked.deleted = None;
        }
        out.push(Inline::Text(run));
    }
    p.content = out;
    join_runs(p);
    if only.is_some() {
        return matched as usize;
    }
    count
}

/// Joins neighboring runs that look the same, carry the same marks and came from the same markup
/// (or none), as accepting or rejecting the change between them leaves them.
fn join_runs(p: &mut Paragraph) {
    let mut out: Vec<Inline> = Vec::with_capacity(p.content.len());
    for inline in std::mem::take(&mut p.content) {
        if let (Some(Inline::Text(prev)), Inline::Text(run)) = (out.last_mut(), &inline) {
            if prev.props == run.props && prev.link == run.link && prev.tracked == run.tracked && prev.origin.id() == run.origin.id() {
                prev.text.push_str(&run.text);
                continue;
            }
        }
        out.push(inline);
    }
    p.content = out;
}

/// Which revision the selective resolver leaves showing: Word's id, and its author and date, as
/// two shared copies can give different changes the same id.
struct Target<'a> {
    revision: &'a Revision,
    moves: Option<Vec<(String, String)>>,
    group: Option<Vec<(String, Change)>>,
}

impl Target<'_> {
    fn is(&self, el: &Element) -> bool {
        let id = el.attr_ns(ns::W, "id");
        if let Some(moves) = &self.moves {
            return moves.iter().any(|(tag, n)| el.is(ns::W, tag) && id == Some(n));
        }
        let is = |id_: &str, author: &str, date: Option<&str>| {
            id == Some(id_) && el.attr_ns(ns::W, "author").unwrap_or("") == author && el.attr_ns(ns::W, "date") == date
        };
        if let Some(group) = &self.group {
            return group.iter().any(|(tag, c)| el.is(ns::W, tag) && is(&c.id, &c.author, c.date.as_deref()));
        }
        kind_of(el).is_some() && is(&self.revision.id, &self.revision.author, self.revision.date.as_deref())
    }
}

/// The range starts share a name. Each range has its own end id and can contain
/// several revision ids. Never resolve an incomplete pair as that can lose text.
fn move_pair(blocks: &[Block], revision: &Revision) -> Option<Vec<(String, String)>> {
    fn visit<'a>(blocks: &'a [Block], out: &mut Vec<&'a Element>) {
        for block in blocks {
            match block {
                Block::Paragraph(p) => {
                    for inline in &p.content {
                        if let Inline::Raw { xml } = inline {
                            out.push(xml);
                        }
                    }
                    // The range can close at the end of this paragraph or
                    // at the start of the next. Include the mark in either case.
                    if let Some(mark) = p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "rPr"])) {
                        for m in mark.elements().filter(|el| el.is(ns::W, "moveFrom") || el.is(ns::W, "moveTo")) {
                            if out.last().is_some_and(|end| end.is(ns::W, &format!("{}RangeEnd", m.local))) {
                                out.insert(out.len() - 1, m);
                            } else {
                                out.push(m);
                            }
                        }
                    }
                }
                Block::Table(t) => {
                    for cell in t.rows.iter().flat_map(|r| &r.cells) {
                        visit(&cell.blocks, out);
                    }
                }
                Block::Raw { xml, .. } => out.push(xml),
            }
        }
    }
    let mut elements = Vec::new();
    visit(blocks, &mut elements);
    let mut pairs = std::collections::HashMap::<&str, Vec<(String, String)>>::new();
    let mut selected = None;
    for side in ["moveFrom", "moveTo"] {
        let start = format!("{side}RangeStart");
        let end = format!("{side}RangeEnd");
        let mut open = None;
        for &el in &elements {
            let Some(id) = el.attr_ns(ns::W, "id") else { continue };
            if el.is(ns::W, &start) {
                open = el.attr_ns(ns::W, "name").map(|name| (name, id, vec![(start.clone(), id.to_owned())]));
            } else if let Some((name, range, members)) = &mut open {
                if el.is(ns::W, side) {
                    if kind_of(el) == Some(revision.kind) && id == revision.id {
                        selected = Some(*name);
                    }
                    members.push((side.to_owned(), id.to_owned()));
                } else if el.is(ns::W, &end) && id == *range {
                    members.push((end.clone(), id.to_owned()));
                    pairs.entry(name).or_default().append(members);
                    open = None;
                }
            }
        }
    }
    let pair = pairs.remove(selected?)?;
    ["moveFrom", "moveTo"].iter().all(|side| pair.iter().any(|(tag, _)| tag == side)).then_some(pair)
}

/// Retags an origin's revision marks, replacing it only when it has some: an origin is shared
/// by identity (a hyperlink's wrapper is found by its runs' origins), and one with nothing to
/// hide stays the one it was.
/// Origins as they were before retagging, by the retagged copy's identity.
type Saved = std::collections::HashMap<usize, (Origin, Origin)>;

fn retag_origin(origin: &mut Origin, target: &Target, found: &mut bool, saved: &mut Saved) {
    let Some(el) = origin.get() else { return };
    let mut copy = el.clone();
    retag_xml(&mut copy, target, found);
    if copy != *el {
        let original = origin.clone();
        *origin = Origin::new(copy);
        // The retagged one is kept too, so its address can't be reused while it's the key.
        saved.insert(origin.id(), (origin.clone(), original));
    }
}

fn retag_xml(el: &mut Element, target: &Target, found: &mut bool) {
    let move_range = matches!(el.local.as_str(), "moveFromRangeStart" | "moveFromRangeEnd" | "moveToRangeStart" | "moveToRangeEnd");
    let cell = el.in_ns(ns::W) && CELL_MARKS.contains(&&*el.local);
    if kind_of(el).is_some() || move_range || cell {
        if target.is(el) {
            *found = true;
        } else {
            el.local = format!("{HIDDEN}{}", el.local).into();
        }
    }
    for child in el.elements_mut() {
        retag_xml(child, target, found);
    }
}

fn retag_blocks(blocks: &mut [Block], target: &Target, found: &mut bool, saved: &mut Saved) {
    for block in blocks {
        match block {
            Block::Paragraph(p) => {
                retag_origin(&mut p.origin, target, found, saved);
                for inline in &mut p.content {
                    match inline {
                        Inline::Raw { xml } => retag_xml(xml, target, found),
                        Inline::Text(run) => retag_origin(&mut run.origin, target, found, saved),
                        Inline::Break { origin, .. } => retag_origin(origin, target, found, saved),
                        Inline::Image(image) => retag_origin(&mut image.origin, target, found, saved),
                    }
                }
            }
            Block::Table(t) => {
                retag_origin(&mut t.origin, target, found, saved);
                for row in &mut t.rows {
                    retag_origin(&mut row.origin, target, found, saved);
                    for cell in &mut row.cells {
                        retag_origin(&mut cell.origin, target, found, saved);
                        retag_blocks(&mut cell.blocks, target, found, saved);
                    }
                }
            }
            Block::Raw { xml, .. } => retag_xml(xml, target, found),
        }
    }
}

fn restore_origin(origin: &mut Origin, saved: &mut Saved) {
    // Untouched since it was retagged: the very origin it was, as the hyperlink a run is in is
    // found by its origin's identity.
    if let Some((_, original)) = saved.remove(&origin.id()) {
        *origin = original;
        return;
    }
    let Some(el) = origin.get() else { return };
    let mut copy = el.clone();
    restore_xml(&mut copy);
    if copy != *el {
        *origin = Origin::new(copy);
    }
}

fn restore_xml(el: &mut Element) {
    if let Some(rest) = el.local.strip_prefix(HIDDEN) {
        el.local = rest.into();
    }
    for child in el.elements_mut() {
        restore_xml(child);
    }
}

fn restore_blocks(blocks: &mut [Block], saved: &mut Saved) {
    for block in blocks {
        match block {
            Block::Paragraph(p) => {
                restore_origin(&mut p.origin, saved);
                for inline in &mut p.content {
                    match inline {
                        Inline::Raw { xml } => restore_xml(xml),
                        Inline::Text(run) => restore_origin(&mut run.origin, saved),
                        Inline::Break { origin, .. } => restore_origin(origin, saved),
                        Inline::Image(image) => restore_origin(&mut image.origin, saved),
                    }
                }
            }
            Block::Table(t) => {
                restore_origin(&mut t.origin, saved);
                for row in &mut t.rows {
                    restore_origin(&mut row.origin, saved);
                    for cell in &mut row.cells {
                        restore_origin(&mut cell.origin, saved);
                        restore_blocks(&mut cell.blocks, saved);
                    }
                }
            }
            Block::Raw { xml, .. } => restore_xml(xml),
        }
    }
}

/// Which change in some blocks is the merge that made the cell at `at` in the table at `table`.
pub(crate) fn merge_at(blocks: &[Block], table: &[u32], at: (u32, u32)) -> Option<usize> {
    let cell = [table, &[at.0, at.1]].concat();
    collect_in(blocks)
        .iter()
        .position(|f| f.group.is_some() && f.revision.text == "Merged" && f.place.as_ref().is_some_and(|p| p.path.starts_with(&cell)))
}

/// Accepts (`true`) or rejects (`false`) every tracked change in the body.
pub fn resolve_all(doc: &mut Document, accept: bool) -> Result<usize> {
    let office_core::model::Body::Flow { blocks } = &mut doc.body else { return Ok(0) };
    let mut taken = std::mem::take(blocks);
    let result = resolve_in(doc, StoryId::Body, &mut taken, None, accept);
    doc.body = office_core::model::Body::Flow { blocks: taken };
    let Resolved { mut count, breaks } = result?;
    let mut last = last_section(doc).cloned().unwrap_or_else(|| Element::new(ns::W, "sectPr"));
    let changed = section_change(&last).is_some();
    if changed || !breaks.is_empty() {
        resolve_section(&mut last, accept);
        breaks.iter().rev().for_each(|gone| crate::sections::take_over(&mut last, gone));
        crate::put_style(doc, crate::SECTION, 0, Some(&last));
        count += usize::from(changed);
    }
    Ok(count)
}

/// The settings of the document's last section, as they're kept.
pub(crate) fn last_section(doc: &Document) -> Option<&Element> {
    doc.origin.get()?.path(ns::W, &["body", "sectPr"])
}

/// The change to a section's settings, if one's tracked.
pub(crate) fn section_change(sect: &Element) -> Option<Revision> {
    sect.child(ns::W, "sectPrChange").map(|e| revision(e, RevisionKind::Formatting))
}

/// Accepts or rejects it. Which headers and footers a section has isn't tracked.
pub(crate) fn resolve_section(sect: &mut Element, accept: bool) {
    let old = sect.child(ns::W, "sectPrChange").and_then(|c| c.child(ns::W, "sectPr")).cloned();
    match old {
        Some(old) if !accept => {
            sect.children.retain(|n| matches!(n, Node::Element(e) if e.local.ends_with("Reference")));
            sect.children.extend(old.children);
        }
        _ => _ = sect.remove_children(ns::W, "sectPrChange"),
    }
}

fn resolve_blocks(
    doc: &mut Document,
    part: &str,
    blocks: &mut Vec<Block>,
    accept: bool,
    count: &mut usize,
    breaks: &mut Vec<Element>,
) -> Result<()> {
    // A rejected table can separate two halves of a split paragraph.
    // Remove empty tables and range boundaries before joining paragraphs.
    for b in blocks.iter_mut() {
        if let Block::Table(t) = b {
            resolve_table(doc, part, t, accept, count)?;
        }
    }
    blocks.retain(|b| match b {
        Block::Table(t) => !t.rows.is_empty(),
        Block::Raw { xml, .. } if xml.in_ns(ns::W) => {
            !matches!(xml.local.as_str(), "moveFromRangeStart" | "moveFromRangeEnd" | "moveToRangeStart" | "moveToRangeEnd")
        }
        _ => true,
    });
    let mut i = 0;
    while i < blocks.len() {
        if let Block::Paragraph(p) = &mut blocks[i] {
            let broken = matches!(&p.content[..], [Inline::Break { .. }]);
            resolve_paragraph(doc, part, p, accept, count)?;
            // A paragraph mark that goes (deleted and accepted, inserted and rejected) joins
            // the paragraph to the next, which gives the joined one its formatting.
            let goes = mark_goes(p, accept);
            let (ins, del) = mark_changes(p);
            *count += ins as usize + del as usize;
            let beside = blocks.get(i + 1).filter(|b| matches!(b, Block::Paragraph(_)));
            if goes && beside.is_some_and(|b| crate::view::same_controls(&blocks[i], b)) {
                let Block::Paragraph(mut p) = blocks.remove(i) else { unreachable!() };
                breaks.extend(crate::view::section_end(&p).cloned());
                if let Block::Paragraph(n) = &mut blocks[i] {
                    // (A page break put in before a paragraph is in one of its own, which goes without a trace.)
                    if broken {
                        n.content.splice(0..0, p.content);
                    } else if ins
                        && !accept
                        && !del
                        && !adds_nothing(&p, n)
                        && p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "rPr", "ins"])).is_some()
                    {
                        // An inserted paragraph mark rejected: the paragraph it was added
                        // to (a heading Enter was pressed after) keeps its properties, and
                        // takes the next one's mark changes, being its end now.
                        // The mark that's left is the next paragraph's: its formatting and
                        // changes (hidden ones too, while another change resolves) come along.
                        let mut o = p.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "p"));
                        let ppr = o.child_or_insert(ns::W, "pPr");
                        ppr.clear(ns::W, &["rPr", "sectPr"]);
                        // (So is a section break: one that was put in with the mark goes.)
                        for of_mark in ["rPr", "sectPr"].into_iter().filter_map(|k| n.origin.get()?.path(ns::W, &["pPr", k])) {
                            ppr.place(of_mark.clone(), office_core::formats::docx::PPR);
                        }
                        p.origin = Origin::new(o);
                        p.mark = n.mark.clone();
                        p.content.append(&mut n.content);
                        *n = p;
                    } else {
                        let mut content = p.content;
                        content.append(&mut n.content);
                        n.content = content;
                    }
                }
                continue;
            }
            // With a table or a content control after it there's nothing to join it to. Its section break goes, and an
            // empty one that was put in before a table does whole. A deleted one stays: it may be all there is between
            // two tables, or the only paragraph.
            if goes && i + 1 < blocks.len() {
                let others = blocks.iter().filter(|b| matches!(b, Block::Paragraph(_))).count() > 1;
                let before_table = matches!(blocks[i + 1], Block::Table(_));
                if let Block::Paragraph(p) = &mut blocks[i] {
                    if let Some(end) = crate::view::section_end(p).cloned() {
                        crate::view::set_section_end(p, None);
                        breaks.push(end);
                    }
                    if p.content.is_empty() && ins && !accept && before_table && others {
                        blocks.remove(i);
                        continue;
                    }
                }
            }
            if let Block::Paragraph(p) = &mut blocks[i] {
                strip_mark(p);
                if let Some(mut end) = crate::view::section_end(p).filter(|_| !breaks.is_empty()).cloned() {
                    breaks.drain(..).rev().for_each(|gone| crate::sections::take_over(&mut end, &gone));
                    crate::view::set_section_end(p, Some(end));
                }
            }
        }
        i += 1;
    }
    Ok(())
}

/// Whether `p`, which goes, is empty and has nothing of its own that the paragraph after it hasn't: one that was put in
/// before that. Then the one after it stays as it is, rather than `p` with its text.
fn adds_nothing(p: &Paragraph, next: &Paragraph) -> bool {
    let of = |p: &Paragraph| -> Vec<Element> {
        let all = p.origin.get().and_then(|o| o.child(ns::W, "pPr")).into_iter().flat_map(|pr| pr.elements());
        all.filter(|e| !e.is(ns::W, "rPr") && !e.is(ns::W, "sectPr")).cloned().collect()
    };
    p.content.is_empty() && p.props == next.props && {
        let there = of(next);
        of(p).iter().all(|e| there.iter().any(|t| t.same_content(e)))
    }
}

/// Whether a paragraph's mark was inserted, and whether it was deleted (both, when one author
/// deleted a mark another inserted).
fn mark_changes(p: &Paragraph) -> (bool, bool) {
    let Some(rpr) = p.origin.get().and_then(|o| o.child(ns::W, "pPr")).and_then(|ppr| ppr.child(ns::W, "rPr")) else {
        return (false, false);
    };
    (
        rpr.child(ns::W, "ins").is_some() || rpr.child(ns::W, "moveTo").is_some(),
        rpr.child(ns::W, "del").is_some() || rpr.child(ns::W, "moveFrom").is_some(),
    )
}

/// The mark goes when its deletion is accepted or its insertion rejected.
fn mark_goes(p: &Paragraph, accept: bool) -> bool {
    let (ins, del) = mark_changes(p);
    (del && accept) || (ins && !accept)
}

fn strip_mark(p: &mut Paragraph) {
    if mark_changes(p) == (false, false) {
        return;
    }
    let mut o = p.origin.get().unwrap().clone();
    if let Some(rpr) = o.child_mut(ns::W, "pPr").and_then(|ppr| ppr.child_mut(ns::W, "rPr")) {
        rpr.clear(ns::W, &["ins", "del", "moveFrom", "moveTo"]);
    }
    p.origin = Origin::new(o);
}

fn resolve_paragraph(doc: &mut Document, part: &str, p: &mut Paragraph, accept: bool, count: &mut usize) -> Result<()> {
    // The paragraph mark's formatting change: what an empty paragraph shows.
    if let Some(change) = p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "rPr", "rPrChange"])).cloned() {
        *count += 1;
        let mut o = p.origin.get().unwrap().clone();
        let rpr = o.child_mut(ns::W, "pPr").and_then(|ppr| ppr.child_mut(ns::W, "rPr")).unwrap();
        if accept {
            rpr.remove_children(ns::W, "rPrChange");
        } else {
            // The old formatting back, after the mark's own insertion or deletion.
            let mut children: Vec<Node> = rpr
                .children
                .iter()
                .filter(|n| matches!(n, Node::Element(e) if e.in_ns(ns::W) && matches!(e.local.strip_prefix(HIDDEN).unwrap_or(&e.local), "ins" | "del" | "moveFrom" | "moveTo")))
                .cloned()
                .collect();
            children.extend(change.child(ns::W, "rPr").map(|r| r.children.clone()).unwrap_or_default());
            rpr.children = children;
            p.mark = Some(Box::new(read_run_props(rpr)));
        }
        p.origin = Origin::new(o);
    }
    // The paragraph's own formatting change.
    if let Some(change) = p.origin.get().and_then(|o| o.child(ns::W, "pPr")).and_then(|ppr| ppr.child(ns::W, "pPrChange")).cloned() {
        *count += 1;
        let mut o = p.origin.get().unwrap().clone();
        let ppr = o.child_mut(ns::W, "pPr").unwrap();
        if accept {
            ppr.remove_children(ns::W, "pPrChange");
        } else if let Some(old) = change.child(ns::W, "pPr") {
            // The old properties, keeping the paragraph mark's formatting and section break.
            let keep: Vec<Node> = ppr
                .children
                .iter()
                .filter(|n| matches!(n, Node::Element(e) if e.is(ns::W, "rPr") || e.is(ns::W, "sectPr")))
                .cloned()
                .collect();
            ppr.children = old.children.clone();
            ppr.children.extend(keep);
            p.props = read_para_props(ppr);
        }
        p.origin = Origin::new(o);
    }
    // The settings of the section it ends.
    if let Some(sect) = p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "sectPr"])).filter(|s| section_change(s).is_some()) {
        *count += 1;
        let mut sect = sect.clone();
        resolve_section(&mut sect, accept);
        crate::view::set_section_end(p, Some(sect));
    }
    let mut out = Vec::with_capacity(p.content.len());
    for inline in std::mem::take(&mut p.content) {
        match inline {
            mut i if object_deletion(&i).or(object_insertion(&i)).is_some() => {
                let (ins, del) = (object_insertion(&i).is_some(), object_deletion(&i).is_some());
                *count += ins as usize + del as usize;
                if !(ins && !accept || del && accept) {
                    let left = object_origin(&i).and_then(settled).map(Origin::new).unwrap_or_default();
                    match &mut i {
                        Inline::Break { origin, .. } => *origin = left,
                        Inline::Image(img) => img.origin = left,
                        _ => unreachable!(),
                    }
                    out.push(i);
                }
            }
            Inline::Raw { xml } if kind_of(&xml).is_some_and(|k| k != RevisionKind::Formatting) => {
                *count += 1;
                let keep = matches!((xml.local.as_str(), accept), ("ins" | "moveTo", true) | ("del" | "moveFrom", false));
                if keep {
                    let content = if accept { xml } else { undelete(&xml) };
                    for mut i in read_inlines_in(doc, part, &content)? {
                        resolve_run_change(&mut i, accept, count);
                        out.push(i);
                    }
                }
            }
            // Range markers for moves mean nothing once the move is settled.
            Inline::Raw { xml }
                if xml.in_ns(ns::W)
                    && matches!(xml.local.as_str(), "moveFromRangeStart" | "moveFromRangeEnd" | "moveToRangeStart" | "moveToRangeEnd") => {}
            mut i => {
                resolve_run_change(&mut i, accept, count);
                out.push(i);
            }
        }
    }
    for i in &mut out {
        if let Inline::Raw { xml } = i {
            resolve_boxes(doc, part, xml, accept, count)?;
        }
    }
    p.content = out;
    Ok(())
}

/// A picture's or break's run without the changes around it, but for those that aren't being settled.
fn settled(el: &Element) -> Option<Element> {
    let aside = el.local.strip_prefix(HIDDEN);
    if !el.in_ns(ns::W) || !matches!(aside.unwrap_or(&el.local), "ins" | "del") {
        return Some(el.clone());
    }
    let inside = el.elements().next().and_then(settled);
    if aside.is_none() {
        return inside;
    }
    Some(Element { children: inside.into_iter().map(Node::Element).collect(), ..el.clone() })
}

/// Deleted text as text again: `w:delText` back to `w:t`, `w:delInstrText` to `w:instrText`.
fn undelete(el: &Element) -> Element {
    let mut el = el.clone();
    fn walk(e: &mut Element) {
        if e.local == "txbxContent" {
            return;
        }
        if e.in_ns(ns::W) {
            match e.local.as_str() {
                "delText" => e.local = "t".into(),
                "delInstrText" => e.local = "instrText".into(),
                _ => {}
            }
        }
        for c in e.elements_mut() {
            walk(c);
        }
    }
    walk(&mut el);
    el
}

/// A run's formatting change: accepted, the record of the old goes; rejected, the old comes back.
fn resolve_run_change(i: &mut Inline, accept: bool, count: &mut usize) {
    let Inline::Text(run) = i else { return };
    let Some(change) = run.origin.get().and_then(|o| o.child(ns::W, "rPr")).and_then(|r| r.child(ns::W, "rPrChange")).cloned() else {
        return;
    };
    *count += 1;
    let mut o = run.origin.get().unwrap().clone();
    let rpr = o.child_mut(ns::W, "rPr").unwrap();
    if accept {
        rpr.remove_children(ns::W, "rPrChange");
    } else {
        rpr.children = change.child(ns::W, "rPr").map(|r| r.children.clone()).unwrap_or_default();
        run.props = read_run_props(rpr);
    }
    run.origin = Origin::new(o);
}

/// Resolve a property snapshot in the object's shell, returning restored properties so
/// the modeled values can be refreshed along with the preserved XML.
fn resolve_properties(origin: &mut Origin, property: &str, accept: bool, count: &mut usize) -> Option<Element> {
    let mut shell = origin.get()?.clone();
    let props = shell.child_mut(ns::W, property)?;
    let change_name = format!("{property}Change");
    let change = props.child(ns::W, &change_name)?.clone();
    *count += 1;
    let restored = if accept {
        props.remove_children(ns::W, &change_name);
        None
    } else {
        let old = change.child(ns::W, property).cloned().unwrap_or_else(|| Element::new(ns::W, property));
        // Changes to the row or cell itself aren't part of how it looked: they're settled, or not, on their own.
        let own = |e: &Element| {
            let name = e.local.strip_prefix(HIDDEN).unwrap_or(&e.local);
            e.in_ns(ns::W) && (CELL_MARKS.contains(&name) || matches!(name, "ins" | "del"))
        };
        let marks: Vec<Element> = props.elements().filter(|e| own(e)).cloned().collect();
        *props = old.clone();
        props.children.retain(|n| !matches!(n, Node::Element(e) if own(e)));
        props.children.extend(marks.into_iter().map(Node::Element));
        Some(old)
    };
    *origin = Origin::new(shell);
    restored
}

fn resolve_table(doc: &mut Document, part: &str, t: &mut Table, accept: bool, count: &mut usize) -> Result<()> {
    // (The text in it isn't about how wide it is.)
    let own = |t: &Table| !crate::cells::groups(t).is_empty() || t.rows.iter().any(|r| r.origin.get().is_some_and(row_marked));
    let settled = own(t);
    resolve_table_cells(doc, part, t, accept, count)?;
    crate::cells::settle_grid(t, accept, settled);
    Ok(())
}

fn row_marked(row: &Element) -> bool {
    row.child(ns::W, "trPr").is_some_and(|p| p.child(ns::W, "ins").is_some() || p.child(ns::W, "del").is_some())
}

fn resolve_table_cells(doc: &mut Document, part: &str, t: &mut Table, accept: bool, count: &mut usize) -> Result<()> {
    if let Some(old) = resolve_properties(&mut t.origin, "tblPr", accept, count) {
        t.style = old.child(ns::W, "tblStyle").and_then(office_core::formats::docx::val).map(str::to_string);
    }
    // With changes to the cells themselves, they're worked on as the file has them.
    let marked = crate::cells::any_marks(t);
    let all = t.rows.len();
    let mut parts = if marked { crate::cells::take_apart(t) } else { t.rows.iter().map(|_| Vec::new()).collect() };
    let mut resized = false;
    let mut kept = Vec::new();
    let mut kept_parts = Vec::new();
    let mut original_indices = Vec::new();
    for (index, (mut row, mut cells)) in std::mem::take(&mut t.rows).into_iter().zip(parts.drain(..)).enumerate() {
        if let Some(props) = row.origin.get().and_then(|o| o.child(ns::W, "trPr")) {
            let ins = props.child(ns::W, "ins").is_some();
            let del = props.child(ns::W, "del").is_some();
            *count += ins as usize + del as usize;
            if (del && accept) || (ins && !accept) {
                continue;
            }
            if ins || del {
                let mut o = row.origin.get().unwrap().clone();
                o.child_mut(ns::W, "trPr").unwrap().clear(ns::W, &["ins", "del"]);
                row.origin = Origin::new(o);
            }
        }
        if let Some(old) = resolve_properties(&mut row.origin, "trPr", accept, count) {
            row.height = old
                .child(ns::W, "trHeight")
                .and_then(|h| h.attr_ns(ns::W, "val"))
                .and_then(|v| office_core::units::Emu::parse(v, office_core::units::Emu::PER_TWIP));
            row.header = old
                .child(ns::W, "tblHeader")
                .is_some_and(|e| office_core::formats::docx::val(e).and_then(office_core::units::parse_bool).unwrap_or(true));
        }
        for cell in row.cells.iter_mut().chain(cells.iter_mut().map(|p| &mut p.cell)) {
            let width = crate::cells::props(cell).and_then(cell_width);
            if let Some(old) = resolve_properties(&mut cell.origin, "tcPr", accept, count) {
                resized |= width != cell_width(&old);
                cell.fill = old.child(ns::W, "shd").and_then(office_core::formats::docx::read_shading);
            }
            resolve_blocks(doc, part, &mut cell.blocks, accept, count, &mut Vec::new())?;
        }
        original_indices.push(index);
        kept.push(row);
        kept_parts.push(cells);
    }
    if marked {
        let merged = crate::cells::resolve(&mut kept_parts, &mut t.columns, accept, count);
        for r in (0..kept.len()).rev().filter(|&r| merged[r]) {
            if kept_parts[r].iter().all(|p| p.goes_on) {
                kept.remove(r);
                kept_parts.remove(r);
            }
        }
        if t.columns.is_empty() {
            return Ok(());
        }
        t.rows = kept;
        crate::cells::put_together(t, kept_parts);
        if resized {
            crate::cells::widths_from_cells(t);
        }
        crate::cells::say_widths(t, false);
        return Ok(());
    }
    // Count surviving rows in each original span, including deletions in the middle.
    // A row span that reached into a removed row stops where the rows end.
    for r in 0..kept.len() {
        for c in 0..kept[r].cells.len() {
            let end = original_indices[r].saturating_add(kept[r].cells[c].row_span as usize);
            let span = original_indices[r..].iter().take_while(|&&i| i < end).count().max(1) as u32;
            kept[r].cells[c].row_span = span;
        }
    }
    let fewer = kept.len() < all;
    t.rows = kept;
    if resized {
        crate::cells::widths_from_cells(t);
    }
    // And a cell its removed owner covered is a cell of its own again.
    for r in 0..t.rows.len() {
        for c in 0..t.rows[r].cells.len() {
            if t.rows[r].cells[c].covered && t.owner(r, c).is_none_or(|o| o == (r, c)) {
                t.rows[r].cells[c].covered = false;
            }
        }
    }
    if fewer {
        crate::cells::trim_columns(t);
    }
    Ok(())
}

/// Gives every revision element in `root` an id of its own, renumbering the second and later
/// of any that share one. Returns whether it changed anything.
pub(crate) fn unique_ids(root: &mut Element) -> bool {
    fn is_revision(e: &Element) -> bool {
        e.in_ns(ns::W)
            && (matches!(e.local.as_str(), "ins" | "del" | "moveFrom" | "moveTo")
                || CELL_MARKS.contains(&&*e.local)
                || e.local.ends_with("Change"))
    }
    // New ids go past every id in the part, move ranges' and bookmarks' included, and skip any
    // in use: a file's ids can be as high as the numbers go.
    fn ids(e: &Element, used: &mut std::collections::HashSet<u64>) {
        if let Some(n) = e.attr_ns(ns::W, "id").and_then(|v| v.trim().parse::<u64>().ok()) {
            used.insert(n);
        }
        e.elements().for_each(|c| ids(c, used));
    }
    struct Fresh {
        next: u64,
        used: std::collections::HashSet<u64>,
    }
    impl Fresh {
        fn take(&mut self) -> u64 {
            loop {
                self.next = self.next.checked_add(1).unwrap_or(1);
                if !self.used.contains(&self.next) {
                    self.used.insert(self.next);
                    return self.next;
                }
            }
        }
    }
    fn fix(e: &mut Element, seen: &mut std::collections::HashSet<String>, fresh: &mut Fresh, changed: &mut bool) {
        if is_revision(e) {
            if let Some(id) = e.attr_ns(ns::W, "id") {
                // Word reads ids as numbers: 014 is 14.
                let key = id.trim().parse::<u64>().map(|n| n.to_string()).unwrap_or_else(|_| id.to_string());
                if !seen.insert(key) {
                    let next = fresh.take();
                    e.set_attr(ns::W, "id", next.to_string());
                    seen.insert(next.to_string());
                    *changed = true;
                }
            }
        }
        for c in e.elements_mut() {
            fix(c, seen, fresh, changed);
        }
    }
    let mut used = std::collections::HashSet::new();
    ids(root, &mut used);
    // Word's ids are 32-bit numbers: new ones start past the highest of those.
    let next = used.iter().copied().filter(|&n| n <= i32::MAX as u64).max().unwrap_or(0);
    let mut fresh = Fresh { next, used };
    let mut changed = false;
    fix(root, &mut Default::default(), &mut fresh, &mut changed);
    changed
}
