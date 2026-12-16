// Opt-in desktop probe. Keep the window open for inspection, and record a
// phase only after the app has had a second frame to present the change.
use super::*;
use serde_json::json;
use std::time::Instant;

pub fn start(base: PathBuf, window: &mut Window, cx: &Context<Workspace>) {
    let file = move |ext: &str| base.with_added_extension(ext);
    cx.on_next_frame(window, move |app, w, cx| {
        let t = Instant::now();
        app.open(vec![file("docx")], w, cx);
        after_paint(w, cx, move |app, w, cx| {
            let open = ms(t);
            let tab = app.tabs[0].word_mut().unwrap();
            let pages = tab.doc.page_count();
            assert!(!tab.styles.is_empty());
            let t = Instant::now();
            tab.doc.insert_text("Unsaved draft ");
            let insert = ms(t);
            tab.doc.layout(&mut Host(w.text_system().clone()));
            let layout = ms(t) - insert;
            cx.notify();
            after_paint(w, cx, move |app, w, cx| {
                let edit = ms(t);
                let tab = app.tabs[0].word_mut().unwrap();
                let t = Instant::now();
                let height = tab
                    .doc
                    .page_sizes()
                    .iter()
                    .map(|(_, h)| h + 18.)
                    .sum::<f64>();
                tab.scroll = (height + 18.) / 2.;
                cx.notify();
                after_paint(w, cx, move |app, _, cx| {
                    let scroll = ms(t);
                    let tab = app.tabs[0].word_mut().unwrap();
                    assert!(tab.scroll > 0. && tab.page > 0);
                    let t = Instant::now();
                    tab.save_copy(&file("saved.docx")).unwrap();
                    let save = ms(t);
                    let t = Instant::now();
                    tab.export(&file("txt")).unwrap();
                    let export = ms(t);
                    let result = json!({ "open": open, "pages": pages, "edit": edit,
                        "insert": insert, "layout": layout, "scroll": scroll, "save": save, "export": export });
                    document::write_new(&file("json"), result.to_string().as_bytes()).unwrap();
                    cx.notify();
                });
            });
        });
    });
}
fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.
}
fn after_paint(
    window: &mut Window,
    cx: &Context<Workspace>,
    f: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
) {
    cx.on_next_frame(window, move |_, w, cx| cx.on_next_frame(w, f))
}
