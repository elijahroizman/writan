// Viewing and arranging a PDF's pages: the page list and outline on the
// left, the page commands and document details in the inspector, the zoom
// and page bar under the pages, and the page list's context menu. Buttons
// send typed `PageCmd`s. Annotation and form tools are in pdf_ui.rs.
use super::*;
use crate::picture::Action;

/// Each row of the page list.
const THUMB_ROW: f32 = 230.;

/// Where a page dragged to `at` would go: before the page under it, or after
/// it past its middle, as main's Sidebar.
fn thumb_target(list: &UniformListScrollHandle, at: Point<Pixels>, count: usize) -> usize {
    let handle = list.0.borrow().base_handle.clone();
    let y = f32::from(at.y - handle.bounds().top() - handle.offset().y);
    let i = (y / THUMB_ROW)
        .floor()
        .clamp(0., count.saturating_sub(1) as f32);
    let past = y - i * THUMB_ROW > THUMB_ROW / 2.;
    (i as usize + usize::from(past)).min(count)
}

#[derive(Clone, Debug, PartialEq)]
pub enum PageCmd {
    Go(usize),
    /// A page action on the current page, or on a page from its menu.
    Act(Option<usize>, Action),
    Zoom(crate::pdf_view::Zoom),
    Menu(Option<(Point<Pixels>, usize)>),
    /// A page dragged in the page list to another place.
    MovePage(usize, usize),
    InsertFile(usize),
    Extract(usize),
    Outline(bool),
    ToggleBookmark(usize),
    Copy,
    SelectAll,
    ToWord,
    CancelWord,
    /// Opens the page number box.
    PageBox,
    Find,
    /// Goes to an outline entry: a page and a spot on it, or a web address.
    Bookmark(usize),
}
impl PageCmd {
    pub fn from_name(name: &str) -> Option<Self> {
        use crate::pdf_view::Zoom;
        if let Some(i) = name.strip_prefix("Page ").and_then(|s| s.parse().ok()) {
            return Some(Self::Go(i));
        }
        Some(match name {
            "Plus" | "Zoom in" => Self::Zoom(Zoom::In),
            "Minus" | "Zoom out" => Self::Zoom(Zoom::Out),
            "Actual size" => Self::Zoom(Zoom::Actual),
            "Fit" | "Fit width" => Self::Zoom(Zoom::Width),
            "Fit page" => Self::Zoom(Zoom::Page),
            "Copy" => Self::Copy,
            // PDF text can't be replaced, so Replace opens Find.
            "Find" | "Replace" => Self::Find,
            "Select All" => Self::SelectAll,
            "Insert PDF" => Self::InsertFile(usize::MAX),
            "Extract" => Self::Extract(usize::MAX),
            "Word (.docx)" => Self::ToWord,
            "PDF outlines" => Self::Outline(true),
            "PDF thumbnails" => Self::Outline(false),
            _ => return None,
        })
    }
}

fn nb(id: impl Into<SharedString>, cmd: PageCmd, cx: &Context<Workspace>) -> Button {
    let id: SharedString = id.into();
    row()
        .id(ElementId::Name(id.clone()))
        .role(Role::Button)
        .aria_label(crate::ui::a11y_name(&id))
        .h(px(28.))
        .rounded(px(7.))
        .cursor_pointer()
        .text_color(tc().fg_muted)
        .hover(|s| s.bg(tc().hover).text_color(tc().fg))
        .on_click(cx.listener(move |a, _, w, cx| a.page_cmd(cmd.clone(), w, cx)))
}
fn ntool(
    tip: &'static str,
    ico: &'static str,
    cmd: PageCmd,
    on: bool,
    cx: &Context<Workspace>,
) -> AnyElement {
    if !on {
        return row()
            .flex_1()
            .h(px(28.))
            .justify_center()
            .opacity(0.35)
            .child(icon(ico))
            .into_any_element();
    }
    nb(tip, cmd, cx)
        .justify_center()
        .flex_1()
        .child(icon(ico))
        .tooltip(move |w, cx| gpui_component::tooltip::Tooltip::new(tip).build(w, cx))
        .into_any_element()
}
fn nact(
    label: &'static str,
    ico: &'static str,
    cmd: PageCmd,
    on: bool,
    cx: &Context<Workspace>,
) -> AnyElement {
    let item = row().flex_1().px(px(6.)).gap(px(6.)).h(px(28.));
    if !on {
        return item
            .opacity(0.35)
            .child(icon(ico).size(px(15.)))
            .child(label)
            .into_any_element();
    }
    nb(label, cmd, cx)
        .flex_1()
        .px(px(6.))
        .gap(px(6.))
        .child(icon(ico).size(px(15.)))
        .child(label)
        .into_any_element()
}

/// A paper size's name, as on main.
pub fn paper(w: f32, h: f32) -> String {
    let (a, b) = (w.min(h), w.max(h));
    let near = |x: f32, y: f32| (x - y).abs() < 3.;
    if near(a, 612.) && near(b, 792.) {
        "US Letter".into()
    } else if near(a, 612.) && near(b, 1008.) {
        "US Legal".into()
    } else if near(a, 595.) && near(b, 842.) {
        "A4".into()
    } else if near(a, 420.) && near(b, 595.) {
        "A5".into()
    } else if near(a, 842.) && near(b, 1191.) {
        "A3".into()
    } else {
        format!(
            "{} × {} mm",
            (w / 72. * 25.4).round(),
            (h / 72. * 25.4).round()
        )
    }
}

impl Workspace {
    /// Runs a named viewing or page command on a PDF tab.
    pub fn page_named(&mut self, name: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let pdf = matches!(self.tabs.get(self.active), Some(File::Other(n)) if matches!(&n.model, Model::Picture(p) if p.pdf()));
        if !pdf {
            return false;
        }
        match PageCmd::from_name(name) {
            Some(cmd) => {
                self.page_cmd(cmd, w, cx);
                true
            }
            None => false,
        }
    }
    pub fn page_cmd(&mut self, cmd: PageCmd, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.menu.clear();
        if let Err(e) = self.run_page_cmd(cmd, w, cx) {
            self.status = e.to_string();
        }
        self.redraw(w, cx)
    }
    fn run_page_cmd(
        &mut self,
        cmd: PageCmd,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> anyhow::Result<()> {
        use crate::pdf_view::Zoom;
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return Ok(());
        };
        let Model::Picture(p) = &mut n.model else {
            return Ok(());
        };
        if let Some(pages) = &mut n.pages {
            pages.menu = None;
        }
        match cmd {
            PageCmd::Go(page) => {
                p.flush_ink()?;
                p.go(page)?;
            }
            PageCmd::Act(page, action) => {
                p.flush(cx)?;
                p.view.selected = None;
                match page {
                    Some(page) => p.act_on(page, action)?,
                    None => p.act(action)?,
                }
            }
            PageCmd::MovePage(from, to) => {
                p.flush(cx)?;
                p.move_page(from, to)?;
            }
            PageCmd::Zoom(z) => {
                let Some(pages) = &mut n.pages else {
                    return Ok(());
                };
                let current = pages.scale();
                // Keep the middle of the view still, or bring the page's top
                // into view for Fit page, as main's setZoom.
                pages.hold(pages.anchor_middle(z == Zoom::Page));
                match z {
                    Zoom::In | Zoom::Out => {
                        n.fit = false;
                        n.zoom = crate::pages::step_zoom(current, z == Zoom::In);
                    }
                    Zoom::Actual => {
                        n.fit = false;
                        n.zoom = 1.;
                    }
                    Zoom::Width | Zoom::Page => {
                        n.fit = true;
                        pages.fit_page = p.page;
                        pages.mode = if z == Zoom::Width {
                            crate::pages::ZoomMode::Width
                        } else {
                            crate::pages::ZoomMode::Page
                        };
                    }
                }
            }
            PageCmd::Menu(menu) => {
                if let Some(pages) = &mut n.pages {
                    pages.menu = menu;
                }
            }
            PageCmd::InsertFile(page) => {
                p.flush(cx)?;
                if page != usize::MAX {
                    p.go(page)?;
                }
                return self.pick_pdf(w, cx);
            }
            PageCmd::Extract(page) => {
                let page = if page == usize::MAX { p.page } else { page };
                p.flush(cx)?;
                let data = p.extract(page)?;
                let title = n.name.trim_end_matches(".pdf").to_string();
                return self.save_copy_as(format!("{title} (page {}).pdf", page + 1), data, w, cx);
            }
            PageCmd::Outline(show) => p.act(Action::Outline(show))?,
            PageCmd::ToggleBookmark(i) => {
                if let Some(pages) = &mut n.pages
                    && !pages.toggled.remove(&i)
                {
                    pages.toggled.insert(i);
                }
            }
            PageCmd::PageBox => {
                self.open_page_box(w, cx);
                return Ok(());
            }
            PageCmd::Find => {
                self.open_find(false, w, cx);
                return Ok(());
            }
            PageCmd::Bookmark(i) => {
                let Some(entry) = p.outline.as_ref().and_then(|o| o.get(i)) else {
                    return Ok(());
                };
                let (page, y, url) = (entry.page, entry.y, entry.url.clone());
                match (page, url) {
                    (Some(page), _) => {
                        self.go_to_spot(page, y, w, cx);
                        return Ok(());
                    }
                    (None, Some(url)) if crate::pdf_links::safe(&url) => cx.open_url(&url),
                    _ => {}
                }
            }
            PageCmd::Copy => {
                if let Some(text) = p.copied() {
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                }
            }
            PageCmd::SelectAll => {
                p.view.tool = crate::annotation::Tool::Select;
                p.select_all();
            }
            PageCmd::ToWord => return self.pdf_to_word(w, cx),
            PageCmd::CancelWord => {
                if let Some(pages) = &mut n.pages {
                    pages.word = None;
                }
                self.status = "Conversion cancelled".into();
            }
        }
        Ok(())
    }

    /// Keys that move through a PDF's pages.
    pub fn page_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return false;
        };
        let Model::Picture(p) = &mut n.model else {
            return false;
        };
        let primary = k.modifiers.platform || k.modifiers.control;
        let cmd = match k.key.as_str() {
            "c" if primary => PageCmd::Copy,
            "a" if primary => PageCmd::SelectAll,
            "home" if !primary => PageCmd::Go(0),
            "end" if !primary => PageCmd::Go(p.count - 1),
            "left" if !primary => PageCmd::Act(None, Action::Previous),
            "right" if !primary => PageCmd::Act(None, Action::Next),
            "up" | "down" | "pageup" | "pagedown" | "space" if !primary => {
                if let Some(pages) = &n.pages {
                    let view = pages.list.viewport_bounds().size.height;
                    let step = match k.key.as_str() {
                        "up" => -px(48.),
                        "down" => px(48.),
                        "pageup" => -(view - px(48.)),
                        "space" if k.modifiers.shift => -(view - px(48.)),
                        _ => view - px(48.),
                    };
                    pages.list.scroll_by(step);
                    crate::pages::Pages::after_scroll(cx.entity().downgrade(), p.generation, w);
                    cx.notify();
                }
                return true;
            }
            _ => return false,
        };
        self.page_cmd(cmd, w, cx);
        true
    }

    fn pick_pdf(&mut self, w: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<()> {
        self.pick_files(w, cx, |a, paths, _, _| {
            for path in paths
                .iter()
                .filter(|p| file::extension(&p.to_string_lossy()) == "pdf")
            {
                let result = std::fs::read(path)
                    .map_err(anyhow::Error::from)
                    .and_then(|bytes| {
                        let Some(n) = a.tabs.get_mut(a.active).and_then(File::native) else {
                            anyhow::bail!("Open a PDF")
                        };
                        let Model::Picture(p) = &mut n.model else {
                            anyhow::bail!("Open a PDF")
                        };
                        p.insert_pdf(bytes.into())
                    });
                if let Err(e) = result {
                    a.status = e.to_string();
                    break;
                }
            }
        })
    }

    fn pdf_to_word(&mut self, w: &mut Window, cx: &mut Context<Self>) -> anyhow::Result<()> {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return Ok(());
        };
        let name = n.name.clone();
        let Model::Picture(p) = &mut n.model else {
            return Ok(());
        };
        if n.pages.as_ref().is_some_and(|pg| pg.word.is_some()) {
            return Ok(());
        }
        p.flush(cx)?;
        let pdf = p
            .document()
            .ok_or_else(|| anyhow::anyhow!("Open a PDF to convert"))?;
        let source = name.clone();
        let ocr = p.extra.ocr.snapshot();
        let work = cx
            .background_executor()
            .spawn(async move { crate::convert::word_from_document(&pdf, &source, &ocr) });
        self.status = "Converting to Word…".into();
        let task = cx.spawn_in(w, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |a, w, cx| {
                for tab in &mut a.tabs {
                    if let Some(n) = tab.native()
                        && n.name == name
                        && let Some(pages) = &mut n.pages
                    {
                        pages.word = None;
                    }
                }
                let opened = result.and_then(|(bytes, image_only)| {
                    let copy = std::path::Path::new(&name).with_extension("docx");
                    let mut file =
                        File::from_bytes(None, &copy.to_string_lossy(), Some(bytes.into()), w, cx)?;
                    file.require_save_as();
                    a.show(file, w, cx);
                    Ok(image_only)
                });
                a.status = match opened {
                    Ok(true) => "This PDF contains only pictures and no text could be read".into(),
                    Ok(false) => String::new(),
                    Err(e) => format!("Couldn't convert this PDF · {e}"),
                };
                a.redraw(w, cx)
            });
        });
        if let Some(n) = self.tabs.get_mut(self.active).and_then(File::native)
            && let Some(pages) = &mut n.pages
        {
            pages.word = Some(task);
        }
        Ok(())
    }

    /// The page list and outline on the left.
    pub(super) fn pdf_navigator(&self, cx: &Context<Self>) -> Div {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return div();
        };
        let Model::Picture(p) = &n.model else {
            return div();
        };
        let outline = p.outline.is_some();
        let tabs = row()
            .mx(px(6.))
            .h(px(28.))
            .rounded(px(8.))
            .bg(tc().field)
            .children(
                [
                    ("Pages", PageCmd::Outline(false), !outline),
                    ("Outline", PageCmd::Outline(true), outline),
                ]
                .map(|(label, cmd, on)| {
                    nb(label, cmd, cx)
                        .flex_1()
                        .justify_center()
                        .when(on, |e| e.bg(tc().accent_soft).text_color(tc().accent_ink))
                        .child(label)
                }),
            );
        let panel = col()
            .flex_1()
            .min_h_0()
            .w_full()
            .gap(px(8.))
            .pt(px(8.))
            .bg(tc().block)
            .rounded(px(11.))
            .child(tabs);
        let panel = if let Some(entries) = &p.outline {
            panel.child(self.pdf_outline(entries, p.page, n.pages.as_deref(), cx))
        } else {
            panel.child(self.pdf_thumbnails(p, n.pages.as_deref(), cx))
        };
        col().h_full().w(px(244.)).p(px(8.)).child(panel)
    }

    fn pdf_thumbnails(
        &self,
        p: &crate::picture::Picture<crate::file::PictureImage>,
        pages: Option<&crate::pages::Pages>,
        cx: &Context<Self>,
    ) -> AnyElement {
        let view = cx.entity();
        let (current, count) = (p.page, p.count);
        // The drop line shows once a drag has started.
        let drop = pages.and_then(|pg| pg.dragging).filter(|d| d.moved);
        let list = uniform_list("navigator", count, move |range, w, cx| {
            range
                .map(|j| {
                    let preview = view.update(cx, |a, cx| a.pdf_thumbnail(j, w, cx));
                    let preview = preview
                        .rounded(px(4.))
                        .border_1()
                        .border_color(if j == current { tc().accent } else { tc().line });
                    let label = div().w(px(22.)).text_center().child((j + 1).to_string());
                    let before = drop.is_some_and(|d| d.to == j);
                    let after = drop.is_some_and(|d| d.to == count && j + 1 == count);
                    let line = col()
                        .items_center()
                        .h(px(THUMB_ROW))
                        .gap(px(4.))
                        .border_color(tc().accent)
                        .when(before, |e| e.border_t_2())
                        .when(after, |e| e.border_b_2())
                        .child(preview)
                        .child(label);
                    let menu = view.clone();
                    let press = view.clone();
                    let up = view.clone();
                    line.id(("thumb", j))
                        .w_full()
                        .cursor_pointer()
                        .text_color(if current == j { tc().fg } else { tc().fg_faint })
                        .on_mouse_down(MouseButton::Left, move |e, _, cx| {
                            let at = e.position;
                            press.update(cx, |a, _| {
                                if let Some(n) = a.tabs.get_mut(a.active).and_then(File::native)
                                    && let Some(pages) = &mut n.pages
                                {
                                    pages.dragging = Some(crate::pages::ThumbDrag {
                                        from: j,
                                        to: j,
                                        start: at,
                                        moved: false,
                                        at,
                                    });
                                }
                            })
                        })
                        .on_mouse_up(MouseButton::Left, move |_, w, cx| {
                            up.update(cx, |a, cx| a.thumb_drop(w, cx))
                        })
                        .on_mouse_down(MouseButton::Right, move |e, w, cx| {
                            let at = e.position;
                            // As on main, the page becomes current, then its menu opens.
                            menu.update(cx, |a, cx| {
                                a.page_cmd(PageCmd::Go(j), w, cx);
                                a.page_cmd(PageCmd::Menu(Some((at, j))), w, cx)
                            })
                        })
                })
                .collect::<Vec<_>>()
        })
        .flex_1()
        .min_h_0()
        .when_some(pages, |list, pages| list.track_scroll(&pages.thumbs))
        .w_full();
        // While a page is dragged, the window's pointer moves it, past the
        // list's edges too, and the list scrolls near them.
        let dragging = pages.and_then(|pg| pg.dragging).is_some();
        let ws = cx.entity();
        let watcher = canvas(
            |_, _, _| (),
            move |_, _, w, _| {
                if !dragging {
                    return;
                }
                let moving = ws.clone();
                w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                    if phase == DispatchPhase::Bubble {
                        let at = e.position;
                        moving.update(cx, |a, cx| a.thumb_drag(at, w, cx));
                    }
                });
                let up = ws.clone();
                w.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                    if phase == DispatchPhase::Bubble && e.button == MouseButton::Left {
                        up.update(cx, |a, cx| a.thumb_drop(w, cx));
                    }
                });
                let step = ws.clone();
                w.on_next_frame(move |w, cx| {
                    step.update(cx, |a, cx| a.thumb_autoscroll(w, cx));
                });
            },
        )
        .absolute()
        .size_0();
        div()
            .relative()
            .flex_1()
            .min_h_0()
            .flex()
            .flex_col()
            .child(list)
            .child(watcher)
            .into_any_element()
    }

    fn thumb_drag(&mut self, at: Point<Pixels>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        let count = match &n.model {
            Model::Picture(p) => p.count,
            _ => return,
        };
        let Some(pages) = &mut n.pages else { return };
        let Some(mut d) = pages.dragging else { return };
        d.at = at;
        if !d.moved && (at.y - d.start.y).abs() < px(6.) {
            pages.dragging = Some(d);
            return;
        }
        d.moved = true;
        d.to = thumb_target(&pages.thumbs, at, count);
        if pages.dragging != Some(d) {
            pages.dragging = Some(d);
            self.redraw(w, cx)
        }
    }
    // Near the top or bottom of the list, a dragged page scrolls it.
    fn thumb_autoscroll(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        let count = match &n.model {
            Model::Picture(p) => p.count,
            _ => return,
        };
        let Some(pages) = &mut n.pages else { return };
        let Some(mut d) = pages.dragging.filter(|d| d.moved) else {
            return;
        };
        let handle = pages.thumbs.0.borrow().base_handle.clone();
        let b = handle.bounds();
        let step = if d.at.y < b.top() + px(40.) {
            px(14.)
        } else if d.at.y > b.bottom() - px(40.) {
            px(-14.)
        } else {
            return;
        };
        let o = handle.offset();
        let max = handle.max_offset().y;
        handle.set_offset(point(o.x, (o.y + step).clamp(-max, px(0.))));
        d.to = thumb_target(&pages.thumbs, d.at, count);
        pages.dragging = Some(d);
        self.redraw(w, cx)
    }
    // A press without a drag goes to the page; a drag moves it, as main's onMove.
    fn thumb_drop(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        let Some(d) = n.pages.as_mut().and_then(|pg| pg.dragging.take()) else {
            return;
        };
        if !d.moved {
            return self.page_cmd(PageCmd::Go(d.from), w, cx);
        }
        let to = if d.to > d.from { d.to - 1 } else { d.to };
        if to != d.from {
            self.page_cmd(PageCmd::MovePage(d.from, to), w, cx)
        } else {
            self.redraw(w, cx)
        }
    }

    fn pdf_outline(
        &self,
        entries: &[crate::outline::Bookmark],
        page: usize,
        pages: Option<&crate::pages::Pages>,
        cx: &Context<Self>,
    ) -> AnyElement {
        if entries.is_empty() {
            return div()
                .p(px(12.))
                .text_color(tc().fg_faint)
                .child("This PDF has no outline")
                .into_any_element();
        }
        // An entry is hidden when any entry above it at a lower depth is
        // closed. As on main, a top entry with fewer than 12 children starts
        // open and the rest start closed.
        let toggled = pages.map(|p| p.toggled.clone()).unwrap_or_default();
        let open = |i: usize| {
            let depth = entries[i].depth;
            let children = entries[i + 1..]
                .iter()
                .take_while(|e| e.depth > depth)
                .filter(|e| e.depth == depth + 1)
                .count();
            (depth == 0 && children < 12) != toggled.contains(&i)
        };
        let mut shown = vec![];
        let mut hide_below: Option<usize> = None;
        for (i, entry) in entries.iter().enumerate() {
            if let Some(depth) = hide_below {
                if entry.depth > depth {
                    continue;
                }
                hide_below = None;
            }
            let parent = entries
                .get(i + 1)
                .is_some_and(|next| next.depth > entry.depth);
            shown.push((i, parent));
            if parent && !open(i) {
                hide_below = Some(entry.depth);
            }
        }
        let rows = shown.into_iter().map(|(i, parent)| {
            let entry = &entries[i];
            let open = open(i);
            let toggle = div().w(px(14.)).when(parent, |e| {
                e.child(
                    nb(
                        format!("Toggle bookmark {i}"),
                        PageCmd::ToggleBookmark(i),
                        cx,
                    )
                    .h(px(20.))
                    .justify_center()
                    .child(icon(if open { "ChevronDown" } else { "ChevronRight" }).size(px(12.))),
                )
            });
            let line = row()
                .min_h(px(28.))
                .pr(px(12.))
                .pl(px(6. + entry.depth.min(8) as f32 * 12.))
                .gap(px(4.))
                .text_color(tc().fg_muted)
                .child(toggle)
                .child(div().flex_1().truncate().child(entry.title.clone()));
            match (entry.page, &entry.url) {
                (Some(target), _) => nb(format!("Bookmark {i}"), PageCmd::Bookmark(i), cx)
                    .min_h(px(28.))
                    .h_auto()
                    .child(
                        line.when(page == target, |r| r.text_color(tc().accent_ink))
                            .child((target + 1).to_string()),
                    )
                    .into_any_element(),
                (None, Some(url)) => {
                    let url = SharedString::from(url.clone());
                    nb(format!("Bookmark {i}"), PageCmd::Bookmark(i), cx)
                        .min_h(px(28.))
                        .h_auto()
                        .tooltip(move |w, cx| {
                            gpui_component::tooltip::Tooltip::new(url.clone()).build(w, cx)
                        })
                        .child(line)
                        .into_any_element()
                }
                _ => line.into_any_element(),
            }
        });
        col()
            .id("pdf-outline")
            .flex_1()
            .min_h_0()
            .overflow_y_scroll()
            .children(rows)
            .into_any_element()
    }

    /// The bar under the pages: undo, the page number, zoom and fits.
    pub(super) fn pdf_footer(&self, cx: &Context<Self>) -> Div {
        use crate::pdf_view::Zoom;
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return row();
        };
        let Model::Picture(p) = &n.model else {
            return row();
        };
        let zoom = n.pages.as_ref().map_or(n.zoom, |pg| pg.scale());
        row()
            .h(px(32.))
            .px(px(12.))
            .text_size(px(12.))
            .text_color(tc().fg_faint)
            .child(format!(
                "{} {}",
                p.count,
                if p.count == 1 { "page" } else { "pages" }
            ))
            .child(spacer())
            .child(ntool(
                "Undo",
                "Undo2",
                PageCmd::Act(None, Action::Undo),
                p.can_undo(),
                cx,
            ))
            .child(ntool(
                "Redo",
                "Redo2",
                PageCmd::Act(None, Action::Redo),
                p.can_redo(),
                cx,
            ))
            .child(div().w(px(10.)))
            .child(ntool(
                "Previous page",
                "ChevronUp",
                PageCmd::Act(None, Action::Previous),
                p.page > 0,
                cx,
            ))
            .child(match n.pages.as_ref().and_then(|pg| pg.page_box.as_ref()) {
                Some((input, _)) => div()
                    .w(px(44.))
                    .child(
                        gpui_component::Sizable::small(gpui_component::input::Input::new(input))
                            .appearance(false),
                    )
                    .into_any_element(),
                None => nb("Page number", PageCmd::PageBox, cx)
                    .px(px(6.))
                    .child((p.page + 1).to_string())
                    .into_any_element(),
            })
            .child(format!("/ {}", p.count))
            .child(ntool(
                "Next page",
                "ChevronDown",
                PageCmd::Act(None, Action::Next),
                p.page + 1 < p.count,
                cx,
            ))
            .child(div().w(px(10.)))
            .child(ntool(
                "Zoom out",
                "Minus",
                PageCmd::Zoom(Zoom::Out),
                true,
                cx,
            ))
            .child(
                nb("Actual size", PageCmd::Zoom(Zoom::Actual), cx)
                    .px(px(6.))
                    .child(format!("{:.0}%", zoom * 100.)),
            )
            .child(ntool("Zoom in", "Plus", PageCmd::Zoom(Zoom::In), true, cx))
            .child(ntool(
                "Fit width",
                "MoveHorizontal",
                PageCmd::Zoom(Zoom::Width),
                true,
                cx,
            ))
            .child(ntool(
                "Fit page",
                "Scaling",
                PageCmd::Zoom(Zoom::Page),
                true,
                cx,
            ))
    }

    /// The inspector's Page, Edit and Document sections.
    pub(super) fn page_sections(&self, cx: &Context<Self>) -> crate::ui::word_inspector::Parts {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return vec![];
        };
        let Model::Picture(p) = &n.model else {
            return vec![];
        };
        let page = p.page;
        let more = p.count > 1;
        let pages = card(format!("Page {}", page + 1))
            .child(
                row()
                    .child(ntool(
                        "Rotate left",
                        "RotateCcw",
                        PageCmd::Act(None, Action::Rotate(-90)),
                        true,
                        cx,
                    ))
                    .child(ntool(
                        "Rotate right",
                        "RotateCw",
                        PageCmd::Act(None, Action::Rotate(90)),
                        true,
                        cx,
                    ))
                    .child(ntool(
                        "Move up",
                        "ArrowUp",
                        PageCmd::Act(None, Action::MoveUp),
                        page > 0,
                        cx,
                    ))
                    .child(ntool(
                        "Move down",
                        "ArrowDown",
                        PageCmd::Act(None, Action::MoveDown),
                        page + 1 < p.count,
                        cx,
                    )),
            )
            .child(
                row()
                    .child(nact(
                        "Duplicate",
                        "Copy",
                        PageCmd::Act(None, Action::Duplicate),
                        true,
                        cx,
                    ))
                    .child(nact(
                        "Insert",
                        "FilePlus",
                        PageCmd::InsertFile(usize::MAX),
                        true,
                        cx,
                    )),
            )
            .child(
                row()
                    .child(nact(
                        "Extract",
                        "FileOutput",
                        PageCmd::Extract(usize::MAX),
                        true,
                        cx,
                    ))
                    .child(nact(
                        "Delete",
                        "Trash2",
                        PageCmd::Act(None, Action::DeletePage),
                        more,
                        cx,
                    )),
            );
        let converting = n.pages.as_ref().is_some_and(|pg| pg.word.is_some());
        let edit = card("Edit")
            .child(nact(
                if converting {
                    "Converting…"
                } else {
                    "Edit as Word document"
                },
                "FileText",
                PageCmd::ToWord,
                !converting,
                cx,
            ))
            .when(converting, |c| {
                c.child(nact("Cancel", "X", PageCmd::CancelWord, true, cx))
            })
            // Scanned pages are read in the background, as on main.
            .when_some(p.extra.ocr.progress, |c, (done, total)| {
                c.child(
                    row()
                        .px(px(8.))
                        .text_size(px(12.))
                        .text_color(tc().fg_faint)
                        .child(format!("Reading scans {done}/{total}")),
                )
            });
        let (size, version) = p.info();
        let [title, author, producer] = p.metadata();
        let paper = p
            .page_size(page)
            .map_or_else(String::new, |(w, h)| paper(w, h));
        let rows = [
            ("Title", title),
            ("Author", author),
            ("Pages", Some(p.count.to_string())),
            ("Page size", Some(paper)),
            ("File size", Some(size)),
            ("PDF version", Some(version)),
            ("Created with", producer),
        ];
        let document = card("Document").children(rows.into_iter().filter_map(|(name, value)| {
            let value = value?;
            Some(
                row()
                    .px(px(8.))
                    .gap(px(8.))
                    .text_color(tc().fg_muted)
                    .child(name)
                    .child(spacer())
                    .child(
                        div()
                            .text_color(tc().fg)
                            .max_w(px(160.))
                            .truncate()
                            .child(value),
                    ),
            )
        }));
        vec![
            ("page", pages.into_any_element()),
            ("edit", edit.into_any_element()),
            ("document", document.into_any_element()),
        ]
    }

    /// The page list's context menu, as on main.
    pub(super) fn page_menu(&self, cx: &Context<Self>) -> Option<AnyElement> {
        let File::Other(n) = self.tabs.get(self.active)? else {
            return None;
        };
        let Model::Picture(p) = &n.model else {
            return None;
        };
        let (at, page) = n.pages.as_ref()?.menu?;
        let entry = |label: &'static str, ico: &'static str, cmd: PageCmd| {
            nb(label, cmd, cx)
                .px(px(10.))
                .gap(px(8.))
                .child(icon(ico).size(px(14.)).text_color(tc().fg_faint))
                .child(label)
        };
        let list = col()
            .w(px(240.))
            .rounded(px(10.))
            .bg(tc().raised)
            .shadow_lg()
            .p(px(6.))
            .gap(px(2.))
            .text_size(px(13.))
            .child(entry(
                "Rotate right",
                "RotateCw",
                PageCmd::Act(Some(page), Action::Rotate(90)),
            ))
            .child(entry(
                "Rotate left",
                "RotateCcw",
                PageCmd::Act(Some(page), Action::Rotate(-90)),
            ))
            .child(entry(
                "Duplicate",
                "Copy",
                PageCmd::Act(Some(page), Action::Duplicate),
            ))
            .child(entry(
                "Insert blank page after",
                "FilePlus",
                PageCmd::Act(Some(page), Action::InsertBlank),
            ))
            .child(entry(
                "Insert pages from file…",
                "ArrowDownToLine",
                PageCmd::InsertFile(page),
            ))
            .child(entry(
                "Extract as PDF…",
                "FileOutput",
                PageCmd::Extract(page),
            ))
            .when(p.count > 1, |l| {
                l.child(entry(
                    "Delete page",
                    "Trash2",
                    PageCmd::Act(Some(page), Action::DeletePage),
                ))
            });
        Some(
            deferred(
                div()
                    .absolute()
                    .size_full()
                    .top_0()
                    .left_0()
                    .id("page-menu-away")
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|a, _, w, cx| a.page_cmd(PageCmd::Menu(None), w, cx)),
                    )
                    .child(anchored().position(at).snap_to_window().child(
                        list.on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation()),
                    )),
            )
            .with_priority(2)
            .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn paper_names_match_main() {
        assert_eq!(super::paper(612., 792.), "US Letter");
        assert_eq!(super::paper(842., 595.), "A4");
        assert_eq!(super::paper(300., 300.), "106 × 106 mm");
        assert_eq!(crate::pages::step_zoom(1., true), 1.1);
        assert_eq!(crate::pages::step_zoom(1., false), 0.9);
        assert_eq!(crate::pages::step_zoom(8., true), 8.);
    }
}
