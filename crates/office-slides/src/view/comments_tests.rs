use office_core::drawing::Xfrm;
use office_core::model::{Body, Document, Kind, Paragraph};
use office_core::Compiler;
use office_engine::collab::{JournalTake, TestRoom};
use office_engine::pos::Selection;
use serde_json::json;

use super::*;
use crate::Decks;

/// A deck whose slides have a text box for each of their texts, from id 2 on.
fn open(texts: &[&[&str]]) -> SlidesView {
    let mut doc = Document::new(Kind::Slides);
    let at = |i: usize| Xfrm { y: Emu(914_400 * i as i64), width: Emu(4_572_000), height: Emu(457_200), ..Default::default() };
    let frame = |(i, t): (usize, &&str)| Frame::text_box(i as u32 + 2, at(i), t.lines().map(Paragraph::text).collect());
    let slides = texts.iter().map(|all| Slide { frames: all.iter().enumerate().map(frame).collect(), ..Default::default() }).collect();
    doc.body = Body::Slides { size: Default::default(), slides };
    reopen(&Compiler::new().with_layer(Decks).write(&doc, Kind::Slides).unwrap())
}

fn reopen(bytes: &[u8]) -> SlidesView {
    SlidesView::open(bytes).unwrap()
}

/// Selects from one place in a text box to another, each a paragraph and an offset.
fn select(v: &mut SlidesView, slide: usize, frame: u32, from: (u32, u32), to: (u32, u32)) {
    v.set_active(slide);
    let at = |(p, i)| Pos::new(Path::top(p), i);
    assert!(v.select_text(frame, Selection { anchor: at(from), focus: at(to) }));
}

fn add(v: &mut SlidesView, slide: usize, n: u32, text: &str) {
    let target = v.comment_target();
    let date = format!("2026-12-01T10:00:{n:02}.000");
    v.comment(slide, &CommentOp::Add { target, id: format!("{{{n}}}"), author: "Ana".into(), date, text: text.into() }).unwrap();
}

fn answer(v: &mut SlidesView, slide: usize, on: u32, n: u32) {
    let op = CommentOp::Reply {
        on: format!("{{{on}}}"),
        id: format!("{{r{n}}}"),
        author: "Bo".into(),
        date: "2026-12-01T11:00:00".into(),
        text: format!("answer {n}"),
    };
    v.comment(slide, &op).unwrap();
}

fn delete(v: &mut SlidesView, slide: usize, on: u32) {
    v.comment(slide, &CommentOp::Delete { on: format!("{{{on}}}"), post: None }).unwrap();
}

/// Each comment on a slide: what it says and its answers, and what it's on.
fn told(v: &SlidesView, slide: usize) -> Vec<String> {
    let one = |c: CommentView| {
        let said = std::iter::once(&c.first).chain(&c.replies).map(|p| p.text.as_str()).collect::<Vec<_>>().join(" / ");
        format!("{said}{} [{}{}]", if c.resolved { " (resolved)" } else { "" }, c.quote, if c.lost { " gone" } else { "" })
    };
    views(&v.slides()[slide]).into_iter().map(one).collect()
}

fn type_at(v: &mut SlidesView, slide: usize, frame: u32, at: (u32, u32), text: &str) {
    select(v, slide, frame, at, at);
    v.insert_text(text);
}

#[test]
fn a_comment_goes_on_what_is_selected_and_survives_saving() {
    let mut v = open(&[&["Naïve plans\nfor 😀 later"], &["Two"]]);
    v.set_active(0);
    add(&mut v, 0, 1, "On the slide");
    v.select_frames(vec![2]);
    add(&mut v, 0, 2, "On the box");
    // From "plans" to past the emoji, over two paragraphs.
    select(&mut v, 0, 2, (0, 7), (1, 8));
    assert_eq!(v.comment_target().quote, "plans\nfor 😀");
    add(&mut v, 0, 3, "On words");
    v.comment(0, &CommentOp::Resolve { on: "{2}".into(), resolved: true }).unwrap();
    v.comment(0, &CommentOp::Edit { on: "{1}".into(), post: None, text: "Changed".into() }).unwrap();
    v.comment(0, &CommentOp::Place { on: "{1}".into(), x: 40.0, y: 20.0 }).unwrap();
    let all = ["Changed []", "On the box (resolved) [Naïve plans\nfor 😀 later]", "On words [plans\nfor 😀]"];
    assert_eq!(told(&v, 0), all);
    let saved = reopen(&v.save().unwrap());
    assert_eq!(told(&saved, 0), all);
    assert_eq!(views(&saved.slides()[0])[0].at, Some((40.0, 20.0)));
    assert!(v.comment(0, &CommentOp::Edit { on: "{1}".into(), post: None, text: " ".into() }).is_err());
    assert!(v.comment(0, &CommentOp::Delete { on: "{9}".into(), post: None }).is_err());
}

#[test]
fn places_in_text_count_both_ways() {
    let v = open(&[&["Naïve 😀 plans\n\nlast"]]);
    let f = &v.slides()[0].frames[0];
    for (p, text) in f.paragraphs().iter().map(|p| p.plain_text()).enumerate() {
        for (i, _) in text.char_indices().chain([(text.len(), ' ')]) {
            let at = Pos::new(Path::top(p as u32), i as u32);
            assert_eq!(pos_at(f, unit_at(f, &at)), at);
        }
    }
}

#[test]
fn undo_and_redo_go_through_comments_one_at_a_time() {
    let mut v = open(&[&["One"]]);
    v.set_active(0);
    add(&mut v, 0, 1, "First");
    answer(&mut v, 0, 1, 1);
    delete(&mut v, 0, 1);
    assert!(told(&v, 0).is_empty() && v.is_dirty());
    let steps = [vec!["First / answer 1 []"], vec!["First []"], vec![]];
    for was in &steps {
        assert!(v.undo());
        assert_eq!(told(&v, 0), *was);
    }
    assert!(v.redo() && v.redo() && v.redo());
    assert!(told(&v, 0).is_empty());
}

#[test]
fn a_comment_stays_on_its_words_as_they_move() {
    let mut v = open(&[&["Hello big world"]]);
    select(&mut v, 0, 2, (0, 6), (0, 9));
    add(&mut v, 0, 1, "Hm");
    type_at(&mut v, 0, 2, (0, 0), "Oh! ");
    assert_eq!(told(&v, 0), ["Hm [big]"]);
    select(&mut v, 0, 2, (0, 4), (0, 4));
    v.enter();
    assert_eq!(told(&v, 0), ["Hm [big]"]);
    assert_eq!(told(&reopen(&v.save().unwrap()), 0), ["Hm [big]"]);
    // Its words go, and come back when that's undone.
    select(&mut v, 0, 2, (1, 6), (1, 9));
    v.backspace(false);
    assert_eq!(told(&v, 0), ["Hm [Oh! \nHello  world gone]"]);
    assert!(v.undo());
    assert_eq!(told(&v, 0), ["Hm [big]"]);
    v.end_edit();
    v.select_frames(vec![2]);
    v.delete_frames();
    assert_eq!(told(&v, 0), ["Hm [ gone]"]);
}

#[test]
fn a_comment_written_while_its_words_move_finds_them() {
    let mut v = open(&[&["Hello big world"]]);
    select(&mut v, 0, 2, (0, 6), (0, 9));
    let target = v.comment_target();
    type_at(&mut v, 0, 2, (0, 0), "Oh! ");
    let op = |n: u32, target: &Target| CommentOp::Add {
        target: target.clone(),
        id: format!("{{{n}}}"),
        author: "Ana".into(),
        date: format!("2026-12-01T10:00:0{n}"),
        text: "Hm".into(),
    };
    v.comment(0, &op(1, &target)).unwrap();
    // The words are gone, and then the box.
    select(&mut v, 0, 2, (0, 10), (0, 13));
    v.backspace(false);
    v.comment(0, &op(2, &target)).unwrap();
    v.end_edit();
    v.select_frames(vec![2]);
    v.delete_frames();
    v.comment(0, &op(3, &target)).unwrap();
    assert!(v.undo() && v.undo());
    assert_eq!(told(&v, 0)[1], "Hm [Oh! Hello  world]");
    assert!(v.redo() && v.redo());
    assert_eq!(told(&v, 0)[2], "Hm []");
}

#[test]
fn a_copy_of_a_slide_starts_without_comments() {
    let mut v = open(&[&["One"]]);
    v.set_active(0);
    add(&mut v, 0, 1, "Hm");
    let mut v = reopen(&v.save().unwrap());
    v.duplicate_slides(&[0]);
    let bytes = v.save().unwrap();
    let saved = reopen(&bytes);
    assert_eq!((told(&saved, 0).len(), told(&saved, 1).len()), (1, 0));
    let pkg = office_core::opc::Package::read(&bytes).unwrap();
    let copy = String::from_utf8(pkg.part(saved.slides()[1].part.as_deref().unwrap()).unwrap().to_vec()).unwrap();
    assert!(!copy.contains("commentRel"), "{copy}");
    // Deleting the slide and undoing that brings them back.
    v.delete_slides(&[0]);
    assert!(v.undo());
    assert_eq!(told(&v, 0), ["Hm []"]);
}

#[test]
fn marks_move_with_a_new_slide_size() {
    let mut v = open(&[&["One"]]);
    v.set_active(0);
    add(&mut v, 0, 1, "Hm");
    v.comment(0, &CommentOp::Place { on: "{1}".into(), x: 640.0, y: 360.0 }).unwrap();
    assert!(v.set_size(9_144_000, 6_858_000, false));
    assert_eq!(views(&v.slides()[0])[0].at, Some((480.0, 360.0)));
    assert!(v.undo());
    assert_eq!(views(&v.slides()[0])[0].at, Some((640.0, 360.0)));
}

struct Room(TestRoom<SlidesView>);

impl Room {
    fn new(texts: &[&[&str]], n: usize, first: impl FnOnce(&mut SlidesView)) -> Room {
        let mut v = open(texts);
        first(&mut v);
        let bytes = v.save().unwrap();
        let mut views: Vec<SlidesView> = (0..n).map(|_| reopen(&bytes)).collect();
        views.iter_mut().for_each(|v| v.set_active(0));
        Room(TestRoom::from_views(views))
    }

    /// Everyone's changes go to everyone, and all have the same comments, which this returns, and markup.
    fn sync(&mut self) -> Vec<String> {
        self.0.sync();
        let (first, rest) = self.0.views.split_first().unwrap();
        for v in rest {
            assert_eq!(told(v, 0), told(first, 0));
            assert!(office_engine::merge::same(&v.slides()[0], &first.slides()[0]));
        }
        assert!(self.0.views.iter().all(|v| v.collab_lost() == json!([])), "nothing is lost");
        told(first, 0)
    }
}

#[test]
fn people_commenting_at_once_keep_all_of_it() {
    let mut room = Room::new(&[&["Hello big world"]], 2, |v| add(v, 0, 1, "First"));
    let [a, b] = room.0.views.as_mut_slice() else { panic!() };
    add(a, 0, 2, "Second");
    answer(a, 0, 1, 1);
    add(b, 0, 3, "Third");
    answer(b, 0, 1, 2);
    b.set_background(&[0], Some(&office_core::drawing::look::FillLook::Color { hex: "FF0000".into() }));
    assert_eq!(room.sync(), ["First / answer 1 / answer 2 []", "Second []", "Third []"]);
    // An answer to one someone deletes at the same time keeps it, whichever comes first.
    for (deletes, answers, n) in [(0, 1, 3), (1, 0, 4)] {
        delete(&mut room.0.views[deletes], 0, 1);
        answer(&mut room.0.views[answers], 0, 1, n);
        assert!(room.sync().iter().any(|c| c.starts_with("First") && c.contains(&format!("answer {n}"))));
    }
    // Undoing a comment leaves everyone else's.
    add(&mut room.0.views[0], 0, 5, "Mine");
    room.sync();
    add(&mut room.0.views[1], 0, 6, "Theirs");
    room.sync();
    assert!(room.0.views[0].undo());
    let left = room.sync();
    assert!(left.contains(&"Theirs []".to_string()) && !left.contains(&"Mine []".to_string()), "{left:?}");
}

#[test]
fn people_reacting_at_once_all_count() {
    let first = |v: &mut SlidesView| {
        add(v, 0, 1, "Good?");
        answer(v, 0, 1, 1);
    };
    let mut room = Room::new(&[&["One"]], 3, first);
    react(&mut room.0.views[0], None, "👍", "Ana", true);
    react(&mut room.0.views[1], None, "👍", "Bo", true);
    react(&mut room.0.views[2], Some("{r1}"), "🎉", "Cy", true);
    assign(&mut room.0.views[1], Some(TaskView { to: vec!["Cy".into()], ..Default::default() }));
    room.sync();
    for v in &room.0.views {
        let mut all = reacted(v);
        all.sort();
        assert!(all == ["🎉 Cy", "👍 Ana+Bo"] || all == ["🎉 Cy", "👍 Bo+Ana"], "{all:?}");
        assert_eq!(views(&v.slides()[0])[0].task.as_ref().map(|t| t.to.join("")), Some("Cy".into()));
    }
}

#[test]
fn a_comment_stays_on_its_words_while_others_type() {
    let mut room = Room::new(&[&["Hello big world"]], 2, |_| {});
    let [a, b] = room.0.views.as_mut_slice() else { panic!() };
    select(a, 0, 2, (0, 6), (0, 9));
    add(a, 0, 1, "Hm");
    type_at(b, 0, 2, (0, 0), "Oh! ");
    assert_eq!(room.sync(), ["Hm [big]"]);
    // Both type before it at once.
    let [a, b] = room.0.views.as_mut_slice() else { panic!() };
    type_at(a, 0, 2, (0, 0), "Well. ");
    type_at(b, 0, 2, (0, 10), "very ");
    assert_eq!(room.sync(), ["Hm [big]"]);
}

#[test]
fn undoing_an_agents_edits_leaves_the_comments() {
    let mut room = Room::new(&[&["Hello big world"], &["Two"]], 2, |_| {});
    room.0.views[0].collab_watch("c1");
    let b = &mut room.0.views[1];
    select(b, 0, 2, (0, 6), (0, 9));
    add(b, 0, 1, "From the agent");
    type_at(b, 0, 2, (0, 0), "Oh! ");
    room.sync();
    answer(&mut room.0.views[0], 0, 1, 1);
    room.sync();
    let done = room.0.views[0].collab_undo("c1", 0, false);
    assert_eq!((done.changed, done.kept), (1, 0));
    assert_eq!(room.sync(), ["From the agent / answer 1 [big]"]);
    assert_eq!(room.0.views[0].slides()[0].frames[0].paragraphs()[0].plain_text(), "Hello big world");
}

#[test]
fn comments_are_recovered_after_a_crash() {
    let mut v = open(&[&["Hello big world"]]);
    v.set_active(0);
    add(&mut v, 0, 1, "Saved");
    let mut crashed = reopen(&v.save().unwrap());
    v.recovery_start();
    let changes: [&dyn Fn(&mut SlidesView); 6] = [
        &|v| add(v, 0, 2, "Second"),
        &|v| answer(v, 0, 1, 1),
        &|v| {
            select(v, 0, 2, (0, 6), (0, 9));
            add(v, 0, 3, "On words");
        },
        &|v| type_at(v, 0, 2, (0, 0), "Oh! "),
        &|v| delete(v, 0, 2),
        &|v| assert!(v.undo()),
    ];
    for change in changes {
        change(&mut v);
        let JournalTake::Delta(log) = v.recovery_take() else { panic!("a log") };
        assert!(crashed.recovery_apply(&log));
        assert_eq!(told(&crashed, 0), told(&v, 0));
    }
    assert_eq!(told(&reopen(&crashed.save().unwrap()), 0), ["Saved / answer 1 []", "Second []", "On words [big]"]);
}

fn react(v: &mut SlidesView, post: Option<&str>, emoji: &str, author: &str, react: bool) {
    let date = format!("2026-12-01T12:00:{:02}.000Z", author.len() + usize::from(author == "Cy"));
    let op = CommentOp::React { on: "{1}".into(), post: post.map(str::to_string), emoji: emoji.into(), react, author: author.into(), date };
    v.comment(0, &op).unwrap();
}

fn assign(v: &mut SlidesView, task: Option<TaskView>) {
    let op = CommentOp::Assign { on: "{1}".into(), task, author: "Ana".into(), date: "2026-12-01T12:00:00.000Z".into() };
    v.comment(0, &op).unwrap();
}

/// The first comment's reactions, and its first reply's.
fn reacted(v: &SlidesView) -> Vec<String> {
    let c = &views(&v.slides()[0])[0];
    let of = |p: &PostView| p.reactions.iter().map(|r| format!("{} {}", r.emoji, r.by.join("+"))).collect::<Vec<_>>();
    of(&c.first).into_iter().chain(c.replies.iter().flat_map(of)).collect()
}

fn slide_part(v: &mut SlidesView, name: &str) -> String {
    let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let part = pkg.part_names().find(|p| p.contains(name)).unwrap_or_default().to_string();
    pkg.part(&part).map(|p| String::from_utf8(p.to_vec()).unwrap()).unwrap_or_default()
}

#[test]
fn people_react_to_comments_and_replies() {
    let mut v = open(&[&["One"]]);
    v.set_active(0);
    add(&mut v, 0, 1, "Good?");
    answer(&mut v, 0, 1, 1);
    react(&mut v, None, "👍", "Bo", true);
    react(&mut v, None, "👍", "Cy", true);
    react(&mut v, None, "👍", "Cy", true);
    react(&mut v, Some("{r1}"), "❤️", "Ana", true);
    assert_eq!(reacted(&v), ["👍 Bo+Cy", "❤️ Ana"]);
    let markup = slide_part(&mut v, "modernComment");
    assert!(
        markup.contains(r#"<p223:rxn type="👍"><p223:instance time="2026-12-01T12:00:02.000" authorId=""#) && !markup.contains("by="),
        "{markup}"
    );
    // Someone who has only reacted is among the authors.
    assert!(slide_part(&mut v, "ppt/authors").contains(r#"name="Cy""#));
    let mut again = reopen(&v.save().unwrap());
    assert_eq!(reacted(&again), reacted(&v));
    react(&mut again, None, "👍", "Bo", false);
    react(&mut again, Some("{r1}"), "❤️", "Ana", false);
    assert_eq!(reacted(&again), ["👍 Cy"]);
    react(&mut again, None, "👍", "Cy", false);
    assert!(!slide_part(&mut again, "modernComment").contains("extLst"));
    assert!(again.undo());
    assert_eq!(reacted(&again), ["👍 Cy"]);
}

#[test]
fn a_comment_can_be_someones_task() {
    let mut v = open(&[&["One"]]);
    v.set_active(0);
    add(&mut v, 0, 1, "Check the numbers");
    answer(&mut v, 0, 1, 1);
    let task = TaskView { to: vec!["Bo".into(), "Dee".into()], due: Some("2027-01-31".into()), done: false };
    assign(&mut v, Some(task.clone()));
    let mut v = reopen(&v.save().unwrap());
    assert_eq!(views(&v.slides()[0])[0].task, Some(task.clone()));
    let markup = slide_part(&mut v, "modernComment");
    // Bo is who answered.
    let bo = office_core::formats::xlsx::comments::id_of("Bo");
    assert!(markup.contains(&format!(r#"assignedTo="{bo} "#)) && markup.contains(r#"dueDate="2027-01-31T00:00:00.000""#), "{markup}");
    assign(&mut v, Some(TaskView { done: true, ..task }));
    assert!(slide_part(&mut v, "modernComment").contains(r#"complete="100%""#));
    assign(&mut v, None);
    assert_eq!(views(&v.slides()[0])[0].task, None);
    let markup = slide_part(&mut v, "modernComment");
    assert!(!markup.contains("assignedTo") && !markup.contains("complete") && !markup.contains("dueDate"), "{markup}");
    let bad = TaskView { due: Some("soon".into()), ..Default::default() };
    assert!(v.comment(0, &CommentOp::Assign { on: "{1}".into(), task: Some(bad), author: "Ana".into(), date: String::new() }).is_err());
}

#[test]
fn a_comment_on_a_cell_has_its_mark_there_and_goes_along() {
    let mut v = open(&[&["One"]]);
    v.set_active(0);
    v.insert_table(3, 3);
    let id = v.selection().frames[0];
    let mut host = office_engine::measure::FixedMeasurer::default();
    let el = v.elements(&mut host, 0).into_iter().find(|e| e.id == id.to_string()).unwrap();
    assert!(v.begin_edit(&mut host, id, Some((el.x + el.width / 2.0, el.y + el.height / 2.0))));
    v.insert_text("Middle");
    let target = v.comment_target();
    assert_eq!((target.cell, target.quote.as_str()), (Some((1, 1)), "Middle"));
    add(&mut v, 0, 1, "Why?");
    assert_eq!(told(&v, 0), ["Why? [Middle]"]);
    // Narrower columns take the mark along.
    let at = views(&v.slides()[0])[0].at;
    v.select_frames(vec![id]);
    v.table_op("cols", Some("6"));
    assert_eq!(told(&v, 0), ["Why? [Middle]"]);
    assert_ne!(views(&v.slides()[0])[0].at, at);
    let v = reopen(&v.save().unwrap());
    assert_eq!(told(&v, 0), ["Why? [Middle]"]);
}

#[test]
fn layouts_take_no_comments() {
    let mut v = SlidesView::blank();
    assert!(v.edit_designs());
    let index = v.selection().active;
    assert!(v.comment(index, &CommentOp::Delete { on: "{1}".into(), post: None }).unwrap_err().contains("not on layouts"));
}
