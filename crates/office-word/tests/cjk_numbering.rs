use office_engine::display::Item;
use office_engine::measure::FixedMeasurer;
use office_word::numbering::{format_number, Numbering};
use office_word::view::WordView;

const SAMPLE: &[u8] = include_bytes!("../../../tests/stress/samples/cjk-list-markers.docx");

fn markers(sequence: &str, count: usize) -> Vec<String> {
    let mut out: Vec<_> = sequence.chars().map(|c| format!("{c}.")).collect();
    out.extend((out.len() + 1..=count).map(|n| format!("{n}.")));
    out
}

fn assert_render_and_round_trip(bytes: &[u8], expected: &[String]) {
    let mut view = WordView::open(bytes).unwrap();
    for _ in 0..2 {
        let labels: Vec<_> = office_word::list_labels(&view.doc).into_iter().flatten().collect();
        assert_eq!(labels, expected);
        let mut host = FixedMeasurer::default();
        view.layout(&mut host);
        let mut painted = Vec::new();
        for page in 0..view.page_count() {
            for item in view.paint(&mut host, page).items {
                if let Item::Text { text, .. } = item {
                    if expected.contains(&text) {
                        painted.push(text);
                    }
                }
            }
        }
        assert_eq!(painted, expected, "markers must appear in the actual display list");
        view = WordView::open(&view.save().unwrap()).unwrap();
    }
}

#[test]
fn cjk_sample_markers_are_painted_and_survive_saving() {
    let mut expected = markers("甲乙丙丁戊己庚辛壬癸", 12);
    expected.extend(markers("子丑寅卯辰巳午未申酉戌亥", 14));
    assert_render_and_round_trip(SAMPLE, &expected);
}
