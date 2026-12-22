//! Comments in shared copies: every copy ends up with the same ones, on the same text.

use office_core::model::{Block, Body, Document, Paragraph};
use office_core::{Compiler, Kind};
use office_engine::collab::{TestPeer, TestRoom};
use office_engine::pos::Selection;

use std::collections::BTreeMap;

use serde_json::json;

use super::*;
use crate::Words;

impl TestPeer for Copy {
    fn collab_start(&mut self, client: &str) {
        self.0.collab_start(client)
    }
    fn collab_take(&mut self) -> Option<Value> {
        self.0.collab_take()
    }
    fn collab_receive(&mut self, op: &Value) -> bool {
        self.0.collab_receive(op)
    }
}

struct Copy(WordView);

/// What the page asks for ([`WordView::comment`]).
enum CommentCmd {
    Post { path: Vec<u32>, start: u32, end: u32, author: String, date: String, text: String },
    Reply { thread: String, author: String, date: String, text: String },
    Resolve { id: String, on: bool },
    Delete { id: String, undo: bool },
    Restore { id: String },
}

impl WordView {
    fn run(&mut self, cmd: CommentCmd) -> Option<String> {
        let said = |author, date, text| json!({ "do": "add", "author": author, "date": date, "text": text });
        let op = match cmd {
            CommentCmd::Post { path, start, end, author, date, text } => {
                let mut op = said(author, date, text);
                op["at"] = json!({ "path": path, "start": start, "end": end });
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
    room: TestRoom<Copy>,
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
        let views = (0..n).map(|_| Copy(WordView::open(&opening).unwrap())).collect();
        Room { room: TestRoom::from_views(views), opening, log: Vec::new() }
    }

    fn v(&mut self, i: usize) -> &mut WordView {
        &mut self.room.views[i].0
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
        let mut late = Copy(WordView::open(&self.opening).unwrap());
        late.0.collab_start("late");
        for op in &self.log {
            late.0.collab_receive(op);
        }
        let first = self.v(0).all_comments().unwrap();
        let said = texts(self.v(0));
        for v in self.room.views.iter().chain([&late]) {
            assert_eq!(texts(&v.0), said);
            assert_eq!(v.0.all_comments().unwrap(), first);
            let c = v.0.comments.as_ref().unwrap();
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
    let cmd = CommentCmd::Post { path: vec![block], start, end, author: author.into(), date: DATE.into(), text: text.into() };
    v.run(cmd).unwrap()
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
fn a_comment_its_answer_and_resolving_it_reach_everyone() {
    let mut room = Room::new(&["The quick brown fox", "jumps"], 3);
    let id = post(room.v(1), 0, "quick", "Bo", "How quick?");
    room.sync();
    assert!(room.v(0).is_dirty(), "the host has something to save");
    assert!(reply(room.v(2), &id, "Cy", "Very").is_some());
    room.sync();
    resolve(room.v(0), &id, true);
    room.sync();
    let all = room.agree();
    assert_eq!(said(&all), ["How quick?", "Very"]);
    assert_eq!((&all["notes"][0]["author"], &all["notes"][0]["date"]), (&json!("Bo"), &json!(DATE)));
    assert_eq!(all["notes"][1]["thread"], json!(id));
    assert_eq!(all["resolved"][&id], json!(true));
    assert_eq!(on(&all, &id), ("quick", false, "[[[0],4,9]]".into()));
}

#[test]
fn a_comment_doesnt_conflict_with_typing_in_its_words() {
    for first in [0, 1] {
        let mut room = Room::new(&["The quick brown fox"], 2);
        let id = post(room.v(0), 0, "quick brown", "Ada", "Hm");
        caret(room.v(1), 0, 9);
        room.v(1).insert_text(", clever");
        room.send(first);
        room.send(1 - first);
        room.sync();
        let all = room.agree();
        assert_eq!(on(&all, &id).0, "quick, clever brown", "relay order {first}");
        assert_eq!(room.v(0).collab_lost(), json!([]));
        assert_eq!(room.v(1).collab_lost(), json!([]));
    }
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

/// What goes in or out beside the text starts or ends as it does, so where it went can be read two
/// ways.
#[test]
fn a_comment_stays_whole_when_text_like_it_goes_in_or_out_beside_it() {
    let mut room = Room::new(&["Say w0-0. now", "Two"], 2);
    let id = post(room.v(0), 0, "w0-0.", "Ada", "Hm");
    room.sync();
    caret(room.v(1), 0, 4);
    room.v(1).insert_text("w0-5. ");
    room.sync();
    assert_eq!(on(&room.agree(), &id), ("w0-0.", false, "[[[0],10,15]]".into()));
    assert!(room.v(1).undo());
    room.sync();
    assert_eq!(on(&room.agree(), &id), ("w0-0.", false, "[[[0],4,9]]".into()));
}

/// Enter, at the start of the text or in it, and undoing that, once someone has typed there too.
#[test]
fn undoing_enter_keeps_comments_on_their_text() {
    for enter in [0, 4, 6, 9] {
        let mut room = Room::new(&["The quick brown fox"], 2);
        let id = post(room.v(0), 0, "quick", "Ada", "Hm");
        room.sync();
        caret(room.v(1), 0, enter);
        room.v(1).enter();
        room.sync();
        assert_eq!(on(&room.agree(), &id).0.replace('\n', ""), "quick", "enter at {enter}");
        // In the first half, which undo joins the rest to.
        let first = if enter == 0 { 1 } else { 0 };
        caret(room.v(0), first, 0);
        room.v(0).insert_text("Oh! ");
        room.sync();
        assert!(room.v(1).undo(), "enter at {enter}");
        room.sync();
        let all = room.agree();
        assert_eq!(texts(room.v(0)), ["Oh! The quick brown fox"]);
        assert_eq!(on(&all, &id), ("quick", false, "[[[0],8,13]]".into()), "enter at {enter}");
    }
}

#[test]
fn part_of_the_text_going_and_coming_back() {
    let mut room = Room::new(&["The quick brown fox"], 2);
    let id = post(room.v(0), 0, "quick brown", "Ada", "Hm");
    room.sync();
    select(room.v(1), (0, 9), (0, 19));
    room.v(1).backspace(false);
    room.sync();
    assert_eq!(on(&room.agree(), &id).0, "quick");
    assert!(room.v(1).undo());
    room.sync();
    assert_eq!(on(&room.agree(), &id).0, "quick brown");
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
fn a_comment_stays_on_a_word_typed_over_its_own() {
    let mut room = Room::new(&["A fox runs", "Tail"], 2);
    let id = post(room.v(0), 0, "fox", "Ada", "Hm");
    room.sync();
    select(room.v(1), (0, 2), (0, 5));
    for c in ["c", "a", "t"] {
        room.v(1).insert_text(c);
        room.sync();
    }
    assert_eq!(on(&room.agree(), &id), ("cat", false, "[[[0],2,5]]".into()));
}

#[test]
fn a_comment_made_while_its_paragraph_changes() {
    for first in [0, 1] {
        // Split before it, joined to the one above, and deleted.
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

        let mut room = Room::new(&["Some words here", "Other", "Last"], 2);
        let id = post(room.v(0), 1, "Other", "Ada", "Hm");
        room.v(1).delete_blocks(&[], 1, 1).unwrap();
        room.send(first);
        room.send(1 - first);
        room.sync();
        let all = room.agree();
        assert_eq!((said(&all), on(&all, &id).0, on(&all, &id).1), (vec!["Hm"], "Other", true));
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
fn an_answer_and_resolving_at_once_both_count_and_the_last_to_resolve_wins() {
    for first in [0, 1] {
        let mut room = Room::new(&["The quick brown fox"], 2);
        let id = post(room.v(0), 0, "quick", "Ada", "Hm");
        room.sync();
        resolve(room.v(0), &id, true);
        reply(room.v(1), &id, "Bo", "Me");
        room.send(first);
        room.send(1 - first);
        room.sync();
        let all = room.agree();
        assert_eq!((said(&all), &all["resolved"][&id]), (vec!["Hm", "Me"], &json!(true)));

        resolve(room.v(0), &id, false);
        room.sync();
        // Copy 0 resolves it and thinks better of it; copy 1 resolves it.
        resolve(room.v(0), &id, true);
        resolve(room.v(0), &id, false);
        resolve(room.v(1), &id, true);
        room.send(first);
        room.send(1 - first);
        room.sync();
        // Copy 0's second change waits for its first, so it comes last whichever went first.
        assert_eq!(room.agree()["resolved"][&id], json!(false));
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

#[test]
fn comments_go_on_after_sharing_stops() {
    let mut room = Room::new(&["The quick brown fox"], 2);
    let id = post(room.v(1), 0, "quick", "Bo", "Hm");
    room.sync();
    let v = room.v(0);
    v.collab_stop();
    caret(v, 0, 0);
    v.insert_text("Oh! ");
    assert!(reply(v, &id, "Ada", "Yes").is_some());
    let all = v.all_comments().unwrap();
    assert_eq!((said(&all), on(&all, &id).2), (vec!["Hm", "Yes"], "[[[0],8,13]]".into()));
    assert!(v.undo());
    assert_eq!(on(&v.all_comments().unwrap(), &id).2, "[[[0],4,9]]");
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
    let cmd = CommentCmd::Post { path: cell.0.clone(), start: 5, end: 9, author: "Ada".into(), date: DATE.into(), text: "Cell".into() };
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
fn a_file_comment_with_no_marker_is_answered() {
    let body = "<w:p><w:r><w:t>One</w:t></w:r></w:p><w:p><w:r><w:t>Two</w:t></w:r></w:p>";
    let mut room = Room::open(with_body(body), 2);
    assert_eq!(on(&room.agree(), "0"), ("", false, "[[[0],0,0]]".into()));
    let xml = part(&room.v(0).save().unwrap(), "word/document.xml");
    assert_eq!(count(&xml, "0"), [0, 0, 0], "left alone until there's an answer");
    reply(room.v(1), "0", "Bo", "Yes");
    room.sync();
    room.agree();
    let xml = part(&room.v(0).save().unwrap(), "word/document.xml");
    assert_eq!((count(&xml, "0"), count(&xml, "1")), ([1, 1, 1], [1, 1, 1]), "{xml}");
}

#[test]
fn a_comment_in_a_text_box_or_a_content_control_keeps_its_markers_there() {
    let text = format!(r#"<w:p>{RANGE}<w:r><w:commentReference w:id="0"/></w:r></w:p>"#);
    let boxed = format!(
        r#"<w:p><w:r><w:t>One</w:t></w:r><w:r><w:pict><v:shape xmlns:v="urn:schemas-microsoft-com:vml"><v:textbox><w:txbxContent>{text}</w:txbxContent></v:textbox></v:shape></w:pict></w:r></w:p>"#
    );
    let control = format!("<w:p><w:r><w:t>One</w:t></w:r></w:p><w:sdt><w:sdtContent>{text}</w:sdtContent></w:sdt><w:p/>");
    for body in [boxed, control] {
        let mut room = Room::open(with_body(&body), 2);
        caret(room.v(1), 0, 0);
        room.v(1).enter();
        reply(room.v(1), "0", "Bo", "Yes");
        room.sync();
        room.agree();
        let xml = part(&room.v(0).save().unwrap(), "word/document.xml");
        assert_eq!((count(&xml, "0"), count(&xml, "1")), ([1, 1, 1], [1, 1, 1]), "{xml}");
        // The answer's are beside them.
        assert!(xml.contains(&answered(RANGE)), "{xml}");
        assert!(!part(&room.v(0).save().unwrap(), "word/document.xml").contains("\"+"));
    }
}

#[test]
fn a_comment_on_a_short_word_in_a_paragraph_someone_splits() {
    let line = "Sales were up in Q4 this year.";
    let cut = line.find("in").unwrap() as u32;
    for first in [0, 1] {
        let race = |what: &str, edit: &dyn Fn(&mut WordView)| {
            // The same words are in the next paragraph too.
            let mut room = Room::new(&["Q4", line, "Q4 again"], 2);
            let id = post(room.v(0), 1, what, "Ada", "Hm");
            edit(room.v(1));
            room.send(first);
            room.send(1 - first);
            room.sync();
            let all = room.agree();
            let (said, lost, at) = on(&all, &id);
            (said.to_string(), lost, at)
        };
        // Split before it, and twice; split inside what's selected; and joined to the one above.
        let once = |v: &mut WordView| {
            caret(v, 1, cut);
            v.enter();
        };
        assert_eq!(race("Q4", &once), ("Q4".into(), false, "[[[2],3,5]]".into()), "relay order {first}");
        let twice = |v: &mut WordView| {
            once(v);
            caret(v, 1, 5);
            v.enter();
        };
        assert_eq!(race("Q4", &twice), ("Q4".into(), false, "[[[3],3,5]]".into()), "relay order {first}");
        assert_eq!(race("up in Q4", &once), ("up \nin Q4".into(), false, "[[[1],11,14],[[2],0,5]]".into()), "relay order {first}");
        let typed = |v: &mut WordView| {
            once(v);
            v.insert_text("Mostly ");
        };
        assert_eq!(race("Q4", &typed), ("Q4".into(), false, "[[[2],10,12]]".into()), "relay order {first}");
        let join = |v: &mut WordView| {
            caret(v, 1, 0);
            v.backspace(false);
        };
        assert_eq!(race("Q4", &join), ("Q4".into(), false, "[[[0],19,21]]".into()), "relay order {first}");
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
                let mut back = WordView::open(&copy).unwrap();
                assert!(back.recovery_apply(&op), "{what} is lost");
                assert!(marks(&back)["0"].whole);
            }
            office_engine::collab::JournalTake::Empty => panic!("{what} isn't kept"),
        }
    }
}

#[test]
fn recovery_takes_a_new_copy_when_a_note_with_a_marker_changes() {
    use office_engine::collab::JournalTake;
    // Answered while shared, or a comment there deleted in a document that never was.
    for shared in [true, false] {
        for (story, block, new_copy) in [(StoryId::Note(0), 0, true), (StoryId::Body, 1, false)] {
            let mut room = Room::open(commented_note(), 1);
            let mut alone = WordView::open(&room.opening).unwrap();
            let v = if shared { room.v(0) } else { &mut alone };
            if shared {
                reply(v, "0", "Ada", "Yes");
                v.collab_stop();
            }
            v.recovery_start();
            if !shared {
                v.recovery_marked(Vec::new());
            }
            v.story = story;
            let end = text::len(pos::para(v.blocks(story), &Path::top(block)).unwrap());
            caret(v, block, end);
            v.insert_text("typed");
            assert_eq!(matches!(v.recovery_take(), JournalTake::Invalidated), new_copy, "{story:?}, shared: {shared}");
        }
    }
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

/// `RANGE` with an answer to it, comment 1.
fn answered(range: &str) -> String {
    ["Start", "End"].iter().fold(range.to_string(), |s, end| {
        s.replace(
            &format!(r#"<w:commentRange{end} w:id="0"/>"#),
            &format!(r#"<w:commentRange{end} w:id="0"/><w:commentRange{end} w:id="1"/>"#),
        )
    })
}

/// A document with a comment on a footnote's text.
fn commented_note() -> Vec<u8> {
    let mut host = office_engine::measure::FixedMeasurer::default();
    let mut v = WordView::open(&commented()).unwrap();
    caret(&mut v, 0, 0);
    assert!(v.insert_note(&mut host, crate::NoteKind::Footnote));
    v.insert_text("noted");
    let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    // The comment is on the note's text instead.
    let body = String::from_utf8(pkg.part("word/document.xml").unwrap().to_vec()).unwrap();
    let mut body = office_core::xml::parse_element(&body).unwrap();
    unmark(&mut body, &|id| id == "0");
    pkg.replace("word/document.xml", body.to_xml_string().into_bytes()).unwrap();
    let notes = String::from_utf8(pkg.part("word/footnotes.xml").unwrap().to_vec()).unwrap();
    let end = notes.rfind("</w:p>").unwrap();
    let marks = format!(r#"{RANGE}<w:r><w:commentReference w:id="0"/></w:r>"#);
    pkg.replace("word/footnotes.xml", format!("{}{marks}{}", &notes[..end], &notes[end..]).into_bytes()).unwrap();
    pkg.to_bytes().unwrap()
}

#[test]
fn an_answer_to_a_comment_in_a_footnote_goes_there() {
    let mut room = Room::open(commented_note(), 2);
    reply(room.v(1), "0", "Bo", "Yes");
    room.sync();
    room.agree();
    for _ in 0..2 {
        let saved = room.v(0).save().unwrap();
        let (body, notes) = (part(&saved, "word/document.xml"), part(&saved, "word/footnotes.xml"));
        assert_eq!((count(&body, "0"), count(&body, "1")), ([0; 3], [0; 3]), "{body}");
        assert_eq!((count(&notes, "0"), count(&notes, "1")), ([1; 3], [1; 3]), "{notes}");
        assert!(notes.contains(&answered(RANGE)), "{notes}");
    }
}

#[test]
fn markers_between_paragraphs_arent_left_behind() {
    let (start, end) = (r#"<w:commentRangeStart w:id="0"/>"#, r#"<w:commentRangeEnd w:id="0"/>"#);
    let body = format!(
        r#"<w:p><w:r><w:t>Before</w:t></w:r></w:p>{start}<w:p><w:r><w:t>The commented one</w:t></w:r></w:p>{end}<w:p><w:r><w:commentReference w:id="0"/></w:r><w:r><w:t>After</w:t></w:r></w:p>"#
    );
    let mut room = Room::open(with_body(&body), 2);
    assert_eq!(on(&room.agree(), "0").0, "The commented one");
    let blocks = room.v(0).blocks(StoryId::Body).to_vec();
    // An answer, then its text goes elsewhere.
    reply(room.v(1), "0", "Bo", "Yes");
    room.sync();
    let xml = part(&room.v(0).save().unwrap(), "word/document.xml");
    assert_eq!((count(&xml, "0"), count(&xml, "1")), ([1; 3], [1; 3]), "{xml}");
    assert_eq!(room.v(0).blocks(StoryId::Body), blocks, "saving leaves the document as it was");
    select(room.v(1), (2, 0), (2, 17));
    let (text, rich) = room.v(1).cut();
    caret(room.v(1), 0, 0);
    room.v(1).paste(&text, Some(&rich));
    room.sync();
    assert_eq!(on(&room.agree(), "0").0, "The commented one");
    let xml = part(&room.v(0).save().unwrap(), "word/document.xml");
    assert_eq!((count(&xml, "0"), count(&xml, "1")), ([1; 3], [1; 3]), "{xml}");
}

#[test]
fn a_comment_stays_out_of_a_new_paragraph_that_repeats_its_text() {
    for first in [0, 1] {
        for old_split in [false, true] {
            // One it was split off long ago counts for no more than any other.
            let mut room = Room::new(&["Budget: 10 Reference: 10", "End"], 2);
            caret(room.v(0), 0, 11);
            if old_split {
                room.v(0).enter();
            } else {
                select(room.v(0), (0, 10), (0, 24));
                room.v(0).backspace(false);
            }
            room.sync();
            let id = post(room.v(0), 0, "10", "Ada", "Hm");
            let v = room.v(1);
            if !old_split {
                v.insert_paragraphs(&[], 1, &[0], &[("Reference: 10".to_string(), None)]).unwrap();
            }
            select(v, (0, 8), (0, 10));
            v.insert_text("20");
            room.send(first);
            room.send(1 - first);
            room.sync();
            let all = room.agree();
            assert!(on(&all, &id).2.starts_with("[[[0],"), "relay order {first}, split {old_split}: {all}");
        }
    }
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

#[test]
fn an_undo_a_change_brings_back_moves_a_comment_as_changes_of_their_own_do() {
    // Copy 1 is an agent. Copy 2 deletes what a comment is on, with the agent's letter in it, before
    // it hears that copy 0 undid that letter: its deletion brings the letter back first.
    for sent in [false, true] {
        let mut room = Room::new(&["abTAIL"], 3);
        room.v(0).collab_watch("c1");
        let id = post(room.v(0), 0, "ab", "Ada", "Hm");
        room.sync();
        caret(room.v(1), 0, 1);
        room.v(1).insert_text("X");
        room.sync();
        assert_eq!(on(&room.agree(), &id).0, "aXb");
        assert!(room.v(0).collab_undo("c1", 0, false).changed > 0);
        room.send(0);
        select(room.v(2), (0, 0), (0, 3));
        room.v(2).backspace(false);
        if sent {
            room.send(2);
        }
        room.deliver_one();
        assert_eq!(texts(room.v(2)), ["TAIL"]);
        // What it shows until the relay has all of it is what everyone ends up with.
        let shown = room.v(2).all_comments().unwrap();
        room.sync();
        let all = room.agree();
        assert_eq!(on(&all, &id), ("aXb", true, "[[[0],0,0]]".into()), "already sent: {sent}");
        assert_eq!(shown, all, "already sent: {sent}");
    }
}

/// Three copies typing, splitting, joining, deleting, pasting, undoing and commenting at random,
/// sending and receiving in a random order: they always end up the same, and so does someone who
/// joins late. No comment goes unless someone deletes it, and none is in a place that isn't there.
#[test]
fn random_edits_and_comments_converge() {
    let rounds = std::env::var("ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(150);
    let mut seed = 0x51a7_2d3c_9be1_4f03u64;
    let mut next = |n: usize| {
        seed ^= seed << 13;
        seed ^= seed >> 7;
        seed ^= seed << 17;
        (seed % n.max(1) as u64) as usize
    };
    for round in 0..rounds {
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
                    let units = |n: u32| all[p][..n as usize].encode_utf16().count() as u32;
                    let (start, end) = (units(a), units(b));
                    let cmd = CommentCmd::Post {
                        path: vec![p as u32],
                        start,
                        end,
                        author: format!("c{i}"),
                        date: DATE.into(),
                        text: step.to_string(),
                    };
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
    }
}
