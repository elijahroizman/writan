//! Version history for presentations, workbooks, PDFs, Markdown, text and pictures, as main's
//! VersionHistory.tsx, VersionPreview.tsx and VersionTimeline.tsx: each saved version drawn
//! beside a timeline, and Restore, which puts the document back in place while what it is now
//! stays in the history; a version can also be named, opened as a copy or deleted. Word has its
//! own (`word_history.rs`), which lays its pages out live.
//!
//! A version is drawn as its PDF export, the pages each kind prints, and only the pages in
//! view are drawn, at most `KEPT` of them kept, so a long version costs no more than a short one.
use super::*;
use crate::ui::word_history::{day_name, time_of};
use std::sync::Arc;
use writan_history::Version;

/// Pages kept drawn at once.
const KEPT: usize = 8;
/// The width pages are drawn at, in pixels.
const DRAW_WIDTH: f32 = 1100.;

/// A version as its PDF, and each page drawn so far.
struct Shown {
    pdf: Arc<hayro::hayro_syntax::Pdf>,
    /// Each page's size in points.
    sizes: Vec<(f32, f32)>,
    /// Drawn pages, least recently used first.
    drawn: Vec<(usize, Arc<RenderImage>)>,
    /// Pages being drawn now.
    drawing: Vec<usize>,
}

pub struct Panel {
    /// The tab's file, by path.
    path: PathBuf,
    /// The tab, by the address of its model.
    key: usize,
    list: Vec<Version>,
    selected: usize,
    /// The version shown: its id and pages, or why it couldn't be read.
    shown: Option<(String, Result<Shown, String>)>,
    scroll: f32,
    renaming: Option<Entity<InputState>>,
    menu: bool,
    focus: FocusHandle,
}

fn tab_key(f: &File) -> usize {
    match f {
        File::Word(t) => &**t as *const Tab as usize,
        File::Other(n) => &**n as *const crate::file::Native as usize,
    }
}

fn root() -> Option<PathBuf> {
    crate::storage::history_dir()
}
fn read(path: &std::path::Path, id: &str) -> Result<Vec<u8>, String> {
    let root = root().ok_or("No profile directory")?;
    writan_history::read(&root, path.to_string_lossy().into_owned(), id.into())
}
fn list(path: &std::path::Path) -> Vec<Version> {
    root()
        .and_then(|r| writan_history::list(&r, path.to_string_lossy().into_owned()).ok())
        .unwrap_or_default()
}
/// "Today at 10:27", "18 Nov at 10:39".
fn when(ms: u64) -> String {
    format!("{} at {}", day_name(ms), time_of(ms))
}

impl Workspace {
    /// Opens Version history for the tab in front, which isn't a Word document.
    pub fn open_version_panel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(tab) = self.tabs.get(self.active) else {
            return;
        };
        let Some(path) = tab.path().cloned() else {
            self.status = "Save a file first".into();
            return;
        };
        let focus = cx.focus_handle();
        focus.focus(w, cx);
        self.collab.versions = Some(Panel {
            list: list(&path),
            key: tab_key(tab),
            path,
            selected: 0,
            shown: None,
            scroll: 0.,
            renaming: None,
            menu: false,
            focus,
        });
        self.show_panel_version(w, cx);
        cx.notify()
    }
    fn close_version_panel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        self.collab.versions = None;
        self.focus_editor(w, cx);
        cx.notify()
    }
    /// The tab the panel is for, while it's still open.
    fn panel_tab(&self) -> Option<usize> {
        let p = self.collab.versions.as_ref()?;
        self.tabs.iter().position(|f| tab_key(f) == p.key)
    }

    /// Reads the picked version and makes its PDF, if it isn't the one shown.
    fn show_panel_version(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(index) = self.panel_tab() else {
            self.collab.versions = None;
            return;
        };
        let name = self.tabs[index].name().to_owned();
        let Some(p) = self.collab.versions.as_mut() else {
            return;
        };
        let Some(version) = p.list.get(p.selected).cloned() else {
            p.shown = None;
            return;
        };
        if p.shown.as_ref().is_some_and(|(id, _)| *id == version.id) {
            return;
        }
        p.scroll = 0.;
        let shown = read(&p.path, &version.id).and_then(|bytes| {
            let pdf = if file::extension(&name) == "pdf" {
                bytes
            } else {
                let mut f = File::from_bytes(None, &name, Some(bytes.into()), w, cx)
                    .map_err(|e| e.to_string())?;
                let mut host = Host(w.text_system().clone());
                match &f {
                    File::Other(n) if matches!(n.model, Model::Source { .. }) => {
                        let bytes = f.bytes(cx).map_err(|e| e.to_string())?;
                        crate::pdf::source_pdf(&name, &bytes, &mut host)
                    }
                    _ => f.export_pdf(&mut host),
                }
                .map_err(|e| e.to_string())?
            };
            let pdf = hayro::hayro_syntax::Pdf::new(pdf)
                .map_err(|_| "This version couldn’t be read.".to_string())?;
            let sizes = pdf
                .pages()
                .iter()
                .map(|pg| pg.render_dimensions())
                .collect();
            Ok(Shown {
                pdf: Arc::new(pdf),
                sizes,
                drawn: vec![],
                drawing: vec![],
            })
        });
        let p = self.collab.versions.as_mut().unwrap();
        p.shown = Some((
            version.id,
            shown.map_err(|_| "This version couldn’t be read.".to_string()),
        ));
    }

    fn step_panel(&mut self, to: isize, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.collab.versions.as_mut() {
            let last = p.list.len().saturating_sub(1) as isize;
            p.selected = to.clamp(0, last) as usize;
            p.renaming = None;
            p.menu = false;
        }
        self.show_panel_version(w, cx);
        cx.notify()
    }
    fn refresh_panel(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = self.collab.versions.as_mut() {
            let list = list(&p.path);
            let id = p.list.get(p.selected).map(|x| x.id.clone());
            p.selected = id
                .and_then(|id| list.iter().position(|x| x.id == id))
                .unwrap_or(0);
            p.list = list;
            p.shown = None;
        }
        self.show_panel_version(w, cx);
        cx.notify()
    }

    /// Draws the pages in view that aren't drawn yet, off the window's thread.
    fn draw_panel_pages(&mut self, wanted: Vec<usize>, cx: &mut Context<Self>) {
        let Some(p) = self.collab.versions.as_mut() else {
            return;
        };
        let Some((id, Ok(s))) = p.shown.as_mut() else {
            return;
        };
        for page in wanted {
            if s.drawn.iter().any(|(i, _)| *i == page) || s.drawing.contains(&page) {
                continue;
            }
            s.drawing.push(page);
            let (pdf, id) = (s.pdf.clone(), id.clone());
            cx.spawn(async move |this, cx| {
                let image = cx
                    .background_executor()
                    .spawn(async move {
                        let pixmap = crate::picture::pixmap(&pdf, page, DRAW_WIDTH).ok()?;
                        let (w, h) = (pixmap.width() as u32, pixmap.height() as u32);
                        let mut bytes = pixmap.data_as_u8_slice().to_vec();
                        for px in bytes.as_chunks_mut::<4>().0 {
                            px.swap(0, 2)
                        }
                        let img = image::RgbaImage::from_raw(w, h, bytes)?;
                        Some(Arc::new(RenderImage::new([image::Frame::new(img)])))
                    })
                    .await;
                let _ = this.update(cx, |app, cx| {
                    let Some(p) = app.collab.versions.as_mut() else {
                        return;
                    };
                    let Some((now, Ok(s))) = p.shown.as_mut() else {
                        return;
                    };
                    if *now != id {
                        return;
                    }
                    s.drawing.retain(|i| *i != page);
                    if let Some(image) = image {
                        s.drawn.push((page, image));
                        if s.drawn.len() > KEPT {
                            let (_, old) = s.drawn.remove(0);
                            cx.drop_image(old, None);
                        }
                    }
                    cx.notify()
                });
            })
            .detach();
        }
    }

    /// Restores the picked version in place after asking, as main does. What the document is
    /// now stays in the history.
    fn restore_panel_version(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(index), Some(p)) = (self.panel_tab(), self.collab.versions.as_ref()) else {
            return;
        };
        let Some(version) = p.list.get(p.selected).cloned() else {
            return;
        };
        let day = day_name(version.time);
        let recent = matches!(day.as_str(), "Today" | "Yesterday");
        let at = format!(
            "{} at {}",
            if recent {
                day.to_lowercase()
            } else {
                day.clone()
            },
            time_of(version.time)
        );
        let detail = format!(
            "The document goes back to how it was {}{at}. What it is now stays in the history, so you can come back to it.",
            if recent { "" } else { "on " }
        );
        let mut ask = crate::prompt::Ask::confirm(
            format!("Restore this version of “{}”?", self.tabs[index].title()),
            Some(&detail),
            "Restore",
            false,
        );
        ask.kind = crate::prompt::Kind::Info;
        self.ask(ask, w, cx, move |app, answer, w, cx| {
            if answer != 1 {
                return;
            }
            if let Err(e) = app.restore_panel_now(&version, &at, w, cx) {
                app.status = e.to_string()
            }
            if let Some(p) = app.collab.versions.as_mut() {
                p.selected = 0;
            }
            app.refresh_panel(w, cx);
        });
    }
    fn restore_panel_now(
        &mut self,
        version: &Version,
        at: &str,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        let index = self
            .panel_tab()
            .ok_or_else(|| anyhow::anyhow!("The document closed."))?;
        let path = self.collab.versions.as_ref().unwrap().path.clone();
        let versions = self.prefs.versions();
        if self.tabs[index].dirty(cx)
            && let Some(warning) = self.tabs[index].save(None, versions.as_deref(), cx)?
        {
            self.status = warning
        }
        let bytes = read(&path, &version.id).map_err(anyhow::Error::msg)?;
        let original = std::fs::read(&path).ok().map(|b| blake3::hash(&b));
        if let Some(root) = versions.as_deref() {
            writan_history::remember_original(root, &path);
        }
        crate::document::replace(&path, original, &bytes)?;
        if let Some(root) = versions.as_deref() {
            writan_history::record(
                root,
                &path,
                &bytes,
                Some(format!("Restored from {at}")),
                writan_history::stamp(&path),
            )?;
        }
        // The tab opens the restored file in place; a shared one stops following first.
        self.stop_sharing(index);
        let name = self.tabs[index].name().to_owned();
        let fresh = File::from_bytes(Some(&path), &name, Some(bytes.into()), w, cx)?;
        let _ = self.tabs[index].clear_snapshot();
        self.tabs[index] = fresh;
        if let Some(p) = self.collab.versions.as_mut() {
            p.key = tab_key(&self.tabs[index]);
        }
        self.redraw(w, cx);
        Ok(())
    }
    fn open_panel_copy(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let (Some(index), Some(p)) = (self.panel_tab(), self.collab.versions.as_ref()) else {
            return;
        };
        let Some(version) = p.list.get(p.selected).cloned() else {
            return;
        };
        let ext = file::extension(self.tabs[index].name());
        let stamp = version.label.clone().unwrap_or_else(|| {
            format!(
                "{} {}",
                day_name(version.time),
                time_of(version.time).replace(':', ".")
            )
        });
        let name = format!("{} ({stamp}).{ext}", self.tabs[index].title());
        match read(&p.path, &version.id)
            .map_err(anyhow::Error::msg)
            .and_then(|bytes| File::from_bytes(None, &name, Some(bytes.into()), w, cx))
        {
            Ok(f) => {
                self.collab.versions = None;
                self.show(f, w, cx)
            }
            Err(e) => self.status = e.to_string(),
        }
    }
    fn delete_panel_version(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.collab.versions.as_ref() else {
            return;
        };
        let Some(version) = p.list.get(p.selected).cloned() else {
            return;
        };
        let path = p.path.clone();
        let ask = crate::prompt::Ask::confirm(
            "Delete this version?",
            Some("This copy is deleted for good."),
            "Delete",
            true,
        );
        self.ask(ask, w, cx, move |app, answer, w, cx| {
            if answer != 1 {
                return;
            }
            if let Some(root) = root()
                && let Err(e) = writan_history::delete(
                    &root,
                    path.to_string_lossy().into_owned(),
                    version.id.clone(),
                )
            {
                app.status = e
            }
            app.refresh_panel(w, cx)
        });
    }
    fn rename_panel_version(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.collab.versions.as_mut() else {
            return;
        };
        let (Some(version), Some(input)) = (p.list.get(p.selected).cloned(), p.renaming.take())
        else {
            return;
        };
        let label = input.read(cx).value().trim().to_owned();
        if label != version.label.clone().unwrap_or_default()
            && let Some(root) = root()
            && let Err(e) = writan_history::label(
                &root,
                p.path.to_string_lossy().into_owned(),
                version.id.clone(),
                (!label.is_empty()).then_some(label),
            )
        {
            self.status = e
        }
        p.focus.clone().focus(w, cx);
        self.refresh_panel(w, cx)
    }
    fn begin_panel_rename(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.collab.versions.as_ref() else {
            return;
        };
        let label = p
            .list
            .get(p.selected)
            .and_then(|v| v.label.clone())
            .unwrap_or_default();
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .placeholder("Name this version. Named versions are always kept.")
                .default_value(label)
        });
        let sub = cx.subscribe_in(
            &input,
            w,
            |app, _, e: &gpui_component::input::InputEvent, w, cx| {
                if let gpui_component::input::InputEvent::PressEnter { .. } = e {
                    app.rename_panel_version(w, cx)
                }
            },
        );
        sub.detach();
        input.focus_handle(cx).focus(w, cx);
        let p = self.collab.versions.as_mut().unwrap();
        p.renaming = Some(input);
        p.menu = false;
        cx.notify()
    }
    fn panel_key(&mut self, e: &KeyDownEvent, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.collab.versions.as_ref() else {
            return;
        };
        if p.renaming
            .as_ref()
            .is_some_and(|r| r.focus_handle(cx).is_focused(w))
        {
            if e.keystroke.key == "escape" {
                let p = self.collab.versions.as_mut().unwrap();
                p.renaming = None;
                p.focus.clone().focus(w, cx);
                cx.notify();
            }
            return;
        }
        let i = p.selected as isize;
        let last = p.list.len() as isize - 1;
        match e.keystroke.key.as_str() {
            "escape" if p.menu => {
                self.collab.versions.as_mut().unwrap().menu = false;
                cx.notify()
            }
            "escape" => self.close_version_panel(w, cx),
            // The timeline runs oldest to newest, left to right; the list is newest first.
            "left" | "up" => self.step_panel(i + 1, w, cx),
            "right" | "down" => self.step_panel(i - 1, w, cx),
            "home" => self.step_panel(last, w, cx),
            "end" => self.step_panel(0, w, cx),
            "pageup" | "pagedown" => {
                let p = self.collab.versions.as_mut().unwrap();
                p.scroll = (p.scroll
                    + if e.keystroke.key == "pageup" {
                        -600.
                    } else {
                        600.
                    })
                .max(0.);
                cx.notify()
            }
            _ => return,
        }
        cx.stop_propagation()
    }

    /// Paints the shown version's pages fitted to the width, from its scroll, and asks for the
    /// ones in view that aren't drawn yet.
    fn paint_panel(&mut self, b: Bounds<Pixels>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(p) = self.collab.versions.as_mut() else {
            return;
        };
        let Some((_, Ok(s))) = p.shown.as_mut() else {
            return;
        };
        let width = f32::from(b.size.width);
        let height = f32::from(b.size.height);
        let widest = s.sizes.iter().map(|s| s.0).fold(1., f32::max);
        let z = ((width - 64.) / widest).clamp(0.1, 1.6);
        let total: f32 = s.sizes.iter().map(|(_, h)| h * z + 16.).sum::<f32>() + 32.;
        p.scroll = p.scroll.clamp(0., (total - height).max(0.));
        let mut top = 24. - p.scroll;
        let mut wanted = vec![];
        for (i, (pw, ph)) in s.sizes.iter().enumerate() {
            let (pw, ph) = (pw * z, ph * z);
            if top > height {
                break;
            }
            if top + ph > 0. {
                let bounds = Bounds::new(
                    b.origin + point(px((width - pw) / 2.), px(top)),
                    size(px(pw), px(ph)),
                );
                w.paint_quad(fill(bounds, rgb(0xffffff)));
                match s.drawn.iter().position(|(k, _)| *k == i) {
                    Some(k) => {
                        let entry = s.drawn.remove(k);
                        let _ = w.paint_image(
                            bounds,
                            bounds,
                            Corners::default(),
                            entry.1.clone(),
                            0,
                            false,
                        );
                        s.drawn.push(entry);
                    }
                    None => wanted.push(i),
                }
            }
            top += ph + 16.;
        }
        if !wanted.is_empty() {
            let this = cx.entity().downgrade();
            cx.defer(move |cx| {
                let _ = this.update(cx, |app, cx| app.draw_panel_pages(wanted, cx));
            });
        }
    }

    /// Version history over the window, while it's open.
    pub fn version_panel_layer(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let p = self.collab.versions.as_ref()?;
        let index = self.panel_tab()?;
        let tab = &self.tabs[index];
        let version = p.list.get(p.selected);
        let dirty = tab.dirty(cx);
        let view = cx.entity();
        let center = |text: &'static str| {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(tc().fg_faint)
                .child(text)
        };
        let canvas_area = match (&p.shown, p.list.is_empty()) {
            (_, true) => center(
                "No versions yet. Each time you save (or autosave), Writan keeps a copy here.",
            )
            .into_any_element(),
            (Some((_, Err(_))), _) => center("This version couldn’t be read.").into_any_element(),
            _ => div()
                .id("version-pages")
                .size_full()
                .on_scroll(cx.listener(|a, e: &ScrollEvent, _, cx| {
                    if let Some(p) = a.collab.versions.as_mut() {
                        p.scroll = (p.scroll - f32::from(e.delta.pixel_delta(px(32.)).y)).max(0.);
                    }
                    cx.notify()
                }))
                .child(
                    canvas(
                        |_, _, _| (),
                        move |b, _, w, cx| {
                            // Pages stay inside the canvas, under the dock.
                            w.with_content_mask(Some(ContentMask { bounds: b }), |w| {
                                view.update(cx, |a, cx| a.paint_panel(b, w, cx))
                            })
                        },
                    )
                    .size_full(),
                )
                .into_any_element(),
        };
        let title: SharedString = match version {
            Some(x) => x.label.clone().unwrap_or_else(|| when(x.time)).into(),
            None => tab.title().into(),
        };
        let facts: Vec<String> = version
            .map(|x| {
                let mut f = vec![];
                if x.label.is_some() {
                    f.push(when(x.time));
                }
                if p.selected == 0 {
                    f.push("Latest".into());
                }
                match x.source.as_str() {
                    "original" => f.push("Before Writan first saved it".into()),
                    "outside" => f.push("Changed in another app".into()),
                    _ => {}
                }
                if p.selected + 1 == p.list.len() {
                    f.push("Oldest kept".into())
                }
                f
            })
            .unwrap_or_default();
        let can_restore = version.is_some() && !(p.selected == 0 && !dirty);
        let square = |id: &'static str, name: &'static str| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(id)
                .size(px(28.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(7.))
                .cursor_pointer()
                .hover(|s| s.bg(tc().hover))
                .child(crate::icons::icon(name))
        };
        let pill = |id: &'static str, label: &'static str| {
            div()
                .id(id)
                .role(Role::Button)
                .aria_label(label)
                .px(px(12.))
                .h(px(30.))
                .flex()
                .items_center()
                .rounded(px(7.))
                .cursor_pointer()
                .child(label)
        };
        let mut head = div().flex().items_center().gap(px(8.)).p(px(12.)).child(
            div().flex_1().min_w_0().child(match &p.renaming {
                Some(input) => div().child(Input::new(input)).into_any_element(),
                None => div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .id("Name version")
                            .cursor_pointer()
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_size(px(15.))
                            .truncate()
                            .child(title)
                            .when(version.is_some(), |d| {
                                d.on_click(cx.listener(|a, _, w, cx| a.begin_panel_rename(w, cx)))
                            }),
                    )
                    .when(!facts.is_empty(), |c| {
                        c.child(
                            div()
                                .text_size(px(12.))
                                .text_color(tc().fg_faint)
                                .child(facts.join(", ")),
                        )
                    })
                    .into_any_element(),
            }),
        );
        if version.is_some() {
            head = head
                .child(
                    square("Version menu", "Menu").on_click(cx.listener(|a, _, _, cx| {
                        if let Some(p) = a.collab.versions.as_mut() {
                            p.menu = !p.menu
                        }
                        cx.notify()
                    })),
                )
                .child(
                    pill("Restore version", "Restore")
                        .map(|d| {
                            if can_restore {
                                d.bg(tc().accent).text_color(tc().accent_fg)
                            } else {
                                d.bg(tc().press).text_color(tc().fg_faint)
                            }
                        })
                        .when(can_restore, |d| {
                            d.on_click(cx.listener(|a, _, w, cx| a.restore_panel_version(w, cx)))
                        }),
                );
        }
        head = head.child(
            square("Close versions", "X")
                .on_click(cx.listener(|a, _, w, cx| a.close_version_panel(w, cx))),
        );
        // The timeline: oldest on the left, one tick a version, grouped by day.
        let mut timeline = div().flex().flex_wrap().items_end().gap(px(10.)).flex_1();
        let mut day = String::new();
        let mut group = div().flex().items_end().gap(px(3.));
        let n = p.list.len();
        let label = |d: String| div().text_size(px(10.)).text_color(tc().fg_faint).child(d);
        for k in 0..n {
            let i = n - 1 - k;
            let x = &p.list[i];
            let name = day_name(x.time);
            if name != day && !day.is_empty() {
                timeline = timeline.child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(2.))
                        .child(label(day.clone()))
                        .child(group),
                );
                group = div().flex().items_end().gap(px(3.));
            }
            day = name;
            let on = i == p.selected;
            let tip = format!(
                "{}{}",
                when(x.time),
                x.label
                    .as_ref()
                    .map(|l| format!(" · {l}"))
                    .unwrap_or_default()
            );
            group = group.child(
                div()
                    .id(("version-tick", i))
                    .w(px(if on { 4. } else { 3. }))
                    .h(px(if x.label.is_some() { 20. } else { 14. }))
                    .rounded(px(2.))
                    .cursor_pointer()
                    .bg(if on { tc().accent } else { tc().press })
                    .tooltip(move |w, cx| {
                        gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                    })
                    .on_click(cx.listener(move |a, _, w, cx| a.step_panel(i as isize, w, cx))),
            );
        }
        if n > 0 {
            timeline = timeline.child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(2.))
                    .child(label(day))
                    .child(group),
            );
        }
        let i = p.selected as isize;
        let foot = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .p(px(12.))
            .border_t_1()
            .border_color(tc().line)
            .when(n > 0, |r| {
                r.child(
                    square("Older version", "ArrowLeft")
                        .on_click(cx.listener(move |a, _, w, cx| a.step_panel(i + 1, w, cx))),
                )
                .child(timeline)
                .child(
                    square("Newer version", "ArrowRight")
                        .on_click(cx.listener(move |a, _, w, cx| a.step_panel(i - 1, w, cx))),
                )
            })
            .when(dirty, |r| {
                r.child(div().flex_1()).child(
                    pill("Save version", "Save version")
                        .bg(tc().field)
                        .tooltip(|w, cx| {
                            gpui_component::tooltip::Tooltip::new(
                                "Save the document now, as a new version",
                            )
                            .build(w, cx)
                        })
                        .on_click(cx.listener(|a, _, w, cx| {
                            if let Some(index) = a.panel_tab() {
                                a.active = index;
                                a.action("Save", w, cx);
                            }
                            a.refresh_panel(w, cx)
                        })),
                )
            });
        let menu = p.menu.then(|| {
            let entry = |id: &'static str, label: String| {
                div()
                    .id(id)
                    .role(Role::Button)
                    .aria_label(label.clone())
                    .h(px(28.))
                    .px(px(10.))
                    .flex()
                    .items_center()
                    .rounded(px(6.))
                    .cursor_pointer()
                    .hover(|s| s.bg(tc().field))
                    .child(label)
            };
            div()
                .flex()
                .flex_col()
                .absolute()
                .bottom(px(110.))
                .right(px(110.))
                .w(px(200.))
                .p(px(5.))
                .rounded(px(9.))
                .bg(tc().raised)
                .shadow_lg()
                .occlude()
                .child(
                    entry(
                        "Rename version",
                        if version.is_some_and(|x| x.label.is_some()) {
                            "Rename…".into()
                        } else {
                            "Name this version…".into()
                        },
                    )
                    .on_click(cx.listener(|a, _, w, cx| a.begin_panel_rename(w, cx))),
                )
                .child(
                    entry("Open version copy", "Open as a copy".into())
                        .on_click(cx.listener(|a, _, w, cx| a.open_panel_copy(w, cx))),
                )
                .child(div().h(px(1.)).my(px(4.)).bg(tc().selected))
                .child(
                    entry("Delete version", "Delete version".into())
                        .text_color(tc().danger)
                        .on_click(cx.listener(|a, _, w, cx| a.delete_panel_version(w, cx))),
                )
        });
        Some(
            div()
                .absolute()
                .inset_0()
                .occlude()
                .bg(tc().scrim)
                .p(px(24.))
                .track_focus(&p.focus)
                .on_key_down(cx.listener(|a, e: &KeyDownEvent, w, cx| a.panel_key(e, w, cx)))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .size_full()
                        .relative()
                        .rounded(px(12.))
                        .bg(tc().raised)
                        .shadow_lg()
                        .overflow_hidden()
                        .child(div().flex_1().min_h_0().bg(tc().panel).child(canvas_area))
                        .child(
                            div()
                                .flex()
                                .flex_col()
                                .border_t_1()
                                .border_color(tc().line)
                                .child(head)
                                .child(foot),
                        )
                        .children(menu),
                )
                .into_any_element(),
        )
    }
}
