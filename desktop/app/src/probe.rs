// Opt-in desktop probe. Keep the window open for inspection, and record a
// phase only after the app has had a second frame to present the change.
use super::*;
use serde_json::json;
use std::time::Instant;

pub fn start(base: PathBuf, window: &mut Window, cx: &Context<Workspace>) {
    if base.with_added_extension("xlsx").exists() {
        return sheet(base, window, cx);
    }
    if base.with_added_extension("pptx").exists() {
        return deck(base, window, cx);
    }
    if base.with_added_extension("pdf").exists() {
        return crate::probe_pdf::start(base, window, cx);
    }
    if base.with_added_extension("md").exists() {
        return markdown(base, window, cx);
    }
    let file = move |ext: &str| base.with_added_extension(ext);
    cx.on_next_frame(window, move |app, w, cx| {
        let t = Instant::now();
        app.open(vec![file("docx")], w, cx);
        let load = ms(t);
        timed_frames(w,cx,t,move |app,w,cx,open_frame|{
            let open = ms(t);
            let focused = w.is_window_active();
            let tab = app.tabs[0].word_mut().unwrap();
            // A long document opens its first pages, then lays out the rest.
            let t = Instant::now();
            tab.finish_progressive(&mut Host(w.text_system().clone()));
            let complete = ms(t);
            let pages = tab.doc.page_count();
            assert!(!tab.styles.is_empty());
            let t = Instant::now();
            tab.doc.insert_text("Unsaved draft ");
            let insert = ms(t);
            tab.doc.layout(&mut Host(w.text_system().clone()));
            let layout = ms(t) - insert;
            app.text_input_changed(w, cx);
            timed_frames(w,cx,t,move |app,w,cx,edit_frame|{
                let edit = ms(t);
                let tab = app.tabs[0].word_mut().unwrap();
                let t = Instant::now();
                let height = tab
                    .doc
                    .page_sizes()
                    .iter()
                    .map(|(_, h)| h + 18.)
                    .sum::<f64>();
                let delta=(tab.scroll-(height+18.)/2.)*tab.zoom;
                app.scroll_word(point(px(0.),px(delta as f32)),w,cx);
                timed_frames(w,cx,t,move |app,w,cx,scroll_frame|{
                    let scroll = ms(t);
                    let tab = app.tabs[0].word_mut().unwrap();
                    assert!(tab.scroll > 0. && tab.page > 0);
                    let t = Instant::now();
                    tab.save_copy(&file("saved.docx"), None).unwrap();
                    let save = ms(t);
                    let t = Instant::now();
                    tab.export(&file("txt")).unwrap();
                    let export = ms(t);
                    let (pdf, pdf_peak) = pdf_export(|| tab.pdf(&mut Host(w.text_system().clone())), &file("pdf"));
                    // Crash recovery: the whole file once, then one change in the journal.
                    let copies = tempfile::tempdir().unwrap();
                    tab.doc.insert_text("x");
                    let t = Instant::now();
                    crate::recovery::checkpoint_word(tab, copies.path()).unwrap();
                    let recovery_whole = ms(t);
                    tab.doc.insert_text("y");
                    let t = Instant::now();
                    crate::recovery::checkpoint_word(tab, copies.path()).unwrap();
                    let recovery_change = ms(t);
                    tab.draft = Default::default();
                    let result = json!({ "open": open, "load":load, "focused":focused, "pages": pages, "complete": complete, "edit": edit,
                        "firstCallback":{"open":open_frame,"edit":edit_frame,"scroll":scroll_frame},
                        "insert": insert, "layout": layout, "scroll": scroll, "save": save, "export": export,
                        "pdf": pdf, "pdfPeakMiB": pdf_peak,
                        "recoveryWhole": recovery_whole, "recoveryChange": recovery_change });
                    document::write_new(&file("json"), result.to_string().as_bytes()).unwrap();
                    cx.notify();
                });
            });
        });
    });
}
// The sheet workflow, step for step as desktop/app/bench/sheet.js runs it in main:
// open, commit twenty cells with each one drawn, scroll halfway, save and export CSV.
fn sheet(base: PathBuf, window: &mut Window, cx: &Context<Workspace>) {
    let file = move |ext: &str| base.with_added_extension(ext);
    cx.on_next_frame(window, move |app, w, cx| {
        let t = Instant::now();
        app.open(vec![file("xlsx")], w, cx);
        let load = ms(t);
        timed_frames(w, cx, t, move |app, w, cx, open_frame| {
            let open = ms(t);
            type_cells(app, 0, Instant::now(), w, cx, move |app, w, cx, typing| {
                let t = Instant::now();
                let n = app.tabs[0].native().unwrap();
                let Model::Sheet(s) = &mut n.model else {
                    unreachable!()
                };
                let g = s.grid(0);
                let rows = g.content.0;
                n.offset.1 = g.y(g.rows) / 2.;
                app.redraw(w, cx);
                timed_frames(w, cx, t, move |app, w, cx, scroll_frame| {
                    let scroll = ms(t);
                    let t = Instant::now();
                    let bytes = app.tabs[0].bytes(cx).unwrap();
                    document::write_new(&file("saved.xlsx"), &bytes).unwrap();
                    let save = ms(t);
                    let t = Instant::now();
                    let n = app.tabs[0].native().unwrap();
                    let Model::Sheet(s) = &mut n.model else {
                        unreachable!()
                    };
                    let csv = s.export_csv().unwrap().unwrap();
                    document::write_new(&file("csv"), &csv).unwrap();
                    let export = ms(t);
                    let (pdf, pdf_peak) = pdf_export(
                        || app.tabs[0].export_pdf(&mut Host(w.text_system().clone())),
                        &file("pdf"),
                    );
                    let result = json!({ "open": open, "load": load, "type": typing, "scroll": scroll,
                        "save": save, "export": export, "pdf": pdf, "pdfPeakMiB": pdf_peak, "rows": rows,
                        "firstCallback": { "open": open_frame, "scroll": scroll_frame } });
                    document::write_new(&file("json"), result.to_string().as_bytes()).unwrap();
                    cx.notify();
                });
            });
        });
    });
}
// The deck workflow: open, retype the first slide's title, switch through ten
// slides with each one drawn, save a PPTX copy and export a PDF.
fn deck(base: PathBuf, window: &mut Window, cx: &Context<Workspace>) {
    let file = move |ext: &str| base.with_added_extension(ext);
    cx.on_next_frame(window, move |app, w, cx| {
        let t = Instant::now();
        app.open(vec![file("pptx")], w, cx);
        let load = ms(t);
        timed_frames(w, cx, t, move |app, w, cx, open_frame| {
            let open = ms(t);
            let t = Instant::now();
            let n = app.tabs[0].native().unwrap();
            let Model::Slides(v) = &mut n.model else {
                unreachable!()
            };
            let slides = v.slides().len();
            let id = v.slide_text()[0].0;
            let host = &mut Host(w.text_system().clone());
            assert!(v.begin_edit(host, id, None));
            v.insert_text("Unsaved draft ");
            app.text_input_changed(w, cx);
            timed_frames(w, cx, t, move |app, w, cx, edit_frame| {
                let edit = ms(t);
                switch_slides(app, 1, Instant::now(), w, cx, move |app, w, cx, switch| {
                    let t = Instant::now();
                    let bytes = app.tabs[0].bytes(cx).unwrap();
                    document::write_new(&file("saved.pptx"), &bytes).unwrap();
                    let save = ms(t);
                    let (export, pdf_peak) = pdf_export(
                        || app.tabs[0].export_pdf(&mut Host(w.text_system().clone())),
                        &file("pdf"),
                    );
                    let result = json!({ "open": open, "load": load, "edit": edit, "switch": switch,
                        "save": save, "export": export, "pdfPeakMiB": pdf_peak, "slides": slides,
                        "firstCallback": { "open": open_frame, "edit": edit_frame } });
                    document::write_new(&file("json"), result.to_string().as_bytes()).unwrap();
                    cx.notify();
                });
            });
        });
    });
}
// The Markdown workflow, as tests/stress/perf/bench.mjs runs it on main: open
// to read, switch to split view and type a marker with each key drawn until
// the preview shows it, scroll both panes halfway, save, and convert to DOCX.
fn markdown(base: PathBuf, window: &mut Window, cx: &Context<Workspace>) {
    let file = move |ext: &str| base.with_added_extension(ext);
    cx.on_next_frame(window, move |app, w, cx| {
        let t = Instant::now();
        app.open(vec![file("md")], w, cx);
        let load = ms(t);
        timed_frames(w, cx, t, move |app, w, cx, open_frame| {
            let open = ms(t);
            app.action("Edit with preview", w, cx);
            let n = app.tabs[0].native().unwrap();
            let Model::Source { state, .. } = &n.model else {
                unreachable!()
            };
            // Type into prose in the middle of the note.
            let at = state.read(cx).value().find("This section tracks").unwrap_or(0);
            state.update(cx, |e, cx| e.set_selected_range(at..at, cx));
            after_paint(w, cx, move |app, w, cx| {
                type_markdown(app, 0, Instant::now(), w, cx, move |app, w, cx, typing| {
                    let t = Instant::now();
                    let n = app.tabs[0].native().unwrap();
                    let Model::Source { state, preview, .. } = &n.model else {
                        unreachable!()
                    };
                    preview.as_ref().unwrap().scroll_to(0.5);
                    let rows = state.read(cx).value().lines().count();
                    let line = state.read(cx).line_height().unwrap_or(px(20.));
                    state.update(cx, |e, cx| {
                        e.set_scroll_offset(point(px(0.), -line * (rows as f32 / 2.)), cx)
                    });
                    app.redraw(w, cx);
                    timed_frames(w, cx, t, move |app, _, cx, scroll_frame| {
                        let scroll = ms(t);
                        let t = Instant::now();
                        let bytes = app.tabs[0].bytes(cx).unwrap();
                        document::write_new(&file("saved.md"), &bytes).unwrap();
                        let save = ms(t);
                        assert!(String::from_utf8_lossy(&bytes).contains(MARKER));
                        let t = Instant::now();
                        let docx = office_convert_wasm::convert_inner(&bytes, "notes.md", "docx").unwrap();
                        document::write_new(&file("docx"), &docx).unwrap();
                        let export = ms(t);
                        let result = json!({ "open": open, "load": load, "edit": typing, "scroll": scroll,
                            "save": save, "export": export, "rows": rows,
                            "firstCallback": { "open": open_frame, "scroll": scroll_frame } });
                        document::write_new(&file("json"), result.to_string().as_bytes()).unwrap();
                        cx.notify();
                    });
                })
            });
        });
    });
}
const MARKER: &str = "writanmdperf";
fn type_markdown(
    app: &mut Workspace,
    i: usize,
    start: Instant,
    w: &mut Window,
    cx: &mut Context<Workspace>,
    done: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>, f64) + 'static,
) {
    let n = app.tabs[0].native().unwrap();
    let Model::Source { state, .. } = &n.model else {
        unreachable!()
    };
    let key = &MARKER[i..i + 1];
    state.update(cx, |e, cx| e.replace(key, w, cx));
    timed_frames(w, cx, start, move |app, w, cx, _| {
        if i + 1 < MARKER.len() {
            type_markdown(app, i + 1, start, w, cx, done)
        } else {
            preview_shows(app, start, w, cx, done)
        }
    })
}
// The preview parses in the background: wait for the frame that shows the marker.
fn preview_shows(
    app: &mut Workspace,
    start: Instant,
    w: &mut Window,
    cx: &mut Context<Workspace>,
    done: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>, f64) + 'static,
) {
    let n = app.tabs[0].native().unwrap();
    let Model::Source {
        preview: Some(p), ..
    } = &n.model
    else {
        unreachable!()
    };
    if p.view.read(cx).rendered_text().as_str().contains(MARKER) {
        return timed_frames(w, cx, start, move |app, w, cx, _| {
            done(app, w, cx, ms(start))
        });
    }
    cx.on_next_frame(w, move |app, w, cx| preview_shows(app, start, w, cx, done))
}
fn switch_slides(
    app: &mut Workspace,
    i: usize,
    start: Instant,
    w: &mut Window,
    cx: &mut Context<Workspace>,
    done: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>, f64) + 'static,
) {
    let n = app.tabs[0].native().unwrap();
    let Model::Slides(v) = &mut n.model else {
        unreachable!()
    };
    let len = v.slides().len();
    v.set_active(i % len);
    app.redraw(w, cx);
    timed_frames(w, cx, start, move |app, w, cx, _| {
        if i == 10 {
            done(app, w, cx, ms(start))
        } else {
            switch_slides(app, i + 1, start, w, cx, done)
        }
    })
}
fn type_cells(
    app: &mut Workspace,
    i: u32,
    start: Instant,
    w: &mut Window,
    cx: &mut Context<Workspace>,
    done: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>, f64) + 'static,
) {
    let n = app.tabs[0].native().unwrap();
    let Model::Sheet(s) = &mut n.model else {
        unreachable!()
    };
    s.set_input(
        0,
        office_core::model::CellRef::new(i, 1),
        &format!("Unsaved draft {i}"),
    );
    app.redraw(w, cx);
    timed_frames(w, cx, start, move |app, w, cx, _| {
        if i + 1 == 20 {
            done(app, w, cx, ms(start))
        } else {
            type_cells(app, i + 1, start, w, cx, done)
        }
    })
}
/// Exports a PDF to `path`: the milliseconds it took, writing included, and on
/// Linux the peak resident memory during the export in MiB.
fn pdf_export(
    export: impl FnOnce() -> anyhow::Result<Vec<u8>>,
    path: &std::path::Path,
) -> (f64, Option<f64>) {
    // Writing 5 to clear_refs resets the process's VmHWM peak to its current RSS.
    let reset = std::fs::write("/proc/self/clear_refs", "5").is_ok();
    let t = Instant::now();
    document::write_new(path, &export().unwrap()).unwrap();
    let time = ms(t);
    let peak = std::fs::read_to_string("/proc/self/status")
        .ok()
        .filter(|_| reset)
        .and_then(|s| {
            let line = s.lines().find(|l| l.starts_with("VmHWM:"))?;
            let kib: f64 = line.split_whitespace().nth(1)?.parse().ok()?;
            Some((kib / 1024. * 100.).round() / 100.)
        });
    (time, peak)
}
fn ms(t: Instant) -> f64 {
    t.elapsed().as_secs_f64() * 1000.
}
// Retain both frame intervals so a long second wait can be distinguished
// from time spent before the first callback. Keep the same two-frame metric.
fn timed_frames(
    window: &mut Window,
    cx: &Context<Workspace>,
    start: Instant,
    f: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>, f64) + 'static,
) {
    cx.on_next_frame(window, move |_, w, cx| {
        let first = ms(start);
        cx.on_next_frame(w, move |app, w, cx| f(app, w, cx, first))
    })
}
fn after_paint(
    window: &mut Window,
    cx: &Context<Workspace>,
    f: impl FnOnce(&mut Workspace, &mut Window, &mut Context<Workspace>) + 'static,
) {
    cx.on_next_frame(window, move |_, w, cx| cx.on_next_frame(w, f))
}

// A separate process exercises the remaining tabs, so its allocations and
// rendering don't get counted as part of the single-document Word trial.
pub fn workspace(root: PathBuf, w: &mut Window, cx: &Context<Workspace>) {
    cx.on_next_frame(w, move |app, w, cx| {
        // Render the Home palette before opening the first workspace file.
        // This exercises the command rows and their real icon assets.
        app.action("Command palette", w, cx);
        after_paint(w, cx, move |app, w, cx| {
            assert!(app.palette.take().is_some());
            app.focus_editor(w, cx);
            check_tab(root, 0, app, w, cx)
        })
    })
}

fn check_tab(
    root: PathBuf,
    index: usize,
    app: &mut Workspace,
    w: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let files = [
        "normal-sheet.xlsx",
        "normal-deck.pptx",
        "normal-notes.md",
        "normal-paper.pdf",
        "pixel.png",
    ];
    if index == files.len() {
        // Exercise both hosts of linked Excel tables against the same workbook.
        for name in ["linked.docx", "linked.pptx"] {
            let file = File::open(None, name, w, cx).unwrap();
            app.show(file, w, cx);
            let active = app.active;
            app.action("Excel insert 0", w, cx);
            assert!(app.status.is_empty(), "{}", app.status);
            let path = root.join(name);
            app.tabs[active].save(Some(&path), None, cx).unwrap();
            app.tabs[active] = File::open(Some(&path), name, w, cx).unwrap();
            assert!(app.excel_menu().iter().any(|(c, _)| c == "Excel refresh 0"));
            let Model::Sheet(s) = &mut app.tabs[0].native().unwrap().model else {
                unreachable!()
            };
            s.set_input(0, office_core::model::CellRef::new(0, 0), name);
            app.action("Excel refresh 0", w, cx);
            assert!(app.status.is_empty(), "{}", app.status);
            app.action("Excel unlink 0", w, cx);
            assert!(app.status.is_empty(), "{}", app.status);
            assert!(!app.excel_menu().iter().any(|(c, _)| c == "Excel refresh 0"));
            let bytes = app.tabs[active].bytes(cx).unwrap();
            assert!(
                !office_core::opc::Package::read(&bytes)
                    .unwrap()
                    .has("writan/excel-links.json")
            );
            app.action("Undo", w, cx);
            assert!(app.excel_menu().iter().any(|(c, _)| c == "Excel refresh 0"));
            app.action("Excel chart 0 0", w, cx);
            assert!(app.status.is_empty(), "{}", app.status);
            app.tabs[active].save(None, None, cx).unwrap();
            app.tabs[active] = File::open(Some(&path), name, w, cx).unwrap();
            assert!(app.excel_menu().iter().any(|(c, _)| c == "Excel refresh 1"));
            app.action("Excel toggle 1", w, cx);
            assert!(app.status.is_empty(), "{}", app.status);
            let before = app.tabs[active].revision(cx);
            app.activate(0, w, cx);
            let Model::Sheet(s) = &mut app.tabs[0].native().unwrap().model else {
                unreachable!()
            };
            s.set_input(
                0,
                office_core::model::CellRef::new(1, 1),
                if name.ends_with("docx") { "321" } else { "654" },
            );
            app.activate(active, w, cx);
            assert!(app.status.is_empty(), "{}", app.status);
            assert!(before != app.tabs[active].revision(cx));
            let refreshed = app.tabs[active].revision(cx);
            app.activate(0, w, cx);
            app.activate(active, w, cx);
            assert!(refreshed == app.tabs[active].revision(cx));
            app.action("Excel unlink 1", w, cx);
            assert!(!app.excel_menu().iter().any(|(c, _)| c == "Excel refresh 1"));
        }
        document::write_new(
            &root.join("passed.json"),
            serde_json::to_string(&files).unwrap().as_bytes(),
        )
        .unwrap();
        cx.quit();
        return;
    }
    let name = files[index];
    app.open(vec![root.join(name)], w, cx);
    assert_eq!(app.tabs.len(), index + 1, "{}", app.status);
    after_paint(w, cx, move |app, w, cx| {
        match index {
            0 => {
                use crate::sheet::{Move, SheetCmd};
                app.sheet_begin(Some("Workspace test".into()), false, w, cx)
                    .unwrap();
                app.sheet_commit(Move::None, false, w, cx);
                let Model::Sheet(s) = &mut app.tabs[index].native().unwrap().model else {
                    unreachable!()
                };
                s.select(0, (0, 0), (4, 3));
                app.sheet_cmd(
                    SheetCmd::InsertChart(office_core::model::ChartKind::Column),
                    w,
                    cx,
                );
                app.sheet_cmd(
                    SheetCmd::SetChart(Box::new(office_sheets::view::ChartPatch {
                        kind: Some(office_core::model::ChartKind::Line),
                        ..Default::default()
                    })),
                    w,
                    cx,
                );
                assert!(app.status.is_empty(), "{}", app.status);
            }
            1 => app.action("New slide", w, cx),
            2 => {
                app.action("Edit with preview", w, cx);
                app.tabs[index]
                    .source()
                    .unwrap()
                    .update(cx, |s, cx| s.replace("Workspace test ", w, cx));
            }
            3 => app.action("Rotate right", w, cx),
            _ => app.action("Flip horizontal", w, cx),
        }
        after_paint(w, cx, move |app, w, cx| {
            assert!(app.tabs[index].dirty(cx), "{name}: {}", app.status);
            if index != 2 {
                app.action("Undo", w, cx);
                if index == 0 {
                    let Model::Sheet(s) = &mut app.tabs[index].native().unwrap().model else {
                        unreachable!()
                    };
                    assert_eq!(
                        s.sheets()[0].charts[0].kind,
                        office_core::model::ChartKind::Column
                    );
                } else {
                    assert!(!app.tabs[index].dirty(cx), "{name} undo");
                }
                app.action("Redo", w, cx);
                assert!(app.tabs[index].dirty(cx), "{name} redo");
            }
            if index == 2 {
                return note_edits(root, index, name, app, w, cx);
            }
            reopen(root, index, name, app, w, cx);
        })
    })
}

// A note is clean again once its edit is taken back, and its outline and
// spelling follow the text.
fn note_edits(
    root: PathBuf,
    index: usize,
    name: &'static str,
    app: &mut Workspace,
    w: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let state = app.tabs[index].source().unwrap().clone();
    let typed = "Workspace test ".len();
    state.update(cx, |s, cx| {
        let at = s.cursor();
        s.set_selected_range(at - typed..at, cx);
        s.replace("", w, cx)
    });
    after_paint(w, cx, move |app, w, cx| {
        assert!(
            !app.tabs[index].dirty(cx),
            "{name} clean after removing the edit"
        );
        let n = app.tabs[index].native().unwrap();
        let Model::Source {
            state,
            preview: Some(p),
            ..
        } = &n.model
        else {
            unreachable!()
        };
        assert!(p.headings().len() > 3, "{name} outline");
        let state = state.clone();
        state.update(cx, |s, cx| s.replace("Workspace tset ", w, cx));
        after_paint(w, cx, move |app, w, cx| {
            assert!(app.tabs[index].dirty(cx), "{name} dirty after typing");
            // Spelling checks once typing pauses.
            spelled(root, index, name, state, 0, app, w, cx)
        })
    })
}

#[allow(clippy::too_many_arguments)]
fn spelled(
    root: PathBuf,
    index: usize,
    name: &'static str,
    state: Entity<gpui_component::input::EditorState>,
    frame: usize,
    app: &mut Workspace,
    w: &mut Window,
    cx: &mut Context<Workspace>,
) {
    let misspelled = state
        .read(cx)
        .diagnostics()
        .is_some_and(|d| d.iter().any(|e| e.range.len() == 4));
    if misspelled || !cfg!(target_os = "linux") {
        return reopen(root, index, name, app, w, cx);
    }
    assert!(frame < 600, "{name} spelling underlines tset");
    cx.on_next_frame(w, move |app, w, cx| {
        spelled(root, index, name, state, frame + 1, app, w, cx)
    });
}

fn reopen(
    root: PathBuf,
    index: usize,
    name: &'static str,
    app: &mut Workspace,
    w: &mut Window,
    cx: &mut Context<Workspace>,
) {
    // Dropping the tab without cleanup releases the lock exactly as a
    // process exit would. Recovery must never point at the original.
    let original = std::fs::read(root.join(name)).unwrap();
    app.tabs[index].checkpoint(cx).unwrap();
    drop(app.tabs.pop());
    app.recover(w, cx).unwrap();
    assert_eq!(app.tabs.len(), index + 1);
    assert!(app.tabs[index].dirty(cx));
    assert!(app.tabs[index].path().is_none());
    let path = root.join(format!("saved-{name}"));
    app.tabs[index]
        .save(Some(&path), app.prefs.versions().as_deref(), cx)
        .unwrap();
    assert!(!app.tabs[index].dirty(cx));
    assert_eq!(std::fs::read(root.join(name)).unwrap(), original);
    app.recover(w, cx).unwrap();
    assert_eq!(app.tabs.len(), index + 1);
    let File::Other(saved) = File::open(Some(&path), name, w, cx).unwrap() else {
        unreachable!()
    };
    match saved.model {
        Model::Sheet(s) => {
            assert_eq!(
                s.sheets()[0].charts[0].kind,
                office_core::model::ChartKind::Line
            );
            let rendered = office_slides::view::paint_sheet_chart(
                &mut Host(w.text_system().clone()),
                s.doc(),
                s.sheets(),
                &s.sheets()[0].charts[0],
                480.,
                288.,
            );
            assert!(rendered.is_some());
            assert_eq!(
                s.cell_info(0, office_core::model::CellRef::new(0, 0))
                    .display,
                "Workspace test"
            )
        }
        Model::Slides(s) => assert_eq!(s.slides().len(), 13),
        Model::Source { state, .. } => {
            assert!(state.read(cx).value().contains("Workspace tset"))
        }
        Model::Picture(p) if p.pdf() => assert_eq!(p.dimensions, (792, 612)),
        Model::Picture(p) => assert_eq!(
            image::load_from_memory(&p.bytes("png").unwrap())
                .unwrap()
                .to_rgb8()
                .get_pixel(1, 0)[0],
            255
        ),
    }
    check_tab(root, index + 1, app, w, cx);
}

/// Background load for bench/keyboard.py. With WRITAN_GPUI_PROBE_TICK_MS set,
/// a thread sends a change on that interval and the workspace renders again
/// for each one, as a live session's edits arriving from the network would.
pub fn tick(window: &mut Window, cx: &Context<Workspace>) {
    let Some(interval) = std::env::var("WRITAN_GPUI_PROBE_TICK_MS")
        .ok()
        .and_then(|ms| ms.parse().ok())
        .map(std::time::Duration::from_millis)
    else {
        return;
    };
    let (send, mut changes) = tokio::sync::mpsc::unbounded_channel::<()>();
    std::thread::spawn(move || {
        while send.send(()).is_ok() {
            std::thread::sleep(interval);
        }
    });
    cx.spawn_in(window, async move |this, cx| {
        while changes.recv().await.is_some() {
            if this.update(cx, |_, cx| cx.notify()).is_err() {
                break;
            }
        }
    })
    .detach();
}
