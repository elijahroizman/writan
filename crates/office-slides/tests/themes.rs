use office_core::opc::{content_types::types, rels::kind, Package};
use office_slides::view::SlidesView;

#[test]
fn saving_a_rethemed_deck_keeps_theme_parts_referenced_with_different_case() {
    let mut view = SlidesView::blank();
    view.apply_theme("Copper").unwrap();
    let pkg = view.doc.package.as_mut().unwrap();
    let main = pkg.main_part().unwrap();
    let master = &pkg.related(&main, kind::SLIDE_MASTER).unwrap()[0].1;
    let theme = &pkg.related(master, kind::THEME).unwrap()[0].1;
    for owner in [&main, master] {
        let mut rels = pkg.rels(owner).unwrap();
        for rel in rels.0.iter_mut().filter(|r| r.is(kind::THEME)) {
            rel.target.make_ascii_uppercase();
        }
        pkg.put_rels(owner, &rels);
    }
    let saved = view.save().unwrap();
    assert!(Package::read(&saved).unwrap().has(theme));
    assert_eq!(SlidesView::open(&saved).unwrap().doc.theme.unwrap().name, "Copper");
}
