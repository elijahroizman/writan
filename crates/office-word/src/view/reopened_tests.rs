use std::collections::HashSet;

use office_core::model::{Block, Body, Document, Paragraph};
use office_core::{Compiler, Kind};
use office_engine::collab::{Stays, TestRoom};
use office_engine::pos::{Path, Pos, Selection};
use office_engine::testing::each_case;
use office_engine::text;

use super::{StoryId, StoryKind, WordView};
use crate::{ListKind, NoteKind, Words};

// A red 1x1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
    0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63,
    0xF8, 0xCF, 0xC0, 0xF0, 0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44,
    0xAE, 0x42, 0x60, 0x82,
];

fn document(paras: &[&str]) -> WordView {
    let mut doc = Document::new(Kind::Word);
    doc.body = Body::Flow { blocks: paras.iter().map(|t| Block::Paragraph(Paragraph::text(*t))).collect() };
    let bytes = Compiler::new().with_layer(Words).write_as::<office_core::Docx>(&doc).unwrap();
    let bytes = WordView::open(&bytes).unwrap().save().unwrap();
    WordView::open(&bytes).unwrap()
}

/// Opens the document to `n` copies as sharing does: all from the bytes it's saved as, the first going on with its
/// history.
fn share(mut v: WordView, n: usize) -> TestRoom<WordView> {
    let bytes = v.save().unwrap();
    let mut room = TestRoom::from_views((0..n).map(|_| WordView::open(&bytes).unwrap()).collect());
    room.views[0].history_in(v.history_out());
    room
}

fn says(v: &WordView) -> Vec<String> {
    let one = |b: &Block| match b {
        // (Without the marks of where comments are, which count as letters.)
        Block::Paragraph(p) => text::flat(p).text.replace(text::OBJECT, ""),
        Block::Table(t) => format!("[{}x{}]", t.rows.len(), t.rows[0].cells.len()),
        _ => "[block]".into(),
    };
    v.blocks(StoryId::Body).iter().map(one).collect()
}

/// What the body says and looks like, without how it's saved or which runs the text is in.
fn looks(v: &WordView) -> String {
    let blocks: Vec<Block> = v.blocks(StoryId::Body).to_vec();
    let mut json = serde_json::to_value(&blocks).unwrap();
    fn clean(v: &mut serde_json::Value) {
        if let Some(map) = v.as_object_mut() {
            // Bold is saved as both, pictures get a name, and widths are rounded.
            ["boldComplex", "italicComplex", "sizeComplex", "media", "columns"].iter().for_each(|k| _ = map.remove(*k));
            map.values_mut().for_each(clean);
        } else if let Some(list) = v.as_array_mut() {
            list.iter_mut().for_each(clean);
            list.dedup_by(|b, a| {
                let (Some(x), Some(y)) = (a["text"].as_str(), b["text"].as_str()) else { return false };
                let text = format!("{x}{y}");
                let same = a["props"] == b["props"] && a["link"] == b["link"];
                if same {
                    a["text"] = text.into();
                }
                same
            });
        }
    }
    clean(&mut json);
    json.to_string()
}

fn agree(room: &TestRoom<WordView>) -> Vec<String> {
    for v in &room.views[1..] {
        assert_eq!(looks(v), looks(&room.views[0]));
        assert_eq!(v.paragraph_states(), room.views[0].paragraph_states());
    }
    let mut seen = HashSet::new();
    let twice = room.views[0].blocks(StoryId::Body).iter().filter_map(super::collab::block_id).find(|id| !seen.insert(id.to_string()));
    assert_eq!(twice, None, "two paragraphs have one id");
    says(&room.views[0])
}

fn select(v: &mut WordView, block: u32, from: u32, to: u32) {
    v.set_selection(Selection { anchor: Pos::new(Path::top(block), from), focus: Pos::new(Path::top(block), to) });
}

fn put(v: &mut WordView, block: u32, at: u32, text: &str) {
    select(v, block, at, at);
    v.insert_text(text);
}

fn bold(v: &mut WordView, block: u32, from: u32, to: u32) {
    select(v, block, from, to);
    v.format(&|p| p.bold = Some(true));
}

fn picture(v: &mut WordView, block: u32, at: u32) {
    select(v, block, at, at);
    v.insert_image(PNG.to_vec(), "image/png", 10.0, 10.0);
}

fn undo_all(room: &mut TestRoom<WordView>) -> usize {
    let mut n = 0;
    while room.views[0].undo() {
        assert_eq!(room.views[0].undo_stays(), Stays::Nothing, "{n} undone: {}", looks(&room.views[0]));
        room.sync();
        agree(room);
        n += 1;
    }
    assert_eq!(room.views[0].undo_stays(), Stays::Nothing, "{n} undone: {}", looks(&room.views[0]));
    n
}

type Edit = (&'static str, fn(&mut WordView));

const EDITS: &[Edit] = &[
    ("typing", |v| put(v, 0, 3, " XX")),
    ("bold", |v| bold(v, 0, 0, 3)),
    ("typing in bold", |v| {
        bold(v, 0, 0, 3);
        put(v, 0, 2, "ZZ");
    }),
    ("bold on what was typed", |v| {
        put(v, 0, 3, " XX");
        bold(v, 0, 3, 6);
    }),
    ("looks", |v| {
        select(v, 1, 0, 6);
        v.set_size(40);
        v.set_color("FF0000");
        put(v, 1, 3, "q");
    }),
    ("a new paragraph", |v| {
        select(v, 0, 3, 3);
        v.enter();
        v.insert_text("new");
    }),
    ("joining two", |v| {
        select(v, 1, 0, 0);
        v.backspace(false);
    }),
    ("deleting one", |v| v.delete_blocks(&[], 1, 1).unwrap()),
    ("alignment", |v| {
        select(v, 1, 0, 0);
        v.align("center");
    }),
    ("a list", |v| {
        select(v, 1, 0, 0);
        v.list(Some(ListKind::Bullets));
    }),
    ("a style", |v| {
        select(v, 0, 0, 0);
        v.set_style("Heading1");
    }),
    ("a table", |v| {
        select(v, 0, 13, 13);
        v.insert_table(2, 2);
    }),
    ("typing in a table", |v| {
        select(v, 0, 13, 13);
        v.insert_table(2, 2);
        v.insert_text("cell");
        bold(v, 0, 0, 3);
    }),
    ("a picture", |v| picture(v, 0, 3)),
    ("a picture deleted", |v| {
        picture(v, 0, 3);
        select(v, 0, 3, 4);
        v.backspace(false);
    }),
    ("a link", |v| {
        select(v, 0, 0, 3);
        v.set_link("https://example.com");
    }),
    ("pasting lines", |v| {
        select(v, 0, 3, 3);
        v.paste("a\nb\nc", None);
    }),
];

#[test]
fn what_was_done_before_sharing_goes_back_and_again() {
    for (name, edit) in EDITS {
        let mut v = document(&["One two three", "Second line here", "Third"]);
        let was = looks(&v);
        edit(&mut v);
        let made = looks(&v);
        let mut room = share(v, 2);
        let n = undo_all(&mut room);
        assert!(n > 0, "{name}");
        assert_eq!(looks(&room.views[0]), was, "{name}");
        for _ in 0..n {
            assert!(room.views[0].redo(), "{name}");
            room.sync();
            agree(&room);
        }
        assert!(!room.views[0].redo());
        assert_eq!(looks(&room.views[1]), made, "{name}");
        undo_all(&mut room);
        assert_eq!(looks(&room.views[1]), was, "{name}");
        // And it opens as it is.
        assert_eq!(says(&WordView::open(&room.views[0].save().unwrap()).unwrap()), says(&room.views[1]), "{name}");
    }
}

#[test]
fn what_was_undone_before_sharing_can_be_redone() {
    for (name, edit) in EDITS {
        let mut v = document(&["One two three", "Second line here", "Third"]);
        edit(&mut v);
        let made = looks(&v);
        let mut n = 0;
        while v.undo() {
            n += 1;
        }
        let was = looks(&v);
        let mut room = share(v, 2);
        for _ in 0..n {
            assert!(room.views[0].redo(), "{name}");
            room.sync();
            agree(&room);
        }
        assert_eq!(looks(&room.views[1]), made, "{name}");
        undo_all(&mut room);
        assert_eq!(looks(&room.views[1]), was, "{name}");
    }
}

#[test]
fn others_edits_stay_beside_what_goes_back() {
    let mut v = document(&["One two three", "Second", "Third"]);
    bold(&mut v, 0, 0, 3);
    put(&mut v, 0, 13, " four");
    bold(&mut v, 0, 14, 18);
    put(&mut v, 2, 5, " mine");
    let mut room = share(v, 3);
    // Two others write in the same paragraphs, and add and take out ones around them.
    put(&mut room.views[1], 0, 7, " AGENT");
    room.sync();
    room.views[2].delete_blocks(&[], 1, 1).unwrap();
    room.views[1].insert_paragraphs(&[], 0, &[0], &[("Title".to_string(), None)]).unwrap();
    room.sync();
    assert_eq!(agree(&room), ["Title", "One two AGENT three four", "Third mine"]);
    assert_eq!(undo_all(&mut room), 4);
    assert_eq!(agree(&room), ["Title", "One two AGENT three", "Third"]);
    assert!(!looks(&room.views[2]).contains("bold"));
    while room.views[0].redo() {}
    room.sync();
    assert_eq!(agree(&room), ["Title", "One two AGENT three four", "Third mine"]);
}

#[test]
fn what_someone_changed_since_stays_and_undo_goes_on_to_the_one_before() {
    let mut v = document(&["One", "Two"]);
    put(&mut v, 1, 3, " first");
    put(&mut v, 0, 3, " second");
    let mut room = share(v, 2);
    select(&mut room.views[1], 0, 4, 10);
    room.views[1].insert_text("other");
    room.sync();
    assert!(room.views[0].undo());
    assert_eq!(room.views[0].undo_stays(), Stays::All);
    room.sync();
    assert_eq!(agree(&room), ["One other", "Two"]);
}

#[test]
fn a_history_lasts_through_others_leaving_and_coming_back() {
    let mut v = document(&["One", "Two", "Three"]);
    bold(&mut v, 0, 0, 3);
    put(&mut v, 1, 3, " a");
    for n in 0..3 {
        let mut room = share(v, 2);
        put(&mut room.views[1], 2, 5, &format!(" agent{n}"));
        room.sync();
        put(&mut room.views[0], 1, 5 + n, "b");
        put(&mut room.views[1], 0, 3 + n * 2, " x");
        room.sync();
        agree(&room);
        room.views[0].collab_stop();
        v = room.views.remove(0);
        // Alone.
        put(&mut v, 0, 0, "-");
        v.history.seal();
    }
    let mut room = share(v, 2);
    assert_eq!(agree(&room), ["---One   xxx", "Two abbb", "Three agent2 agent1 agent0"]);
    undo_all(&mut room);
    assert_eq!(agree(&room), ["One   xxx", "Two", "Three agent2 agent1 agent0"]);
    // (What was typed in bold text is.)
    assert!(looks(&room.views[1]).starts_with(r#"[{"content":[{"text":"One","type":"text"}"#), "{}", looks(&room.views[1]));
    while room.views[0].redo() {}
    room.sync();
    assert_eq!(agree(&room), ["---One   xxx", "Two abbb", "Three agent2 agent1 agent0"]);
}

/// Also once nobody else is there any more.
#[test]
fn it_goes_back_after_sharing_ends() {
    let mut v = document(&["One", "Two"]);
    bold(&mut v, 0, 0, 3);
    put(&mut v, 1, 3, " mine");
    let was = looks(&document(&["One", "Two"]));
    let mut room = share(v, 2);
    put(&mut room.views[1], 1, 0, "Agent ");
    room.sync();
    let mut v = room.views.remove(0);
    v.collab_stop();
    assert!(v.undo());
    assert_eq!(says(&v), ["One", "Agent Two"]);
    assert!(v.undo() && !v.undo());
    assert_eq!(looks(&v).replace("Agent ", ""), was);
}

#[test]
fn a_picture_deleted_before_sharing_comes_back_with_its_bytes() {
    let mut v = document(&["One"]);
    picture(&mut v, 0, 3);
    // In the file by then.
    let mut v = WordView::open(&v.save().unwrap()).unwrap();
    select(&mut v, 0, 3, 4);
    v.backspace(false);
    let mut room = share(v, 2);
    // Nobody gets it before it's there again.
    put(&mut room.views[0], 0, 0, "!");
    let op = room.views[0].collab_take().unwrap();
    assert_eq!(op["steps"]["media"], serde_json::json!([]));
    room.queue.push(serde_json::json!({ "seq": 1, "client": "c0", "id": op["id"], "base": op["base"], "steps": op["steps"] }));
    room.seq = 1;
    room.sync();
    assert!(room.views[0].undo() && room.views[0].undo());
    room.sync();
    agree(&room);
    for v in &mut room.views {
        let back = WordView::open(&v.save().unwrap()).unwrap();
        let Block::Paragraph(p) = &back.blocks(StoryId::Body)[0] else { panic!() };
        let image = p.content.iter().find_map(|i| if let office_core::model::Inline::Image(i) = i { Some(i) } else { None }).unwrap();
        assert_eq!(&*back.doc.media_bytes(&image.media).unwrap(), PNG);
    }
}

#[test]
fn a_note_and_a_header_go_back() {
    let mut host = office_engine::measure::FixedMeasurer::default();
    let mut v = document(&["One two", "Three"]);
    let was = looks(&v);
    select(&mut v, 0, 3, 3);
    v.insert_note(&mut host, NoteKind::Footnote);
    v.insert_text("A note");
    v.layout(&mut host);
    assert!(v.edit_header_footer(0, StoryKind::Header));
    v.insert_text("A header");
    v.exit_header_footer();
    let mut room = share(v, 2);
    undo_all(&mut room);
    assert_eq!(looks(&room.views[1]), was);
    while room.views[0].redo() {}
    room.sync();
    agree(&room);
    let back = WordView::open(&room.views[1].save().unwrap()).unwrap();
    let stories: Vec<String> = back
        .stories()
        .flat_map(|s| back.blocks(s).to_vec())
        .filter_map(|b| if let Block::Paragraph(p) = b { Some(text::flat(&p).text) } else { None })
        .collect();
    assert!(stories.iter().any(|s| s.contains("A note")) && stories.iter().any(|s| s == "A header"), "{stories:?}");
}

/// Does something to a comment and records how to undo it, as the page does (`CommentStore.run`).
fn on_comment(v: &mut WordView, op: serde_json::Value, undo: &str) -> String {
    let id = v.comment(op.clone()).unwrap();
    let mut back = serde_json::json!({ "do": undo, "id": id });
    let mut again = op;
    match undo {
        "delete" => {
            back["undo"] = true.into();
            again = serde_json::json!({ "do": "restore", "id": id });
        }
        "resolve" => back["on"] = false.into(),
        _ => {}
    }
    v.record_external(serde_json::json!({ "undo": back, "redo": again }).to_string());
    id
}

/// What everyone sees of the comments, resolved ones with a tick.
fn remarks(v: &WordView) -> Vec<String> {
    let all = v.comments().and_then(|c| c.as_array().cloned()).unwrap_or_default();
    let gone = |id: &serde_json::Value| all.iter().any(|c| c["id"] == *id && c["deleted"] == true);
    let shown = all.iter().filter(|c| c["deleted"] != true && !gone(&c["note"]["root"]));
    let says = |c: &serde_json::Value| {
        let file = || {
            crate::word(&v.doc)?.comments.iter().find(|f| c["id"] == f.id).map(|f| {
                f.blocks.iter().map(|b| if let Block::Paragraph(p) = b { text::flat(p).text } else { String::new() }).collect::<String>()
            })
        };
        let text = c["note"]["text"].as_str().map(str::to_string).or_else(file).unwrap_or_default();
        format!("{text}{}", if c["resolved"] == true { "✓" } else { "" })
    };
    shown.map(says).collect()
}

/// Undoes or redoes as the page does, and syncs.
fn step(room: &mut TestRoom<WordView>, undo: bool) -> bool {
    let v = &mut room.views[0];
    let done = if undo { v.undo() } else { v.redo() };
    for op in v.take_external_steps() {
        let op: serde_json::Value = serde_json::from_str(&op).unwrap();
        v.comment(op[if undo { "undo" } else { "redo" }].clone());
    }
    room.sync();
    agree(room);
    assert_eq!(remarks(&room.views[1]), remarks(&room.views[0]));
    done
}

#[test]
fn what_was_done_to_comments_goes_back() {
    let mut v = document(&["One two three", "Second"]);
    let at = |block: u32, start: u32, end: u32, text: &str| serde_json::json!({ "do": "add", "at": { "path": [block], "start": start, "end": end }, "author": "Ada", "date": "2027-01-01T00:00:00Z", "text": text });
    on_comment(&mut v, at(0, 4, 7, "kept"), "delete");
    put(&mut v, 0, 13, " four");
    let id = on_comment(&mut v, at(1, 0, 6, "deleted"), "delete");
    on_comment(&mut v, serde_json::json!({ "do": "delete", "id": id }), "restore");
    on_comment(&mut v, at(1, 0, 6, "undone"), "delete");
    v.undo();
    for op in v.take_external_steps() {
        v.comment(serde_json::from_str::<serde_json::Value>(&op).unwrap()["undo"].clone());
    }
    // (The page writes what comments say in the file itself, so here only those deleted are seen to come back.)
    let mut room = share(v, 2);
    room.sync();
    let none = remarks(&room.views[0]).len();
    assert!(step(&mut room, false));
    assert!(remarks(&room.views[1]).contains(&"undone".to_string()));
    assert!(step(&mut room, true));
    assert_eq!(remarks(&room.views[1]).len(), none);
    assert!(step(&mut room, true));
    assert!(remarks(&room.views[1]).contains(&"deleted".to_string()), "{:?}", remarks(&room.views[1]));
    assert!(step(&mut room, true));
    assert_eq!(remarks(&room.views[1]).len(), none);
    assert!(step(&mut room, true));
    assert_eq!(agree(&room), ["One two three", "Second"]);
    while step(&mut room, false) {}
    assert_eq!(agree(&room), ["One two three four", "Second"]);
}

/// Run with `cargo test -- --ignored fit_offices_formats`.
#[test]
#[ignore]
fn what_goes_back_fits_offices_formats() {
    let mut host = office_engine::measure::FixedMeasurer::default();
    let mut v = document(&["One two three", "Second"]);
    picture(&mut v, 0, 3);
    select(&mut v, 1, 3, 3);
    v.insert_note(&mut host, NoteKind::Footnote);
    v.insert_text("A note");
    let mut v = WordView::open(&v.save().unwrap()).unwrap();
    v.delete_blocks(&[], 0, 0).unwrap();
    select(&mut v, 0, 0, 7);
    v.backspace(false);
    v.insert_table(2, 2);
    let mut room = share(v, 2);
    undo_all(&mut room);
    office_engine::testing::fits_office("undone.docx", &room.views[1].save().unwrap());
    while room.views[0].redo() {}
    room.sync();
    office_engine::testing::fits_office("redone.docx", &room.views[1].save().unwrap());
}

/// Nobody gets to see a comment that was deleted before they joined, unless undo brings it back.
#[test]
fn a_deleted_comment_is_sent_only_once_it_is_back() {
    let mut v = document(&["One two three", "Second"]);
    let add = |v: &mut WordView, on: serde_json::Value, text: &str| {
        let mut op = serde_json::json!({ "do": "add", "author": "Ada", "date": "2027-01-01T00:00:00Z", "text": text });
        op.as_object_mut().unwrap().extend(on.as_object().unwrap().clone());
        on_comment(v, op, "delete")
    };
    let id = add(&mut v, serde_json::json!({ "at": { "path": [0], "start": 4, "end": 7 } }), "SECRET");
    add(&mut v, serde_json::json!({ "root": id }), "ANSWER");
    on_comment(&mut v, serde_json::json!({ "do": "delete", "id": id }), "restore");
    let mut room = share(v, 2);
    room.sync();
    // Its text moves meanwhile.
    put(&mut room.views[1], 0, 0, "Well, ");
    room.sync();
    assert!(!serde_json::to_string(&room.had).unwrap().contains("SECRET"));
    assert!(!room.views[0].collab_unsent().to_string().contains("SECRET"));
    assert!(remarks(&room.views[1]).is_empty());
    assert!(step(&mut room, true));
    assert_eq!(remarks(&room.views[1]), ["SECRET", "ANSWER"]);
    let on = |v: &WordView| v.comments().unwrap()[0]["text"].clone();
    assert_eq!((on(&room.views[0]), on(&room.views[1])), ("two".into(), "two".into()));
    assert!(step(&mut room, true));
    assert_eq!(remarks(&room.views[1]), ["SECRET"]);
    assert!(step(&mut room, true));
    assert!(remarks(&room.views[1]).is_empty());
    while step(&mut room, false) {}
    assert!(remarks(&room.views[1]).is_empty());
}

/// One that was resolved when it was deleted comes back resolved.
#[test]
fn a_deleted_comment_comes_back_resolved() {
    let mut v = document(&["One two three"]);
    let id = on_comment(
        &mut v,
        serde_json::json!({ "do": "add", "at": { "path": [0], "start": 4, "end": 7 }, "author": "Ada", "date": "2027-01-01T00:00:00Z", "text": "Hm" }),
        "delete",
    );
    on_comment(&mut v, serde_json::json!({ "do": "resolve", "id": id, "on": true }), "resolve");
    on_comment(&mut v, serde_json::json!({ "do": "delete", "id": id }), "restore");
    let mut room = share(v, 2);
    for want in [&["Hm\u{2713}"][..], &["Hm"], &[]] {
        assert!(step(&mut room, true));
        assert_eq!(remarks(&room.views[1]), want);
    }
}

/// What the file's own comment said is gone with it, so undoing its deletion goes on to the change before.
#[test]
fn a_files_comment_that_was_deleted_is_passed_over() {
    let mut v = document(&["One", "Two"]);
    put(&mut v, 0, 3, " mine");
    v.record_external(serde_json::json!({ "undo": { "do": "restore", "id": "0" }, "redo": { "do": "delete", "id": "0" } }).to_string());
    let mut room = share(v, 2);
    assert!(step(&mut room, true));
    assert_eq!(room.views[0].undo_stays(), Stays::Unable);
    assert!(room.views[0].take_external_steps().is_empty());
    assert_eq!(agree(&room), ["One", "Two"]);
    assert!(!room.views[0].undo());
}

/// The others get a note that was deleted before they joined only with the text that refers to it, and with its picture.
#[test]
fn a_deleted_note_is_sent_only_once_it_is_back() {
    let mut host = office_engine::measure::FixedMeasurer::default();
    let mut v = document(&["One two", "Three"]);
    select(&mut v, 0, 3, 3);
    v.insert_note(&mut host, NoteKind::Footnote);
    v.insert_text("SECRET");
    v.insert_image(PNG.to_vec(), "image/png", 10.0, 10.0);
    v.exit_header_footer();
    v.delete_blocks(&[], 0, 0).unwrap();
    let mut room = share(v, 2);
    put(&mut room.views[0], 0, 5, " four");
    room.sync();
    assert!(!serde_json::to_string(&room.had).unwrap().contains("SECRET"));
    while !says(&room.views[0])[0].starts_with("One") {
        assert!(room.views[0].undo());
    }
    room.sync();
    agree(&room);
    assert!(serde_json::to_string(&room.had).unwrap().contains("SECRET"));
    for v in &mut room.views {
        let back = WordView::open(&v.save().unwrap()).unwrap();
        let note = back.stories().find(|s| matches!(s, StoryId::Note(_))).unwrap();
        let Block::Paragraph(p) = &back.blocks(note)[0] else { panic!() };
        assert!(text::flat(p).text.contains("SECRET"));
        let image = p.content.iter().find_map(|i| if let office_core::model::Inline::Image(i) = i { Some(i) } else { None }).unwrap();
        assert_eq!(&*back.doc.media_bytes(&image.media).unwrap(), PNG);
    }
    undo_all(&mut room);
    assert_eq!(agree(&room), ["One two", "Three"]);
    while room.views[0].redo() {
        assert_eq!(room.views[0].undo_stays(), Stays::Nothing);
        room.sync();
        agree(&room);
    }
    assert_eq!(agree(&room), ["Three four"]);
}

/// Whatever a person did before, and whoever does what after, undoing and redoing all of it leaves every copy alike, every word
/// the others wrote, and none of the person's that it doesn't say stays.
#[test]
fn random_histories_from_before_sharing_go_back_beside_others() {
    let rounds = std::env::var("ROUNDS").ok().and_then(|r| r.parse().ok()).unwrap_or(300u64);
    each_case(0..rounds, |round| {
        let mut seed = (round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as u32
        };
        let edit = |v: &mut WordView, next: &mut dyn FnMut(usize) -> u32, word: &str| {
            let all = says(v);
            let at = next(all.len());
            let len = all[at as usize].len();
            if all[at as usize].starts_with('[') {
                return;
            }
            let (a, b) = (next(len + 1), next(len + 1));
            match next(9) {
                0..=3 => put(v, at, a, word),
                4 => bold(v, at, a.min(b), a.max(b)),
                5 => {
                    select(v, at, a, a);
                    v.enter();
                }
                6 if word == "x" => {
                    select(v, at, a.min(b), a.max(b));
                    v.backspace(false);
                }
                7 if all.len() > 2 && word == "x" => v.delete_blocks(&[], at, at).unwrap(),
                8 => {
                    select(v, at, a, a);
                    v.align("center");
                }
                _ => put(v, at, a, word),
            }
            v.history.seal();
        };
        let mut v = document(&["alpha beta", "gamma", "delta epsilon", "zeta"]);
        let was = looks(&v);
        for _ in 0..1 + next(6) {
            edit(&mut v, &mut next, "x");
        }
        for _ in 0..next(3) {
            v.undo();
        }
        let mut room = share(v, 3);
        agree(&room);
        let others = next(3) > 0;
        let theirs = |v: &WordView| says(v).concat().matches('Q').count();
        let mut typed = 0;
        if others {
            for _ in 0..1 + next(4) {
                let who = 1 + next(2) as usize;
                let before = theirs(&room.views[who]);
                edit(&mut room.views[who], &mut next, "Q");
                typed += theirs(&room.views[who]) - before;
                if next(2) == 0 {
                    room.sync();
                }
                if next(3) == 0 {
                    edit(&mut room.views[0], &mut next, "x");
                }
            }
        }
        room.sync();
        agree(&room);
        if next(2) == 0 {
            // They all leave, and come back.
            room.views[0].collab_stop();
            let mut v = room.views.remove(0);
            if next(2) == 0 {
                edit(&mut v, &mut next, "x");
            }
            room = share(v, 3);
            agree(&room);
        }
        // (The person can have taken some of it out.)
        let wrote = theirs(&room.views[0]);
        let all = |room: &TestRoom<WordView>| (wrote..=typed).contains(&theirs(&room.views[0]));
        let mut stayed = false;
        while room.views[0].undo() {
            stayed |= room.views[0].undo_stays() != Stays::Nothing;
            if next(2) == 0 {
                room.sync();
            }
        }
        stayed |= room.views[0].undo_stays() != Stays::Nothing;
        room.sync();
        agree(&room);
        assert!(all(&room), "round {round}");
        if !others {
            assert!(!stayed, "round {round}");
            assert_eq!(looks(&room.views[0]), was, "round {round}");
        } else if !stayed {
            assert!(!says(&room.views[0]).concat().contains('x'), "round {round}: {:?}", says(&room.views[0]));
        }
        while room.views[0].redo() {}
        room.sync();
        agree(&room);
        assert!(all(&room), "round {round}");
    });
}
