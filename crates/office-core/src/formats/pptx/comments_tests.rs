use std::slice::from_ref;

use super::*;
use crate::drawing::Xfrm;
use crate::model::{Body, Document, Kind, Origin, Paragraph};
use crate::xml::parse_element;
use crate::Compiler;

const NS: &str = r#"xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main""#;
/// As PowerPoint writes them: a resolved one on a shape with an answer, and one on a word. The reaction is made up
/// after Microsoft's schema; the id of its extension isn't from a file.
const NEWER: &str = r##"<p188:cmLst xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships" xmlns:p188="http://schemas.microsoft.com/office/powerpoint/2018/8/main"><p188:cm id="{58E48DB1-C255-42C5-833E-26BE17624FE5}" authorId="{720ED06B-9B19-35B8-20A1-29290B871DB7}" status="resolved" created="2026-08-21T16:22:22.914"><ac:deMkLst xmlns:ac="http://schemas.microsoft.com/office/drawing/2013/main/command"><pc:docMk xmlns:pc="http://schemas.microsoft.com/office/powerpoint/2013/main/command"/><pc:sldMk xmlns:pc="http://schemas.microsoft.com/office/powerpoint/2013/main/command" cId="109857222" sldId="256"/><ac:spMk id="2" creationId="{00000000-0000-0000-0000-000000000000}"/></ac:deMkLst><p188:replyLst><p188:reply id="{A7499343-5459-44E1-B54D-4071EFDBBD66}" authorId="{720ED06B-9B19-35B8-20A1-29290B871DB7}" created="2026-08-21T16:22:39.274"><p188:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-GB"/><a:t>Nice and big</a:t></a:r></a:p></p188:txBody></p188:reply></p188:replyLst><p188:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-GB"/><a:t>Make this colorful</a:t></a:r></a:p></p188:txBody><p188:extLst><p:ext xmlns:p="http://schemas.openxmlformats.org/presentationml/2006/main" uri="{57CB4572-C831-44C2-8A1C-0ADB6CCDFE69}"><p223:reactions xmlns:p223="http://schemas.microsoft.com/office/powerpoint/2022/03/main"><p223:rxn type="👍"/></p223:reactions></p:ext></p188:extLst></p188:cm><p188:cm id="{8F3CEB8C-E68C-084F-8002-53BA267FBCD2}" authorId="{720ED06B-9B19-35B8-20A1-29290B871DB7}" created="2026-08-22T23:01:55.033"><ac:txMkLst xmlns:ac="http://schemas.microsoft.com/office/drawing/2013/main/command"><pc:docMk xmlns:pc="http://schemas.microsoft.com/office/powerpoint/2013/main/command"/><pc:sldMk xmlns:pc="http://schemas.microsoft.com/office/powerpoint/2013/main/command" cId="109857222" sldId="256"/><ac:spMk id="2" creationId="{00000000-0000-0000-0000-000000000000}"/><ac:txMk cp="6" len="5"><ac:context len="12" hash="209311747"/></ac:txMk></ac:txMkLst><p188:pos x="1867930" y="485089"/><p188:txBody><a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr lang="en-US"/><a:t>Which one?</a:t></a:r></a:p></p188:txBody></p188:cm></p188:cmLst>"##;
const PEOPLE: &str = r#"<p188:authorLst xmlns:p188="http://schemas.microsoft.com/office/powerpoint/2018/8/main"><p188:author id="{720ED06B-9B19-35B8-20A1-29290B871DB7}" name="Ana Lee" initials="AL" userId="S::ana@example.com::1" providerId="AD"/></p188:authorLst>"#;

/// A deck of slides with one text box each.
fn deck(texts: &[&str]) -> Document {
    let mut doc = Document::new(Kind::Slides);
    let at = Xfrm { width: Emu(914_400), height: Emu(914_400), ..Default::default() };
    let slide = |t: &&str| Slide { frames: vec![Frame::text_box(2, at.clone(), vec![Paragraph::text(*t)])], ..Default::default() };
    doc.body = Body::Slides { size: Default::default(), slides: texts.iter().map(slide).collect() };
    doc
}

fn save(doc: &Document) -> Vec<u8> {
    Compiler::new().write(doc, Kind::Slides).unwrap()
}

fn open(bytes: &[u8]) -> Document {
    Compiler::new().read(bytes, Some("deck.pptx")).unwrap()
}

fn slides(doc: &mut Document) -> &mut Vec<Slide> {
    let Body::Slides { slides, .. } = &mut doc.body else { panic!() };
    slides
}

fn change(slide: &mut Slide, f: impl FnOnce(&mut Vec<Element>)) {
    let mut comments: Vec<Element> = list(slide).cloned().collect();
    f(&mut comments);
    let mut root = slide.origin.get().unwrap().clone();
    put_list(&mut root, comments);
    slide.origin = Origin::new(root);
}

fn newer_deck() -> Vec<u8> {
    let mut pkg = Package::read(&save(&deck(&["Hello world", "Two"]))).unwrap();
    pkg.put("ppt/comments/modernComment_100_0.xml", NEWER.into(), COMMENTS_TYPE);
    pkg.put("ppt/authors.xml", PEOPLE.into(), AUTHORS_TYPE);
    pkg.relate("ppt/presentation.xml", kind::AUTHORS, "ppt/authors.xml").unwrap();
    let mut rels = pkg.rels("ppt/slides/slide1.xml").unwrap();
    let rel_type = COMMENTS_REL.to_string();
    rels.add_as(Relationship { id: "rId9".into(), rel_type, target: "../comments/modernComment_100_0.xml".into(), external: false });
    pkg.put_rels("ppt/slides/slide1.xml", &rels);
    let mut xml = pkg.xml("ppt/slides/slide1.xml").unwrap();
    name_part(&mut xml.root, Some("rId9"));
    pkg.replace("ppt/slides/slide1.xml", xml.to_bytes()).unwrap();
    pkg.to_bytes().unwrap()
}

fn older_deck() -> Vec<u8> {
    let mut pkg = Package::read(&save(&deck(&["One", "Two"]))).unwrap();
    let info = |inside: &str| {
        format!(
            r#"<p:extLst><p:ext uri="{THREAD_EXT}"><p15:threadingInfo xmlns:p15="http://schemas.microsoft.com/office/powerpoint/2012/main" timeZoneBias="300">{inside}</p15:threadingInfo></p:ext></p:extLst>"#
        )
    };
    let list = format!(
        r#"<p:cmLst {NS}><p:cm authorId="0" dt="2007-10-23T09:14:49.723" idx="1"><p:pos x="3472" y="1558"/><p:text>first</p:text></p:cm><p:cm authorId="1" dt="2016-12-31T21:30:00.000" idx="4"><p:pos x="10" y="10"/><p:text>late</p:text>{}</p:cm><p:cm authorId="0" dt="2016-12-31T22:00:00.000" idx="2"><p:pos x="10" y="10"/><p:text>answer</p:text>{}</p:cm></p:cmLst>"#,
        info(""),
        info(r#"<p15:parentCm authorId="1" idx="4"/>"#),
    );
    let people = format!(
        r#"<p:cmAuthorLst {NS}><p:cmAuthor id="0" name="Ana Lee" initials="AL" lastIdx="2" clrIdx="0"/><p:cmAuthor id="1" name="Bo" initials="B" lastIdx="7" clrIdx="1"/></p:cmAuthorLst>"#
    );
    pkg.put("ppt/comments/comment1.xml", list.into_bytes(), OLD_COMMENTS_TYPE);
    pkg.put("ppt/commentAuthors.xml", people.into_bytes(), OLD_AUTHORS_TYPE);
    pkg.relate("ppt/presentation.xml", "commentAuthors", "ppt/commentAuthors.xml").unwrap();
    pkg.relate("ppt/slides/slide1.xml", kind::COMMENTS, "ppt/comments/comment1.xml").unwrap();
    pkg.to_bytes().unwrap()
}

fn text_of(pkg: &Package, part: &str) -> String {
    String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap()
}

/// Who said what, answers after what they answer.
fn told(slide: &Slide) -> Vec<String> {
    list(slide)
        .map(|c| std::iter::once(c).chain(replies(c)).map(|p| format!("{}: {}", author(p), said(p))).collect::<Vec<_>>().join(" / "))
        .collect()
}

#[test]
fn newer_comments_read_and_stay_as_they_are() {
    let bytes = newer_deck();
    let mut doc = open(&bytes);
    let first = &slides(&mut doc)[0];
    assert_eq!(told(first), ["Ana Lee: Make this colorful / Ana Lee: Nice and big", "Ana Lee: Which one?"]);
    let all: Vec<&Element> = list(first).collect();
    assert!(resolved(all[0]) && !resolved(all[1]));
    assert_eq!(anchor(all[0]), Anchor { frame: Some(2), text: None });
    assert_eq!(anchor(all[1]), Anchor { frame: Some(2), text: Some((6, 5)) });
    assert_eq!(date(all[0]), "2026-08-21T16:22:22.914Z");
    // Another slide's edit leaves the part alone, and one of this slide's too.
    slides(&mut doc)[1].name = Some("Renamed".into());
    slides(&mut doc)[0].name = Some("Renamed".into());
    let saved = Package::read(&save(&doc)).unwrap();
    assert_eq!(text_of(&saved, "ppt/comments/modernComment_100_0.xml"), NEWER);
    assert_eq!(text_of(&saved, "ppt/authors.xml"), PEOPLE);
    let slide = text_of(&saved, "ppt/slides/slide1.xml");
    assert!(!slide.contains("cmLst") && slide.contains(r#"r:id="rId9""#), "{slide}");
}

#[test]
fn a_change_to_one_newer_comment_keeps_what_the_others_say() {
    let mut doc = open(&newer_deck());
    change(&mut slides(&mut doc)[0], |all| {
        reply(&mut all[1], "{AAAAAAAA-0000-4000-8000-000000000001}", "Cy Twombly", "2026-12-01T10:00:00.000Z", "This\none & that");
        set_resolved(&mut all[0], false);
    });
    let saved = Package::read(&save(&doc)).unwrap();
    let xml = text_of(&saved, "ppt/comments/modernComment_100_0.xml");
    assert!(xml.contains("p223:rxn") && !xml.contains("by=") && !xml.contains("initials="), "{xml}");
    assert!(xml.contains(r#"<ac:context len="12" hash="209311747"/>"#), "{xml}");
    assert!(xml.contains(r#"cId="0" sldId="256""#), "{xml}");
    assert!(!xml.contains("resolved"), "{xml}");
    let people = text_of(&saved, "ppt/authors.xml");
    assert!(people.contains(r#"name="Cy Twombly" initials="CT" userId="Cy Twombly" providerId="None""#), "{people}");
    let mut again = open(&saved.to_bytes().unwrap());
    let first = &slides(&mut again)[0];
    assert_eq!(told(first)[1], "Ana Lee: Which one? / Cy Twombly: This\none & that");
    // The schema's order: the anchor, the place, the answers and the text.
    let order: Vec<&str> = list(first).nth(1).unwrap().elements().map(|e| e.local.as_str()).collect();
    assert_eq!(order, ["txMkLst", "pos", "replyLst", "txBody"]);
}

#[test]
fn a_first_comment_makes_its_parts_and_the_last_one_takes_them_along() {
    let mut doc = open(&save(&deck(&["One", "Two"])));
    let on = on_shape(&slides(&mut doc)[1].frames, 2, Some((0, 3))).unwrap();
    let new = new("{BBBBBBBB-0000-4000-8000-000000000001}", "Ana Lee", "2026-12-01T10:00:00.000", "Hm", on);
    change(&mut slides(&mut doc)[1], |all| all.push(new));
    let bytes = save(&doc);
    let saved = Package::read(&bytes).unwrap();
    let part = "ppt/comments/modernComment_101_0.xml";
    let xml = text_of(&saved, part);
    assert!(xml.contains(r#"<pc:sldMk cId="0" sldId="257" "#) && xml.contains(r#"<ac:txMk cp="0" len="3"/>"#), "{xml}");
    assert_eq!(saved.content_type(part), Some(COMMENTS_TYPE));
    let rels = saved.rels("ppt/slides/slide2.xml").unwrap();
    let rel = rels.0.iter().find(|r| r.rel_type == COMMENTS_REL).unwrap();
    assert!(text_of(&saved, "ppt/slides/slide2.xml").contains(&format!(r#"r:id="{}""#, rel.id)));
    assert!(saved.rels("ppt/presentation.xml").unwrap().0.iter().any(|r| r.rel_type.ends_with("2018/10/relationships/authors")));

    let mut doc = open(&bytes);
    assert_eq!(told(&slides(&mut doc)[1]), ["Ana Lee: Hm"]);
    change(&mut slides(&mut doc)[1], Vec::clear);
    let saved = Package::read(&save(&doc)).unwrap();
    assert!(!saved.has(part) && !text_of(&saved, "ppt/slides/slide2.xml").contains("commentRel"));
    assert!(saved.rels("ppt/slides/slide2.xml").unwrap().first(kind::COMMENTS).is_none());
    // A deleted slide's go with it.
    let mut doc = open(&bytes);
    slides(&mut doc).remove(1);
    assert!(!Package::read(&save(&doc)).unwrap().has(part));
}

#[test]
fn older_comments_stay_the_older_kind() {
    let mut doc = open(&older_deck());
    let first = &slides(&mut doc)[0];
    assert_eq!(told(first), ["Ana Lee: first", "Bo: late / Ana Lee: answer"]);
    let all: Vec<&Element> = list(first).collect();
    // One doesn't say where it was written, and the other was five hours behind.
    assert_eq!((date(all[0]).as_str(), date(all[1]).as_str()), ("2007-10-23T09:14:49.723", "2017-01-01T02:30:00.000Z"));
    assert_eq!(place(all[0]), Some((Emu(5_511_800), Emu(2_473_325))));
    change(&mut slides(&mut doc)[0], |all| {
        reply(&mut all[0], "{AAAAAAAA-0000-4000-8000-000000000001}", "Bo", "2026-12-01T10:00:00.000", "ok");
        say(&mut all[1], "later");
    });
    let added = new("{BBBBBBBB-0000-4000-8000-000000000001}", "Cy", "2026-12-01T10:00:00.000", "new", on_slide());
    change(&mut slides(&mut doc)[1], |all| all.push(added));
    let bytes = save(&doc);
    let saved = Package::read(&bytes).unwrap();
    assert!(!saved.part_names().any(|p| p.contains("modernComment") || p.ends_with("/authors.xml")));
    let xml = text_of(&saved, "ppt/comments/comment1.xml");
    let was = r#"<p:cm authorId="0" dt="2007-10-23T09:14:49.723" idx="1"><p:pos x="3472" y="1558"/><p:text>first</p:text></p:cm>"#;
    assert!(xml.contains(was), "{xml}");
    let answer = r#"<p:cm authorId="1" dt="2026-12-01T10:00:00.000" idx="8"><p:pos x="3472" y="1558"/><p:text>ok</p:text><p:extLst><p:ext uri="{C676402C-5697-4E1C-873F-D02D1690AC5C}"><p15:threadingInfo timeZoneBias="0" xmlns:p15="http://schemas.microsoft.com/office/powerpoint/2012/main"><p15:parentCm authorId="0" idx="1"/>"#;
    assert!(xml.contains(answer), "{xml}");
    assert!(xml.contains(r#"<p15:parentCm authorId="1" idx="4"/>"#), "{xml}");
    let people = text_of(&saved, "ppt/commentAuthors.xml");
    assert!(
        people.contains(r#"name="Bo" initials="B" lastIdx="8""#) && people.contains(r#"id="2" name="Cy" initials="C" lastIdx="1""#),
        "{people}"
    );
    let mut again = open(&bytes);
    assert_eq!(told(&slides(&mut again)[0]), ["Ana Lee: first / Bo: ok", "Bo: later / Ana Lee: answer"]);
    assert_eq!(told(&slides(&mut again)[1]), ["Cy: new"]);
}

#[test]
fn resolving_an_older_comment_makes_them_all_the_newer_kind() {
    let mut doc = open(&older_deck());
    change(&mut slides(&mut doc)[0], |all| set_resolved(&mut all[0], true));
    let bytes = save(&doc);
    let saved = Package::read(&bytes).unwrap();
    assert!(!saved.has("ppt/comments/comment1.xml") && !saved.has("ppt/commentAuthors.xml"));
    assert!(saved.rels("ppt/presentation.xml").unwrap().first("commentAuthors").is_none());
    let mut again = open(&bytes);
    let first = &slides(&mut again)[0];
    assert_eq!(told(first), ["Ana Lee: first", "Bo: late / Ana Lee: answer"]);
    assert_eq!(list(first).map(resolved).collect::<Vec<_>>(), [true, false]);
    assert_eq!(list(first).map(date).last().unwrap(), "2017-01-01T02:30:00.000Z");
}

#[test]
fn times_move_over_days_months_and_leap_years() {
    let at = |t: &str, by| later(t, by).unwrap();
    assert_eq!(at("2024-02-28T23:30:00.5", 60), "2024-02-29T00:30:00.5");
    assert_eq!(at("2023-02-28T23:30:00", 60), "2023-03-01T00:30:00");
    assert_eq!(at("2024-03-01T00:10:00", -20), "2024-02-29T23:50:00");
    assert_eq!(at("2026-01-01T00:00:00", -1), "2025-12-31T23:59:00");
    assert_eq!(later("soon", 5), None);
}

#[test]
fn a_comment_follows_its_words() {
    let units = |s: &str| s.encode_utf16().collect::<Vec<u16>>();
    let words = |was: &str, on: (u32, u32), now: &str| {
        let (at, len) = moved(on, &units(was), &units(now));
        String::from_utf16(&units(now)[at as usize..(at + len) as usize]).unwrap()
    };
    let was = "Hello big world";
    for (now, on) in [
        ("Oh, Hello big world", "big"),
        ("Hello big, wide world", "big"),
        ("Hello bigger world", "big"),
        ("Hello very big world", "big"),
        ("Hello small world", "small"),
        ("Hello world", ""),
        ("", ""),
        (was, "big"),
    ] {
        assert_eq!(words(was, (6, 3), now), on, "{now}");
    }
    assert_eq!((words("ab", (0, 2), "abc").as_str(), words("ab", (0, 2), "xab").as_str()), ("ab", "ab"));
}

#[test]
fn two_changes_to_a_slides_comments_both_count() {
    let cm = |n: u8, text: &str| new(&format!("{{{n}}}"), "Ana", "2026-12-01T10:00:00", text, on_slide());
    let slide = |all: Vec<Element>| {
        let mut root = parse_element(&format!("<p:sld {NS}/>")).unwrap();
        put_list(&mut root, all);
        Slide { origin: Origin::new(root), ..Default::default() }
    };
    let answered = |mut c: Element, n: u8| {
        reply(&mut c, &format!("{{r{n}}}"), "Bo", "2026-12-01T11:00:00", &format!("answer {n}"));
        c
    };
    let both = |was: &[Element], now: &[Element], live: &[Element]| {
        told(&slide(merged(&slide(was.to_vec()), &slide(now.to_vec()), &slide(live.to_vec()), &[])))
    };
    let (one, two) = (cm(1, "one"), cm(2, "two"));
    assert_eq!(both(&[], from_ref(&one), from_ref(&two)), ["Ana: two", "Ana: one"]);
    let was = [one.clone()];
    // Two answers, an answer to a deleted one, and a delete of one that's been answered.
    let (a, b) = (answered(one.clone(), 1), answered(one.clone(), 2));
    assert_eq!(both(&was, from_ref(&b), from_ref(&a)), ["Ana: one / Bo: answer 1 / Bo: answer 2"]);
    assert_eq!(both(&was, from_ref(&b), &[]), ["Ana: one / Bo: answer 2"]);
    assert_eq!(both(&was, &[], from_ref(&a)), ["Ana: one / Bo: answer 1"]);
    assert_eq!(both(&was, &[], &was), Vec::<String>::new());
    // Edited and resolved at once.
    let (mut edited, mut done) = (one.clone(), a.clone());
    say(&mut edited, "uno");
    set_resolved(&mut done, true);
    let out = merged(&slide(was.to_vec()), &slide(vec![edited]), &slide(vec![done]), &[]);
    assert!(resolved(&out[0]) && said(&out[0]) == "uno" && replies(&out[0]).count() == 1);
}
