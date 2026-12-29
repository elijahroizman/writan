use office_core::drawing::Xfrm;
use office_core::model::{Body, Document, Kind, Paragraph};
use office_core::opc::Package;
use office_core::units::Emu;
use office_core::Compiler;
use office_engine::collab::{JournalTake, TestRoom};
use office_engine::measure::FixedMeasurer;
use office_engine::pos::{Path, Pos, Selection};

use super::*;
use crate::view::SlidesView;
use crate::Decks;

const NS: &str = r#"xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main""#;

/// As the page writes one: a fade that takes `ms`.
fn fade(class: &str, ms: u32) -> String {
    let t = "<p:tgtEl><p:spTgt/></p:tgtEl>";
    let set = |at: u32, val: &str| {
        format!(
            r#"<p:set><p:cBhvr><p:cTn dur="1" fill="hold"><p:stCondLst><p:cond delay="{at}"/></p:stCondLst></p:cTn>{t}<p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="{val}"/></p:to></p:set>"#
        )
    };
    let effect =
        |dir: &str| format!(r#"<p:animEffect transition="{dir}" filter="fade"><p:cBhvr><p:cTn dur="{ms}"/>{t}</p:cBhvr></p:animEffect>"#);
    let does = if class == "exit" { effect("out") + &set(ms - 1, "hidden") } else { set(0, "visible") + &effect("in") };
    format!(
        r#"<p:cTn {NS} presetID="10" presetClass="{class}" presetSubtype="0" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst>{does}</p:childTnLst></p:cTn>"#
    )
}

/// A deck of slides with a text box for each of their texts, from id 2 on.
fn open(texts: &[&[&str]]) -> SlidesView {
    let mut doc = Document::new(Kind::Slides);
    let at = |i: usize| Xfrm { y: Emu(914_400 * i as i64), width: Emu(4_572_000), height: Emu(457_200), ..Default::default() };
    let frame = |(i, t): (usize, &&str)| Frame::text_box(i as u32 + 2, at(i), t.lines().map(Paragraph::text).collect());
    let slides = texts.iter().map(|all| Slide { frames: all.iter().enumerate().map(frame).collect(), ..Default::default() }).collect();
    doc.body = Body::Slides { size: Default::default(), slides };
    SlidesView::open(&Compiler::new().with_layer(Decks).write(&doc, Kind::Slides).unwrap()).unwrap()
}

fn add(v: &mut SlidesView, frame: u32, start: Start) -> Place {
    let op = Op::Add { frame, paragraphs: false, markup: fade("entr", 500), start, trigger: None, at: None };
    v.animate(0, &op).unwrap()[0]
}

/// An effect with how its text goes, and what follows it, as a file can have them.
fn add_marked(v: &mut SlidesView, frame: u32, iterate: &str, follows: &str) -> Place {
    let markup = fade("entr", 500).replacen("<p:childTnLst>", &format!("{iterate}<p:childTnLst>"), 1);
    let markup = format!("{}{follows}</p:cTn>", markup.strip_suffix("</p:cTn>").unwrap());
    let op = Op::Add { frame, paragraphs: false, markup, start: Start::Click, trigger: None, at: None };
    v.animate(0, &op).unwrap()[0]
}

fn by(kind: &str, share: u32) -> String {
    format!(r#"<p:iterate type="{kind}"><p:tmPct val="{share}"/></p:iterate>"#)
}

const TARGET: &str = "<p:tgtEl><p:spTgt/></p:tgtEl>";

/// Its shape goes once it has played, or with the next click.
fn hides(next: bool) -> String {
    let (rel, starts) = if next {
        ("nextClick", "")
    } else {
        ("sameClick", r#"<p:stCondLst><p:cond evt="end" delay="0"><p:tn val="effect"/></p:cond></p:stCondLst>"#)
    };
    format!(
        r#"<p:subTnLst><p:set><p:cBhvr><p:cTn dur="1" fill="hold" display="0" masterRel="{rel}" afterEffect="1">{starts}</p:cTn>{TARGET}<p:attrNameLst><p:attrName>style.visibility</p:attrName></p:attrNameLst></p:cBhvr><p:to><p:strVal val="hidden"/></p:to></p:set></p:subTnLst>"#
    )
}

fn timing(v: &SlidesView) -> String {
    v.slides()[0].origin.get().unwrap().child(P, "timing").map(Element::to_xml_string).unwrap_or_default()
}

/// Each effect: what it's on, how it starts, its delay and how long it takes.
fn told(v: &SlidesView) -> Vec<String> {
    let one = |t: &Option<String>, e: &FxView| {
        let on = e.paragraphs.map(|(a, b)| if a == b { format!("p{a}") } else { format!("p{a}-{b}") }).unwrap_or_default();
        let trigger = t.as_ref().map(|t| format!("on {t}: ")).unwrap_or_default();
        format!("{trigger}{}{on} {} {:?} {}+{}", e.frame.as_deref().unwrap_or("?"), e.class, e.start, e.delay_ms, e.duration_ms)
    };
    v.animations(0).iter().flat_map(|s| s.effects.iter().map(|e| one(&s.trigger, e)).collect::<Vec<_>>()).collect()
}

fn reopen(v: &mut SlidesView) -> SlidesView {
    SlidesView::open(&v.save().unwrap()).unwrap()
}

/// What PowerPoint 2016 wrote for a shape that grows on a click, and one that turns after it, half a second in.
#[test]
fn powerpoints_own_comes_back_as_it_was() {
    let par = |id: u32, conds: &str, inner: &str| {
        format!(
            r#"<p:par><p:cTn id="{id}" fill="hold"><p:stCondLst>{conds}</p:stCondLst><p:childTnLst>{inner}</p:childTnLst></p:cTn></p:par>"#
        )
    };
    let at = |d: &str| format!(r#"<p:cond delay="{d}"/>"#);
    let grow = r#"<p:par><p:cTn id="5" presetID="6" presetClass="emph" presetSubtype="0" fill="hold" grpId="0" nodeType="clickEffect"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:animScale><p:cBhvr><p:cTn id="6" dur="2000" fill="hold"/><p:tgtEl><p:spTgt spid="2"/></p:tgtEl></p:cBhvr><p:by x="150000" y="150000"/></p:animScale></p:childTnLst></p:cTn></p:par>"#;
    let spin = r#"<p:par><p:cTn id="8" presetID="8" presetClass="emph" presetSubtype="0" fill="hold" grpId="0" nodeType="afterEffect"><p:stCondLst><p:cond delay="500"/></p:stCondLst><p:childTnLst><p:animRot by="21600000"><p:cBhvr><p:cTn id="9" dur="500" fill="hold"/><p:tgtEl><p:spTgt spid="3"/></p:tgtEl><p:attrNameLst><p:attrName>r</p:attrName></p:attrNameLst></p:cBhvr></p:animRot></p:childTnLst></p:cTn></p:par>"#;
    let click = par(3, &at("indefinite"), &(par(4, &at("0"), grow) + &par(7, &at("2000"), spin)));
    let markup = format!(
        r#"<p:timing {NS}><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="2" dur="indefinite" nodeType="mainSeq"><p:childTnLst>{click}</p:childTnLst></p:cTn><p:prevCondLst><p:cond evt="onPrev" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:prevCondLst><p:nextCondLst><p:cond evt="onNext" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:nextCondLst></p:seq></p:childTnLst></p:cTn></p:par></p:tnLst><p:bldLst><p:bldP spid="2" grpId="0" animBg="1"/><p:bldP spid="3" grpId="0"/></p:bldLst></p:timing>"#
    );
    let from = parse_element(&markup).unwrap();
    let mut v = open(&[&["One", "Two"]]);
    let frames = v.slides()[0].frames.clone();
    let mut read = Timing::read(&from);
    assert!(read.write(&frames).unwrap().same_content(&from));
    // A change to one leaves the other's markup alone, and what comes after it later by as much.
    read.change(
        &Op::Set { on: vec![(0, 0)], start: None, delay_ms: Some(250), duration_ms: Some(3000), repeat: None, sound: None, path: None },
        &frames,
        &|_, _| Vec::new(),
    )
    .unwrap();
    let now = read.write(&frames).unwrap().to_xml_string();
    assert!(now.contains(r#"<p:cond delay="3250"/>"#) && now.contains(r#"dur="3000""#), "{now}");
    let new = add(&mut v, 2, Start::Click);
    assert_eq!(new, (0, 0));
    // A new list has the same nodes around it.
    let made = v.slides()[0].origin.get().unwrap().child(P, "timing").unwrap().to_xml_string();
    for part in [
        r#"restart="never" nodeType="tmRoot""#,
        r#"<p:seq concurrent="1" nextAc="seek">"#,
        r#"nodeType="mainSeq""#,
        r#"evt="onNext""#,
        r#"<p:bldP spid="2" grpId="0"/>"#,
    ] {
        assert!(made.contains(part), "{part} in {made}");
    }
}

#[test]
fn effects_start_on_clicks_with_and_after_each_other() {
    let mut v = open(&[&["One", "Two", "Three"]]);
    add(&mut v, 2, Start::Click);
    add(&mut v, 3, Start::With);
    add(&mut v, 4, Start::After);
    add(&mut v, 2, Start::Click);
    let set = |on: Place, delay_ms, duration_ms| Op::Set {
        on: vec![on],
        start: None,
        delay_ms,
        duration_ms,
        repeat: None,
        sound: None,
        path: None,
    };
    v.animate(0, &set((0, 1), Some(300), Some(1000))).unwrap();
    let all = ["2 entr Click 0+500", "3 entr With 300+1000", "4 entr After 0+500", "2 entr Click 0+500"];
    assert_eq!(told(&v), all);
    let markup = timing(&v);
    // The third waits for both before it.
    assert!(markup.contains(r#"<p:cond delay="1300"/>"#), "{markup}");
    assert_eq!(markup.matches(r#"<p:cond delay="indefinite"/>"#).count(), 2);
    assert!(markup.contains(r#"<p:bldP spid="2" grpId="1"/>"#), "a second one on a shape has a number of its own: {markup}");
    let mut v = reopen(&mut v);
    assert_eq!(told(&v), all);
    // Moved first, it starts with the slide.
    v.animate(0, &Op::Move { on: vec![(0, 2)], to: 0 }).unwrap();
    assert_eq!(told(&v)[0], "4 entr After 0+500");
    assert!(
        timing(&v).contains(r#"<p:cond delay="indefinite"/><p:cond evt="onBegin" delay="0"><p:tn val="2"/></p:cond>"#),
        "{}",
        timing(&v)
    );
    assert_eq!(told(&reopen(&mut v))[0], "4 entr After 0+500");
    v.animate(0, &Op::Remove { on: vec![(0, 0), (0, 1), (0, 2), (0, 3)] }).unwrap();
    assert_eq!(timing(&v), "");
    assert!(v.undo());
    assert_eq!(told(&v).len(), 4);
}

#[test]
fn an_exit_hides_at_its_end_however_long_it_is() {
    let mut v = open(&[&["One"]]);
    let op = Op::Add { frame: 2, paragraphs: false, markup: fade("exit", 500), start: Start::Click, trigger: None, at: None };
    v.animate(0, &op).unwrap();
    v.animate(
        0,
        &Op::Set { on: vec![(0, 0)], start: None, delay_ms: None, duration_ms: Some(2000), repeat: Some(3.0), sound: None, path: None },
    )
    .unwrap();
    let markup = timing(&v);
    assert!(
        markup.contains(r#"dur="2000""#) && markup.contains(r#"<p:cond delay="1999"/>"#) && markup.contains(r#"dur="1" fill="hold""#),
        "{markup}"
    );
    assert!(markup.contains(r#"repeatCount="3000""#));
    assert_eq!(v.animations(0)[0].effects[0].repeat, 3.0);
    // Another look keeps when and how often it plays.
    v.animate(
        0,
        &Op::Set {
            on: vec![(0, 0)],
            start: Some(Start::After),
            delay_ms: Some(100),
            duration_ms: None,
            repeat: None,
            sound: None,
            path: None,
        },
    )
    .unwrap();
    v.animate(0, &Op::Replace { on: vec![(0, 0)], markup: fade("entr", 700) }).unwrap();
    assert_eq!(told(&v), ["2 entr After 100+700"]);
    assert_eq!(v.animations(0)[0].effects[0].repeat, 3.0);
}

#[test]
fn a_shapes_click_has_a_list_of_its_own() {
    let mut v = open(&[&["Button", "One", "Two"]]);
    add(&mut v, 3, Start::Click);
    let op = Op::Add { frame: 4, paragraphs: false, markup: fade("entr", 500), start: Start::With, trigger: Some(2), at: None };
    assert_eq!(v.animate(0, &op).unwrap(), [(1, 0)]);
    assert_eq!(told(&reopen(&mut v)), ["3 entr Click 0+500", "on 2: 4 entr Click 0+500"]);
    let markup = timing(&v);
    assert!(
        markup.contains(r#"nodeType="interactiveSeq"><p:stCondLst><p:cond evt="onClick" delay="0"><p:tgtEl><p:spTgt spid="2"/>"#),
        "{markup}"
    );
    v.animate(0, &Op::Trigger { on: vec![(1, 0)], trigger: None }).unwrap();
    assert_eq!(told(&v), ["3 entr Click 0+500", "4 entr Click 0+500"]);
    assert!(v.undo());
    // Without the button nothing can start it.
    v.set_active(0);
    v.select_frames(vec![2]);
    v.delete_frames();
    assert_eq!(told(&v), ["3 entr Click 0+500"]);
    assert!(v.undo());
    assert_eq!(told(&v).len(), 2);
}

#[test]
fn paragraphs_play_one_by_one_and_stay_with_their_text() {
    let mut v = open(&[&["One\nTwo\nThree"]]);
    let op = Op::Add { frame: 2, paragraphs: true, markup: fade("entr", 500), start: Start::Click, trigger: None, at: None };
    assert_eq!(v.animate(0, &op).unwrap().len(), 3);
    assert!(timing(&v).contains(r#"<p:bldP spid="2" grpId="0" build="p"/>"#), "{}", timing(&v));
    let at = |v: &mut SlidesView, p: u32, i: u32| {
        v.set_active(0);
        assert!(v.select_text(2, Selection::caret(Pos::new(Path::top(p), i))));
    };
    // A new paragraph after the first plays after it.
    at(&mut v, 0, 3);
    v.enter();
    v.insert_text("Between");
    let on = |v: &SlidesView| told(v).iter().map(|t| t.split(' ').next().unwrap().to_string()).collect::<Vec<_>>();
    assert_eq!(on(&v), ["2p0", "2p1", "2p2", "2p3"]);
    v.animate(0, &Op::Remove { on: vec![(0, 1)] }).unwrap();
    // One put in before others moves theirs.
    at(&mut v, 2, 0);
    v.enter();
    assert_eq!(on(&v), ["2p0", "2p3", "2p4"]);
    // Joined to the one before, it goes.
    at(&mut v, 4, 0);
    v.backspace(false);
    assert_eq!(on(&v), ["2p0", "2p3"]);
    // The first one deleted takes its own along, not the next one's.
    let ms = v.animations(0)[0].effects[1].duration_ms + 200;
    let set = Op::Set { on: vec![(0, 1)], start: None, delay_ms: None, duration_ms: Some(ms), repeat: None, sound: None, path: None };
    v.animate(0, &set).unwrap();
    v.set_active(0);
    assert!(v.select_text(2, Selection { anchor: Pos::new(Path::top(0), 0), focus: Pos::new(Path::top(1), 0) }));
    v.backspace(false);
    assert_eq!(told(&v), [format!("2p2 entr Click 0+{ms}")]);
}

#[test]
fn text_plays_a_letter_at_a_time_and_by_paragraph() {
    let mut v = open(&[&["One two\nThree", "Next"]]);
    add_marked(&mut v, 2, &by("lt", 10_000), "");
    add(&mut v, 3, Start::After);
    let markup = timing(&v);
    // Eleven letters, each a tenth of 500 ms after the one before: the next starts when the last has played.
    assert!(markup.contains(r#"<p:cond delay="1000"/>"#), "{markup}");
    let view = v.animations(0)[0].effects[0].clone();
    assert_eq!((view.pieces, view.gap, view.spread_ms), (Some(Pieces::Letters), Some(10.0), 500));
    let mut v = open(&[&["One two\nThree", "Next"]]);
    add_marked(&mut v, 2, &by("wd", 50_000), "");
    add(&mut v, 3, Start::After);
    assert_eq!(v.animations(0)[0].effects[0].spread_ms, 500);
    // Another look, and one on each paragraph, keep it.
    v.animate(0, &Op::Replace { on: vec![(0, 0)], markup: fade("entr", 700) }).unwrap();
    assert_eq!(v.animate(0, &Op::Paragraphs { on: vec![(0, 0)], each: true }).unwrap(), [(0, 0), (0, 1)]);
    assert_eq!(told(&reopen(&mut v)), ["2p0 entr Click 0+700", "2p1 entr Click 0+700", "3 entr After 0+500"]);
    assert!(v.animations(0)[0].effects[1].pieces == Some(Pieces::Words) && v.animations(0)[0].effects[1].spread_ms == 0);
    assert_eq!(v.animate(0, &Op::Paragraphs { on: vec![(0, 0), (0, 1)], each: false }).unwrap(), [(0, 0)]);
    assert_eq!(told(&v), ["2 entr Click 0+700", "3 entr After 0+500"]);
}

#[test]
fn copies_are_animated_as_well() {
    let mut v = open(&[&["One", "Two"], &["Else"]]);
    add(&mut v, 2, Start::Click);
    add(&mut v, 3, Start::With);
    v.set_active(0);
    v.select_frames(vec![3]);
    v.duplicate_frames();
    let copy = v.selection().frames[0];
    assert_eq!(told(&v)[2], format!("{copy} entr With 0+500"));
    v.select_frames(vec![2]);
    let clipboard = v.copy_frames();
    v.set_active(1);
    assert!(v.paste_frames(&clipboard));
    assert_eq!(v.animations(1)[0].effects.len(), 1);
    v.duplicate_slides(&[0]);
    assert_eq!(v.animations(1)[0].effects.len(), 3);
    // Grouped, they can't move on their own.
    let mut host = FixedMeasurer::default();
    v.set_active(0);
    v.select_frames(vec![2, 3]);
    v.group(&mut host);
    assert_eq!(told(&v), [format!("{copy} entr With 0+500")]);
}

#[test]
fn what_is_not_an_animation_is_refused() {
    let mut v = open(&[&["One"]]);
    let add = |frame: u32, markup: String| Op::Add { frame, paragraphs: false, markup, start: Start::Click, trigger: None, at: None };
    for bad in
        ["", "<p:cTn/>", "x", &fade("mediacall", 5), &fade("entr", 5).replace("<p:spTgt/>", r#"<p:spTgt xmlns:r="urn:r" r:id="1"/>"#)]
    {
        assert!(v.animate(0, &add(2, bad.into())).is_err(), "{bad}");
    }
    assert!(v.animate(0, &add(9, fade("entr", 5))).is_err());
    assert!(v.animate(0, &Op::Remove { on: vec![(0, 0)] }).is_err());
    let line = r#"<p:cTn presetID="42" presetClass="path" fill="hold"><p:childTnLst><p:animMotion origin="layout" path="M 0 0 L 0 0.25" pathEditMode="relative" ptsTypes="AA"><p:cBhvr><p:cTn dur="2000" fill="hold"/><p:tgtEl><p:spTgt/></p:tgtEl></p:cBhvr><p:rCtr x="0" y="12500"/></p:animMotion></p:childTnLst></p:cTn>"#;
    v.animate(0, &add(2, line.replacen("<p:cTn ", &format!("<p:cTn {NS} "), 1))).unwrap();
    let path = |path: &str| Op::Set {
        on: vec![(0, 0)],
        start: None,
        delay_ms: None,
        duration_ms: None,
        repeat: None,
        sound: None,
        path: Some(path.into()),
    };
    assert!(v.animate(0, &path("M 0 0 <x/>")).is_err() && v.animate(0, &path("")).is_err());
    v.animate(0, &path("M 0 0 L 0.5 -1.5E-6 E")).unwrap();
    assert_eq!(v.animations(0)[0].effects[0].path.as_deref(), Some("M 0 0 L 0.5 -1.5E-6 E"));
    assert!(!timing(&v).contains("rCtr") && !timing(&v).contains("ptsTypes"));
}

fn room(first: impl FnOnce(&mut SlidesView)) -> TestRoom<SlidesView> {
    let mut v = open(&[&["One", "Two", "Three"]]);
    first(&mut v);
    let bytes = v.save().unwrap();
    TestRoom::from_views((0..2).map(|_| SlidesView::open(&bytes).unwrap()).collect())
}

fn agree(room: &mut TestRoom<SlidesView>) -> Vec<String> {
    room.sync();
    assert_eq!(told(&room.views[0]), told(&room.views[1]));
    assert!(merge::same(&room.views[0].slides()[0], &room.views[1].slides()[0]));
    told(&room.views[0])
}

#[test]
fn two_people_animating_one_slide_both_count() {
    let mut room = room(|v| _ = add(v, 2, Start::Click));
    let [a, b] = room.views.as_mut_slice() else { panic!() };
    add(a, 3, Start::Click);
    a.set_background(&[0], Some(&office_core::drawing::look::FillLook::Color { hex: "FF0000".into() }));
    add(b, 4, Start::With);
    b.animate(0, &Op::Set { on: vec![(0, 0)], start: None, delay_ms: Some(900), duration_ms: None, repeat: None, sound: None, path: None })
        .unwrap();
    assert_eq!(agree(&mut room), ["2 entr Click 900+500", "4 entr With 0+500", "3 entr Click 0+500"]);
    assert!(room.views.iter().all(|v| v.collab_lost() == serde_json::json!([])));
    // A shape one deletes takes along what the other had it do.
    let [a, b] = room.views.as_mut_slice() else { panic!() };
    a.set_active(0);
    a.select_frames(vec![3]);
    a.delete_frames();
    b.animate(0, &Op::Set { on: vec![(0, 2)], start: None, delay_ms: Some(50), duration_ms: None, repeat: None, sound: None, path: None })
        .unwrap();
    assert_eq!(agree(&mut room).len(), 2);
    assert_eq!(room.views[1].collab_lost(), serde_json::json!([]));
    // Two delays for one: the first counts, and the second can be put back.
    for (i, ms) in [(0, 10), (1, 20)] {
        let op = Op::Set { on: vec![(0, 0)], start: None, delay_ms: Some(ms), duration_ms: None, repeat: None, sound: None, path: None };
        room.views[i].animate(0, &op).unwrap();
    }
    assert_eq!(agree(&mut room)[0], "2 entr Click 10+500");
    let lost = room.views[1].collab_lost();
    assert!(room.views[1].collab_restore(lost[0]["id"].as_u64().unwrap()));
    assert_eq!(agree(&mut room)[0], "2 entr Click 20+500");
}

#[test]
fn animations_are_recovered_and_an_agents_undone() {
    let mut v = open(&[&["One", "Two"]]);
    let mut crashed = reopen(&mut v);
    v.recovery_start();
    add(&mut v, 2, Start::Click);
    add(&mut v, 3, Start::After);
    let JournalTake::Delta(log) = v.recovery_take() else { panic!("a log") };
    assert!(crashed.recovery_apply(&log));
    assert_eq!(told(&reopen(&mut crashed)), told(&v));

    let mut room = room(|_| {});
    room.views[0].collab_watch("c1");
    add(&mut room.views[1], 2, Start::Click);
    room.sync();
    add(&mut room.views[0], 3, Start::Click);
    room.sync();
    room.views[0].collab_undo("c1", 0, false);
    assert_eq!(agree(&mut room), ["3 entr Click 0+500"]);
}

fn heard(on: &[Place], sound: Sound) -> Op {
    Op::Set { on: on.to_vec(), start: None, delay_ms: None, duration_ms: None, repeat: None, sound: Some(sound), path: None }
}

#[test]
fn a_shape_dims_or_goes_after_its_animation() {
    let mut v = open(&[&["One", "Two"]]);
    let after = |v: &SlidesView, i: usize| v.animations(0)[0].effects[i].after.clone();
    let dims = format!(
        r#"<p:subTnLst><p:animClr clrSpc="rgb" dir="cw"><p:cBhvr override="childStyle"><p:cTn dur="1" fill="hold" display="0" masterRel="nextClick" afterEffect="1"/>{TARGET}<p:attrNameLst><p:attrName>ppt_c</p:attrName></p:attrNameLst></p:cBhvr><p:to><a:srgbClr val="FF0000"/></p:to></p:animClr></p:subTnLst>"#
    );
    add_marked(&mut v, 2, "", &dims);
    add_marked(&mut v, 3, "", &hides(true));
    let again = reopen(&mut v);
    assert_eq!((after(&again, 0), after(&again, 1)), (Some(After::Dim { color: "FF0000".into() }), Some(After::HideNext)));
    // Another look keeps it.
    v.animate(0, &Op::Replace { on: vec![(0, 0)], markup: fade("entr", 700) }).unwrap();
    assert_eq!(after(&v, 0), Some(After::Dim { color: "FF0000".into() }));

    let mut v = open(&[&["One", "Two"]]);
    add_marked(&mut v, 2, "", &hides(false));
    assert_eq!(after(&v, 0), Some(After::Hide));
    // Once its effect, node 5, has ended.
    let ends = r#"<p:cond evt="end" delay="0"><p:tn val="5"/></p:cond>"#;
    assert!(timing(&v).contains(ends), "{}", timing(&v));
    // Something before it moves its number along.
    v.animate(0, &Op::Add { frame: 3, paragraphs: false, markup: fade("entr", 500), start: Start::Click, trigger: None, at: Some(0) })
        .unwrap();
    assert!(!timing(&v).contains(ends));
}

#[test]
fn an_animation_has_a_sound_that_is_saved_and_copied() {
    let mut v = open(&[&["One", "Two"], &["Three"]]);
    add_marked(&mut v, 2, "", &hides(false));
    let wave: Vec<u8> = b"RIFF\x24\0\0\0WAVEfmt ".iter().copied().chain([7; 40]).collect();
    let media = v.add_media("audio/wav", wave.clone());
    let sound = |v: &SlidesView, i: usize, e: usize| v.animations(i)[0].effects[e].sound.clone();
    v.animate(0, &heard(&[(0, 0)], Sound::Play { media, name: "chime.wav".into() })).unwrap();
    let plays = |v: &SlidesView, i: usize, e: usize| match sound(v, i, e) {
        Some(Sound::Play { media, name }) => (v.media(&media).map(|b| b.to_vec()), name),
        _ => (None, String::new()),
    };
    assert_eq!(plays(&v, 0, 0), (Some(wave.clone()), "chime.wav".into()));
    let bytes = v.save().unwrap();
    let pkg = office_core::opc::Package::read(&bytes).unwrap();
    let (rel, part) = pkg.related("ppt/slides/slide1.xml", "audio").unwrap().remove(0);
    assert_eq!((part.as_str(), pkg.part(&part).unwrap()), ("ppt/media/audio1.wav", wave.as_slice()));
    let slide = String::from_utf8(pkg.part("ppt/slides/slide1.xml").unwrap().to_vec()).unwrap();
    assert!(slide.contains(&format!(r#"<p:sndTgt r:embed="{}" name="chime.wav"/>"#, rel.id)) && !slide.contains("media:"), "{slide}");
    // After a dim or hide that was there.
    let mut v = SlidesView::open(&bytes).unwrap();
    assert_eq!(plays(&v, 0, 0), (Some(wave.clone()), "chime.wav".into()));
    assert_eq!(v.animations(0)[0].effects[0].after, Some(After::Hide));
    // To another slide, where the relationship is another.
    v.set_active(0);
    v.select_frames(vec![2]);
    let copied = v.copy_frames();
    v.set_active(1);
    assert!(v.paste_frames(&copied));
    assert_eq!(plays(&v, 1, 0).0, Some(wave.clone()));
    let again = reopen(&mut v);
    assert_eq!(plays(&again, 1, 0), (Some(wave), "chime.wav".into()));
    v.animate(0, &heard(&[(0, 0)], Sound::Stop)).unwrap();
    assert!(timing(&v).contains(r#"<p:cmd type="evt" cmd="onstopaudio">"#));
    assert_eq!(sound(&v, 0, 0), Some(Sound::Stop));
    v.animate(0, &heard(&[(0, 0)], Sound::None)).unwrap();
    assert_eq!(sound(&v, 0, 0), None);
    assert!(v.animate(0, &heard(&[(0, 0)], Sound::Play { media: "no".into(), name: String::new() })).is_err());
}

/// The groups a chart is drawn in, and how many items each has.
fn drawn(v: &mut SlidesView, slide: usize) -> Vec<String> {
    let mut host = FixedMeasurer::default();
    let items = serde_json::to_value(v.paint(&mut host, slide).items).unwrap();
    fn ids(v: &serde_json::Value, out: &mut Vec<String>) {
        if let Some(id) = v.get("id").and_then(|i| i.as_str()) {
            out.push(id.to_string());
        }
        match v {
            serde_json::Value::Array(a) => a.iter().for_each(|v| ids(v, out)),
            serde_json::Value::Object(o) => o.values().for_each(|v| ids(v, out)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    ids(&items, &mut out);
    out
}

#[test]
fn a_chart_comes_in_by_its_parts() {
    use office_core::model::{ChartGrouping, ChartKind};
    let mut v = SlidesView::blank();
    let id = v.insert_chart(ChartKind::Column, ChartGrouping::Standard);
    add(&mut v, id, Start::Click);
    assert!(timing(&v).contains(&format!(r#"<p:bldGraphic spid="{id}" grpId="0"><p:bldAsOne/></p:bldGraphic>"#)), "{}", timing(&v));
    let whole = drawn(&mut v, 0);
    let places = v.animate(0, &Op::Build { on: vec![(0, 0)], by: Build::Series }).unwrap();
    assert_eq!(places.len(), 4);
    let markup = timing(&v);
    assert!(
        markup.contains(r#"<p:graphicEl><a:chart seriesIdx="-3" categoryIdx="-3" bldStep="gridLegend"/></p:graphicEl>"#)
            && markup.contains(r#"<a:chart seriesIdx="2" categoryIdx="-4" bldStep="series"/>"#)
            && markup.contains(r#"<p:bldSub><a:bldChart bld="series""#),
        "{markup}"
    );
    let parts = |v: &SlidesView| v.animations(0)[0].effects.iter().map(|e| e.part.clone().unwrap_or_default()).collect::<Vec<_>>();
    assert_eq!(parts(&reopen(&mut v)), ["bg", "s0", "s1", "s2"]);
    assert_eq!(drawn(&mut v, 0).iter().filter(|i| !whole.contains(i)).collect::<Vec<_>>(), ["bg", "s0", "s1", "s2"]);
    v.animate(0, &Op::Build { on: places, by: Build::Category }).unwrap();
    assert_eq!(parts(&v), ["bg", "c0", "c1", "c2", "c3"]);
    assert_eq!(drawn(&mut v, 0).iter().filter(|i| !whole.contains(i)).collect::<Vec<_>>(), ["bg", "c0", "c1", "c2", "c3"]);
    assert!(timing(&v).contains(r#"<a:bldChart bld="category""#));
    let all: Vec<Place> = (0..5).map(|i| (0, i)).collect();
    assert_eq!(v.animate(0, &Op::Build { on: all, by: Build::CategoryPoints }).unwrap().len(), 13);
    assert_eq!(parts(&v)[1..4], ["s0c0", "s1c0", "s2c0"]);
    let all: Vec<Place> = (0..13).map(|i| (0, i)).collect();
    assert_eq!(v.animate(0, &Op::Build { on: all, by: Build::Whole }).unwrap(), [(0, 0)]);
    assert!(timing(&v).contains("bldAsOne") && !timing(&v).contains("graphicEl"));
    assert_eq!(drawn(&mut v, 0), whole);
    // Every kind that can be made has parts.
    for kind in [ChartKind::Bar, ChartKind::Line, ChartKind::Area, ChartKind::Pie, ChartKind::Doughnut, ChartKind::Scatter] {
        for by in [Build::Series, Build::Category, Build::SeriesPoints] {
            let mut v = SlidesView::blank();
            let id = v.insert_chart(kind, ChartGrouping::Standard);
            add(&mut v, id, Start::Click);
            let whole = placed(&mut v, 0);
            let count = v.animate(0, &Op::Build { on: vec![(0, 0)], by }).unwrap().len();
            let there = drawn(&mut v, 0);
            // Each where it was, whatever group it's in now.
            // Lines and areas are cut up into points.
            if by == Build::Series || !matches!(kind, ChartKind::Area | ChartKind::Line) {
                assert_eq!(placed(&mut v, 0), whole, "{kind:?} {by:?}");
            }
            // A line starts at its first point, which isn't drawn alone.
            let missing: Vec<String> = parts(&v).into_iter().filter(|p| !there.contains(p)).collect();
            let first = |p: &String| matches!(kind, ChartKind::Area | ChartKind::Line) && (p == "c0" || p.ends_with("c0"));
            assert!(count > 1 && missing.iter().all(first), "{kind:?} {by:?} {missing:?} {there:?}");
        }
    }
}

#[test]
fn a_chart_built_by_its_parts_goes_with_its_data() {
    use office_core::formats::pptx::chart_table::ChartTable;
    use office_core::model::{ChartEdit, ChartField, ChartGrouping, ChartKind};
    let mut v = SlidesView::blank();
    let id = v.insert_chart(ChartKind::Column, ChartGrouping::Standard);
    add(&mut v, id, Start::Click);
    let places = v.animate(0, &Op::Build { on: vec![(0, 0)], by: Build::CategoryPoints }).unwrap();
    let last = places[places.len() - 1];
    let slow = Op::Set { on: vec![last], start: None, delay_ms: Some(700), duration_ms: None, repeat: None, sound: None, path: None };
    v.animate(0, &slow).unwrap();
    let parts = |v: &SlidesView| v.animations(0)[0].effects.iter().map(|e| e.part.clone().unwrap_or_default()).collect::<Vec<_>>();
    let mut t = ChartTable::sample(ChartKind::Column, ChartGrouping::Standard);
    let set = |v: &mut SlidesView, t: &ChartTable| {
        let value = serde_json::to_string(t).unwrap();
        assert!(v.edit_chart(id, ChartEdit { field: ChartField::Table, series: 0, point: 0, value }));
    };
    t.series.pop();
    t.categories.push("More".into());
    t.series.iter_mut().for_each(|s| s.values.push(Some(1.0)));
    set(&mut v, &t);
    assert_eq!(parts(&v), ["bg", "s0c0", "s1c0", "s0c1", "s1c1", "s0c2", "s1c2", "s0c3", "s1c3", "s0c4", "s1c4"]);
    assert_eq!(parts(&reopen(&mut v)).len(), 11);
    // It's one step to undo, and what was set for a part is back too.
    assert!(v.undo());
    assert_eq!(parts(&v).len(), 13);
    assert_eq!(v.animations(0)[0].effects[12].delay_ms, 700);
}

/// What's drawn of a slide, each with where it is on it.
fn placed(v: &mut SlidesView, slide: usize) -> Vec<String> {
    let mut host = FixedMeasurer::default();
    let items = serde_json::to_value(v.paint(&mut host, slide).items).unwrap();
    fn walk(v: &serde_json::Value, x: f64, y: f64, out: &mut Vec<String>) {
        for item in v.as_array().unwrap() {
            let n = |k: &str| item[k].as_f64().unwrap_or(0.0);
            if let Some(items) = item.get("items") {
                walk(items, x + n("x"), y + n("y"), out);
                continue;
            }
            let mut item = item.clone();
            for (k, by) in [("x", x), ("y", y), ("x1", x), ("x2", x), ("y1", y), ("y2", y)] {
                if let Some(at) = item[k].as_f64() {
                    item[k] = ((at + by).round() as i64).into();
                }
            }
            out.push(item.to_string());
        }
    }
    let mut out = Vec::new();
    walk(&items, 0.0, 0.0, &mut out);
    out.sort();
    out
}

#[test]
fn a_diagram_comes_in_by_its_shapes() {
    let bytes: &[u8] = include_bytes!("../../office-core/src/formats/test_data/poi-SmartArt.pptx");
    let mut v = SlidesView::open(bytes).unwrap();
    let id = v.slides()[0].frames.iter().find(|f| matches!(f.content, office_core::model::FrameContent::Raw { .. })).unwrap().id;
    let whole = placed(&mut v, 0);
    add(&mut v, id, Start::Click);
    let places = v.animate(0, &Op::Build { on: vec![(0, 0)], by: Build::Each }).unwrap();
    assert!(places.len() > 2);
    assert_eq!(placed(&mut v, 0), whole);
    let ids: Vec<_> = v.animations(0)[0].effects.iter().map(|e| e.part.clone().unwrap()).collect();
    let there = drawn(&mut v, 0);
    assert!(ids.iter().all(|id| there.contains(id)), "{ids:?} {there:?}");
    // By level, they come together, and still do when that starts otherwise.
    let places = v.animate(0, &Op::Build { on: places, by: Build::Level }).unwrap();
    let starts = |v: &SlidesView| v.animations(0)[0].effects.iter().map(|e| e.start).collect::<Vec<_>>();
    assert_eq!(starts(&v)[..2], [Start::Click, Start::With]);
    let op = serde_json::json!({ "do": "set", "on": places, "start": "after" });
    v.animate(0, &serde_json::from_value(op).unwrap()).unwrap();
    assert_eq!(starts(&v)[..2], [Start::After, Start::With]);
    assert!(timing(&reopen(&mut v)).contains(r#"<a:bldDgm bld="one"#));
}

/// Each effect's node, and those that what follows it waits for.
fn waits(markup: &str) -> Vec<(String, Vec<String>)> {
    fn walk(el: &Element, out: &mut Vec<(String, Vec<String>)>) {
        if el.is(P, "cTn") && el.attr("presetClass").is_some() {
            out.push((el.attr("id").unwrap().into(), Vec::new()));
        }
        if el.is(P, "tn") {
            out.last_mut().unwrap().1.push(el.attr("val").unwrap().into());
        }
        el.elements().for_each(|e| walk(e, out));
    }
    let mut out = Vec::new();
    walk(&office_core::xml::parse_element(markup).unwrap(), &mut out);
    out
}

#[test]
fn what_follows_an_effect_stays_with_its_own_in_copies_and_merges() {
    use office_core::model::{ChartGrouping, ChartKind};
    let own = |markup: &str, count: usize| {
        let all = waits(markup);
        assert_eq!(all.len(), count);
        assert!(all.iter().all(|(id, on)| on.iter().all(|o| o == id)), "{all:?}");
        all.iter().map(|(_, on)| on.len()).collect::<Vec<_>>()
    };
    let mut v = SlidesView::blank();
    let id = v.insert_chart(ChartKind::Column, ChartGrouping::Standard);
    add_marked(&mut v, id, "", &hides(false));
    v.animate(0, &heard(&[(0, 0)], Sound::Stop)).unwrap();
    v.animate(0, &Op::Build { on: vec![(0, 0)], by: Build::Series }).unwrap();
    assert_eq!(own(&timing(&v), 4), [2; 4]);
    v.select_frames(vec![id]);
    v.duplicate_frames();
    assert_eq!(own(&timing(&v), 8), [2; 8]);
    // One moves the other's along, who changed something else.
    let mut room = room(|v| {
        add_marked(v, 2, "", &hides(false));
        v.animate(0, &heard(&[(0, 0)], Sound::Stop)).unwrap();
    });
    let [a, b] = room.views.as_mut_slice() else { panic!() };
    a.animate(0, &Op::Add { frame: 3, paragraphs: false, markup: fade("entr", 500), start: Start::Click, trigger: None, at: Some(0) })
        .unwrap();
    add(b, 4, Start::With);
    assert_eq!(agree(&mut room).len(), 3);
    assert!(room.views.iter().all(|v| v.collab_lost() == serde_json::json!([])));
    room.views.iter().for_each(|v| assert_eq!(own(&timing(v), 3).iter().sum::<usize>(), 2));
}

/// What's in the last slide's part, in order.
fn last_slide(bytes: &[u8]) -> Vec<String> {
    let v = SlidesView::open(bytes).unwrap();
    let part = v.slides().last().unwrap().part.clone().unwrap();
    Package::read(bytes).unwrap().xml(&part).unwrap().root.elements().map(|e| e.local.to_string()).collect()
}

/// A deck with a slide made here that has a transition and an animation before it's ever saved.
fn new_and_animated() -> SlidesView {
    let mut v = SlidesView::blank();
    v.add_slide(1, None);
    let at = v.slides().len() - 1;
    v.set_active(at);
    let frame = v.insert_shape("rect", false, [false; 2]);
    let fade = crate::Transition { kind: "fade".into(), direction: None, duration_ms: Some(700), on_click: true, after_ms: None };
    v.set_transition(&[at], Some(fade));
    v.animate(at, &Op::Add { frame, paragraphs: false, markup: self::fade("entr", 500), start: Start::Click, trigger: None, at: None })
        .unwrap();
    v
}

#[test]
fn a_new_slides_content_comes_before_its_transition_and_animations() {
    let bytes = new_and_animated().save().unwrap();
    let order = ["cSld", "AlternateContent", "timing"];
    assert_eq!(last_slide(&bytes), order);

    // A file Writan saved the other way round is right again once it's saved.
    let mut pkg = Package::read(&bytes).unwrap();
    let part = SlidesView::open(&bytes).unwrap().slides().last().unwrap().part.clone().unwrap();
    let mut slide = pkg.xml(&part).unwrap();
    slide.root.children.rotate_left(1);
    let kind = pkg.content_type(&part).unwrap().to_string();
    pkg.put_xml(&part, &slide, &kind);
    let old = pkg.to_bytes().unwrap();
    assert_ne!(last_slide(&old), order);
    let mut old = SlidesView::open(&old).unwrap();
    assert_eq!(last_slide(&old.save().unwrap()), order);

    // An edit to it after that comes back after a crash.
    for mut v in [new_and_animated(), old] {
        let saved = v.save().unwrap();
        v.recovery_start();
        let at = v.slides().len() - 1;
        let push = crate::Transition { kind: "push".into(), direction: None, duration_ms: Some(900), on_click: true, after_ms: None };
        v.set_transition(&[at], Some(push.clone()));
        let JournalTake::Delta(op) = v.recovery_take() else { panic!("no edits kept") };
        let mut back = SlidesView::open(&saved).unwrap();
        assert!(back.recovery_apply(&op));
        assert_eq!(crate::transition(&back.slides()[at]), Some(push));
        assert_eq!(last_slide(&back.save().unwrap()), order);
    }
}

#[test]
#[ignore = "needs dotnet"]
fn presentations_fit_offices_formats() {
    office_engine::testing::fits_office("deck.pptx", &new_and_animated().save().unwrap());
}
