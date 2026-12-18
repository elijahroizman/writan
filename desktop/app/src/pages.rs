// A PDF can mix page sizes. GPUI lays out only the rows in view. Each page is
// drawn on a background thread at the size it is shown, so scrolling never
// waits for hayro. The bitmaps live in a cache with a byte limit that belongs
// to the tab, and closing the tab frees it.
use super::*;
use crate::{
    file::PictureImage,
    picture::{Picture, Surface},
};
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

// Main's PDF viewer caps a page bitmap at 4.2 million pixels. A Letter page at
// 100% on a 2x display is 3.4 million. Visible pages are always kept, even
// when they alone exceed the cache limit.
const MAX_PIXELS: f32 = 4.2e6;
const CACHE_BYTES: usize = 64 << 20;
const PAGE_JOBS: usize = 3;
const THUMB_JOBS: usize = 1;
pub const THUMB_WIDTH: f32 = 155.;
const GAP: f32 = 12.;

#[derive(Clone, Copy, PartialEq, Eq, Hash)]
struct Key {
    page: usize,
    width: u32,
}
struct Entry {
    image: Arc<RenderImage>,
    size: (f32, f32),
    used: u64,
    // Drawn before the last edit. Shown until the new bitmap arrives.
    stale: bool,
}
impl Entry {
    fn bytes(&self) -> usize {
        let s = self.image.size(0);
        (s.width.0 * s.height.0 * 4) as usize
    }
}

// The probe waits until no visible page is still being drawn.
pub fn drawing(app: &Workspace) -> bool {
    match app.tabs.get(app.active) {
        Some(File::Other(n)) => n
            .pages
            .as_ref()
            .is_some_and(|p| p.missing > 0 || !p.jobs.is_empty()),
        _ => false,
    }
}

/// How the pages fit the window when no zoom is set, as on main.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum ZoomMode {
    /// Fit the width, but no bigger than 125% for portrait pages.
    Auto,
    Width,
    Page,
}

// main's zoom presets.
const STEPS: [f64; 20] = [
    0.1, 0.25, 0.33, 0.5, 0.67, 0.75, 0.8, 0.9, 1., 1.1, 1.25, 1.5, 1.75, 2., 2.5, 3., 4., 5., 6.4,
    8.,
];
/// The next preset zoom in or out.
pub fn step_zoom(zoom: f64, up: bool) -> f64 {
    if up {
        STEPS.into_iter().find(|s| *s > zoom + 0.001).unwrap_or(8.)
    } else {
        STEPS
            .into_iter()
            .rev()
            .find(|s| *s < zoom - 0.001)
            .unwrap_or(0.1)
    }
}

pub struct Pages {
    pub list: ListState,
    pub thumbs: UniformListScrollHandle,
    pub mode: ZoomMode,
    /// The page list's context menu: where and which page.
    pub menu: Option<(Point<Pixels>, usize)>,
    /// A page dragged in the page list, and where it would go.
    pub dragging: Option<(usize, usize)>,
    /// Outline entries with their children hidden.
    pub collapsed: HashSet<usize>,
    /// A conversion to Word in progress.
    pub word: Option<Task<()>>,
    generation: u64,
    selected: usize,
    zoom: f64,
    // The zoom the pages are laid out at. Fit width derives it from the view.
    scale: f64,
    widest: f32,
    frame: u64,
    cache: HashMap<Key, Entry>,
    bytes: usize,
    jobs: HashSet<Key>,
    missing: usize,
    links: HashMap<usize, Arc<[crate::pdf_links::Link]>>,
}

impl Pages {
    pub fn new(count: usize) -> Self {
        Self {
            list: ListState::new(count, ListAlignment::Top, px(0.)),
            thumbs: UniformListScrollHandle::new(),
            mode: ZoomMode::Auto,
            menu: None,
            dragging: None,
            collapsed: HashSet::new(),
            word: None,
            generation: 0,
            selected: 0,
            zoom: -1.,
            scale: 1.,
            widest: 612.,
            frame: 0,
            cache: HashMap::new(),
            bytes: 0,
            jobs: HashSet::new(),
            missing: 0,
            links: HashMap::new(),
        }
    }
    /// The zoom the pages are shown at.
    pub fn scale(&self) -> f64 {
        self.scale
    }
    /// Scrolls so a point on a page, in points from its top, is in view.
    pub fn reveal(&mut self, page: usize, y: f32) {
        self.selected = page;
        self.list.scroll_to(ListOffset {
            item_ix: page,
            offset_in_item: px((y * (self.scale * 96. / 72.) as f32 - 48.).max(0.)),
        });
    }
    #[cfg(test)]
    fn bytes(&self) -> usize {
        self.bytes
    }
    // A zoom of 0 fits the widest page to the view.
    pub fn sync(&mut self, picture: &Picture<PictureImage>, zoom: f64) {
        self.frame += 1;
        self.missing = 0;
        let edited = self.generation != picture.generation;
        if edited {
            self.forget(picture);
            self.widest = (0..picture.count)
                .filter_map(|i| picture.page_size(i))
                .map(|(w, _)| w)
                .fold(1., f32::max);
        }
        let scale = if zoom > 0. {
            zoom
        } else {
            let view = self.list.viewport_bounds().size;
            let (vw, vh) = (f32::from(view.width), f32::from(view.height));
            if vw > 0. && vh > 0. {
                let page = picture.page_size(picture.page).unwrap_or((612., 792.));
                let width = ((vw - 2. * GAP) / (self.widest.max(page.0) * 96. / 72.)) as f64;
                let height = ((vh - 2. * GAP) / (page.1 * 96. / 72.)) as f64;
                match self.mode {
                    ZoomMode::Width => width,
                    ZoomMode::Page => width.min(height),
                    ZoomMode::Auto if page.0 > page.1 => width.min(height),
                    ZoomMode::Auto => width.min(1.25),
                }
                .clamp(0.1, 8.)
            } else {
                self.scale
            }
        };
        let reset = edited || self.zoom != zoom || (scale - self.scale).abs() > 1e-3;
        if reset {
            self.generation = picture.generation;
            self.zoom = zoom;
            self.scale = scale;
            // With zero overdraw an unmeasured page has no scroll extent.
            // Use the active page until each row reports its actual height.
            let height = picture.dimensions.1 as f64 * scale * 96. / 72. + GAP as f64;
            self.list
                .reset_with_uniform_height(picture.count, px(height as f32));
        }
        if reset || self.selected != picture.page {
            self.selected = picture.page;
            self.list.scroll_to(ListOffset {
                item_ix: picture.page,
                offset_in_item: px(0.),
            });
            self.thumbs
                .scroll_to_item(picture.page, ScrollStrategy::Nearest);
        }
    }
    // An edit replaces the document. Keep each untouched page's bitmap, and
    // show the old bitmap of an edited page until its new one is drawn.
    fn forget(&mut self, picture: &Picture<PictureImage>) {
        self.jobs.clear();
        self.links.clear();
        let same = picture.count == self.list.item_count();
        let touched = picture.touched;
        self.cache.retain(|key, entry| {
            let size = picture.page_size(key.page);
            if !same || size != Some(entry.size) {
                return false;
            }
            if touched.is_none_or(|page| page == key.page) {
                entry.stale = true;
            }
            true
        });
        self.bytes = self.cache.values().map(Entry::bytes).sum();
    }
    // The best bitmap for a page at a width in device pixels. Returns whether
    // it is the exact one. Otherwise the caller shows the nearest and asks for
    // the exact one.
    fn image(&mut self, key: Key) -> Option<(Arc<RenderImage>, bool)> {
        let frame = self.frame;
        if let Some(e) = self.cache.get_mut(&key) {
            e.used = frame;
            if !e.stale {
                return Some((e.image.clone(), true));
            }
        }
        let best = self
            .cache
            .iter_mut()
            .filter(|(k, _)| k.page == key.page)
            .max_by_key(|(k, e)| (!e.stale, k.width.min(key.width), k.width))?;
        best.1.used = frame;
        Some((best.1.image.clone(), false))
    }
    fn insert(&mut self, key: Key, size: (f32, f32), image: Arc<RenderImage>) {
        let entry = Entry {
            image,
            size,
            used: self.frame,
            stale: false,
        };
        self.bytes += entry.bytes();
        if let Some(old) = self.cache.insert(key, entry) {
            self.bytes -= old.bytes();
        }
        // Drop the least recently shown bitmaps, never one shown this frame.
        while self.bytes > CACHE_BYTES {
            let Some((&k, _)) = self
                .cache
                .iter()
                .filter(|(_, e)| e.used + 1 < self.frame)
                .min_by_key(|(_, e)| e.used)
            else {
                break;
            };
            if let Some(e) = self.cache.remove(&k) {
                self.bytes -= e.bytes();
            }
        }
        // A smaller copy of a page is only useful until the exact one exists.
        let frame = self.frame;
        self.cache.retain(|k, e| {
            let keep = k.page != key.page || k.width == key.width || e.used >= frame;
            if !keep {
                self.bytes -= e.bytes();
            }
            keep
        });
    }
    pub fn after_scroll(weak: WeakEntity<Workspace>, generation: u64, w: &mut Window) {
        w.on_next_frame(move |_, cx| {
            let _ = weak.update(cx, |app, cx| {
                let Some(n) = app.tabs.get_mut(app.active).and_then(File::native) else {
                    return;
                };
                let (Some(pages), Some(p)) = (&mut n.pages, crate::typeset::viewed(&mut n.model))
                else {
                    return;
                };
                if p.generation != generation || p.view.gesture.is_some() {
                    return;
                }
                let top = pages.list.logical_scroll_top();
                let mut index = top.item_ix.min(p.count - 1);
                if index + 1 < p.count
                    && let Some(bounds) = pages.list.bounds_for_item(index)
                    && top.offset_in_item > bounds.size.height * 0.5
                {
                    index += 1
                }
                if index != p.page {
                    if let Err(e) = p.go(index) {
                        app.status = e.to_string();
                    }
                    pages.selected = p.page;
                    pages.thumbs.scroll_to_item(p.page, ScrollStrategy::Nearest);
                    cx.notify();
                }
            });
        });
    }
    pub fn render(&self, cx: &Context<Workspace>) -> Stateful<Div> {
        let weak = cx.entity().downgrade();
        let generation = self.generation;
        self.list.set_scroll_handler(move |_, w, _| {
            Self::after_scroll(weak.clone(), generation, w);
        });
        let view = cx.entity();
        let scale = (self.scale * 96. / 72.) as f32;
        let rows = gpui::list(self.list.clone(), move |index, w, cx| {
            view.update(cx, |app, cx| {
                let Some((size, image, current)) = app.page_image(index, None, w, cx) else {
                    return div().into_any_element();
                };
                let links = app.page_links(index);
                let page = div()
                    .relative()
                    .flex_none()
                    .w(px(size.0 * scale))
                    .h(px(size.1 * scale))
                    .bg(white())
                    .shadow_md()
                    .when_some(image, |e, image| {
                        e.child(
                            img(image.for_display(w, cx))
                                .absolute()
                                .inset_0()
                                .size_full()
                                .object_fit(ObjectFit::Fill),
                        )
                    });
                // Annotations, fields, selection and tools draw over every page.
                let _ = current;
                let page = page.child(app.page_overlay(index, cx));
                let page = page.children(links.iter().enumerate().map(|(i, link)| {
                    let [l, t, r, b] = link.rect;
                    let target = link.target.clone();
                    div()
                        .id(("pdf-link", i))
                        .absolute()
                        .left(relative(l))
                        .top(relative(t))
                        .w(relative(r - l))
                        .h(relative(b - t))
                        .cursor_pointer()
                        .on_mouse_down(
                            MouseButton::Left,
                            cx.listener(move |app, _, w, cx| {
                                app.follow(&target, w, cx);
                                cx.stop_propagation();
                            }),
                        )
                }));
                div()
                    .w_full()
                    .flex()
                    .justify_center()
                    .py(px(GAP / 2.))
                    .child(page)
                    .into_any_element()
            })
        })
        .w_full()
        .h_full();
        div()
            .size_full()
            .id("pdf-scroll")
            .overflow_x_scroll()
            .child(
                div()
                    .min_w_full()
                    .w(px(self.widest * scale + 2. * GAP))
                    .h_full()
                    .child(rows),
            )
    }
}

// Draw the page with the same background as Surface::page, converted for GPUI.
fn draw(pdf: &hayro::hayro_syntax::Pdf, page: usize, width: u32) -> Result<Arc<RenderImage>> {
    match PictureImage::page(crate::picture::pixmap(pdf, page, width as f32)?)? {
        PictureImage::Page(image) => Ok(image),
        PictureImage::Encoded(_) => anyhow::bail!("Unexpected page image"),
    }
}

impl Workspace {
    // Links on a page, while the pointer tool is active.
    fn page_links(&mut self, index: usize) -> Arc<[crate::pdf_links::Link]> {
        let Some(File::Other(n)) = self.tabs.get_mut(self.active) else {
            return Arc::new([]);
        };
        let (Some(pages), Model::Picture(p)) = (&mut n.pages, &n.model) else {
            return Arc::new([]);
        };
        if p.view.tool != crate::annotation::Tool::Select {
            return Arc::new([]);
        }
        let Some(pdf) = p.document() else {
            return Arc::new([]);
        };
        pages
            .links
            .entry(index)
            .or_insert_with(|| crate::pdf_links::read(&pdf, index).into())
            .clone()
    }
    pub fn follow(
        &mut self,
        target: &crate::pdf_links::Target,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        match target {
            crate::pdf_links::Target::Page(page) => self.action(&format!("Page {page}"), w, cx),
            crate::pdf_links::Target::Web(uri) if crate::pdf_links::safe(uri) => cx.open_url(uri),
            crate::pdf_links::Target::Web(_) => self.status = "This link was blocked".into(),
        }
    }
    // The page's size in points, its best bitmap so far, and whether it is the
    // current page. A thumbnail passes its width in logical pixels.
    fn page_image(
        &mut self,
        index: usize,
        thumbnail: Option<f32>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<((f32, f32), Option<PictureImage>, bool)> {
        let Some(File::Other(n)) = self.tabs.get_mut(self.active) else {
            return None;
        };
        let (Some(pages), Some(p)) = (&mut n.pages, crate::typeset::viewed(&mut n.model)) else {
            return None;
        };
        if p.generation != pages.generation || index >= p.count {
            return None;
        }
        let size = p.page_size(index)?;
        let logical = thumbnail.unwrap_or(size.0 * (pages.scale * 96. / 72.) as f32);
        let mut width = logical * w.scale_factor();
        let height = width * size.1 / size.0;
        if width * height > MAX_PIXELS {
            width *= (MAX_PIXELS / (width * height)).sqrt();
        }
        let key = Key {
            page: index,
            width: (width.round() as u32).max(1),
        };
        let found = pages.image(key);
        let exact = found.as_ref().is_some_and(|f| f.1);
        if !exact {
            if thumbnail.is_none() {
                pages.missing += 1;
            }
            let limit = if thumbnail.is_some() {
                THUMB_JOBS + PAGE_JOBS
            } else {
                PAGE_JOBS
            };
            if !pages.jobs.contains(&key)
                && pages.jobs.len() < limit
                && let Some(pdf) = p.document()
            {
                pages.jobs.insert(key);
                let generation = p.generation;
                let work = cx
                    .background_executor()
                    .spawn(async move { draw(&pdf, key.page, key.width) });
                cx.spawn(async move |this, cx| {
                    let result = work.await;
                    let _ = this.update(cx, |app, cx| {
                        app.page_drawn(generation, key, size, result);
                        cx.notify();
                    });
                })
                .detach();
            }
        }
        let current = index == p.page;
        Some((size, found.map(|f| PictureImage::Page(f.0)), current))
    }
    fn page_drawn(
        &mut self,
        generation: u64,
        key: Key,
        size: (f32, f32),
        result: Result<Arc<RenderImage>>,
    ) {
        // The tab may have closed or moved, or an edit replaced the document.
        for tab in &mut self.tabs {
            if let File::Other(n) = tab
                && let Some(pages) = &mut n.pages
                && pages.generation == generation
            {
                pages.jobs.remove(&key);
                match result {
                    Ok(image) => pages.insert(key, size, image),
                    Err(e) => self.status = format!("Page {}: {e}", key.page + 1),
                }
                return;
            }
        }
    }
    // A thumbnail in the PDF navigator, drawn like the pages.
    pub fn pdf_thumbnail(&mut self, index: usize, w: &mut Window, cx: &mut Context<Self>) -> Div {
        let tile = div().w(px(THUMB_WIDTH)).h(px(196.));
        let Some((size, image, _)) = self.page_image(index, Some(THUMB_WIDTH), w, cx) else {
            return tile.bg(white());
        };
        let fit = (THUMB_WIDTH / size.0).min(196. / size.1);
        tile.flex().items_center().justify_center().child(
            div()
                .w(px(size.0 * fit))
                .h(px(size.1 * fit))
                .bg(white())
                .when_some(image, |e, image| {
                    e.child(img(image.for_display(w, cx)).size_full())
                }),
        )
    }
}

#[cfg(test)]
mod tests {
    // The gpui glob import brings its own test attribute.
    use super::{CACHE_BYTES, Entry, Key, Pages};
    use crate::{file::PictureImage, picture::Picture};
    use anyhow::Result;
    use gpui::RenderImage;
    use std::sync::Arc;
    fn bitmap(width: u32, height: u32) -> Arc<RenderImage> {
        Arc::new(RenderImage::new([image::Frame::new(
            image::RgbaImage::new(width, height),
        )]))
    }
    fn letter_pdf(pages: usize) -> Picture<PictureImage> {
        let mut word = crate::Tab::blank();
        for i in 0..pages {
            if i > 0 {
                word.doc.page_break();
            }
            word.doc.insert_text(&format!("Page {i}"));
        }
        let bytes = word
            .pdf(&mut office_engine::measure::FixedMeasurer::default())
            .unwrap();
        Picture::tab("pdf", bytes.into()).unwrap()
    }

    #[test]
    fn cache_stays_under_its_limit_but_keeps_visible_pages() {
        let p = letter_pdf(1);
        let mut pages = Pages::new(400);
        pages.sync(&p, 1.);
        // 2000 x 2000 pixels is 16 MB, so the limit holds four.
        for page in 0..40 {
            pages.frame += 2;
            pages.insert(Key { page, width: 2000 }, (612., 792.), bitmap(2000, 2000));
            assert!(pages.bytes() <= CACHE_BYTES, "page {page}");
            assert!(pages.cache.contains_key(&Key { page, width: 2000 }));
        }
        assert_eq!(
            pages.bytes(),
            pages.cache.values().map(Entry::bytes).sum::<usize>()
        );
        // Pages shown in the same frame stay even past the limit.
        pages.frame += 2;
        for page in 100..106 {
            pages.insert(Key { page, width: 2000 }, (612., 792.), bitmap(2000, 2000));
        }
        assert_eq!(pages.cache.len(), 6);
        // A sharper copy replaces the blurry one it stood in for.
        pages.frame += 2;
        pages.insert(
            Key {
                page: 7,
                width: 300,
            },
            (612., 792.),
            bitmap(300, 400),
        );
        assert!(matches!(
            pages.image(Key {
                page: 7,
                width: 900
            }),
            Some((_, false))
        ));
        pages.frame += 2;
        pages.insert(
            Key {
                page: 7,
                width: 900,
            },
            (612., 792.),
            bitmap(900, 1200),
        );
        assert!(!pages.cache.contains_key(&Key {
            page: 7,
            width: 300
        }));
        assert!(matches!(
            pages.image(Key {
                page: 7,
                width: 900
            }),
            Some((_, true))
        ));
    }

    #[test]
    fn an_edit_redraws_only_the_page_it_touched() -> Result<()> {
        let mut p = letter_pdf(3);
        let mut pages = Pages::new(p.count);
        pages.sync(&p, 1.);
        for page in 0..3 {
            let size = p.page_size(page).unwrap();
            pages.insert(Key { page, width: 816 }, size, bitmap(816, 1056));
        }
        p.go(1)?;
        p.annotate(
            1,
            crate::annotation::Kind::Ink {
                strokes: vec![vec![[40., 56.], [180., 123.]]],
                color: 0,
                width: 2.,
            },
        )?;
        pages.sync(&p, 1.);
        let exact = |pages: &mut Pages, page| pages.image(Key { page, width: 816 }).unwrap().1;
        assert!(exact(&mut pages, 0) && exact(&mut pages, 2));
        // The old bitmap stands in until the new one arrives.
        assert!(!exact(&mut pages, 1));
        // A rotated page has another size, so its old bitmap is useless.
        p.command("Rotate right")?;
        pages.sync(&p, 1.);
        assert!(
            pages
                .image(Key {
                    page: 1,
                    width: 816
                })
                .is_none()
        );
        assert!(exact(&mut pages, 0));
        // A removed page shifts the others, so nothing is kept.
        p.command("Delete page")?;
        pages.sync(&p, 1.);
        assert!(pages.cache.is_empty() && pages.bytes() == 0);
        Ok(())
    }
}
