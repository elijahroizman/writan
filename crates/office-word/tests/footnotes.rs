use office_engine::display::Item;
use office_engine::measure::FixedMeasurer;
use office_word::view::WordView;

fn painted_text(view: &mut WordView) -> Vec<String> {
    let mut host = FixedMeasurer::default();
    view.layout(&mut host);
    let mut out = Vec::new();
    for page in 0..view.page_count() {
        for item in view.paint(&mut host, page).items {
            if let Item::Text { text, .. } = item {
                out.push(text.trim().to_string());
            }
        }
    }
    out
}
