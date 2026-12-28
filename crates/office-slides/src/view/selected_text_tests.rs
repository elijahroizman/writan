use office_engine::measure::FixedMeasurer;
use office_engine::pos::{Path, Pos, Selection};
use serde_json::{json, Value};

use super::super::tests::{deck, slide_with, slide_xml};
use super::*;

/// A slide with a box that fits its text, with `body` for its `a:bodyPr` and paragraphs, selected.
fn boxed(body: &str) -> SlidesView {
    let sp = format!(
        r#"<p:sp><p:nvSpPr><p:cNvPr id="9" name="Mine"/><p:cNvSpPr txBox="1"/><p:nvPr/></p:nvSpPr><p:spPr><a:xfrm><a:off x="0" y="0"/><a:ext cx="4000000" cy="952500"/></a:xfrm><a:prstGeom prst="rect"><a:avLst/></a:prstGeom></p:spPr><p:txBody>{body}</p:txBody></p:sp></p:spTree>"#
    );
    let mut v = SlidesView::open(&slide_with(&deck(&[&["Title"]]), &[("</p:spTree>", &sp)])).unwrap();
    v.select_frames(vec![9]);
    v
}

fn select(v: &mut SlidesView, from: u32, to: u32) {
    if v.sel.editing.is_none() {
        v.begin_edit(&mut FixedMeasurer::default(), 9, None);
    }
    let at = |offset| Pos::new(Path(vec![0]), offset);
    v.set_text_sel(Selection { anchor: at(from), focus: at(to) });
}

fn set(v: &mut SlidesView, patch: Value) {
    v.text_style(&serde_json::from_value(patch).unwrap());
}

fn xml(v: &mut SlidesView) -> String {
    slide_xml(&v.save().unwrap(), 0)
}

#[test]
fn letters_are_raised_lowered_and_highlighted_and_put_back() {
    let mut v = boxed(r#"<a:bodyPr/><a:lstStyle/><a:p><a:r><a:rPr sz="2000"/><a:t>H2O</a:t></a:r></a:p>"#);
    let before = xml(&mut v);
    select(&mut v, 1, 2);
    set(&mut v, json!({ "script": "sub", "highlight": "#FFFF00" }));
    let look = v.selected_text().unwrap();
    assert_eq!((&look["script"], &look["highlight"], &look["fontSize"]), (&json!("sub"), &json!("#FFFF00"), &json!(20.0)));
    let now = xml(&mut v);
    assert!(
        now.contains(r#"<a:rPr sz="2000" baseline="-25000"><a:highlight><a:srgbClr val="FFFF00"/></a:highlight></a:rPr><a:t>2</a:t>"#),
        "{now}"
    );
    select(&mut v, 0, 1);
    assert_eq!(v.selected_text().unwrap()["script"], "none", "what's selected, not the first letter's");
    select(&mut v, 1, 2);
    set(&mut v, json!({ "script": "none", "highlight": "none" }));
    assert_eq!(xml(&mut v), before);
    // At a caret it's for what's typed next, and so is turning it off again.
    select(&mut v, 3, 3);
    set(&mut v, json!({ "script": "super" }));
    v.insert_text("3");
    assert_eq!(v.selected_text().unwrap()["script"], "super");
    set(&mut v, json!({ "script": "none" }));
    v.insert_text("x");
    let now = xml(&mut v);
    assert!(
        now.contains(r#"<a:rPr sz="2000" baseline="30000"/><a:t>3</a:t>"#) && now.contains(r#"<a:rPr sz="2000"/><a:t>x</a:t>"#),
        "{now}"
    );
}

#[test]
fn paragraphs_show_the_spacing_they_have_and_change_only_that() {
    let own = r#"<a:pPr><a:lnSpc><a:spcPts val="2400"/></a:lnSpc><a:spcBef><a:spcPct val="50000"/></a:spcBef><a:buNone/></a:pPr>"#;
    let mut v = boxed(&format!(r#"<a:bodyPr/><a:lstStyle/><a:p>{own}<a:r><a:rPr sz="2000"/><a:t>One</a:t></a:r></a:p>"#));
    let look = v.selected_text().unwrap();
    // Half of a 20 pt line, which is 24 pt high.
    assert_eq!([&look["lineSpacing"], &look["spaceBefore"], &look["spaceAfter"]], [&json!("24 pt"), &json!(12.0), &json!(0.0)]);
    set(&mut v, json!({ "spaceAfter": 6 }));
    let now = xml(&mut v);
    assert!(now.contains(&own.replace("<a:buNone/>", r#"<a:spcAft><a:spcPts val="600"/></a:spcAft><a:buNone/>"#)), "{now}");
    set(&mut v, json!({ "lineSpacing": 1.5, "spaceBefore": 0 }));
    let now = xml(&mut v);
    assert!(now.contains(r#"<a:lnSpc><a:spcPct val="150000"/></a:lnSpc><a:spcBef><a:spcPts val="0"/></a:spcBef>"#), "{now}");
}

#[test]
fn text_goes_in_columns_and_its_box_fits_it() {
    let lines = "<a:p><a:r><a:t>Line</a:t></a:r></a:p>".repeat(6);
    let mut v = boxed(&format!(r#"<a:bodyPr wrap="square"><a:spAutoFit/></a:bodyPr><a:lstStyle/>{lines}"#));
    let mut host = FixedMeasurer::default();
    set(&mut v, json!({ "spaceAfter": 1 }));
    v.fit_text(&mut host);
    let height = |v: &SlidesView| v.frame(9).unwrap().shape.xfrm.clone().unwrap().height.0;
    let one = height(&v);
    v.set_columns(Some(2), None);
    v.fit_text(&mut host);
    let look = v.selected_text().unwrap();
    assert_eq!((&look["columns"], &look["columnGap"]), (&json!(2), &json!(18.0)));
    assert!(xml(&mut v).contains(r#"<a:bodyPr wrap="square" numCol="2" spcCol="228600">"#));
    assert!(height(&v) * 10 < one * 7, "{} {one}", height(&v));
    v.set_columns(None, Some(36.0));
    assert!(xml(&mut v).contains(r#"numCol="2" spcCol="457200""#));
    assert!(v.undo() && v.undo());
    assert_eq!((height(&v), &v.selected_text().unwrap()["columns"]), (one, &json!(1)));
}

#[test]
fn what_is_not_alike_in_the_selection_has_no_value() {
    let one = r#"<a:p><a:r><a:rPr b="1"/><a:t>Bold</a:t></a:r><a:r><a:t> plain</a:t></a:r></a:p>"#;
    let two = r#"<a:p><a:pPr><a:spcBef><a:spcPts val="600"/></a:spcBef></a:pPr><a:r><a:t>Next</a:t></a:r></a:p>"#;
    let mut v = boxed(&format!("<a:bodyPr/><a:lstStyle/>{one}{two}"));
    let look = |v: &SlidesView| v.selected_text().unwrap();
    select(&mut v, 0, 4);
    assert_eq!(look(&v)["bold"], true);
    select(&mut v, 0, 8);
    assert_eq!([&look(&v)["bold"], &look(&v)["italic"], &look(&v)["spaceBefore"]], [&json!(null), &json!(false), &json!(0.0)]);
    v.end_edit();
    assert_eq!([&look(&v)["bold"], &look(&v)["spaceBefore"], &look(&v)["columns"]], [&json!(null), &json!(null), &json!(1)]);
    // Together with a table, which has none, there are still columns to set.
    let table = v.insert_table(2, 2);
    assert!(look(&v).get("columns").is_none());
    v.select_frames(vec![table, 9]);
    assert_eq!(look(&v)["columns"], 1);
}

#[test]
fn the_space_before_a_later_paragraph_in_a_cell_shows() {
    let mut host = FixedMeasurer::default();
    let mut v = boxed(r#"<a:bodyPr/><a:lstStyle/><a:p/>"#);
    let id = v.insert_table(1, 1);
    v.begin_edit(&mut host, id, None);
    v.insert_text("One");
    v.enter();
    v.insert_text("Two");
    let before = format!("{:?}", v.paint(&mut host, 0).items);
    set(&mut v, json!({ "spaceBefore": 30 }));
    assert_ne!(format!("{:?}", v.paint(&mut host, 0).items), before);
}
