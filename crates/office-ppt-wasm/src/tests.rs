//! From files written for these tests (tests/stress/samples/make-legacy-ppt.py).

use std::collections::HashMap;
use std::io::{Cursor, Read};

use super::*;

const LEGACY: &[u8] = include_bytes!("../../../tests/stress/samples/legacy.ppt");
const NO_SLIDES: &[u8] = include_bytes!("../../../tests/stress/samples/legacy-no-slides.ppt");
const DESIGN: &[u8] = include_bytes!("../../../tests/stress/samples/legacy-design.ppt");

/// The parts of a converted file.
struct Parts(HashMap<String, String>);

impl Parts {
    fn of(ppt: &[u8]) -> Parts {
        let mut zip = zip::ZipArchive::new(Cursor::new(convert_ppt_bytes(ppt.to_vec()).unwrap())).unwrap();
        let count = zip.len();
        let read = |i: usize| {
            let mut part = zip.by_index(i).unwrap();
            let mut data = Vec::new();
            part.read_to_end(&mut data).unwrap();
            (part.name().to_string(), String::from_utf8_lossy(&data).into_owned())
        };
        Parts((0..count).map(read).collect())
    }

    fn slide(&self, n: usize) -> &str {
        &self.0[&format!("ppt/slides/slide{n}.xml")]
    }

    /// The part `from` is related to by a relationship of this kind.
    fn related(&self, from: &str, kind: &str) -> &str {
        let (folder, file) = from.rsplit_once('/').unwrap();
        let rels = &self.0[&format!("{folder}/_rels/{file}.rels")];
        let target = rels.split("<Relationship ").find(|r| r.contains(&format!("/{kind}\""))).unwrap().split("Target=\"").nth(1).unwrap();
        self.0.get_key_value(&format!("ppt/{}", target.split('"').next().unwrap().trim_start_matches("../"))).unwrap().0
    }
}

/// The shape, picture or group with `text` in it, as far as its end.
fn around<'a>(xml: &'a str, tag: &str, text: &str) -> &'a str {
    let at = xml.find(text).unwrap_or_else(|| panic!("{text:?} is missing from {xml}"));
    let from = xml[..at].rfind(&format!("<{tag}>")).unwrap();
    &xml[from..from + xml[from..].find(&format!("</{tag}>")).unwrap()]
}

fn assert_has(xml: &str, wanted: &[&str]) {
    for w in wanted {
        assert!(xml.contains(w), "{w:?} is missing from {xml}");
    }
}

#[test]
fn a_file_with_no_slides_or_a_password_is_refused() {
    assert!(convert_ppt_bytes(NO_SLIDES.to_vec()).unwrap_err().contains("PowerPoint 95"));
    assert!(convert_ppt_bytes(b"not a compound file".to_vec()).is_err());
    let mut locked = DESIGN.to_vec();
    let token = [0x5F, 0xC0, 0x91, 0xE3];
    let at = locked.windows(4).position(|w| w == token).unwrap();
    locked[at..at + 4].copy_from_slice(&0xF3D1_C4DFu32.to_le_bytes());
    assert!(convert_ppt_bytes(locked).unwrap_err().contains("password"));
}

/// The second slide's title is empty and has no shape, and the body's shape names the text after it.
#[test]
fn text_is_kept_whatever_shows_it() {
    let parts = Parts::of(LEGACY);
    assert_has(parts.slide(1), &["Quarterly results", "Sales rose in the north"]);
    assert_has(parts.slide(2), &["The plan for next year", "Hire two people"]);
}

#[test]
fn slides_are_the_newest_ones_on_their_own_masters() {
    let parts = Parts::of(DESIGN);
    assert!(!parts.0.values().any(|p| p.contains("before the last edit")));
    assert!(parts.0["ppt/presentation.xml"].contains("<p:sldSz cx=\"9144000\" cy=\"6858000\"/>"));

    // The title slide is on a layout with the title master's background and band, and not the main one's line.
    let layout = &parts.0[parts.related("ppt/slides/slide1.xml", "slideLayout")];
    assert_has(layout, &["type=\"title\"", "showMasterSp=\"0\"", "<a:srgbClr val=\"1F3864\"/>", "type=\"ctrTitle\"", "type=\"subTitle\""]);
    let master = parts.related(parts.related("ppt/slides/slide2.xml", "slideLayout"), "slideMaster");
    assert_has(&parts.0[master], &["<a:gradFill", "<a:lin ang=\"5400000\"", "<a:buChar char=\"•\"/>", "<p:cxnSp>"]);

    // Its own colors, on a copy of that master.
    let other = parts.related(parts.related("ppt/slides/slide3.xml", "slideLayout"), "slideMaster");
    assert_ne!(master, other);
    assert!(parts.0[parts.related(other, "theme")].contains("<a:accent1><a:srgbClr val=\"FFE699\"/>"));
    assert_has(parts.slide(3), &["show=\"0\""]);
    assert!(!parts.slide(2).contains("show=\"0\""));

    // Footers are the master's, with what they stand for filled in.
    assert_has(parts.slide(2), &["type=\"ftr\"", "Quarterly review", "type=\"slidenum\"", "<a:t>2</a:t>"]);
    assert_has(&parts.0["ppt/notesSlides/notesSlide1.xml"], &["Thank the team first"]);
}

#[test]
fn shapes_are_where_they_were_and_look_the_same() {
    let parts = Parts::of(DESIGN);
    let slide = parts.slide(2);
    // Turned a quarter, so its box was stored on its side. Mirrored, so the turn is the other way.
    assert_has(
        around(slide, "p:sp", "rightArrow"),
        &["rot=\"16200000\" flipH=\"1\"", "<a:ext cx=\"1905000\" cy=\"635000\"/>", "fmla=\"val 75000\""],
    );
    assert_has(
        around(slide, "p:pic", "Stripes"),
        &[
            "descr=\"Colored stripes\"",
            "<a:srcRect l=\"12500\" t=\"25000\"/>",
            "<a:off x=\"635000\" y=\"4286250\"/><a:ext cx=\"1587500\" cy=\"1587500\"/>",
        ],
    );
    // The text on the picture is a shape over it, with an id of its own.
    let words = around(slide, "p:sp", "North site");
    assert_has(words, &["<a:noFill/>", "<a:off x=\"635000\" y=\"4286250\"/>"]);
    let ids: Vec<&str> = slide.split("<p:cNvPr id=\"").skip(1).map(|s| s.split('"').next().unwrap()).collect();
    assert_eq!(ids.iter().collect::<std::collections::HashSet<_>>().len(), ids.len(), "{ids:?}");
    let group = around(slide, "p:grpSp", "prst=\"ellipse\"");
    assert_has(
        group,
        &[
            "<a:off x=\"5080000\" y=\"4127500\"/><a:ext cx=\"3175000\" cy=\"2063750\"/><a:chOff x=\"0\" y=\"0\"/>",
            "<a:prstDash val=\"dash\"/>",
        ],
    );
    assert_has(
        group,
        &["<a:path w=\"300\" h=\"200\"><a:moveTo><a:pt x=\"0\" y=\"0\"/></a:moveTo><a:lnTo><a:pt x=\"300\" y=\"0\"/>", "<a:close/>"],
    );
    let run = around(slide, "a:r", "<a:t>report");
    assert!(run.contains("<a:hlinkClick r:id="), "{run}");
    assert!(parts.0["ppt/slides/_rels/slide2.xml.rels"].contains("Target=\"https://example.com/a%20report\" TargetMode=\"External\""));
}

#[test]
fn a_table_is_a_table() {
    let parts = Parts::of(DESIGN);
    let table = around(parts.slide(3), "p:graphicFrame", "Results by region");
    assert_eq!((table.matches("<a:gridCol ").count(), table.matches("<a:tr ").count()), (3, 4));
    assert_has(table, &["gridSpan=\"3\"", "hMerge=\"1\"", "<a:lnB w=\"12700\"><a:solidFill><a:srgbClr val=\"7F7F7F\"/>", "South", "1370"]);
    assert_has(around(table, "a:tc", "4%"), &["<a:lnBlToTr w=\"9525\"><a:solidFill><a:srgbClr val=\"C00000\"/>"]);
    assert_eq!(table.matches("<a:lnBlToTr").count(), 1);
}

#[test]
fn text_runs_from_the_right_and_numbers_go_on() {
    let parts = Parts::of(DESIGN);
    assert_has(around(parts.slide(4), "a:p", "مرحبا"), &["algn=\"r\"", "rtl=\"1\""]);
    assert_has(around(parts.slide(4), "a:p", "Build it"), &["<a:buAutoNum type=\"arabicPeriod\" startAt=\"4\"/>"]);
}

/// A damaged or hostile file is read as far as it can be: never a panic, and never without end.
#[test]
fn damaged_files_do_not_panic() {
    for file in [LEGACY, DESIGN] {
        for (i, at) in (0..file.len()).step_by(61).enumerate() {
            let mut bytes = file.to_vec();
            bytes[at] = [0xFF, 0, file[at] ^ 0x10][i % 3];
            let _ = convert_ppt_bytes(bytes);
        }
        for len in (0..file.len()).step_by(997) {
            let _ = convert_ppt_bytes(file[..len].to_vec());
        }
    }
}
