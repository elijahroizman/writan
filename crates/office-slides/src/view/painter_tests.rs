//! The format painter: a shape's look on others, text's on other text, and what stays as it was.

use office_core::opc::Package;
use office_engine::pos::{Path, Pos, Selection};

use super::tests::deck;
use super::*;

const SLIDE: &str = "ppt/slides/slide1.xml";

/// A deck with one slide that has these shapes, in the design a new one has.
fn slide(shapes: &str) -> SlidesView {
    let mut pkg = Package::read(&SlidesView::blank().save().unwrap()).unwrap();
    let xml = String::from_utf8(pkg.part(SLIDE).unwrap().to_vec()).unwrap();
    let (from, to) = (xml.find("</p:grpSpPr>").unwrap(), xml.find("</p:spTree>").unwrap());
    let from = from + "</p:grpSpPr>".len();
    let all = format!("{}{shapes}{}", &xml[..from], &xml[to..]);
    let all = all.replacen("<p:sld ", r#"<p:sld xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" "#, 1);
    pkg.replace(SLIDE, all.into_bytes()).unwrap();
    SlidesView::open(&pkg.to_bytes().unwrap()).unwrap()
}

fn sp(id: u32, nv: &str, props: &str, rest: &str) -> String {
    format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="{id}" name="S{id}"/><p:cNvSpPr/><p:nvPr>{nv}</p:nvPr></p:nvSpPr><p:spPr><a:xfrm><a:off x="{id}00000" y="100"/><a:ext cx="900000" cy="900000"/></a:xfrm>{props}</p:spPr>{rest}</p:sp>"#
    )
}

fn body(paras: &str) -> String {
    format!("<p:txBody><a:bodyPr/><a:lstStyle/>{paras}</p:txBody>")
}

/// A saved shape's markup.
fn saved(v: &mut SlidesView, id: u32) -> String {
    let pkg = Package::read(&v.save().unwrap()).unwrap();
    let doc = pkg.xml(SLIDE).unwrap();
    fn find(e: &office_core::xml::Element, id: &str) -> Option<office_core::xml::Element> {
        let own = e.elements().find(|c| c.local.starts_with("nv")).and_then(|nv| nv.child_local("cNvPr"));
        if own.is_some_and(|c| c.attr("id") == Some(id)) {
            return Some(e.clone());
        }
        e.elements().find_map(|c| find(c, id))
    }
    find(&doc.root, &id.to_string()).unwrap().to_xml_string()
}

fn paint(v: &mut SlidesView, from: u32, to: &[u32]) {
    v.select_frames(vec![from]);
    let look = v.copy_format().unwrap();
    v.select_frames(to.to_vec());
    assert!(v.paint_format(&look, false));
}

fn edit(v: &mut SlidesView, id: u32, from: (u32, u32), to: (u32, u32)) {
    v.select_frames(vec![id]);
    let at = |(p, o)| Pos::new(Path::top(p), o);
    assert!(v.select_text(id, Selection { anchor: at(from), focus: at(to) }));
}

/// Fill, line and effects go along with all their markup, and the text's look, and the place and
/// outline stay. One undo takes it all back.
#[test]
fn a_shape_takes_anothers_look_and_keeps_its_place() {
    let look = r#"<a:prstGeom prst="star5"><a:avLst/></a:prstGeom><a:gradFill><a:gsLst><a:gs pos="0"><a:srgbClr val="112233"/></a:gs><a:gs pos="100000"><a:srgbClr val="445566"/></a:gs></a:gsLst><a:lin ang="5400000"/></a:gradFill><a:ln w="38100" cmpd="dbl"><a:solidFill><a:srgbClr val="00FF00"/></a:solidFill><a:prstDash val="dash"/></a:ln><a:effectLst><a:glow rad="63500"><a:srgbClr val="FF0000"/></a:glow></a:effectLst>"#;
    let from = sp(
        2,
        "",
        look,
        &body(
            r#"<a:p><a:pPr algn="ctr"/><a:r><a:rPr lang="en-US" sz="3200" b="1" spc="300"><a:latin typeface="Georgia"/></a:rPr><a:t>From</a:t></a:r></a:p>"#,
        ),
    );
    let to = sp(
        3,
        "",
        r#"<a:prstGeom prst="ellipse"><a:avLst/></a:prstGeom><a:solidFill><a:srgbClr val="ABCDEF"/></a:solidFill>"#,
        &body(r#"<a:p><a:r><a:rPr lang="fr-FR" i="1"/><a:t>To</a:t></a:r></a:p>"#),
    );
    let mut v = slide(&(from + &to));
    let (was, before) = (saved(&mut v, 2), saved(&mut v, 3));
    paint(&mut v, 2, &[3]);
    let after = saved(&mut v, 3);
    for part in [
        "gradFill",
        r#"cmpd="dbl""#,
        r#"prstDash val="dash""#,
        "a:glow",
        "ellipse",
        r#"x="300000""#,
        r#"algn="ctr""#,
        r#"sz="3200""#,
        r#"spc="300""#,
        "Georgia",
        r#"lang="fr-FR""#,
    ] {
        assert!(after.contains(part), "{part} in {after}");
    }
    assert!(!after.contains("ABCDEF") && !after.contains("star5") && !after.contains(r#"i="1""#), "{after}");
    assert_eq!(saved(&mut v, 2), was);
    assert!(v.undo());
    assert_eq!(saved(&mut v, 3), before);
}

/// A shape's theme style goes along whole, and one without any has none to give.
#[test]
fn a_theme_style_goes_along() {
    let mut v = slide("");
    let shape = v.insert_shape("rect", false, [false; 2]);
    let text = v.insert_text_box();
    let plain = v.insert_text_box();
    paint(&mut v, shape, &[text]);
    let after = saved(&mut v, text);
    assert!(after.contains("<p:style>") && after.contains("fillRef"), "{after}");
    paint(&mut v, plain, &[shape]);
    let after = saved(&mut v, shape);
    assert_eq!(after.matches("<a:noFill").count(), 2, "no fill and no line: {after}");
}

/// Text looks like the copied text where it inherits another look: a title's on a content box's.
#[test]
fn a_titles_look_is_said_in_a_body() {
    let shapes = sp(2, r#"<p:ph type="title"/>"#, "", &body("<a:p><a:r><a:t>Title</a:t></a:r></a:p>"))
        + &sp(
            3,
            r#"<p:ph idx="1"/>"#,
            "",
            &body("<a:p><a:r><a:t>one two three</a:t></a:r></a:p><a:p><a:pPr lvl=\"1\"/><a:r><a:t>four</a:t></a:r></a:p>"),
        );
    let bullets = r#"<a:lstStyle><a:lvl1pPr marL="342900" indent="-342900"><a:buChar char="•"/></a:lvl1pPr></a:lstStyle>"#;
    let mut v = slide(&shapes.replace("<a:lstStyle/><a:p><a:r><a:t>one", &format!("{bullets}<a:p><a:r><a:t>one")));
    let looks = |v: &SlidesView, frame: usize, run: usize| {
        let s = &v.slides()[v.sel.active];
        crate::resolve(&v.doc, s, &s.frames[frame]).paragraphs[0].1[run].clone()
    };
    edit(&mut v, 2, (0, 1), (0, 3));
    let look = v.copy_format().unwrap();
    edit(&mut v, 3, (0, 4), (0, 7));
    assert!(v.paint_format(&look, false));
    let (title, two) = (looks(&v, 0, 0), looks(&v, 1, 1));
    assert_eq!((two.size, two.font.clone(), two.bold.unwrap_or(false)), (title.size, title.font.clone(), title.bold.unwrap_or(false)));
    assert_ne!(looks(&v, 1, 0).size, title.size);
    // The paragraph is as it was: only a caret or all of its text takes the paragraph along.
    assert!(!saved(&mut v, 3).contains("buNone"));

    edit(&mut v, 2, (0, 0), (0, 0));
    let look = v.copy_format().unwrap();
    edit(&mut v, 3, (0, 9), (0, 9));
    assert!(v.paint_format(&look, false));
    let after = saved(&mut v, 3);
    assert!(after.contains("buNone") && after.contains(r#"marL="0""#), "{after}");
    assert!(after.contains(r#"<a:pPr lvl="1"/>"#), "the next paragraph is as it was: {after}");
}

/// A shape with no text yet gives the look its text would have.
#[test]
fn an_empty_box_gives_its_look_to_text() {
    let empty = body(r#"<a:p><a:endParaRPr lang="en-US" sz="4000" b="1"/></a:p>"#);
    let mut v = slide(&(sp(2, "", "", &empty) + &sp(3, "", "", &body("<a:p><a:r><a:t>To</a:t></a:r></a:p>"))));
    paint(&mut v, 2, &[3]);
    let after = saved(&mut v, 3);
    assert!(after.contains(r#"<a:r><a:rPr sz="4000" b="1""#) && after.matches("endParaRPr").count() <= 1, "{after}");
}

/// Links, a line's missing fill, and what's in a group.
#[test]
fn links_lines_and_groups() {
    let line = r#"<p:cxnSp><p:nvCxnSpPr><p:cNvPr id="4" name="L"/><p:cNvCxnSpPr/><p:nvPr/></p:nvCxnSpPr><p:spPr><a:xfrm><a:off x="1" y="1"/><a:ext cx="9" cy="9"/></a:xfrm><a:prstGeom prst="line"><a:avLst/></a:prstGeom><a:ln w="25400"><a:solidFill><a:srgbClr val="0000FF"/></a:solidFill><a:tailEnd type="triangle"/></a:ln></p:spPr></p:cxnSp>"#;
    let click = r#"<a:hlinkClick r:id="" action="ppaction://hlinkshowjump?jump=nextslide" xmlns:r="http://schemas.openxmlformats.org/officeDocument/2006/relationships"/>"#;
    let filled = r#"<a:solidFill><a:srgbClr val="ABCDEF"/></a:solidFill>"#;
    let shape = sp(2, "", filled, &body(&format!(r#"<a:p><a:r><a:rPr sz="2000">{click}</a:rPr><a:t>next</a:t></a:r></a:p>"#)));
    let group = format!(
        "<p:grpSp><p:nvGrpSpPr><p:cNvPr id=\"8\" name=\"G\"/><p:cNvGrpSpPr/><p:nvPr/></p:nvGrpSpPr><p:grpSpPr/>{}</p:grpSp>",
        sp(9, "", "", "")
    );
    let mut v = slide(&(shape + line + &group));
    paint(&mut v, 4, &[2]);
    let after = saved(&mut v, 2);
    assert!(after.contains("ABCDEF") && after.contains("0000FF") && after.contains("nextslide"), "{after}");
    paint(&mut v, 2, &[8, 4]);
    assert!(saved(&mut v, 9).contains("ABCDEF"));
    let line = saved(&mut v, 4);
    assert!(!line.contains("ABCDEF") && line.contains(r#"prst="line""#), "{line}");
}

/// Painting again what's there isn't a change, and neither is it on what can't be painted.
#[test]
fn nothing_changes_twice() {
    let mut v = SlidesView::open(&deck(&[&["One", "Two"]])).unwrap();
    paint(&mut v, 2, &[3]);
    let after = saved(&mut v, 3);
    v.mark_saved();
    paint(&mut v, 2, &[3]);
    assert_eq!(saved(&mut v, 3), after);
    assert!(!v.is_dirty());
    v.select_frames(vec![]);
    assert!(v.copy_format().is_none());
}

/// While shared, a look reaches the other copy whole, beside what they do to another shape.
#[test]
fn a_look_goes_to_the_others() {
    let glow = r#"<a:effectLst><a:glow rad="63500"><a:srgbClr val="FF0000"/></a:glow></a:effectLst>"#;
    let shapes = sp(2, "", glow, &body(r#"<a:p><a:r><a:rPr spc="300"/><a:t>A</a:t></a:r></a:p>"#))
        + &sp(3, "", "", &body("<a:p><a:r><a:t>B</a:t></a:r></a:p>"))
        + &sp(4, "", "", "");
    let bytes = slide(&shapes).save().unwrap();
    let mut room = office_engine::collab::TestRoom::from_views((0..2).map(|_| SlidesView::open(&bytes).unwrap()).collect());
    paint(&mut room.views[0], 2, &[3]);
    room.views[1].select_frames(vec![4]);
    room.views[1].set_fill(Some("ABCDEF"));
    room.sync();
    for id in [3, 4] {
        let [a, b] = &mut room.views[..] else { panic!() };
        assert_eq!(saved(a, id), saved(b, id));
    }
    let there = saved(&mut room.views[1], 3);
    assert!(there.contains("a:glow") && there.contains(r#"spc="300""#), "{there}");
    assert!(room.views[0].undo());
    room.sync();
    assert!(!saved(&mut room.views[1], 3).contains("a:glow") && saved(&mut room.views[1], 4).contains("ABCDEF"));
}

/// A table with this `a:tblPr`, whose cells each say their place and have the `a:tcPr` `look` gives.
fn table(id: u32, (rows, cols): (usize, usize), props: &str, look: impl Fn(usize, usize) -> String) -> String {
    let grid = r#"<a:gridCol w="900000"/>"#.repeat(cols);
    let cell = |r, c| {
        format!("<a:tc>{}{}</a:tc>", body(&format!("<a:p><a:r><a:t>{r}{c}</a:t></a:r></a:p>")).replace("p:txBody", "a:txBody"), look(r, c))
    };
    let row = |r| format!(r#"<a:tr h="370840">{}</a:tr>"#, (0..cols).map(|c| cell(r, c)).collect::<String>());
    format!(
        r#"<p:graphicFrame><p:nvGraphicFramePr><p:cNvPr id="{id}" name="T{id}"/><p:cNvGraphicFramePr/><p:nvPr/></p:nvGraphicFramePr><p:xfrm><a:off x="0" y="{id}000000"/><a:ext cx="1800000" cy="741680"/></p:xfrm><a:graphic><a:graphicData uri="http://schemas.openxmlformats.org/drawingml/2006/table"><a:tbl>{props}<a:tblGrid>{grid}</a:tblGrid>{}</a:tbl></a:graphicData></a:graphic></p:graphicFrame>"#,
        (0..rows).map(row).collect::<String>()
    )
}

const MEDIUM: &str = "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}";
const PLAIN: &str = "{2D5ABB26-0587-4C30-8999-92F81FD0307C}";

fn styled(flags: &str, id: &str) -> String {
    format!(r#"<a:tblPr {flags}><a:tableStyleId>{id}</a:tableStyleId></a:tblPr>"#)
}

fn solid(hex: &str) -> String {
    format!(r#"<a:tcPr marL="1000" anchor="ctr"><a:solidFill><a:srgbClr val="{hex}"/></a:solidFill></a:tcPr>"#)
}

/// Each cell's `a:tcPr`, a row at a time.
fn cells(xml: &str) -> Vec<Vec<String>> {
    let pr = |tc: &str| tc.find("<a:tcPr").map_or(String::new(), |i| tc[i..tc.find("</a:tc>").unwrap()].to_string());
    xml.split("<a:tr ").skip(1).map(|tr| tr.split("<a:tc>").skip(1).map(pr).collect()).collect()
}

fn in_cell(v: &mut SlidesView, id: u32, (r, c): (u32, u32), from: u32, to: u32) {
    v.select_frames(vec![id]);
    let path = Path(vec![0, r, c, 0]);
    assert!(v.select_text(id, Selection { anchor: Pos::new(path.clone(), from), focus: Pos::new(path, to) }));
}

#[test]
fn a_table_takes_anothers_style_and_its_cells_looks() {
    let from = table(2, (3, 2), &styled(r#"firstRow="1" bandRow="1""#, MEDIUM), |r, c| match (r, c) {
        (0, _) => solid("111111"),
        (1, 1) => solid("222222"),
        _ => "<a:tcPr/>".into(),
    });
    let to = table(3, (6, 2), &styled(r#"rtl="1" bandCol="1""#, PLAIN), |_, _| solid("999999"));
    let mut v = slide(&(from + &to));
    let was = saved(&mut v, 3);
    paint(&mut v, 2, &[3]);
    let xml = saved(&mut v, 3);
    assert!(xml.contains(MEDIUM) && !xml.contains(PLAIN), "{xml}");
    let props = &xml[xml.find("<a:tblPr").unwrap()..xml.find("<a:tableStyleId").unwrap()];
    assert!(props.contains(r#"firstRow="1""#) && props.contains(r#"rtl="1""#) && !props.contains("bandCol"), "{props}");
    // The header goes on the header, and the rows under it over and over.
    let cells = cells(&xml);
    let has = |r: usize, c: usize| ["111111", "222222", "999999"].into_iter().find(|h| cells[r][c].contains(h));
    assert_eq!((has(0, 0), has(0, 1)), (Some("111111"), Some("111111")));
    assert_eq!((1..6).map(|r| has(r, 1)).collect::<Vec<_>>(), [Some("222222"), None, Some("222222"), None, Some("222222")]);
    assert!((1..6).all(|r| has(r, 0).is_none()));
    // What the style gives isn't written in the cells, or in their text.
    assert!(!cells[2][0].contains("ln") && !xml.contains(r#" b="1""#), "{xml}");
    assert!(v.undo());
    assert_eq!(saved(&mut v, 3), was);
}

#[test]
fn a_cell_takes_anothers_look_with_what_its_table_gives_it() {
    let from = table(2, (2, 2), &styled(r#"firstRow="1""#, MEDIUM), |r, _| if r == 1 { solid("222222") } else { "<a:tcPr/>".into() });
    let to = table(3, (2, 2), &styled("", PLAIN), |_, _| r#"<a:tcPr><a:lnL w="9525"><a:noFill/></a:lnL></a:tcPr>"#.into());
    let mut v = slide(&(from + &to));
    // A header's look comes from its style, so elsewhere it's written out.
    in_cell(&mut v, 2, (0, 0), 0, 0);
    let look = v.copy_format().unwrap();
    in_cell(&mut v, 3, (1, 0), 0, 0);
    assert!(v.paint_format(&look, false));
    let after = cells(&saved(&mut v, 3));
    assert!(after[1][0].contains(r#"<a:solidFill><a:schemeClr val="accent1"/></a:solidFill>"#), "{}", after[1][0]);
    assert!(after[1][0].contains("<a:lnR") && after[1][1].contains("<a:lnL"), "{after:?}");
    assert!(!after[0][1].contains("solidFill"), "only that one");
    // Without a line, it takes away what the next one says about the side they share.
    in_cell(&mut v, 3, (0, 1), 0, 0);
    let bare = v.copy_format().unwrap();
    in_cell(&mut v, 3, (1, 0), 0, 0);
    v.paint_format(&bare, false);
    let side = cells(&saved(&mut v, 3))[1][1].clone();
    assert!(!side.contains("srgbClr") && !side.contains("schemeClr"), "{side}");
    // Part of a cell's text is only text.
    in_cell(&mut v, 2, (1, 0), 0, 1);
    let look = v.copy_format().unwrap();
    in_cell(&mut v, 3, (0, 1), 0, 0);
    v.paint_format(&look, false);
    assert!(!cells(&saved(&mut v, 3))[0][1].contains("222222"));
    // All of it is the cell's, and goes on a whole table.
    in_cell(&mut v, 2, (1, 0), 0, 2);
    let look = v.copy_format().unwrap();
    v.end_edit();
    v.select_frames(vec![3]);
    v.paint_format(&look, false);
    assert!(cells(&saved(&mut v, 3)).iter().flatten().all(|c| c.contains("222222") && c.contains(r#"anchor="ctr""#)));
}

#[test]
fn a_table_in_a_deck_without_the_style_still_looks_the_same() {
    let own = "{11111111-2222-4333-8444-555555555555}";
    let source = slide(&table(2, (2, 1), &styled(r#"firstRow="1""#, own), |_, _| "<a:tcPr/>".into())).save().unwrap();
    let mut pkg = Package::read(&source).unwrap();
    let styles = format!(
        r#"<a:tblStyleLst xmlns:a="http://schemas.openxmlformats.org/drawingml/2006/main" def="{own}"><a:tblStyle styleId="{own}" styleName="Ours"><a:firstRow><a:tcTxStyle b="on"/><a:tcStyle><a:tcBdr/><a:fill><a:solidFill><a:srgbClr val="ABCDEF"/></a:solidFill></a:fill></a:tcStyle></a:firstRow></a:tblStyle></a:tblStyleLst>"#
    );
    pkg.put("ppt/tableStyles.xml", styles.into_bytes(), "application/vnd.openxmlformats-officedocument.presentationml.tableStyles+xml");
    let mut from = SlidesView::open(&pkg.to_bytes().unwrap()).unwrap();
    from.select_frames(vec![2]);
    let look = from.copy_format().unwrap();
    let mut to = slide(&table(3, (2, 1), &styled("", PLAIN), |_, _| "<a:tcPr/>".into()));
    to.select_frames(vec![3]);
    assert!(to.paint_format(&look, true));
    let xml = saved(&mut to, 3);
    assert!(!xml.contains(own) && xml.contains(PLAIN));
    let cells = cells(&xml);
    assert!(cells[0][0].contains("ABCDEF") && !cells[1][0].contains("ABCDEF"), "{cells:?}");
    assert_eq!(xml.matches(r#" b="1""#).count(), 2, "the header's text and its end: {xml}");
}
