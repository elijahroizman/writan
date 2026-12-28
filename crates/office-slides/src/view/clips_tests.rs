use office_core::opc::Package;
use serde_json::json;

use super::super::tests::{deck, slide_xml};
use super::*;

const PNG: &[u8] = &[0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1];

/// A deck with a video on its first slide, selected.
fn with_clip(video: bool, bytes: Vec<u8>) -> (SlidesView, u32) {
    let mut v = SlidesView::open(&deck(&[&["Title"], &["Next"]])).unwrap();
    let media = v.add_media(if video { "video/mp4" } else { "audio/mpeg" }, bytes);
    let poster = v.add_media("image/png", PNG.to_vec());
    let new = json!({ "video": video, "media": media, "poster": poster, "width": 640, "height": 360, "length": 3166, "name": "clip" });
    let id = v.insert_clip(&serde_json::from_value(new).unwrap()).unwrap();
    (v, id)
}

fn clip(v: &SlidesView, slide: usize, id: u32) -> Clip {
    let s = &v.slides()[slide];
    clip_of(v.doc.package.as_ref(), s.relationship_part(), s, super::super::find_frame(&s.frames, id).unwrap()).unwrap()
}

/// What PowerPoint 16 writes for a video put in and left as it is (Apache POI's EmbeddedVideo.pptx), but for what's
/// each file's own.
const TIMING: &str = r#"<p:timing><p:tnLst><p:par><p:cTn id="1" dur="indefinite" restart="never" nodeType="tmRoot"><p:childTnLst><p:seq concurrent="1" nextAc="seek"><p:cTn id="2" dur="indefinite" nodeType="mainSeq"><p:childTnLst><p:par><p:cTn id="3" fill="hold"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="4" fill="hold"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:par><p:cTn id="5" presetID="1" presetClass="mediacall" presetSubtype="0" fill="hold" nodeType="clickEffect"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:cmd type="call" cmd="playFrom(0.0)"><p:cBhvr><p:cTn id="6" dur="3166" fill="hold"/><p:tgtEl><p:spTgt spid="ID"/></p:tgtEl></p:cBhvr></p:cmd></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn></p:par></p:childTnLst></p:cTn><p:prevCondLst><p:cond evt="onPrev" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:prevCondLst><p:nextCondLst><p:cond evt="onNext" delay="0"><p:tgtEl><p:sldTgt/></p:tgtEl></p:cond></p:nextCondLst></p:seq>"#;
const MEDIA: &str = r#"<p:video><p:cMediaNode vol="80000"><p:cTn id="N" fill="hold" display="0"><p:stCondLst><p:cond delay="indefinite"/></p:stCondLst></p:cTn><p:tgtEl><p:spTgt spid="ID"/></p:tgtEl></p:cMediaNode></p:video>"#;
const TOGGLE: &str = r#"presetID="2" presetClass="mediacall" presetSubtype="0" fill="hold" nodeType="clickEffect"><p:stCondLst><p:cond delay="0"/></p:stCondLst><p:childTnLst><p:cmd type="call" cmd="togglePause">"#;

#[test]
fn a_video_is_written_as_powerpoint_does() {
    let (mut v, id) = with_clip(true, vec![7; 50]);
    let bytes = v.save().unwrap();
    let xml = slide_xml(&bytes, 0);
    for part in [TIMING, &MEDIA.replace("\"N\"", "\"12\""), TOGGLE] {
        let part = part.replace("ID\"", &format!("{id}\"")).replace(&format!("preset{id}"), "presetID");
        assert!(xml.contains(&part), "{part}\nin {xml}");
    }
    let pkg = Package::read(&bytes).unwrap();
    let slide = v.slides()[0].part.clone().unwrap();
    let rels = pkg.rels(&slide).unwrap();
    let kinds: Vec<&str> = rels.0.iter().filter(|r| r.target.ends_with(".mp4")).map(|r| r.rel_type.as_str()).collect();
    assert_eq!(kinds.len(), 2, "{kinds:?}");
    assert!(kinds.contains(&"http://schemas.openxmlformats.org/officeDocument/2006/relationships/video"), "{kinds:?}");
    assert!(kinds.contains(&"http://schemas.microsoft.com/office/2007/relationships/media"), "{kinds:?}");
    assert_eq!(pkg.part_names().filter(|p| p.ends_with(".mp4")).count(), 1);
    let back = SlidesView::open(&bytes).unwrap();
    let there = clip(&back, 0, id);
    assert_eq!((there.video, there.playing), (true, Playing { length: 3166, ..Default::default() }));
    assert_eq!(&*back.media(&there.media.unwrap()).unwrap(), &[7; 50]);
}

#[test]
fn how_it_plays_changes_and_goes_back() {
    let (mut v, id) = with_clip(true, vec![7; 50]);
    let plain = slide_xml(&v.save().unwrap(), 0);
    let how = Playing { auto: true, loops: true, muted: true, length: 3166 };
    assert!(v.play_clip(id, how));
    let xml = slide_xml(&v.save().unwrap(), 0);
    // As in LibreOffice's video-loop-mute.pptx, which PowerPoint wrote.
    assert!(
        xml.contains(r#"<p:cond evt="onBegin" delay="0"><p:tn val="2"/></p:cond>"#) && xml.contains(r#"nodeType="afterEffect""#),
        "{xml}"
    );
    assert!(xml.contains(r#"vol="80000" mute="1""#) && xml.contains(r#"repeatCount="indefinite""#), "{xml}");
    assert_eq!(clip(&v, 0, id).playing, how);
    assert!(v.play_clip(id, Playing { length: 3166, ..Default::default() }));
    assert_eq!(slide_xml(&v.save().unwrap(), 0), plain);
    assert!(v.undo() && v.undo() && v.undo() && !v.can_undo());
    assert!(!slide_xml(&v.save().unwrap(), 0).contains("timing"));
}

#[test]
fn a_copy_plays_too_and_one_thats_gone_leaves_nothing() {
    let (mut v, id) = with_clip(true, vec![7; 50]);
    v.play_clip(id, Playing { loops: true, length: 3166, ..Default::default() });
    v.duplicate_frames();
    let copy = v.selection().frames[0];
    assert_ne!(copy, id);
    assert!(clip(&v, 0, copy).playing.loops);
    let plays = |v: &mut SlidesView, slide| slide_xml(&v.save().unwrap(), slide).matches("playFrom").count();
    assert_eq!(plays(&mut v, 0), 2, "one each");
    v.select_frames(vec![id]);
    let copied = v.copy_frames();
    v.set_active(1);
    assert!(v.paste_frames(&copied));
    let pasted = v.selection().frames[0];
    assert_eq!(&*v.media(&clip(&v, 1, pasted).media.unwrap()).unwrap(), &[7; 50]);
    assert_eq!(plays(&mut v, 1), 1);
    // From a slide that was never saved as well.
    v.add_slide(1, None);
    v.set_active(2);
    assert!(v.paste_frames(&copied));
    let again = v.copy_frames();
    assert!(v.paste_frames(&again));
    let twice = v.selection().frames[0];
    assert!(clip(&v, 2, twice).media.is_some());
    // Another deck gets it too.
    let mut other = SlidesView::open(&deck(&[&["Other"]])).unwrap();
    assert!(other.paste_frames(&copied));
    let there = other.selection().frames[0];
    assert!(clip(&other, 0, there).playing.loops);
    v.set_active(0);
    v.select_frames(vec![id, copy]);
    v.delete_frames();
    let xml = slide_xml(&v.save().unwrap(), 0);
    assert!(!xml.contains("cMediaNode") && !xml.contains("mediacall"), "{xml}");
}

#[test]
fn a_big_video_is_copied_by_name() {
    let (mut v, id) = with_clip(true, vec![7; (16 << 20) + 1]);
    let copied = v.copy_frames();
    assert!(copied.len() < 100_000);
    assert!(v.paste_frames(&copied));
    let pasted = v.selection().frames[0];
    assert_eq!(clip(&v, 0, pasted).media, clip(&v, 0, id).media);
    let mut other = SlidesView::open(&deck(&[&["Other"]])).unwrap();
    assert!(other.paste_frames(&copied));
    let f = other.slides()[0].frames.last().unwrap().clone();
    assert!(is_video(&f).is_none() && matches!(f.content, FrameContent::Picture { .. }));
    assert!(!slide_xml(&other.save().unwrap(), 0).contains("playFrom"));
}

#[test]
fn a_poster_takes_the_place_of_the_old_one_only() {
    let (mut v, id) = with_clip(false, vec![7; 50]);
    let new = v.add_media("image/png", vec![0x89, 0x50, 0x4E, 0x47, 9]);
    assert!(v.set_poster(id, &new));
    let back = SlidesView::open(&v.save().unwrap()).unwrap();
    let there = clip(&back, 0, id);
    assert!(!there.video && there.media.is_some());
    let f = super::super::find_frame(&back.slides()[0].frames, id).unwrap();
    let FrameContent::Picture { image } = &f.content else { panic!() };
    assert_eq!(back.media(&image.media).unwrap().last(), Some(&9));
}

#[test]
fn a_big_video_is_not_logged_but_stored_with_the_whole_file() {
    let take = |v: &mut SlidesView| match v.recovery_take() {
        office_engine::collab::JournalTake::Delta(d) => Some(d),
        _ => None,
    };
    let (mut v, id) = with_clip(true, vec![7; 50]);
    v.recovery_start();
    let big = v.add_media("video/mp4", vec![1; (16 << 20) + 1]);
    let poster = v.add_media("image/png", PNG.to_vec());
    let new = json!({ "video": true, "media": big, "poster": poster, "width": 640, "height": 360, "length": 10, "name": "big" });
    let long = v.insert_clip(&serde_json::from_value(new).unwrap()).unwrap();
    assert!(take(&mut v).is_none());
    // What comes after goes on from that copy, which calls the video something else.
    let mut copy = SlidesView::open(&v.save().unwrap()).unwrap();
    v.recovery_start();
    v.insert_text_box();
    let delta = take(&mut v).unwrap();
    assert!(delta.to_string().len() < 100_000);
    assert!(copy.recovery_apply(&delta));
    let found = clip(&copy, 0, long).media.unwrap();
    assert_eq!(copy.media(&found).unwrap().len(), (16 << 20) + 1);
    assert_eq!(copy.media(&clip(&copy, 0, id).media.unwrap()).unwrap().len(), 50);
    let back = SlidesView::open(&copy.save().unwrap()).unwrap();
    assert!(clip(&back, 0, long).media.is_some());
    // One that's back by undo isn't in a copy made while it was gone.
    v.select_frames(vec![long]);
    v.delete_frames();
    v.recovery_start();
    assert!(v.undo() && take(&mut v).is_none());
}

#[test]
fn a_linked_video_keeps_its_trim() {
    let (mut v, id) = with_clip(true, vec![7; 50]);
    let linked = v.save().unwrap();
    let mut pkg = Package::read(&linked).unwrap();
    let slide = v.slides()[0].part.clone().unwrap();
    let xml = String::from_utf8(pkg.part(&slide).unwrap().to_vec()).unwrap();
    let start = xml.find("<p14:media").unwrap();
    let end = start + xml[start..].find("/>").unwrap();
    let media = xml[start..end].replace("r:embed", "r:link");
    let xml = format!("{}{media}><p14:trim st=\"100\" end=\"200.5\"/></p14:media>{}", &xml[..start], &xml[end + 2..]);
    pkg.replace(&slide, xml.into_bytes()).unwrap();
    let mut v = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
    assert_eq!(clip(&v, 0, id).trim, Some([100.0, 200.5]));
    v.select_frames(vec![id]);
    v.insert_text_box();
    let xml = slide_xml(&v.save().unwrap(), 0);
    assert!(xml.contains("r:link=") && xml.contains(r#"<p14:trim st="100" end="200.5"/>"#), "{xml}");
}

#[test]
fn one_that_waits_for_a_click_does_not_hold_up_another() {
    let (mut v, first) = with_clip(true, vec![7; 50]);
    v.duplicate_frames();
    let second = v.selection().frames[0];
    let by_itself = Playing { auto: true, length: 10, ..Default::default() };
    assert!(v.play_clip(second, by_itself) && v.play_clip(first, by_itself));
    assert!(v.play_clip(first, Playing { length: 10, ..Default::default() }));
    let xml = slide_xml(&v.save().unwrap(), 0);
    assert!(xml.find("afterEffect").unwrap() < xml.find("clickEffect").unwrap(), "{xml}");
}
