// Comment threads in a Word document, as main's Comments.tsx shows them:
// add one on the selected text, reply, resolve or reopen a thread, and
// delete a thread or a reply. Each change is one undo step. The commented
// text of open threads is highlighted on the page.
use crate::document::Tab;
use anyhow::{Result, anyhow, ensure};
use office_core::{
    model::{Block, Body, Inline},
    xml::ns,
};
use office_engine::{
    pos::{Path, Pos, Selection},
    text,
};
use office_word::{Comment, view::WordView};
use serde::{Deserialize, Serialize};

pub const SET: &str = "comment";

/// The revision, active thread and comment count and hash the highlights were drawn for.
pub type MarksKey = (u64, Option<String>, Option<(usize, u64)>);

/// Where a comment's markers sit in the body: block, index in its content, the marker.
type Markers = Vec<(usize, usize, Inline)>;

/// Host-owned undo data. A comment keeps its exact id and marker places, so
/// undo puts it back where it was even after another comment was deleted.
#[derive(Serialize, Deserialize)]
enum Step {
    Comment {
        added: bool,
        comment: Comment,
        markers: Markers,
    },
    Done {
        id: String,
        done: bool,
    },
}

fn is_marker(item: &Inline, id: &str) -> bool {
    let Inline::Raw { xml } = item else {
        return false;
    };
    ((xml.is(ns::W, "commentRangeStart") || xml.is(ns::W, "commentRangeEnd"))
        && xml.attr_ns(ns::W, "id") == Some(id))
        || (xml.is(ns::W, "r")
            && xml
                .child(ns::W, "commentReference")
                .is_some_and(|m| m.attr_ns(ns::W, "id") == Some(id)))
}

fn comment(v: &WordView, id: &str) -> Result<Comment> {
    office_word::word(&v.doc)
        .and_then(|w| w.comments.iter().find(|c| c.id == id))
        .cloned()
        .ok_or_else(|| anyhow!("No such comment"))
}

/// Tells the view the paragraphs holding `markers` changed, so it lays them out again.
fn changed(v: &mut WordView, markers: &Markers) {
    let first = markers.iter().map(|m| m.0).min();
    let last = markers.iter().map(|m| m.0).max();
    if let (Some(a), Some(b)) = (first, last) {
        v.body_blocks_changed(a as u32, b as u32 + 1)
    }
}

/// Keeps the selection on the same text when markers go in or come out.
fn keep_selection(v: &mut WordView, markers: &Markers, inserted: bool) {
    let n = text::OBJECT.len_utf8() as u32;
    // Each marker's offset in its paragraph, as the paragraph is with the markers in.
    let mut places: Vec<(u32, u32)> = Vec::new();
    for (i, j, _) in markers {
        if let Some(Block::Paragraph(p)) = v.body().get(*i) {
            let at = p.content[..(*j).min(p.content.len())]
                .iter()
                .map(text::inline_len)
                .sum();
            places.push((*i as u32, at));
        }
    }
    let shift = |p: &Pos| {
        let mut out = p.clone();
        if p.path.depth() != 0 {
            return out;
        }
        for &(block, at) in &places {
            let after = if inserted {
                p.offset >= at
            } else {
                p.offset > at
            };
            if p.path.block() == block && after {
                out.offset = if inserted {
                    out.offset + n
                } else {
                    out.offset.saturating_sub(n)
                };
            }
        }
        out
    };
    let sel = v.selection().clone();
    let next = Selection {
        anchor: shift(&sel.anchor),
        focus: shift(&sel.focus),
    };
    if next != sel {
        v.set_selection(next)
    }
}

fn markers(v: &WordView, id: &str) -> Markers {
    let mut markers = Markers::new();
    for (i, b) in v.body().iter().enumerate() {
        let Block::Paragraph(p) = b else { continue };
        for (j, item) in p.content.iter().enumerate() {
            if is_marker(item, id) {
                markers.push((i, j, item.clone()))
            }
        }
    }
    markers
}

fn step(v: &WordView, id: &str, added: bool) -> Result<(String, Markers)> {
    let markers = markers(v, id);
    ensure!(
        markers.len() == 3,
        "Only comments anchored in the document body can be changed here"
    );
    let payload = serde_json::to_string(&Step::Comment {
        added,
        comment: comment(v, id)?,
        markers: markers.clone(),
    })?;
    Ok((payload, markers))
}

/// Adds a comment on the selected body text and selects that text again.
pub fn add(v: &mut WordView, author: &str, date: &str, value: &str) -> Result<String> {
    ensure!(!value.trim().is_empty(), "Enter a comment");
    let (a, b) = v.selection().ordered();
    let state = v.state();
    ensure!(
        state.header_footer.is_none()
            && state.note.is_none()
            && a.path.depth() == 0
            && b.path.depth() == 0
            && a != b,
        "Select text in the document body"
    );
    let start = a.path.block() as usize;
    let end = b.path.block() as usize;
    ensure!(
        matches!(v.body().get(end), Some(Block::Paragraph(_))),
        "Select a body paragraph"
    );
    let id = office_word::add_comment(&mut v.doc, start, author, None, Some(date), value)
        .ok_or_else(|| anyhow!("Select a body paragraph"))?;
    // add_comment wraps a whole paragraph. Move its three new markers onto
    // the selected run boundaries, including across paragraphs.
    if let Body::Flow { blocks } = &mut v.doc.body {
        let Block::Paragraph(p) = &mut blocks[start] else {
            unreachable!()
        };
        let reference = p.content.pop().expect("reference");
        let close = p.content.pop().expect("range end");
        let open = p.content.remove(0);
        let left = text::boundary(p, a.offset);
        let Block::Paragraph(p) = &mut blocks[end] else {
            unreachable!()
        };
        let right = text::boundary(p, b.offset);
        p.content.splice(right..right, [close, reference]);
        let Block::Paragraph(p) = &mut blocks[start] else {
            unreachable!()
        };
        p.content.insert(left, open);
    }
    let (payload, markers) = step(v, &id, true)?;
    v.record_external(payload);
    changed(v, &markers);
    let marker = text::OBJECT.len_utf8() as u32;
    v.set_selection(Selection {
        anchor: Pos::new(a.path, a.offset + marker),
        focus: Pos::new(b.path, b.offset + if start == end { marker } else { 0 }),
    });
    Ok(id)
}

/// Answers a thread.
pub fn reply(
    v: &mut WordView,
    thread: &str,
    author: &str,
    date: &str,
    value: &str,
) -> Result<String> {
    ensure!(!value.trim().is_empty(), "Enter a reply");
    let id = office_word::add_reply(&mut v.doc, thread, author, Some(date), value)
        .ok_or_else(|| anyhow!("This thread's text is gone"))?;
    let (payload, markers) = step(v, &id, true)?;
    v.record_external(payload);
    changed(v, &markers);
    // The reply's markers went in before the selected text.
    let before: Markers = markers
        .into_iter()
        .filter(|(_, _, m)| matches!(m, Inline::Raw { xml } if xml.is(ns::W, "commentRangeStart")))
        .collect();
    keep_selection(v, &before, true);
    Ok(id)
}

/// Deletes a reply, or a thread with all its replies, as one undo step.
pub fn remove(v: &mut WordView, id: &str) -> Result<()> {
    let mut ids: Vec<String> = office_word::word(&v.doc)
        .map(|w| {
            w.comments
                .iter()
                .filter(|c| c.parent.as_deref() == Some(id))
                .map(|c| c.id.clone())
                .collect()
        })
        .unwrap_or_default();
    ids.push(id.to_owned());
    let mut steps = Vec::new();
    let mut all = Markers::new();
    for id in &ids {
        let (payload, markers) = step(v, id, false)?;
        steps.push(payload);
        all.extend(markers);
        office_word::remove_comment(&mut v.doc, id);
    }
    v.record_externals(steps);
    changed(v, &all);
    Ok(())
}

/// Resolves a thread or opens it again.
pub fn set_done(v: &mut WordView, id: &str, done: bool) -> Result<()> {
    ensure!(
        office_word::set_comment_done(&mut v.doc, id, done),
        "No such comment"
    );
    v.record_external(serde_json::to_string(&Step::Done {
        id: id.to_owned(),
        done,
    })?);
    Ok(())
}

/// Undoes or redoes, including comment steps the view hands back.
pub fn history(v: &mut WordView, undo: bool) {
    if !(if undo { v.undo() } else { v.redo() }) {
        return;
    }
    for payload in v.take_external_steps() {
        match serde_json::from_str::<Step>(&payload) {
            Ok(Step::Comment {
                added,
                comment,
                markers,
            }) => {
                if added == undo {
                    office_word::remove_comment(&mut v.doc, &comment.id)
                } else if let Body::Flow { blocks } = &mut v.doc.body {
                    for (i, j, item) in markers.iter().cloned() {
                        if let Some(Block::Paragraph(p)) = blocks.get_mut(i) {
                            p.content.insert(j.min(p.content.len()), item)
                        }
                    }
                    office_word::word_mut(&mut v.doc).comments.push(comment);
                }
                changed(v, &markers);
            }
            Ok(Step::Done { id, done }) => {
                office_word::set_comment_done(&mut v.doc, &id, if undo { !done } else { done });
            }
            Err(_) => {}
        }
    }
}

/// A thread: its first comment, the replies, and the text it is on.
pub struct Thread {
    pub root: Comment,
    pub replies: Vec<Comment>,
    pub quote: String,
    pub range: Option<(Pos, Pos)>,
}

/// Where each comment's range starts and ends in the body.
fn ranges(v: &WordView) -> std::collections::HashMap<String, (Option<Pos>, Option<Pos>)> {
    let mut out: std::collections::HashMap<String, (Option<Pos>, Option<Pos>)> = Default::default();
    for (i, b) in v.body().iter().enumerate() {
        let Block::Paragraph(p) = b else { continue };
        let mut at = 0u32;
        for item in &p.content {
            if let Inline::Raw { xml } = item
                && let Some(id) = xml.attr_ns(ns::W, "id")
            {
                let pos = || Some(Pos::new(Path::top(i as u32), at));
                if xml.is(ns::W, "commentRangeStart") {
                    out.entry(id.to_owned()).or_default().0 = pos();
                } else if xml.is(ns::W, "commentRangeEnd") {
                    out.entry(id.to_owned()).or_default().1 = pos();
                }
            }
            at += text::inline_len(item);
        }
    }
    out
}

/// The document's threads in the order their text comes.
pub fn threads(v: &WordView) -> Vec<Thread> {
    let Some(w) = office_word::word(&v.doc) else {
        return Vec::new();
    };
    if w.comments.is_empty() {
        return Vec::new();
    }
    let places = ranges(v);
    let ids: std::collections::HashSet<&str> = w.comments.iter().map(|c| c.id.as_str()).collect();
    let mut out: Vec<Thread> = w
        .comments
        .iter()
        .filter(|c| c.parent.as_deref().is_none_or(|p| !ids.contains(p)))
        .map(|c| {
            let range = match places.get(&c.id) {
                Some((Some(a), Some(b))) => Some((a.clone(), b.clone())),
                _ => None,
            };
            let quote = range
                .as_ref()
                .map(|(a, b)| quote(v, a, b))
                .unwrap_or_default();
            Thread {
                root: c.clone(),
                replies: w
                    .comments
                    .iter()
                    .filter(|r| r.parent.as_deref() == Some(c.id.as_str()))
                    .cloned()
                    .collect(),
                quote,
                range,
            }
        })
        .collect();
    out.sort_by_key(|t| {
        t.range
            .as_ref()
            .map(|(a, _)| (a.path.block(), a.offset))
            .unwrap_or((u32::MAX, 0))
    });
    out
}

/// The commented text, without the markers.
fn quote(v: &WordView, a: &Pos, b: &Pos) -> String {
    let mut out = String::new();
    for i in a.path.block()..=b.path.block() {
        let Some(Block::Paragraph(p)) = v.body().get(i as usize) else {
            continue;
        };
        let flat = text::flat(p).text;
        let from = if i == a.path.block() {
            a.offset as usize
        } else {
            0
        };
        let to = if i == b.path.block() {
            b.offset as usize
        } else {
            flat.len()
        };
        if !out.is_empty() {
            out.push(' ')
        }
        out.extend(
            flat.get(from.min(to)..to.min(flat.len()))
                .unwrap_or_default()
                .chars()
                .filter(|c| *c != text::OBJECT),
        );
    }
    out.trim().to_owned()
}

/// Up to two letters for a name, as main's avatars show.
pub fn initials(name: &str) -> String {
    let parts: Vec<&str> = name.split_whitespace().collect();
    let s: String = match parts.as_slice() {
        [] => "?".into(),
        [one] => one.chars().take(2).collect(),
        [first, .., last] => first.chars().take(1).chain(last.chars().take(1)).collect(),
    };
    s.to_uppercase()
}

impl Tab {
    /// Highlights the text of open threads, once per document change.
    pub fn refresh_comment_marks(&mut self) {
        // Adding, resolving or deleting a comment leaves the revision as it was.
        let comments = office_word::word(&self.doc.doc).map(|w| {
            use std::hash::{Hash, Hasher};
            let mut h = std::collections::hash_map::DefaultHasher::new();
            for c in &w.comments {
                (&c.id, c.done, &c.parent).hash(&mut h)
            }
            (w.comments.len(), h.finish())
        });
        let has = comments.is_some_and(|c| c.0 > 0);
        let key = (self.doc.revision(), self.active_comment.clone(), comments);
        if self.comment_marks == Some(key.clone()) {
            return;
        }
        let marks = if has {
            threads(&self.doc)
                .into_iter()
                .filter(|t| !t.root.done)
                .filter_map(|t| t.range.map(|(a, b)| (t.root.id, a, b)))
                .collect()
        } else {
            Vec::new()
        };
        self.doc.set_marks(SET, marks);
        self.comment_marks = Some(key);
    }

    /// The open thread whose text is under a point on a page.
    pub fn comment_at(
        &mut self,
        host: &mut dyn office_engine::measure::Measurer,
        page: usize,
        x: f64,
        y: f64,
    ) -> Option<String> {
        self.comment_mark_at(host, page, x, y).map(|m| m.0)
    }

    /// The comment highlighted under a point on a page, and that highlight's
    /// box on the page.
    pub fn comment_mark_at(
        &mut self,
        host: &mut dyn office_engine::measure::Measurer,
        page: usize,
        x: f64,
        y: f64,
    ) -> Option<(String, [f64; 4])> {
        self.doc
            .overlay(host)
            .marks
            .iter()
            .find(|(p, mx, my, mw, mh, set, _)| {
                *p == page && set == SET && x >= *mx && x <= mx + mw && y >= *my && y <= my + mh
            })
            .map(|m| (m.6.clone(), [m.1, m.2, m.3, m.4]))
    }

    /// Shows a thread: makes it the active one and selects its text.
    pub fn focus_comment(&mut self, id: &str) {
        self.active_comment = Some(id.to_owned());
        if let Some(t) = threads(&self.doc).into_iter().find(|t| t.root.id == id)
            && let Some((a, b)) = t.range
            && !t.root.done
        {
            self.doc.exit_header_footer();
            let marker = text::OBJECT.len_utf8() as u32;
            self.doc.set_selection(Selection {
                anchor: Pos::new(a.path, a.offset + marker),
                focus: b,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn doc() -> WordView {
        let mut v = WordView::blank();
        v.insert_text("before 日本 after");
        v.enter();
        v.insert_text("second line");
        crate::find::Matches::default().run(&mut v, "日本", "", crate::find::Step::Search);
        v
    }

    fn count(v: &WordView) -> usize {
        office_word::word(&v.doc).map_or(0, |w| w.comments.len())
    }

    #[test]
    fn threads_reply_resolve_and_delete_with_undo() -> Result<()> {
        let mut v = doc();
        let id = add(&mut v, "Ada", "2026-12-17T00:00:00Z", "review this")?;
        assert_eq!(v.copy().0, "日本");
        let before = v.selection().clone();
        let r = reply(&mut v, &id, "Bob", "2026-12-17T00:01:00Z", "done")?;
        // The reply's start marker went in where the text began, so the text moved right.
        assert_eq!(v.selection().anchor.offset, before.anchor.offset + 3);
        assert_eq!(v.selection().focus.offset, before.focus.offset + 3);
        let t = threads(&v);
        assert_eq!(t.len(), 1);
        assert_eq!((t[0].quote.as_str(), t[0].replies.len()), ("日本", 1));
        assert_eq!(t[0].replies[0].id, r);
        set_done(&mut v, &id, true)?;
        assert!(threads(&v)[0].root.done);
        history(&mut v, true);
        assert!(!threads(&v)[0].root.done);
        history(&mut v, false);
        assert!(threads(&v)[0].root.done);
        // Deleting the thread takes its reply, and one undo brings both back.
        remove(&mut v, &id)?;
        assert_eq!(count(&v), 0);
        assert_eq!(
            office_core::model::blocks_text(v.body()),
            "before 日本 after\nsecond line"
        );
        history(&mut v, true);
        assert_eq!(count(&v), 2);
        let back = WordView::open(&v.save()?)?;
        let t = threads(&back);
        assert_eq!((t.len(), t[0].replies.len(), t[0].root.done), (1, 1, true));
        assert_eq!(t[0].quote, "日本");
        history(&mut v, false);
        assert_eq!(count(&v), 0);
        Ok(())
    }

    #[test]
    fn open_threads_are_highlighted_and_found_under_the_pointer() -> Result<()> {
        let mut host = office_engine::measure::FixedMeasurer::default();
        let mut t = Tab::blank();
        t.doc = doc();
        let id = add(&mut t.doc, "Ada", "2026-12-17T00:00:00Z", "look")?;
        t.doc.layout(&mut host);
        t.refresh_comment_marks();
        let ov = t.doc.overlay(&mut host);
        let &(page, x, y, w, h, _, _) = ov.marks.iter().find(|m| m.5 == SET).expect("highlight");
        assert_eq!(
            t.comment_at(&mut host, page, x + w / 2., y + h / 2.),
            Some(id.clone())
        );
        set_done(&mut t.doc, &id, true)?;
        t.refresh_comment_marks();
        assert!(!t.doc.overlay(&mut host).marks.iter().any(|m| m.5 == SET));
        // The highlight covers the commented word, where the text is drawn.
        let mut plain = WordView::blank();
        plain.insert_text("before 日本 after");
        plain.layout(&mut host);
        crate::find::Matches::default().run(&mut plain, "日本", "", crate::find::Step::Search);
        let word = plain.overlay(&mut host).rects[0];
        assert!(
            (word.1 - x).abs() < 0.01 && (word.3 - w).abs() < 0.01,
            "{word:?} vs {x} {w}"
        );
        assert_eq!(initials("Ada King Lovelace"), "AL");
        assert_eq!(initials("bob"), "BO");
        Ok(())
    }
}
