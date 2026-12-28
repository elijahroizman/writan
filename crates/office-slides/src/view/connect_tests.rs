use office_engine::measure::FixedMeasurer;

use super::super::tests::{deck, slide_xml};
use super::*;

/// A slide with two squares and an elbow between them, from the first's right to the second's left, and their ids.
fn joined() -> (SlidesView, [u32; 3]) {
    let mut v = SlidesView::open(&deck(&[&["Title"]])).unwrap();
    let mut host = FixedMeasurer::default();
    let mut square = |x: f64, y: f64| {
        let id = v.insert_shape("rect", true, [false; 2]);
        v.set_box(&mut host, id, Boxed { x, y, w: 100.0, h: 100.0, ..Default::default() });
        id
    };
    let (a, b) = (square(100.0, 100.0), square(400.0, 300.0));
    let line = v.insert_shape("bentConnector3", false, [false, true]);
    assert!(v.set_end(line, 0, [0.0; 2], Some((a, 3))) && v.set_end(line, 1, [0.0; 2], Some((b, 1))));
    (v, [a, b, line])
}

fn ends(v: &SlidesView, line: u32) -> [[i64; 2]; 2] {
    own_ends(v.frame(line).unwrap()).unwrap().map(|p| p.map(|v| v.round() as i64))
}

fn held(v: &SlidesView, line: u32) -> [Option<Attached>; 2] {
    attached(v.frame(line).unwrap())
}

#[test]
fn a_line_follows_its_shapes_in_one_undo_step() {
    let mut host = FixedMeasurer::default();
    let (mut v, [a, b, line]) = joined();
    assert_eq!((ends(&v, line), held(&v, line)), ([[200, 150], [400, 350]], [Some((a, 3)), Some((b, 1))]));
    let preview = v.following(&[b], 50.0, -200.0);
    v.move_frames(&mut host, &[b], 50.0, -200.0);
    assert_eq!(ends(&v, line), [[200, 150], [450, 150]]);
    assert_eq!((preview.len(), preview[0].at.w.round()), (1, 250.0));
    assert!(v.undo());
    assert_eq!(ends(&v, line), [[200, 150], [400, 350]]);
    // Resized and turned: a quarter turn puts its left on top, so the line comes from above.
    v.set_box(&mut host, b, Boxed { x: 400.0, y: 300.0, w: 100.0, h: 100.0, rot: 90.0, ..Default::default() });
    assert_eq!((ends(&v, line), preset(v.frame(line).unwrap()).as_str()), ([[200, 150], [450, 300]], "bentConnector2"));
    v.set_box(&mut host, a, Boxed { x: 100.0, y: 100.0, w: 200.0, h: 100.0, ..Default::default() });
    assert_eq!(ends(&v, line), [[300, 150], [450, 300]]);
    // Moved along with both, it goes too and stays attached.
    v.move_frames(&mut host, &[a, b, line], 10.0, 10.0);
    assert_eq!((ends(&v, line), held(&v, line)), ([[310, 160], [460, 310]], [Some((a, 3)), Some((b, 1))]));
    let bytes = v.save().unwrap();
    let xml = slide_xml(&bytes, 0);
    assert!(xml.contains(&format!(r#"<p:cNvCxnSpPr><a:stCxn id="{a}" idx="3""#)) && xml.contains(r#"prst="bentConnector2""#), "{xml}");
    let mut back = SlidesView::open(&bytes).unwrap();
    back.move_frames(&mut host, &[a], 0.0, 20.0);
    assert_eq!(ends(&back, line), [[310, 180], [460, 310]]);
}

#[test]
fn a_line_lets_go_when_its_moved_or_a_shape_is_gone() {
    let mut host = FixedMeasurer::default();
    let (mut v, [a, b, line]) = joined();
    v.sel.frames = vec![a];
    v.delete_frames();
    assert_eq!((ends(&v, line), held(&v, line)), ([[200, 150], [400, 350]], [None, Some((b, 1))]));
    v.undo();
    assert_eq!(held(&v, line), [Some((a, 3)), Some((b, 1))]);
    v.move_frames(&mut host, &[line], 0.0, 30.0);
    assert_eq!((ends(&v, line), held(&v, line)), ([[200, 180], [400, 380]], [None; 2]));
}

#[test]
fn copies_are_attached_to_copies() {
    let (mut v, [a, b, line]) = joined();
    v.sel.frames = vec![a, line];
    v.duplicate_frames();
    let [c, copy] = v.sel.frames[..] else { panic!() };
    assert_eq!((held(&v, copy), held(&v, line)), ([Some((c, 3)), None], [Some((a, 3)), Some((b, 1))]));
}

#[test]
fn a_line_follows_a_shape_in_a_group() {
    let mut host = FixedMeasurer::default();
    let (mut v, [a, b, line]) = joined();
    let other = v.insert_shape("ellipse", true, [false; 2]);
    v.set_box(&mut host, other, Boxed { x: 400.0, y: 500.0, w: 100.0, h: 100.0, ..Default::default() });
    v.sel.frames = vec![b, other];
    v.group(&mut host);
    let group = v.sel.frames[0];
    assert_eq!((ends(&v, line), held(&v, line)), ([[200, 150], [400, 350]], [Some((a, 3)), Some((b, 1))]));
    v.move_frames(&mut host, &[group], 100.0, 0.0);
    assert_eq!(ends(&v, line), [[200, 150], [500, 350]]);
    assert_eq!(v.sites().len(), 4, "the title, a square, and both in the group");
}

#[test]
fn a_files_own_line_stays_until_its_shape_moves() {
    let mut host = FixedMeasurer::default();
    let (mut v, [a, _, line]) = joined();
    // Its end isn't at the shape, as some apps save it.
    let index = v.sel.active;
    v.slides_mut()[index].frames.iter_mut().find(|f| f.id == line).unwrap().shape.xfrm.as_mut().unwrap().x = px_emu(240.0);
    let was = ends(&v, line);
    v.set_box(&mut host, 1, Boxed { x: 5.0, y: 5.0, w: 50.0, h: 50.0, ..Default::default() });
    v.insert_text_box();
    assert_eq!(ends(&v, line), was);
    v.move_frames(&mut host, &[a], 0.0, 10.0);
    assert_eq!(ends(&v, line)[0], [200, 160]);
}

#[test]
fn a_line_between_the_same_sides_of_shapes_in_line_holds_both() {
    let mut host = FixedMeasurer::default();
    let (mut v, [a, b, line]) = joined();
    v.set_box(&mut host, b, Boxed { x: 100.0, y: 300.0, w: 100.0, h: 100.0, ..Default::default() });
    // Its box is a little wider than the two ends are apart.
    assert!(v.set_end(line, 1, [0.0; 2], Some((b, 3))));
    assert_eq!(held(&v, line), [Some((a, 3)), Some((b, 3))]);
    v.insert_text_box();
    v.move_frames(&mut host, &[b], 50.0, 0.0);
    assert_eq!((ends(&v, line), held(&v, line)), ([[200, 150], [250, 350]], [Some((a, 3)), Some((b, 3))]));
    // Dropped on something that's gone, an end is free.
    assert!(v.set_end(line, 1, [300.0, 300.0], Some((99, 0))));
    assert_eq!((ends(&v, line)[1], held(&v, line)), ([300, 300], [Some((a, 3)), None]));
}

#[test]
fn a_line_in_a_group_follows_what_changes_there() {
    let mut host = FixedMeasurer::default();
    let (mut v, [a, b, line]) = joined();
    v.sel.frames = vec![a, b, line];
    v.group(&mut host);
    v.change_shape("ellipse");
    let kids = |v: &SlidesView| match &v.frame(v.sel.frames[0]).unwrap().content {
        FrameContent::Group { frames } => frames.clone(),
        _ => panic!(),
    };
    // An ellipse's sites 3 and 1 are at its bottom left and top left.
    let to = kids(&v).into_iter().find(|f| f.id == line).unwrap();
    let near = |p: [f64; 2], x: f64, y: f64| (p[0] - x).hypot(p[1] - y) < 1.0;
    let [from, into] = own_ends(&to).unwrap();
    assert!(near(from, 114.6, 185.4) && near(into, 414.6, 314.6), "{from:?} {into:?}");
    assert_eq!(attached(&to), [Some((a, 3)), Some((b, 1))]);
}

#[test]
fn a_line_in_a_group_follows_a_shape_thats_adjusted() {
    let mut host = FixedMeasurer::default();
    let (mut v, [a, b, line]) = joined();
    v.select_frames(vec![a]);
    v.change_shape("rightArrow");
    // The top of its head.
    assert!(v.set_end(line, 0, [0.0; 2], Some((a, 0))));
    assert_eq!(ends(&v, line)[0], [150, 100]);
    v.sel.frames = vec![a, b, line];
    v.group(&mut host);
    // Only its markup says how long that is.
    v.change_slide(0, None, |s| {
        let f = find_frame_mut(&mut s.frames, a).unwrap();
        let long = [("adj1".to_string(), 50_000.0), ("adj2".to_string(), 90_000.0)];
        change_props(f, &mut |props| geometry::adjust(props.child_mut(ns::A, "prstGeom").unwrap(), &long));
    });
    let [x, y] = own_ends(find_frame(&v.slides()[0].frames, line).unwrap()).unwrap()[0];
    assert!((x - 110.0).hypot(y - 100.0) < 1.0, "{x} {y}");
}

#[test]
fn a_line_follows_a_title_its_layout_moves() {
    let mut host = FixedMeasurer::default();
    let mut v = super::super::tests::themed();
    let at = super::super::tests::design(&v, "Two Content");
    let layout = v.slide(at).unwrap().part.clone().unwrap();
    v.add_slide(0, Some(&layout));
    let slide = v.sel.active;
    let title = v.shown().unwrap().frames[0].id;
    let line = v.insert_shape("line", false, [false; 2]);
    assert!(v.set_end(line, 0, [0.0; 2], Some((title, 2))));
    let was = ends(&v, line)[0];
    v.set_active(at);
    let on_layout = v.shown().unwrap().frames[0].id;
    v.move_frames(&mut host, &[on_layout], 30.0, 40.0);
    v.set_active(slide);
    assert_eq!(ends(&v, line)[0], [was[0] + 30, was[1] + 40]);
    assert!(v.undo());
    v.set_active(slide);
    assert_eq!(ends(&v, line)[0], was);
}
