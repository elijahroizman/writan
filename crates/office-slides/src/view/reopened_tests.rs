use office_core::model::{ChartGrouping, ChartKind, Frame, FrameContent};
use office_engine::collab::{Stays, TestRoom};
use office_engine::measure::FixedMeasurer;
use office_engine::pos::{Path, Pos, Selection};
use office_engine::testing::each_case;

use super::commands::TextPatch;
use super::SlidesView;

// A red 1x1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
    0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63,
    0xF8, 0xCF, 0xC0, 0xF0, 0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44,
    0xAE, 0x42, 0x60, 0x82,
];

fn put(v: &mut SlidesView, slide: usize, frame: u32, at: u32, text: &str) {
    v.set_active(slide);
    assert!(v.select_text(frame, Selection::caret(Pos::new(Path::top(0), at))));
    v.insert_text(text);
    v.end_edit();
}

fn bold(v: &mut SlidesView, slide: usize, frame: u32, from: u32, to: u32) {
    v.set_active(slide);
    assert!(v.select_text(frame, Selection { anchor: Pos::new(Path::top(0), from), focus: Pos::new(Path::top(0), to) }));
    v.text_style(&TextPatch { bold: Some(true), ..Default::default() });
    v.end_edit();
}

/// A text box that says `text` on `slide`.
fn text_box(v: &mut SlidesView, slide: usize, text: &str) -> u32 {
    v.set_active(slide);
    let id = v.insert_text_box();
    put(v, slide, id, 0, text);
    id
}

/// Three slides with two text boxes each, with ids 2 and 3, and notes on the second.
fn deck() -> SlidesView {
    let mut v = SlidesView::blank();
    v.delete_slides(&(1..v.slides().len()).collect::<Vec<_>>());
    v.set_active(0);
    while let Some(f) = v.slides()[0].frames.first().map(|f| f.id) {
        v.select_frames(vec![f]);
        v.delete_frames();
    }
    text_box(&mut v, 0, "First");
    text_box(&mut v, 0, "slide");
    v.duplicate_slides(&[0]);
    v.duplicate_slides(&[1]);
    v.set_notes(1, "What to say");
    SlidesView::open(&v.save().unwrap()).unwrap()
}

fn ids(v: &SlidesView) -> [u32; 2] {
    let f = &v.slides()[0].frames;
    [f[0].id, f[1].id]
}

/// See `office_word`'s: opens the presentation to `n` copies, the first going on with its history.
fn share(mut v: SlidesView, n: usize) -> TestRoom<SlidesView> {
    let bytes = v.save().unwrap();
    let mut room = TestRoom::from_views((0..n).map(|_| SlidesView::open(&bytes).unwrap()).collect());
    room.views[0].history_in(v.history_out());
    room
}

/// That two looks are alike, saying only where they aren't.
#[track_caller]
fn alike(a: &[String], b: &[String], name: &str) {
    assert_eq!(a.len(), b.len(), "{name}");
    a.iter().zip(b).enumerate().for_each(|(i, (a, b))| assert_eq!(a, b, "{name}, slide {i}"));
}

/// Every slide: its text, notes, and what each frame is and where.
fn looks(v: &SlidesView) -> Vec<String> {
    fn frame(f: &Frame) -> String {
        let kind = match &f.content {
            FrameContent::Shape { .. } => "shape",
            FrameContent::Picture { .. } => "picture",
            FrameContent::Table { .. } => "table",
            FrameContent::Group { .. } => "group",
            FrameContent::Raw { .. } => "raw",
        };
        let text: Vec<String> = f
            .paragraphs()
            .into_iter()
            .map(|p| {
                let mut bold: Vec<bool> = p
                    .content
                    .iter()
                    .filter_map(|i| if let office_core::model::Inline::Text(r) = i { Some(r.props.bold == Some(true)) } else { None })
                    .collect();
                bold.dedup();
                format!("{}{bold:?}", p.plain_text())
            })
            .collect();
        format!("{} {kind} {:?} {text:?}", f.id, f.shape.xfrm)
    }
    let notes = |i| crate::notes_text(&v.doc, i);
    v.slides()
        .iter()
        .enumerate()
        .map(|(i, s)| {
            format!(
                "{} {:?} {:?} {:?}",
                s.hidden,
                crate::transition(s).map(|t| t.kind),
                s.frames.iter().map(frame).collect::<Vec<_>>(),
                notes(i)
            )
        })
        .collect()
}

fn agree(room: &TestRoom<SlidesView>) -> Vec<String> {
    let parts = |v: &SlidesView| v.slides().iter().map(|s| s.part.clone()).collect::<Vec<_>>();
    for v in &room.views[1..] {
        assert_eq!(looks(v), looks(&room.views[0]));
        assert_eq!(parts(v), parts(&room.views[0]));
    }
    assert!(parts(&room.views[0]).iter().all(Option::is_some));
    looks(&room.views[0])
}

fn undo_all(room: &mut TestRoom<SlidesView>) -> usize {
    let mut n = 0;
    while room.views[0].undo() {
        assert_eq!(room.views[0].undo_stays(), Stays::Nothing, "{n} undone: {:#?}", looks(&room.views[0]));
        room.sync();
        agree(room);
        n += 1;
    }
    n
}

type Edit = (&'static str, fn(&mut SlidesView, [u32; 2]));

const EDITS: &[Edit] = &[
    ("typing", |v, [a, _]| put(v, 1, a, 5, " XX")),
    ("bold", |v, [a, _]| bold(v, 1, a, 0, 3)),
    ("bold on what was typed", |v, [a, _]| {
        put(v, 1, a, 5, " XX");
        bold(v, 1, a, 5, 8);
        put(v, 1, a, 6, "q");
    }),
    ("moving", |v, [a, b]| {
        v.set_active(1);
        v.move_frames(&mut FixedMeasurer::default(), &[a], 50.0, 20.0);
        v.move_frames(&mut FixedMeasurer::default(), &[b], 5.0, 2.0);
    }),
    ("a new box", |v, _| _ = text_box(v, 1, "Box")),
    ("a new shape", |v, _| {
        v.set_active(1);
        let id = v.insert_shape("rect", true, [false; 2]);
        v.move_frames(&mut FixedMeasurer::default(), &[id], 50.0, 20.0);
    }),
    ("deleting a box", |v, [a, _]| {
        v.set_active(1);
        v.select_frames(vec![a]);
        v.delete_frames();
    }),
    ("a new slide", |v, _| {
        v.add_slide(1, None);
        text_box(v, 2, "Here");
    }),
    ("deleting a slide with notes", |v, [a, _]| {
        put(v, 1, a, 5, " XX");
        v.delete_slides(&[1]);
    }),
    ("deleting all slides", |v, _| v.delete_slides(&[0, 1, 2])),
    ("moving slides", |v, [a, _]| {
        v.move_slide(1, 0);
        put(v, 0, a, 5, " XX");
        v.move_slide(0, 2);
    }),
    ("copying a slide", |v, [a, _]| {
        v.duplicate_slides(&[0, 1]);
        put(v, 2, a, 5, " XX");
    }),
    ("hiding slides", |v, _| v.toggle_hidden(&[0, 2])),
    ("notes", |v, _| {
        v.set_notes(0, "New");
        v.set_notes(1, "Other");
    }),
    ("notes on a new slide", |v, _| {
        v.add_slide(0, None);
        v.set_notes(1, "New");
    }),
    ("a table", |v, _| {
        v.set_active(1);
        v.insert_table(2, 2);
    }),
    ("a picture", |v, _| {
        v.set_active(1);
        v.insert_image(PNG.to_vec(), "image/png", 10.0, 10.0, "p");
    }),
    ("a picture deleted", |v, _| {
        v.set_active(1);
        let id = v.insert_image(PNG.to_vec(), "image/png", 10.0, 10.0, "p");
        v.select_frames(vec![id]);
        v.delete_frames();
    }),
    ("a chart", |v, _| {
        v.set_active(1);
        v.insert_chart(ChartKind::Column, ChartGrouping::Standard);
    }),
    ("a transition", |v, _| {
        v.set_transition(
            &[0],
            Some(crate::Transition { kind: "fade".into(), direction: None, duration_ms: Some(300), on_click: true, after_ms: None }),
        )
    }),
];

#[test]
fn what_was_done_before_sharing_goes_back_and_again() {
    for (name, edit) in EDITS {
        let mut v = deck();
        let was = looks(&v);
        let at = ids(&v);
        edit(&mut v, at);
        let made = looks(&v);
        let mut room = share(v, 2);
        let n = undo_all(&mut room);
        assert!(n > 0, "{name}");
        alike(&looks(&room.views[0]), &was, name);
        for _ in 0..n {
            assert!(room.views[0].redo(), "{name}");
            room.sync();
            agree(&room);
        }
        assert!(!room.views[0].redo());
        alike(&looks(&room.views[1]), &made, name);
        undo_all(&mut room);
        alike(&looks(&room.views[1]), &was, name);
        alike(&looks(&SlidesView::open(&room.views[1].save().unwrap()).unwrap()), &was, name);
    }
}

#[test]
fn what_was_undone_before_sharing_can_be_redone() {
    for (name, edit) in EDITS {
        let mut v = deck();
        let at = ids(&v);
        edit(&mut v, at);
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
        alike(&looks(&room.views[1]), &made, name);
        undo_all(&mut room);
        alike(&looks(&room.views[1]), &was, name);
    }
}

#[test]
fn others_edits_stay_beside_what_goes_back() {
    let mut v = deck();
    let [a, b] = ids(&v);
    put(&mut v, 0, a, 5, " mine");
    bold(&mut v, 0, a, 0, 5);
    v.add_slide(0, None);
    text_box(&mut v, 1, "New");
    v.move_slide(3, 2);
    let mut room = share(v, 3);
    // The other box on that slide, the start of the same text, a slide of their own, and another's place.
    put(&mut room.views[1], 0, b, 5, " AGENT");
    put(&mut room.views[2], 0, a, 0, "Q ");
    room.sync();
    room.views[1].add_slide(3, None);
    text_box(&mut room.views[1], 4, "Theirs");
    room.sync();
    agree(&room);
    undo_all(&mut room);
    let now = agree(&room).join("\n");
    assert!(now.contains("slide AGENT") && now.contains("Q First") && now.contains("Theirs"), "{now}");
    assert!(!now.contains("mine") && !now.contains("New"), "{now}");
    // (What's typed in front of bold text is bold.)
    assert!(now.contains("Q First[true, false]"), "{now}");
    assert_eq!(room.views[0].slides().len(), 4);
    while room.views[0].redo() {}
    room.sync();
    let now = agree(&room).join("\n");
    assert!(
        now.contains("slide AGENT") && now.contains("Q ") && now.contains("Theirs") && now.contains(" mine") && now.contains("New"),
        "{now}"
    );
}

#[test]
fn a_history_lasts_through_others_leaving_and_coming_back() {
    let mut v = deck();
    let was = looks(&v);
    let [a, b] = ids(&v);
    put(&mut v, 0, a, 5, " mine");
    v.delete_slides(&[1]);
    for n in 0..3 {
        let mut room = share(v, 2);
        put(&mut room.views[1], 1, b, 5, &format!(" agent{n}"));
        put(&mut room.views[0], 0, b, 5, "!");
        room.sync();
        agree(&room);
        room.views[0].collab_stop();
        v = room.views.remove(0);
        v.toggle_hidden(&[1]);
    }
    let mut room = share(v, 2);
    undo_all(&mut room);
    let now = agree(&room);
    assert_eq!(now[..2], was[..2]);
    assert_eq!(now[2].replace(" agent2 agent1 agent0", ""), was[2]);
    while room.views[0].redo() {}
    room.sync();
    let now = agree(&room).join("\n");
    assert!(now.contains("First mine") && now.contains("slide!!!") && now.contains("agent2 agent1 agent0"), "{now}");
}

#[test]
fn a_slide_deleted_before_sharing_comes_back_with_its_picture() {
    let mut v = deck();
    v.set_active(1);
    v.insert_image(PNG.to_vec(), "image/png", 10.0, 10.0, "p");
    let mut v = SlidesView::open(&v.save().unwrap()).unwrap();
    v.delete_slides(&[1]);
    let mut room = share(v, 2);
    undo_all(&mut room);
    for v in &mut room.views {
        let back = SlidesView::open(&v.save().unwrap()).unwrap();
        let image =
            back.slides()[1].frames.iter().find_map(|f| if let FrameContent::Picture { image } = &f.content { Some(image) } else { None });
        assert_eq!(&*back.doc.media_bytes(&image.unwrap().media).unwrap(), PNG);
    }
}

/// A slide whose chart the file no longer has stays deleted, and the undo goes on to what came before it.
#[test]
fn what_needs_a_part_that_is_gone_is_passed_over() {
    let mut v = deck();
    v.set_active(1);
    v.insert_chart(ChartKind::Column, ChartGrouping::Standard);
    let mut v = SlidesView::open(&v.save().unwrap()).unwrap();
    let [a, _] = ids(&v);
    put(&mut v, 0, a, 5, " mine");
    v.delete_slides(&[1]);
    let mut room = share(v, 2);
    assert!(room.views[0].undo());
    assert_eq!(room.views[0].undo_stays(), Stays::Unable);
    room.sync();
    let now = agree(&room).join("\n");
    assert!(room.views[0].slides().len() == 2 && !now.contains("mine"), "{now}");
    assert!(!room.views[0].undo());
}

/// The file keeps the chart while its slide is there.
#[test]
fn a_chart_deleted_from_a_slide_comes_back() {
    let mut v = deck();
    v.set_active(1);
    let chart = v.insert_chart(ChartKind::Column, ChartGrouping::Standard);
    let mut v = SlidesView::open(&v.save().unwrap()).unwrap();
    let was = looks(&v);
    let [a, b] = ids(&v);
    put(&mut v, 1, a, 5, " mine");
    v.move_frames(&mut FixedMeasurer::default(), &[chart], 9.0, 9.0);
    v.move_slide(1, 2);
    v.set_active(2);
    v.select_frames(vec![chart]);
    v.delete_frames();
    put(&mut v, 2, b, 5, " too");
    let mut room = share(v, 2);
    assert!(undo_all(&mut room) >= 4);
    for v in &mut room.views {
        alike(&looks(v), &was, "undone");
        alike(&looks(&SlidesView::open(&v.save().unwrap()).unwrap()), &was, "saved");
    }
}

/// A new slide's notes name its part, which what's done to it after goes by.
#[test]
fn changes_after_a_new_slides_notes_can_be_redone() {
    let mut v = deck();
    v.add_slide(0, None);
    v.set_notes(1, "New");
    text_box(&mut v, 1, "Here");
    v.toggle_hidden(&[1]);
    let made = looks(&v);
    let mut n = 0;
    while v.undo() {
        n += 1;
    }
    let mut room = share(v, 2);
    for _ in 0..n {
        assert!(room.views[0].redo());
        assert_eq!(room.views[0].undo_stays(), Stays::Nothing);
        room.sync();
        agree(&room);
    }
    alike(&looks(&room.views[1]), &made, "redone");
}

/// The steps before it say where slides were with it there.
#[test]
fn passing_one_over_keeps_the_places_of_what_came_before() {
    let mut v = deck();
    v.set_active(1);
    v.insert_chart(ChartKind::Column, ChartGrouping::Standard);
    let mut v = SlidesView::open(&v.save().unwrap()).unwrap();
    let was = looks(&v);
    // New slides, which have no part yet, behind the one that's deleted and in front of it.
    v.add_slide(2, None);
    text_box(&mut v, 3, "Last");
    v.add_slide(0, None);
    text_box(&mut v, 1, "New");
    v.move_slide(4, 3);
    v.toggle_hidden(&[1, 4]);
    v.delete_slides(&[2]);
    let mut room = share(v, 2);
    let mut unable = 0;
    while room.views[0].undo() {
        unable += usize::from(room.views[0].undo_stays() == Stays::Unable);
        assert_ne!(room.views[0].undo_stays(), Stays::All);
        room.sync();
        agree(&room);
    }
    assert_eq!(unable, 1);
    alike(&agree(&room), &[was[0].clone(), was[2].clone()], "all but the slide with the chart");
}

/// Run with `cargo test -- --ignored fit_offices_formats`.
#[test]
#[ignore]
fn what_goes_back_fits_offices_formats() {
    let mut v = deck();
    v.set_active(1);
    v.insert_image(PNG.to_vec(), "image/png", 10.0, 10.0, "p");
    let mut v = SlidesView::open(&v.save().unwrap()).unwrap();
    v.delete_slides(&[1]);
    v.duplicate_slides(&[0]);
    v.set_notes(1, "More");
    v.move_slide(1, 0);
    let mut room = share(v, 2);
    undo_all(&mut room);
    office_engine::testing::fits_office("undone.pptx", &room.views[1].save().unwrap());
    while room.views[0].redo() {}
    room.sync();
    office_engine::testing::fits_office("redone.pptx", &room.views[1].save().unwrap());
}

#[test]
fn random_histories_from_before_sharing_go_back_beside_others() {
    let rounds = std::env::var("ROUNDS").ok().and_then(|r| r.parse().ok()).unwrap_or(150u64);
    each_case(0..rounds, |round| {
        let mut seed = (round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as u32
        };
        let edit = |v: &mut SlidesView, next: &mut dyn FnMut(usize) -> u32, word: &str| {
            let n = v.slides().len();
            let slide = next(n) as usize;
            v.set_active(slide);
            let frames: Vec<(u32, usize)> =
                v.slides()[slide].frames.iter().filter_map(|f| Some((f.id, f.paragraphs().first()?.plain_text().len()))).collect();
            let frame = (!frames.is_empty()).then(|| frames[next(frames.len()) as usize]);
            match (next(10), frame) {
                (0..=3, Some((id, len))) => put(v, slide, id, next(len + 1), word),
                (4, Some((id, _))) => v.move_frames(&mut FixedMeasurer::default(), &[id], f64::from(next(9)), 1.0),
                (5, Some((id, _))) if word == "x" => {
                    v.select_frames(vec![id]);
                    v.delete_frames();
                }
                (6, _) => v.add_slide(slide, None),
                (7, _) if n > 2 && word == "x" => v.delete_slides(&[slide]),
                (8, _) => v.move_slide(slide, next(n) as usize),
                (9, _) => v.toggle_hidden(&[slide]),
                _ => _ = text_box(v, slide, word),
            }
            v.history.seal();
        };
        let mut v = deck();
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
        if others {
            for _ in 0..1 + next(4) {
                let who = 1 + next(2) as usize;
                edit(&mut room.views[who], &mut next, "Q");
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
        let theirs = |room: &TestRoom<SlidesView>| looks(&room.views[0]).concat().matches('Q').count();
        let wrote = theirs(&room);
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
        assert!(theirs(&room) >= wrote, "round {round}");
        if !others {
            assert!(!stayed, "round {round}");
            assert_eq!(looks(&room.views[0]), was, "round {round}");
        }
        while room.views[0].redo() {}
        room.sync();
        agree(&room);
    });
}
