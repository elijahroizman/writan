//! Comments in shared copies: every copy ends up with the same ones, on the same text.

use office_core::model::{Block, Body, Document, Paragraph};
use office_core::{Compiler, Kind};
use office_engine::collab::TestRoom;
use office_engine::pos::Selection;

use std::collections::BTreeMap;

use serde_json::json;

use super::*;
use crate::Words;

/// What the page asks for ([`WordView::comment`]).
enum CommentCmd {
    Post { at: Value, author: String, date: String, text: String },
    Reply { thread: String, author: String, date: String, text: String },
    Resolve { id: String, on: bool },
    Delete { id: String, undo: bool },
    Restore { id: String },
}

impl WordView {
    fn run(&mut self, cmd: CommentCmd) -> Option<String> {
        let said = |author, date, text| json!({ "do": "add", "author": author, "date": date, "text": text });
        let op = match cmd {
            CommentCmd::Post { at, author, date, text } => {
                let mut op = said(author, date, text);
                op["at"] = at;
                op
            }
            CommentCmd::Reply { thread, author, date, text } => {
                let mut op = said(author, date, text);
                op["root"] = json!(thread);
                op
            }
            CommentCmd::Resolve { id, on } => json!({ "do": "resolve", "id": id, "on": on }),
            CommentCmd::Delete { id, undo } => json!({ "do": "delete", "id": id, "undo": undo }),
            CommentCmd::Restore { id } => json!({ "do": "restore", "id": id }),
        };
        self.comment(op)
    }

    /// The comments sorted out as the page does (`sorted` in `sharedComments.ts`).
    fn all_comments(&self) -> Option<Value> {
        let mut all = json!({ "notes": [], "deleted": [], "resolved": {}, "places": {} });
        for i in self.comments()?.as_array()? {
            let id = i["id"].as_str()?;
            if i["resolved"].is_boolean() {
                all["resolved"][id] = i["resolved"].clone();
            }
            if i["deleted"] == true {
                all["deleted"].as_array_mut()?.push(json!(id));
                continue;
            }
            if i["at"].is_array() {
                all["places"][id] = json!({ "at": i["at"], "text": i["text"], "lost": i["lost"] });
            }
            let n = &i["note"];
            if n.is_object() {
                let note = json!({ "id": id, "number": i["number"], "thread": n["root"], "paraId": n["para"], "author": n["author"], "date": n["date"], "text": n["text"] });
                all["notes"].as_array_mut()?.push(note);
            }
        }
        Some(all)
    }
}

/// The comments that have markers in a document's body, by id.
fn marks(v: &WordView) -> BTreeMap<String, Marked> {
    marked(v.blocks(StoryId::Body)).into_iter().map(|m| (m.id.clone(), m)).collect()
}

struct Room {
    room: TestRoom<WordView>,
    opening: Vec<u8>,
    /// Every change the relay ordered, for someone joining late.
    log: Vec<Value>,
}

fn write(doc: &Document) -> Vec<u8> {
    Compiler::new().with_layer(Words).write_as::<office_core::Docx>(doc).unwrap()
}

fn document(paras: &[&str]) -> Document {
    let mut doc = Document::new(Kind::Word);
    doc.body = Body::Flow { blocks: paras.iter().map(|t| Block::Paragraph(Paragraph::text(*t))).collect() };
    doc
}

impl Room {
    fn new(paras: &[&str], n: usize) -> Room {
        Room::open(write(&document(paras)), n)
    }

    fn open(opening: Vec<u8>, n: usize) -> Room {
        let views = (0..n).map(|_| WordView::open(&opening).unwrap()).collect();
        Room { room: TestRoom::from_views(views), opening, log: Vec::new() }
    }

    fn v(&mut self, i: usize) -> &mut WordView {
        &mut self.room.views[i]
    }

    fn send(&mut self, i: usize) {
        self.room.send(i)
    }

    /// The relay's next change reaches everyone.
    fn deliver_one(&mut self) {
        if self.room.queue.is_empty() {
            return;
        }
        let op = self.room.queue.remove(0);
        for v in &mut self.room.views {
            v.collab_receive(&op);
        }
        self.log.push(op);
    }

    fn sync(&mut self) {
        loop {
            while !self.room.queue.is_empty() {
                self.deliver_one();
            }
            for i in 0..self.room.views.len() {
                self.send(i);
            }
            if self.room.queue.is_empty() {
                break;
            }
        }
    }

    /// Everyone has the same text and comments, someone who joins now too. Returns the comments.
    fn agree(&mut self) -> Value {
        let mut late = WordView::open(&self.opening).unwrap();
        late.collab_start("late");
        for op in &self.log {
            late.collab_receive(op);
        }
        let first = self.v(0).all_comments().unwrap();
        let said = texts(self.v(0));
        for v in self.room.views.iter().chain([&late]) {
            assert_eq!(texts(v), said);
            assert_eq!(v.all_comments().unwrap(), first);
            let c = v.comments.as_ref().unwrap();
            assert_eq!(c.now, c.settled, "nothing is waiting");
        }
        first
    }
}

fn texts(v: &WordView) -> Vec<String> {
    Stream::of(v.blocks(StoryId::Body)).text.split('\n').map(str::to_string).collect()
}

fn at(block: u32, offset: u32) -> Pos {
    Pos::new(Path::top(block), offset)
}

fn select(v: &mut WordView, from: (u32, u32), to: (u32, u32)) {
    v.set_selection(Selection { anchor: at(from.0, from.1), focus: at(to.0, to.1) });
}

fn caret(v: &mut WordView, block: u32, offset: u32) {
    select(v, (block, offset), (block, offset));
}

const DATE: &str = "2026-12-22T10:00:00Z";

/// Comments on `what` in paragraph `block`.
fn post(v: &mut WordView, block: u32, what: &str, author: &str, text: &str) -> String {
    let said = texts(v)[block as usize].clone();
    let start = said.find(what).unwrap();
    let units = |s: &str| s.encode_utf16().count() as u32;
    let (start, end) = (units(&said[..start]), units(&said[..start + what.len()]));
    let at = json!({ "path": [block], "start": start, "end": end });
    v.run(CommentCmd::Post { at, author: author.into(), date: DATE.into(), text: text.into() }).unwrap()
}

/// Where a comment from `from` to `to` (paragraph, byte) is, as the page says it.
fn over(v: &WordView, from: (u32, u32), to: (u32, u32)) -> Value {
    let all = texts(v);
    let units = |(p, at): (u32, u32)| all[p as usize][..at as usize].encode_utf16().count();
    let end = |p: u32| (p, all[p as usize].len() as u32);
    if from.0 == to.0 {
        return json!({ "path": [from.0], "start": units(from), "end": units(to) });
    }
    let last = json!({ "path": [to.0], "start": 0, "end": units(to) });
    json!({ "path": [from.0], "start": units(from), "end": units(end(from.0)), "last": last })
}

fn post_over(v: &mut WordView, from: (u32, u32), to: (u32, u32), author: &str) -> String {
    let at = over(v, from, to);
    v.run(CommentCmd::Post { at, author: author.into(), date: DATE.into(), text: "Hm".into() }).unwrap()
}

fn reply(v: &mut WordView, thread: &str, author: &str, text: &str) -> Option<String> {
    v.run(CommentCmd::Reply { thread: thread.into(), author: author.into(), date: DATE.into(), text: text.into() })
}

fn resolve(v: &mut WordView, id: &str, on: bool) -> Option<String> {
    v.run(CommentCmd::Resolve { id: id.into(), on })
}

fn delete(v: &mut WordView, id: &str) -> Option<String> {
    v.run(CommentCmd::Delete { id: id.into(), undo: false })
}

fn restore(v: &mut WordView, id: &str) -> Option<String> {
    v.run(CommentCmd::Restore { id: id.into() })
}

fn said(all: &Value) -> Vec<&str> {
    all["notes"].as_array().unwrap().iter().map(|n| n["text"].as_str().unwrap()).collect()
}

/// What a comment is on, and where: its paragraphs' `[path, start, end]`.
fn on<'a>(all: &'a Value, id: &str) -> (&'a str, bool, String) {
    let p = &all["places"][id];
    (p["text"].as_str().unwrap(), p["lost"].as_bool().unwrap(), p["at"].to_string())
}

#[test]
fn a_comment_stays_on_its_text_as_others_edit_around_it() {
    let mut room = Room::new(&["Intro", "The quick brown fox jumps"], 2);
    let id = post(room.v(0), 1, "brown fox", "Ada", "Hm");
    room.sync();
    // Before it, and right against both its ends.
    caret(room.v(1), 1, 4);
    room.v(1).insert_text("very ");
    caret(room.v(1), 1, 15);
    room.v(1).insert_text("dark");
    let end = 15 + 4 + "brown fox".len() as u32;
    caret(room.v(1), 1, end);
    room.v(1).insert_text("es");
    room.sync();
    assert_eq!(on(&room.agree(), &id), ("brown fox", false, "[[[1],19,28]]".into()));
    // Above it, and split inside it.
    caret(room.v(1), 0, 5);
    room.v(1).enter();
    caret(room.v(1), 2, 25);
    room.v(1).enter();
    room.sync();
    assert_eq!(on(&room.agree(), &id), ("brown \nfox", false, "[[[2],19,25],[[3],0,3]]".into()));
    // Joined again.
    room.v(1).backspace(false);
    room.sync();
    assert_eq!(on(&room.agree(), &id), ("brown fox", false, "[[[2],19,28]]".into()));
}

#[test]
fn a_comment_whose_text_goes_stays_and_undo_puts_it_back() {
    let mut room = Room::new(&["One", "The quick brown fox", "Three"], 2);
    let id = post(room.v(0), 1, "quick", "Ada", "Hm");
    room.sync();
    select(room.v(1), (1, 4), (1, 9));
    room.v(1).backspace(false);
    room.sync();
    assert_eq!(on(&room.agree(), &id), ("quick", true, "[[[1],4,4]]".into()));
    assert!(room.v(1).undo());
    room.sync();
    assert_eq!(on(&room.agree(), &id), ("quick", false, "[[[1],4,9]]".into()));
    // The whole paragraph too.
    room.v(1).delete_blocks(&[], 1, 1).unwrap();
    room.sync();
    let all = room.agree();
    assert_eq!(said(&all), ["Hm"]);
    assert!(on(&all, &id).1);
    assert!(room.v(1).undo());
    room.sync();
    assert_eq!(on(&room.agree(), &id), ("quick", false, "[[[1],4,9]]".into()));
}

/// The words come back with others around them, at the point where they were.
#[test]
fn undoing_a_deletion_that_took_more_than_the_text_puts_the_comment_back() {
    for (from, to) in [(0, 10), (0, 19), (2, 12), (4, 9)] {
        let mut room = Room::new(&["The quick brown fox"], 2);
        let id = post(room.v(0), 0, "quick", "Ada", "Hm");
        room.sync();
        select(room.v(1), (0, from), (0, to));
        room.v(1).backspace(false);
        room.sync();
        assert!(on(&room.agree(), &id).1);
        assert!(room.v(1).undo());
        room.sync();
        assert_eq!(on(&room.agree(), &id), ("quick", false, "[[[0],4,9]]".into()), "{from} to {to}");
    }
}

/// Undo merges with what others typed since: the comments go where the text does.
#[test]
fn undo_around_what_others_typed_keeps_comments_on_their_text() {
    let mut room = Room::new(&["One", "The quick brown fox", "Three"], 2);
    let id = post(room.v(0), 1, "quick", "Ada", "Hm");
    room.sync();
    // The words go, someone types in what's left of the paragraph, and they come back.
    select(room.v(1), (1, 0), (1, 10));
    room.v(1).backspace(false);
    room.sync();
    caret(room.v(0), 1, 9);
    room.v(0).insert_text(" jumps");
    room.sync();
    assert_eq!(texts(room.v(1))[1], "brown fox jumps");
    assert!(on(&room.agree(), &id).1);
    assert!(room.v(1).undo());
    room.sync();
    assert_eq!(texts(room.v(1))[1], "The quick brown fox jumps");
    assert_eq!(on(&room.agree(), &id), ("quick", false, "[[[1],4,9]]".into()));
    // The other way: someone comments on words that undo takes out, and redo puts back.
    caret(room.v(1), 1, 25);
    room.v(1).insert_text(" over the dog");
    room.sync();
    let over = post(room.v(0), 1, "over the", "Ada", "Over?");
    caret(room.v(0), 1, 0);
    room.v(0).insert_text("So: ");
    room.sync();
    assert!(room.v(1).undo());
    room.sync();
    let all = room.agree();
    assert_eq!(on(&all, &over), ("over the", true, "[[[1],29,29]]".into()));
    assert_eq!(on(&all, &id), ("quick", false, "[[[1],8,13]]".into()));
    assert!(room.v(1).redo());
    room.sync();
    assert_eq!(on(&room.agree(), &over), ("over the", false, "[[[1],30,38]]".into()));
}

#[test]
fn a_comment_follows_text_thats_moved() {
    // Cut and pasted, in two changes.
    let mut room = Room::new(&["One", "A sentence worth a remark.", "Three"], 2);
    let id = post(room.v(0), 1, "worth a remark", "Ada", "Hm");
    room.sync();
    select(room.v(1), (1, 0), (1, 26));
    let (text, rich) = room.v(1).cut();
    room.sync();
    caret(room.v(1), 2, 5);
    room.v(1).paste(&text, Some(&rich));
    room.sync();
    assert_eq!(on(&room.agree(), &id), ("worth a remark", false, "[[[2],16,30]]".into()));

    // Put in at the new place first, in one change.
    let mut room = Room::new(&["One", "A sentence worth a remark.", "Three"], 2);
    let id = post(room.v(0), 1, "worth a remark", "Ada", "Hm");
    room.sync();
    room.v(1).insert_paragraphs(&[], 3, &[1], &[("A sentence worth a remark.".to_string(), None)]).unwrap();
    room.v(1).delete_blocks(&[], 1, 1).unwrap();
    room.sync();
    assert_eq!(on(&room.agree(), &id), ("worth a remark", false, "[[[2],11,25]]".into()));
}

#[test]
fn a_comment_made_while_its_paragraph_changes() {
    for first in [0, 1] {
        // Split before it, joined to the one above.
        let mut room = Room::new(&["Some words here", "Other", "Last"], 2);
        let id = post(room.v(0), 0, "here", "Ada", "Hm");
        caret(room.v(1), 0, 5);
        room.v(1).enter();
        room.send(first);
        room.send(1 - first);
        room.sync();
        assert_eq!(on(&room.agree(), &id), ("here", false, "[[[1],6,10]]".into()));

        let mut room = Room::new(&["Some words here", "Other", "Last"], 2);
        let id = post(room.v(0), 1, "Other", "Ada", "Hm");
        caret(room.v(1), 1, 0);
        room.v(1).backspace(false);
        room.send(first);
        room.send(1 - first);
        room.sync();
        assert_eq!(on(&room.agree(), &id), ("Other", false, "[[[0],15,20]]".into()));
    }
}

#[test]
fn an_answer_and_deleting_the_comment_at_once_keep_both() {
    for first in [0, 1] {
        let mut room = Room::new(&["The quick brown fox"], 2);
        let id = post(room.v(0), 0, "quick", "Ada", "Hm");
        let old = reply(room.v(0), &id, "Ada", "Anyone?").unwrap();
        let gone = reply(room.v(0), &id, "Ada", "Never mind").unwrap();
        delete(room.v(0), &gone);
        room.sync();
        assert!(delete(room.v(0), &id).is_some());
        assert!(reply(room.v(1), &id, "Bo", "Me").is_some());
        room.send(first);
        room.send(1 - first);
        room.sync();
        // The comment, the answer both had seen and the new one, but not the one deleted before.
        assert_eq!(said(&room.agree()), ["Hm", "Anyone?", "Me"], "relay order {first}");
        // Having seen the answer, deleting it does.
        assert!(delete(room.v(0), &id).is_some());
        room.sync();
        let all = room.agree();
        assert_eq!(all["places"], json!({}));
        assert!(all["deleted"].as_array().unwrap().contains(&json!(id)));
        // There's nothing left to answer, or to bring an answer back to.
        assert_eq!(reply(room.v(1), &id, "Bo", "Hello?"), None);
        assert_eq!(restore(room.v(1), &old), None);
        // Undoing the deletion brings all of it back.
        assert!(restore(room.v(0), &id).is_some());
        room.sync();
        assert_eq!(said(&room.agree()), ["Hm", "Anyone?", "Me"]);
    }
}

#[test]
fn undoing_a_comment_someone_answered_leaves_it() {
    let mut room = Room::new(&["The quick brown fox"], 2);
    let id = post(room.v(0), 0, "quick", "Ada", "Hm");
    room.sync();
    reply(room.v(1), &id, "Bo", "Me");
    room.sync();
    room.v(0).run(CommentCmd::Delete { id: id.clone(), undo: true });
    room.sync();
    assert_eq!(said(&room.agree()), ["Hm", "Me"]);
}

/// A file with a comment on "quick", as Word writes it.
fn commented() -> Vec<u8> {
    let mut doc = document(&["Intro", "quick", "End"]);
    crate::add_comment(&mut doc, 1, "Wes", None, Some(DATE), "From the file").unwrap();
    write(&doc)
}

fn part(bytes: &[u8], name: &str) -> String {
    String::from_utf8(office_core::opc::Package::read(bytes).unwrap().part(name).unwrap().to_vec()).unwrap()
}

#[test]
fn the_files_own_comments_are_shared_too() {
    let mut room = Room::open(commented(), 2);
    assert_eq!(on(&room.agree(), "0"), ("quick", false, "[[[1],1,6]]".into()));
    resolve(room.v(1), "0", true);
    reply(room.v(0), "0", "Ada", "Yes");
    room.sync();
    let all = room.agree();
    assert_eq!((&all["resolved"]["0"], &all["notes"][0]["number"]), (&json!(true), &json!("1")));
    delete(room.v(1), "0");
    room.sync();
    assert_eq!(room.agree()["deleted"], json!(["0"]));
}

/// A reply is a change of no steps, between two that have some.
#[test]
fn what_was_typed_after_a_comment_stays_when_someone_elses_change_comes_in() {
    let mut room = Room::open(commented(), 2);
    let v = room.v(0);
    caret(v, 2, 0);
    v.insert_text("Out. ");
    let out = v.collab_take().unwrap();
    for text in ["One. ", "Two. "] {
        v.insert_text(text);
        v.collab_stage();
        reply(v, "0", "Mia", "Yes");
        v.collab_stage();
    }
    v.insert_text("Three. ");
    v.collab_stage();
    // Someone else's come in while the first is on its way.
    for at in 1..4 {
        caret(room.v(1), 0, 0);
        room.v(1).insert_text("x");
        let op = room.v(1).collab_take().unwrap();
        let op = json!({ "seq": at, "client": "c1", "id": op["id"], "base": op["base"], "steps": op["steps"] });
        for i in [0, 1] {
            room.v(i).collab_receive(&op);
        }
    }
    let op = json!({ "seq": 4, "client": "c0", "id": out["id"], "base": out["base"], "steps": out["steps"] });
    for i in [0, 1] {
        room.v(i).collab_receive(&op);
    }
    let now = texts(room.v(0));
    assert_eq!([&now[0], &now[2]], ["xxxIntro", "Out. One. Two. Three. End"]);
    assert_eq!(room.v(0).collab_lost(), json!([]));
}

#[test]
fn saving_puts_the_markers_around_the_text() {
    let mut room = Room::open(commented(), 2);
    // Untouched, the document is written as it would be without sharing.
    let alone = WordView::open(&room.opening.clone()).unwrap().save().unwrap();
    assert_eq!(part(&room.v(0).save().unwrap(), "word/document.xml"), part(&alone, "word/document.xml"));

    let id = post(room.v(1), 2, "nd", "Bo", "Hm");
    reply(room.v(1), &id, "Bo", "Hm?");
    reply(room.v(0), "0", "Ada", "Yes");
    room.sync();
    // The file's commented text goes, markers and all.
    room.v(0).delete_blocks(&[], 1, 1).unwrap();
    room.sync();
    let before = texts(room.v(0));
    let saved = room.v(0).save().unwrap();
    assert_eq!(texts(room.v(0)), before, "saving leaves the document as it was");
    let back = WordView::open(&saved).unwrap();
    let places = marks(&back);
    let place = |id: &str| (&*places[id].place.quote, places[id].whole);
    // Every comment is still in the text: those whose text is gone at the point where it was.
    assert_eq!(place("0"), ("", true));
    let numbers: BTreeMap<String, String> = room.v(0).all_comments().unwrap()["notes"]
        .as_array()
        .unwrap()
        .iter()
        .map(|n| (n["text"].as_str().unwrap().to_string(), n["number"].as_str().unwrap().to_string()))
        .collect();
    assert_eq!(place(&numbers["Hm"]), ("nd", true));
    assert_eq!(place(&numbers["Hm?"]), ("nd", true));
    assert_eq!(place(&numbers["Yes"]), ("", true));
    // Each marker is there once.
    let xml = part(&saved, "word/document.xml");
    for n in ["0", "1", "2", "3"] {
        for m in ["commentRangeStart", "commentRangeEnd", "commentReference"] {
            assert_eq!(xml.matches(&format!("<w:{m} w:id=\"{n}\"")).count(), 1, "{m} {n}\n{xml}");
        }
    }
}

#[test]
fn a_comment_in_a_table_and_past_characters_of_other_lengths() {
    let mut room = Room::new(&["שלום 👋 quick", "After"], 2);
    let id = post(room.v(0), 0, "quick", "Ada", "Hm");
    room.sync();
    assert_eq!(on(&room.agree(), &id), ("quick", false, "[[[0],8,13]]".into()));
    caret(room.v(1), 0, 0);
    room.v(1).insert_table(2, 2);
    room.sync();
    assert_eq!(on(&room.agree(), &id).0, "quick");
    let table = room.v(0).blocks(StoryId::Body).iter().position(|b| matches!(b, Block::Table(_))).unwrap() as u32;
    let cell = Path(vec![table, 1, 1, 0]);
    room.v(0).set_selection(Selection::caret(Pos::new(cell.clone(), 0)));
    room.v(0).insert_text("in a cell");
    let cmd = CommentCmd::Post {
        at: json!({ "path": cell.0, "start": 5, "end": 9 }),
        author: "Ada".into(),
        date: DATE.into(),
        text: "Cell".into(),
    };
    let id = room.v(0).run(cmd).unwrap();
    room.sync();
    room.v(1).set_selection(Selection::caret(Pos::new(Path(vec![table, 0, 0, 0]), 0)));
    room.v(1).table_op(super::super::TableOp::InsertRow { below: false });
    room.sync();
    assert_eq!(on(&room.agree(), &id), ("cell", false, format!("[[[{table},2,1,0],5,9]]")));
}

/// [`commented`], with `body` for its paragraphs.
fn with_body(body: &str) -> Vec<u8> {
    let mut pkg = office_core::opc::Package::read(&commented()).unwrap();
    let xml = part(&commented(), "word/document.xml");
    let (start, end) = (xml.find("<w:p>").or(xml.find("<w:p ")).unwrap(), xml.rfind("</w:p>").unwrap() + 6);
    pkg.replace("word/document.xml", format!("{}{body}{}", &xml[..start], &xml[end..]).into_bytes()).unwrap();
    pkg.to_bytes().unwrap()
}

/// How many of each marker of comment `id` a saved document has.
fn count(xml: &str, id: &str) -> [usize; 3] {
    ["commentRangeStart", "commentRangeEnd", "commentReference"].map(|m| xml.matches(&format!("<w:{m} w:id=\"{id}\"")).count())
}

const RANGE: &str = r#"<w:commentRangeStart w:id="0"/><w:r><w:t>estimates</w:t></w:r><w:commentRangeEnd w:id="0"/>"#;

#[test]
fn moving_a_reference_keeps_what_else_is_in_its_run() {
    // In a run with text, a tab or a break, and in a tracked insertion of its own.
    for (reference, kept) in [
        (r#"<w:r><w:commentReference w:id="0"/><w:t>precious</w:t></w:r>"#, "precious"),
        (r#"<w:r><w:t>precious</w:t><w:commentReference w:id="0"/></w:r>"#, "precious"),
        (r#"<w:r><w:rPr><w:b/></w:rPr><w:commentReference w:id="0"/><w:tab/></w:r>"#, "<w:tab/>"),
        (r#"<w:r><w:br/><w:commentReference w:id="0"/></w:r>"#, "<w:br/>"),
        (r#"<w:ins w:id="9" w:author="X"><w:r><w:commentReference w:id="0"/></w:r></w:ins>"#, "tail"),
        (r#"<w:ins w:id="9" w:author="X"><w:r><w:commentReference w:id="0"/><w:t>precious</w:t></w:r></w:ins>"#, "precious"),
    ] {
        let mut room = Room::open(with_body(&format!("<w:p>{RANGE}{reference}<w:r><w:t>tail</w:t></w:r></w:p><w:p/>")), 2);
        assert_eq!(on(&room.agree(), "0").0, "estimates");
        // Untouched, it's as it was.
        let xml = part(&room.v(0).save().unwrap(), "word/document.xml");
        assert_eq!((count(&xml, "0"), xml.contains(kept)), ([1, 1, 1], true), "{xml}");
        // The text it's on goes elsewhere, and the reference stays behind.
        let from = 3;
        select(room.v(1), (0, from), (0, from + 9));
        let (text, rich) = room.v(1).cut();
        caret(room.v(1), 1, 0);
        room.v(1).paste(&text, Some(&rich));
        room.sync();
        assert_eq!(on(&room.agree(), "0"), ("estimates", false, "[[[1],0,9]]".into()));
        let xml = part(&room.v(0).save().unwrap(), "word/document.xml");
        assert_eq!(count(&xml, "0"), [1, 1, 1], "{xml}");
        assert!(xml.contains(kept) && xml.contains("tail"), "{kept} is gone\n{xml}");
    }
}

#[test]
fn recovery_after_sharing_takes_a_new_copy_when_a_comments_paragraph_changes() {
    type Edit = fn(&mut WordView);
    let edits: [(&str, Edit, bool); 6] = [
        (
            "typing elsewhere",
            |v| {
                caret(v, 0, 0);
                v.insert_text("x")
            },
            false,
        ),
        (
            "a line above",
            |v| {
                caret(v, 0, 2);
                v.enter()
            },
            false,
        ),
        (
            "typing in its paragraph",
            |v| {
                caret(v, 1, 0);
                v.insert_text("x")
            },
            true,
        ),
        (
            "deleting its words",
            |v| {
                select(v, (1, 4), (1, 9));
                v.backspace(false)
            },
            true,
        ),
        ("deleting its paragraph", |v| v.delete_blocks(&[], 1, 1).unwrap(), true),
        (
            "moving it",
            |v| {
                select(v, (1, 0), (1, 19));
                let (text, rich) = v.cut();
                caret(v, 1, 0);
                v.paste(&text, Some(&rich));
            },
            true,
        ),
    ];
    for (what, edit, new_copy) in edits {
        let mut room = Room::new(&["Intro", "The quick brown fox", "End"], 2);
        post(room.v(1), 1, "quick", "Bo", "Hm");
        room.sync();
        let v = room.v(0);
        v.collab_stop();
        let copy = v.save().unwrap();
        v.recovery_start();
        edit(v);
        match v.recovery_take() {
            office_engine::collab::JournalTake::Invalidated => assert!(new_copy, "{what} needs no copy"),
            office_engine::collab::JournalTake::Delta(op) => {
                assert!(!new_copy, "{what} needs a new copy");
                // The page has it keep the file's comments before the edits come back.
                let mut back = WordView::open(&copy).unwrap();
                back.comments_start();
                let version = back.comments_version();
                assert!(back.recovery_apply(&op), "{what} is lost");
                let (now, then) = (back.comments().unwrap(), v.comments().unwrap());
                assert_eq!((&now[0]["at"][0][0], &now[0]["text"]), (&then[0]["at"][0][0], &then[0]["text"]), "{what}");
                assert!(back.comments_version() > version, "{what}");
                assert!(marks(&back)["0"].whole);
            }
            office_engine::collab::JournalTake::Empty => panic!("{what} isn't kept"),
        }
    }
}

#[test]
fn a_comment_over_several_paragraphs_stays_on_its_text() {
    type Edit = fn(&mut WordView);
    // It's from "quick" to "slow", with the paragraph between them.
    let edits: [(&str, Edit, &str, &str); 8] = [
        ("nothing", |_| {}, "quick fox\nIn between\nThe slow", "[[[0],4,13],[[1],0,10],[[2],0,8]]"),
        (
            "typing before, inside and after it",
            |v| {
                for (block, at) in [(0, 0), (1, 2), (2, 8)] {
                    caret(v, block, at);
                    v.insert_text("x");
                }
            },
            "quick fox\nInx between\nThe slow",
            "[[[0],5,14],[[1],0,11],[[2],0,8]]",
        ),
        (
            "splitting it",
            |v| {
                caret(v, 1, 3);
                v.enter()
            },
            "quick fox\nIn \nbetween\nThe slow",
            "[[[0],4,13],[[1],0,3],[[2],0,7],[[3],0,8]]",
        ),
        (
            "joining it",
            |v| {
                caret(v, 1, 0);
                v.backspace(false)
            },
            "quick foxIn between\nThe slow",
            "[[[0],4,23],[[1],0,8]]",
        ),
        ("deleting the middle", |v| v.delete_blocks(&[], 1, 1).unwrap(), "quick fox\nThe slow", "[[[0],4,13],[[1],0,8]]"),
        ("deleting its start", |v| v.delete_blocks(&[], 0, 0).unwrap(), "In between\nThe slow", "[[[0],0,10],[[1],0,8]]"),
        (
            "a tracked delete over an end, accepted",
            |v| {
                v.set_author("Ada");
                v.set_tracking(true);
                select(v, (1, 3), (2, 4));
                v.backspace(false);
                v.resolve_revisions(true);
            },
            "quick fox\nIn slow",
            "[[[0],4,13],[[1],0,7]]",
        ),
        (
            "undoing a split",
            |v| {
                caret(v, 0, 6);
                v.enter();
                assert!(v.undo());
            },
            "quick fox\nIn between\nThe slow",
            "[[[0],4,13],[[1],0,10],[[2],0,8]]",
        ),
    ];
    for (what, edit, text, places) in edits {
        // Not shared, so nothing keeps the comments until there's one.
        let mut v = WordView::open(&write(&document(&["The quick fox", "In between", "The slow dog"]))).unwrap();
        assert!(v.comments().is_none());
        let id = post_over(&mut v, (0, 4), (2, 8), "Ada");
        edit(&mut v);
        assert_eq!(on(&v.all_comments().unwrap(), &id), (text, false, places.into()), "{what}");
        let back = WordView::open(&v.save().unwrap()).unwrap();
        let there = marks(&back);
        assert!(there["0"].whole, "{what}");
        assert_eq!(&*there["0"].place.quote, text, "{what}");
    }
}

#[test]
fn a_comment_over_several_paragraphs_finds_them_after_others_edit() {
    let mut room = Room::new(&["The quick fox", "In between", "The slow dog"], 2);
    let id = post_over(room.v(0), (0, 4), (2, 8), "Ada");
    let v = room.v(1);
    caret(v, 0, 0);
    v.enter();
    caret(v, 3, 2);
    v.insert_text("en");
    room.send(1);
    room.sync();
    let all = room.agree();
    assert_eq!(on(&all, &id), ("quick fox\nIn between\nThene slow", false, "[[[1],4,13],[[2],0,10],[[3],0,10]]".into()));
}

#[test]
fn a_comment_goes_where_its_put_when_paragraphs_have_no_ids() {
    let mut v = WordView::open(&write(&document(&["Same", "Same", "Same"]))).unwrap();
    for b in v.blocks_mut(StoryId::Body) {
        let Block::Paragraph(p) = b else { continue };
        p.origin = Default::default();
    }
    let id = post(&mut v, 1, "am", "Ada", "Hm");
    assert_eq!(on(&v.all_comments().unwrap(), &id), ("am", false, "[[[1],1,3]]".into()));
}

#[test]
fn a_new_comment_never_has_an_old_ones_id() {
    let mut room = Room::new(&["The quick brown fox"], 2);
    let old = post(room.v(0), 0, "quick", "Ada", "Hm");
    reply(room.v(0), &old, "Ada", "Hm?");
    room.sync();
    // The same copy starts again, from the opening bytes and the changes since.
    let mut again = WordView::open(&room.opening).unwrap();
    again.collab_start("c0");
    for op in &room.log {
        again.collab_receive(op);
    }
    let new = post(&mut again, 0, "fox", "Ada", "New");
    assert_eq!((old.as_str(), new.as_str()), ("c0-1", "c0-3"));
    assert_eq!(said(&again.all_comments().unwrap()), ["Hm", "Hm?", "New"]);
}

#[test]
fn a_comment_on_a_deleted_paragraph_doesnt_go_to_one_split_off_it_before() {
    for first in [0, 1] {
        let mut room = Room::new(&["Intro", "One plan and another", "End"], 2);
        caret(room.v(0), 1, 9);
        room.v(0).enter();
        room.sync();
        let id = post(room.v(0), 1, "One plan", "Ada", "Hm");
        room.v(1).delete_blocks(&[], 1, 1).unwrap();
        room.send(first);
        room.send(1 - first);
        room.sync();
        let all = room.agree();
        assert_eq!((on(&all, &id).0, on(&all, &id).1), ("One plan", true), "relay order {first}");
    }
}

/// Three copies typing, splitting, joining, deleting, pasting, undoing and commenting at random,
/// sending and receiving in a random order: they always end up the same, and so does someone who
/// joins late. No comment goes unless someone deletes it, and none is in a place that isn't there.
#[test]
fn random_edits_and_comments_converge() {
    let rounds = std::env::var("ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(150);
    office_engine::testing::each_case(0..rounds, |round: u64| {
        let mut seed = (round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut next = |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n.max(1) as u64) as usize
        };
        let mut room = Room::open(commented(), 3);
        // Every other round, copy 1 is an agent, whose changes copy 0 undoes now and then.
        let agent = round % 2 == 1;
        if agent {
            room.v(0).collab_watch("c1");
        }
        // Every comment made, and those anyone ever deleted.
        let (mut made, mut deleted) = (vec!["0".to_string()], Vec::new());
        // What each copy can undo that isn't the document's: as the page does.
        let mut undos: Vec<Vec<CommentCmd>> = (0..3).map(|_| Vec::new()).collect();
        for step in 0..70 {
            let i = next(3);
            let all = texts(room.v(i));
            let p = next(all.len());
            let ends: Vec<usize> = all[p].char_indices().map(|(i, _)| i).chain([all[p].len()]).collect();
            let (a, b) = (ends[next(ends.len())], ends[next(ends.len())]);
            let (a, b) = (a.min(b) as u32, a.max(b) as u32);
            let v = room.v(i);
            match next(14) {
                0..=2 => {
                    caret(v, p as u32, a);
                    v.insert_text(["a", "b ", "quick"][next(3)]);
                }
                3 => {
                    caret(v, p as u32, a);
                    v.enter();
                }
                4 => {
                    caret(v, p as u32, 0);
                    v.backspace(false);
                }
                5 => {
                    select(v, (p as u32, a), (p as u32, b));
                    if next(2) == 0 {
                        v.backspace(false);
                    } else {
                        let (text, rich) = v.cut();
                        let to = next(v.blocks(StoryId::Body).len()) as u32;
                        caret(v, to, 0);
                        v.paste(&text, Some(&rich));
                    }
                }
                6 => drop(if next(3) == 0 { v.redo() } else { v.undo() }),
                7 | 8 if a < b => {
                    // Some go on into a later paragraph.
                    let q = p + next(3).min(all.len() - 1 - p);
                    let to = if q > p { all[q].char_indices().nth(1).map_or(0, |(i, _)| i as u32) } else { b };
                    let at = over(v, (p as u32, a), (q as u32, to));
                    let cmd = CommentCmd::Post { at, author: format!("c{i}"), date: DATE.into(), text: step.to_string() };
                    let id = v.run(cmd).unwrap();
                    undos[i].push(CommentCmd::Delete { id: id.clone(), undo: true });
                    made.push(id);
                }
                9 | 10 => {
                    let id = made[next(made.len())].clone();
                    match next(5) {
                        0 | 1 => {
                            if let Some(r) = reply(v, &id, &format!("c{i}"), &format!("r{step}")) {
                                undos[i].push(CommentCmd::Delete { id: r, undo: true });
                            }
                        }
                        2 => drop(resolve(v, &id, next(2) == 0)),
                        3 => {
                            if delete(v, &id).is_some() {
                                undos[i].push(CommentCmd::Restore { id: id.clone() });
                                deleted.push(id);
                            }
                        }
                        _ => {
                            if let Some(cmd) = undos[i].pop() {
                                if let CommentCmd::Delete { id, .. } = &cmd {
                                    deleted.push(id.clone());
                                }
                                v.run(cmd);
                            }
                        }
                    }
                }
                11 | 12 => room.send(i),
                13 if agent && i == 0 => drop(v.collab_undo("c1", 0, false)),
                _ => room.deliver_one(),
            }
        }
        room.sync();
        let all = room.agree();
        for id in made.iter().filter(|id| !deleted.contains(id)) {
            assert!(all["places"].get(id).is_some(), "round {round}: {id} is gone\n{all:#}");
        }
        // Each says what's at its place, unless that's gone.
        let blocks = room.v(0).blocks(StoryId::Body).to_vec();
        for Item { id, place, .. } in &room.v(0).comments.as_ref().unwrap().now.items {
            let Some(p) = place else { continue };
            assert!(pos::para(&blocks, &p.from.path).is_some() && pos::para(&blocks, &p.to.path).is_some(), "round {round}: {id}");
            if !p.lost {
                assert_eq!(without_objects(&text_between(&blocks, &p.from, &p.to)), *p.quote, "round {round}: {id}");
            }
        }
        // And the file has every one of them, once.
        let saved = room.v(0).save().unwrap();
        let back = WordView::open(&saved).unwrap();
        let there = marks(&back);
        for (id, p) in all["places"].as_object().unwrap() {
            let number =
                all["notes"].as_array().unwrap().iter().find(|n| n["id"] == *id).map_or(id.as_str(), |n| n["number"].as_str().unwrap());
            let m = there.get(number).unwrap_or_else(|| panic!("round {round}: {id} isn't in the file"));
            assert!(m.whole, "round {round}: {id}");
            if p["lost"] == false {
                assert_eq!(json!(&*m.place.quote), p["text"], "round {round}: {id}");
            }
        }
    });
}
