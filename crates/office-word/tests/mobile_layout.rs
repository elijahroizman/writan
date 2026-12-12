use office_engine::measure::FixedMeasurer;
use office_word::view::WordView;

#[test]
fn reading_width_does_not_change_paper_or_saved_document() {
    let mut host = FixedMeasurer::default();
    let mut view = WordView::blank();
    view.layout(&mut host);
    let setup = view.page_setup();
    let paper = view.page_sizes()[0];
    view.set_reading_width(360);
    view.layout(&mut host);
    assert_eq!(view.page_sizes()[0].0, 360.0);
    assert_eq!(view.page_setup(), setup);
    view.insert_text("A phone-sized view");
    view.layout(&mut host);
    assert_eq!(view.page_sizes()[0].0, 360.0);
    let mut copy = WordView::open(&view.save().unwrap()).unwrap();
    copy.layout(&mut host);
    assert_eq!(copy.page_sizes()[0], paper);
    assert_eq!(copy.page_setup(), setup);
    view.set_reading_width(0);
    view.layout(&mut host);
    assert_eq!(view.page_sizes()[0], paper);
}

#[test]
fn new_footnotes_follow_undo_and_survive_reopening() {
    let mut host = FixedMeasurer::default();
    let mut view = WordView::blank();
    view.insert_text("A citation");
    view.insert_footnote("First source");
    view.layout(&mut host);
    let mut back = WordView::open(&view.save().unwrap()).unwrap();
    back.layout(&mut host);
    let shows = |doc: &mut WordView, host: &mut FixedMeasurer, text: &str| {
        doc.layout(host);
        format!("{:?}", doc.paint(host, 0).items).contains(text)
    };
    assert!(shows(&mut back, &mut host, "First"));
    view.undo();
    let mut undone = WordView::open(&view.save().unwrap()).unwrap();
    assert!(!shows(&mut undone, &mut host, "First"));
    view.redo();
    assert!(shows(&mut view, &mut host, "First"));
    back.insert_footnote("Second source");
    let mut again = WordView::open(&back.save().unwrap()).unwrap();
    assert!(shows(&mut again, &mut host, "Second"));
    assert!(shows(&mut again, &mut host, "First"));
}
