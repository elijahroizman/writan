// The PDF workflow for bench/desktop.py: open, jump to the middle page, page
// through the whole file one viewport at a time, draw an ink stroke, save and
// export the text. Every step ends when the visible pages have been drawn.
use super::*;
use serde_json::json;
use std::time::Instant;

pub fn start(base: PathBuf, window: &mut Window, cx: &Context<Workspace>) {
    let file = move |ext: &str| base.with_added_extension(ext);
    cx.on_next_frame(window, move |app, w, cx| {
        let t = Instant::now();
        app.open(vec![file("pdf")], w, cx);
        let load = ms(t);
        settled(w, cx, t, move |app, w, cx, open_frame| {
            let open = ms(t);
            let rss_open = rss_mib();
            let count = picture(app).count;
            let t = Instant::now();
            app.action(&format!("Page {}", count / 2), w, cx);
            settled(w, cx, t, move |app, w, cx, _| {
                let scroll = ms(t);
                app.action("Page 0", w, cx);
                settled(w, cx, Instant::now(), move |app, w, cx, _| {
                    let rss_top = rss_mib();
                    let t = Instant::now();
                    page_through(app, vec![], t, w, cx, move |app, w, cx, steps| {
                        let scroll_all = ms(t);
                        let rss_scrolled = rss_mib();
                        let mut sorted = steps.clone();
                        sorted.sort_by(f64::total_cmp);
                        let step_median = sorted.get(sorted.len() / 2).copied().unwrap_or(0.);
                        let step_max = sorted.last().copied().unwrap_or(0.);
                        let t = Instant::now();
                        let p = picture(app);
                        let page = p.page;
                        p.annotate(
                            page,
                            crate::annotation::Kind::Ink {
                                strokes: vec![vec![[60., 80.], [140., 120.], [220., 90.]]],
                                color: 0,
                                width: 2.,
                            },
                        )
                        .unwrap();
                        app.redraw(w, cx);
                        settled(w, cx, t, move |app, _, cx, edit_frame| {
                            let edit = ms(t);
                            let t = Instant::now();
                            let bytes = app.tabs[0].bytes(cx).unwrap();
                            document::write_new(&file("saved.pdf"), &bytes).unwrap();
                            let save = ms(t);
                            let t = Instant::now();
                            let text = picture(app).text().unwrap();
                            document::write_new(&file("txt"), text.as_bytes()).unwrap();
                            let export = ms(t);
                            let result = json!({
                                "open": open, "load": load, "pages": count, "scroll": scroll,
                                "scrollAll": scroll_all, "steps": steps.len(),
                                "stepMedian": step_median, "stepMax": step_max,
                                "edit": edit, "editPage": page, "save": save, "export": export,
                                "rssOpenMiB": rss_open, "rssTopMiB": rss_top,
                                "rssScrolledMiB": rss_scrolled, "rssEndMiB": rss_mib(),
                                "firstCallback": { "open": open_frame, "edit": edit_frame },
                            });
                            document::write_new(&file("json"), result.to_string().as_bytes())
                                .unwrap();
                            cx.notify();
                        });
                    });
                });
            });
        });
    });
}

fn picture(app: &mut Workspace) -> &mut crate::picture::Picture<crate::file::PictureImage> {
    match &mut app.tabs[0].native().unwrap().model {
        Model::Picture(p) => p,
        _ => unreachable!(),
    }
}

// Scroll like Page Down until the last page is in view. Each step records the
// time from the scroll until its pages are on screen.
fn page_through(
    app: &mut Workspace,
    mut steps: Vec<f64>,
    start: Instant,
    w: &mut Window,
    cx: &mut Context<Workspace>,
    done: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>, Vec<f64>) + 'static,
) {
    let n = app.tabs[0].native().unwrap();
    let pages = n.pages.as_ref().unwrap();
    let Model::Picture(p) = &n.model else {
        unreachable!()
    };
    let top = pages.list.logical_scroll_top();
    let viewport = pages.list.viewport_bounds().size.height;
    let at_end = top.item_ix + 1 >= p.count
        || pages
            .list
            .bounds_for_item(p.count - 1)
            .is_some_and(|b| b.bottom() <= pages.list.viewport_bounds().bottom());
    if at_end || steps.len() > 4000 || start.elapsed().as_secs() > 45 {
        return done(app, w, cx, steps);
    }
    pages.list.scroll_by(viewport);
    crate::pages::Pages::after_scroll(cx.entity().downgrade(), p.generation, w);
    cx.notify();
    let t = Instant::now();
    settled(w, cx, t, move |app, w, cx, _| {
        steps.push(ms(t));
        page_through(app, steps, start, w, cx, done)
    })
}

// Wait two frames, then until no visible page is still being drawn.
fn settled(
    window: &mut Window,
    cx: &Context<Workspace>,
    start: Instant,
    f: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>, f64) + 'static,
) {
    cx.on_next_frame(window, move |_, w, cx| {
        let first = ms(start);
        cx.on_next_frame(w, move |app, w, cx| wait(app, w, cx, first, f))
    })
}
fn wait(
    app: &mut Workspace,
    w: &mut Window,
    cx: &mut Context<Workspace>,
    first: f64,
    f: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>, f64) + 'static,
) {
    if crate::pages::drawing(app) {
        cx.notify();
        cx.on_next_frame(w, move |app, w, cx| wait(app, w, cx, first, f))
    } else {
        f(app, w, cx, first)
    }
}

fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.
}

// Resident memory of this process, read from procfs. Other systems report 0
// and the driver's sampled peak stands in.
fn rss_mib() -> f64 {
    std::fs::read_to_string("/proc/self/status")
        .ok()
        .and_then(|s| {
            let line = s.lines().find(|l| l.starts_with("VmRSS:"))?;
            line.split_whitespace().nth(1)?.parse::<f64>().ok()
        })
        .map_or(0., |kb| (kb / 1024. * 100.).round() / 100.)
}
