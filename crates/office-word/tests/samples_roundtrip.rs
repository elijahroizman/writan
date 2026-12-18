//! Every sample document opens or fails cleanly, paints every page, survives an edit and its
//! undo, and saves to a file that reopens with the same text and page count.

use office_core::model::blocks_text;
use office_engine::measure::FixedMeasurer;
use office_engine::pos::{Path, Pos, Selection};
use office_word::view::{Move, WordView};
use std::path::PathBuf;

fn samples() -> Vec<PathBuf> {
    let root = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("../..");
    let mut out = vec![];
    for dir in ["tests/stress/samples", "tests/stress/perf/generated", "scripts/tour"] {
        let Ok(entries) = std::fs::read_dir(root.join(dir)) else { continue };
        for e in entries.flatten() {
            let p = e.path();
            if p.extension().is_some_and(|x| x.eq_ignore_ascii_case("docx")) {
                out.push(p);
            }
        }
    }
    out.sort();
    out
}

fn check(view: &mut WordView, host: &mut FixedMeasurer) -> (String, usize) {
    view.layout(host);
    for page in 0..view.page_count() {
        view.paint(host, page);
    }
    view.overlay(host);
    (blocks_text(view.body()), view.page_count())
}

#[test]
fn every_sample_round_trips_through_an_edit_and_a_save() {
    let files = samples();
    assert!(files.len() > 10, "{files:?}");
    let mut opened = 0;
    for path in files {
        let name = path.display().to_string();
        let bytes = std::fs::read(&path).unwrap();
        // Broken, encrypted and mislabeled files must fail without a panic.
        let Ok(mut view) = WordView::open(&bytes) else { continue };
        opened += 1;
        let mut host = FixedMeasurer::default();
        let (text, pages) = check(&mut view, &mut host);

        let saved = view.save().unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut again = WordView::open(&saved).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(check(&mut again, &mut host), (text.clone(), pages), "{name} after a plain save");

        // Type in the middle paragraph, split it, delete, move about, then undo it all.
        let blocks = view.body().len();
        if blocks > 0 {
            view.set_selection(Selection::caret(Pos::new(Path::top((blocks / 2) as u32), 0)));
            view.insert_text("Ωx 世界");
            view.enter();
            view.backspace(false);
            view.backspace(true);
            for m in [Move::Down, Move::Right, Move::WordRight, Move::LineEnd, Move::PageDown, Move::Up] {
                view.move_caret(&mut host, m, true);
            }
            view.insert_text("y");
            check(&mut view, &mut host);
            while view.undo() {}
            assert_eq!(check(&mut view, &mut host).0, text, "{name} after undo");
        }
        view.select_all();
        view.insert_text("z");
        let saved = view.save().unwrap_or_else(|e| panic!("{name}: {e}"));
        let mut again = WordView::open(&saved).unwrap_or_else(|e| panic!("{name}: {e}"));
        assert_eq!(check(&mut again, &mut host).0, check(&mut view, &mut host).0, "{name} after replacing all");
    }
    assert!(opened > 10, "{opened}");
}
