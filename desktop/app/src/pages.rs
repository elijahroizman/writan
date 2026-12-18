// A PDF can mix page sizes. GPUI lays out only the rows in view. Each page is
// drawn on a background thread at the size it is shown, so scrolling never
// waits for hayro. The bitmaps live in a cache with a byte limit that belongs
// to the tab. A tab in the background lets go of them after SLEEP_AFTER, and
// closing the tab frees them.
//
// The layout follows main's viewer/layout.ts: pages sit 24 px below the top,
// 16 px apart and at least 16 px in from the sides. A zoom keeps the spot
// under the pointer, or the middle of the view, where it was.
use super::*;
use crate::{file::PictureImage, picture::Picture};
use gpui_component::input::{InputEvent, InputState};
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::sync::Arc;
use std::time::{Duration, Instant};

// Main's PDF viewer caps a page bitmap at 4.2 million pixels. A Letter page at
// 100% on a 2x display is 3.4 million. Visible pages are always kept, even
// when they alone exceed the cache limit.
const MAX_PIXELS: f32 = 4.2e6;
const CACHE_BYTES: usize = 32 << 20;
const PAGE_JOBS: usize = 3;
const THUMB_JOBS: usize = 1;
pub const THUMB_WIDTH: f32 = 155.;
const PAD_TOP: f32 = 24.;
const GAP: f32 = 16.;
const SIDE: f32 = 16.;
const PAD_BOTTOM: f32 = 24.;
/// Fit-to-window zoom never goes above this for portrait pages, like Preview and Firefox.
const MAX_AUTO_ZOOM: f64 = 1.25;
/// CSS pixels per point at 100%.
const UNIT: f64 = 96. / 72.;
/// Background tabs let go of their page drawings after this long, as on main.
const SLEEP_AFTER: Duration = Duration::from_secs(30);
/// While a pinch or Ctrl+wheel zoom goes on, pages show their old bitmaps
/// scaled. They are drawn again once it pauses this long.
const SETTLE: Duration = Duration::from_millis(150);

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
        // Until the view is measured and the pages laid out, they count as
        // being drawn.
        Some(File::Other(n)) => n.pages.as_ref().is_some_and(|p| {
            p.missing > 0
                || !p.jobs.is_empty()
                || matches!(&n.model, Model::Picture(pic) if pic.generation != p.generation)
        }),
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
pub fn clamp_zoom(zoom: f64) -> f64 {
    if zoom.is_finite() {
        zoom.clamp(0.1, 8.)
    } else {
        1.
    }
}

/// The zoom for a fit mode, measured against one page in a view of `view`
/// logical pixels. The width also fits the widest page, so a turned page
/// doesn't run off the sides, as in main's fitZoom.
pub fn fit_zoom(mode: ZoomMode, page: (f32, f32), view: (f32, f32), widest: f32) -> f64 {
    let (pw, ph) = (f64::from(page.0), f64::from(page.1));
    if !(pw > 0. && ph > 0. && pw.is_finite() && ph.is_finite()) {
        return 1.;
    }
    let width = f64::from(view.0 - 2. * SIDE);
    let height = f64::from(view.1 - PAD_TOP - GAP);
    let across = f64::from(widest).max(pw);
    let by_width = if width > 0. {
        width / (across * UNIT)
    } else {
        0.1
    };
    let by_height = if height > 0. {
        height / (ph * UNIT)
    } else {
        0.1
    };
    clamp_zoom(match mode {
        ZoomMode::Width => by_width,
        ZoomMode::Page => by_width.min(by_height),
        ZoomMode::Auto if pw > ph => by_width.min(by_height),
        ZoomMode::Auto => by_width.min(MAX_AUTO_ZOOM),
    })
}

/// How much one Ctrl+wheel event zooms, as main's wheelZoomFactor: a
/// trackpad's small precise steps follow e^(delta/100), and a wheel notch
/// steps by 20%. GPUI's delta is positive when the wheel turns up.
pub fn wheel_factor(delta: &ScrollDelta) -> f64 {
    match delta {
        ScrollDelta::Pixels(p) if f32::from(p.y).abs() < 50. => {
            (f64::from(f32::from(p.y)) / 100.).exp()
        }
        d => {
            if f32::from(d.pixel_delta(px(20.)).y) > 0. {
                1.2
            } else {
                1. / 1.2
            }
        }
    }
}

/// A spot to keep in place across a zoom or a change of layout: a point on a
/// page, as fractions of its width and height, and where it was in the view.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Anchor {
    pub page: usize,
    pub u: f32,
    pub v: f32,
    pub x: f32,
    pub y: f32,
}

/// A page dragged in the page list. It moves once the pointer goes 6 px.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThumbDrag {
    pub from: usize,
    /// Where it would go: before this page, or after the last at `count`.
    pub to: usize,
    pub start: Point<Pixels>,
    pub moved: bool,
    pub at: Point<Pixels>,
}

pub struct Pages {
    pub list: ListState,
    /// Sideways scrolling of a page wider than the view.
    pub across: ScrollHandle,
    pub thumbs: UniformListScrollHandle,
    pub mode: ZoomMode,
    /// The page a fit mode measures, chosen with the mode.
    pub fit_page: usize,
    /// The page list's context menu: where and which page.
    pub menu: Option<(Point<Pixels>, usize)>,
    /// A page dragged in the page list.
    pub dragging: Option<ThumbDrag>,
    /// Outline entries opened or closed against their default.
    pub toggled: HashSet<usize>,
    /// A conversion to Word in progress.
    pub word: Option<Task<()>>,
    /// The page number box while it is being typed in.
    pub page_box: Option<(Entity<InputState>, Subscription)>,
    /// The view's bounds in the window, measured as it paints.
    view: Rc<Cell<Bounds<Pixels>>>,
    anchor: Option<Anchor>,
    generation: u64,
    /// The page colors the cached bitmaps were drawn in.
    colors: u64,
    selected: usize,
    zoom: f64,
    // The zoom the pages are laid out at. Fit width derives it from the view.
    scale: f64,
    widest: f32,
    sizes: Vec<(f32, f32)>,
    frame: u64,
    cache: HashMap<Key, Entry>,
    bytes: usize,
    jobs: HashSet<Key>,
    // The thumbnails among `jobs`. Each decodes the whole page, so only
    // THUMB_JOBS run at once.
    thumb_jobs: HashSet<Key>,
    missing: usize,
    links: HashMap<usize, Arc<[crate::pdf_links::Link]>>,
    /// When the zoom last changed, so drawing waits until it settles.
    zoomed: Option<Instant>,
    /// When this tab was last on screen, and the timer that puts it to sleep.
    shown: Instant,
    sleeper: Option<Task<()>>,
    /// When the view last scrolled or zoomed, so background reading waits
    /// for the pages to stand still.
    moved: Instant,
    top: ListOffset,
}

impl Pages {
    pub fn new(count: usize) -> Self {
        Self {
            list: ListState::new(count, ListAlignment::Top, px(0.)),
            across: ScrollHandle::new(),
            thumbs: UniformListScrollHandle::new(),
            mode: ZoomMode::Auto,
            fit_page: 0,
            menu: None,
            dragging: None,
            toggled: HashSet::new(),
            word: None,
            page_box: None,
            view: Rc::new(Cell::new(Bounds::default())),
            anchor: None,
            generation: 0,
            colors: crate::paint::dark::pdf_colors(),
            selected: 0,
            zoom: -1.,
            scale: 1.,
            widest: 612.,
            sizes: vec![],
            frame: 0,
            cache: HashMap::new(),
            bytes: 0,
            jobs: HashSet::new(),
            thumb_jobs: HashSet::new(),
            missing: 0,
            links: HashMap::new(),
            zoomed: None,
            shown: Instant::now(),
            sleeper: None,
            moved: Instant::now(),
            top: ListOffset::default(),
        }
    }
    /// The zoom the pages are shown at.
    pub fn scale(&self) -> f64 {
        self.scale
    }
    /// The view's bounds in the window as last painted.
    pub fn view(&self) -> Bounds<Pixels> {
        self.view.get()
    }
    fn unit(&self) -> f32 {
        (self.scale * UNIT) as f32
    }
    // Space above and below a page in its row.
    fn pads(&self, index: usize) -> (f32, f32) {
        let count = self.sizes.len();
        (
            if index == 0 { PAD_TOP } else { GAP / 2. },
            if index + 1 >= count {
                PAD_BOTTOM
            } else {
                GAP / 2.
            },
        )
    }
    fn row_height(&self, index: usize) -> f32 {
        let (top, bottom) = self.pads(index);
        let h = self.sizes.get(index).map_or(792., |s| s.1);
        top + h * self.unit() + bottom
    }
    /// The width the pages are laid out across, at least the view's.
    fn content_width(&self) -> f32 {
        (self.widest * self.unit() + 2. * SIDE).max(f32::from(self.view().size.width))
    }
    /// Where a spot on a page is now, in the view's coordinates.
    fn spot_in_view(&self, page: usize, u: f32, v: f32) -> Option<Point<Pixels>> {
        let size = *self.sizes.get(page)?;
        let row = self.list.bounds_for_item(page)?;
        let view = self.view();
        let (top, _) = self.pads(page);
        let width = size.0 * self.unit();
        let left = (self.content_width() - width) / 2. + f32::from(self.across.offset().x);
        Some(point(
            px(left + u * width),
            row.top() - view.top() + px(top + v * size.1 * self.unit()),
        ))
    }
    /// The spot under a point in the window, on the page there or the
    /// nearest one, to keep in place across a zoom.
    pub fn anchor_at(&self, at: Point<Pixels>) -> Option<Anchor> {
        let view = self.view();
        let top = self.list.logical_scroll_top();
        let rows = top.item_ix..(top.item_ix + 64).min(self.sizes.len());
        let (page, row) = rows
            .filter_map(|i| Some((i, self.list.bounds_for_item(i)?)))
            .min_by(|a, b| {
                let d = |r: &Bounds<Pixels>| {
                    if at.y < r.top() {
                        f32::from(r.top() - at.y)
                    } else if at.y > r.bottom() {
                        f32::from(at.y - r.bottom())
                    } else {
                        0.
                    }
                };
                d(&a.1).total_cmp(&d(&b.1))
            })?;
        let size = *self.sizes.get(page)?;
        let (pad, _) = self.pads(page);
        let (w, h) = (size.0 * self.unit(), size.1 * self.unit());
        let left = (self.content_width() - w) / 2. + f32::from(self.across.offset().x);
        let x = f32::from(at.x - view.left());
        let y = f32::from(at.y - view.top());
        Some(Anchor {
            page,
            u: (x - left) / w,
            v: (f32::from(at.y - row.top()) - pad) / h,
            x,
            y,
        })
    }
    /// The middle of the view, or its top for Fit page, as main's setZoom.
    pub fn anchor_middle(&self, top: bool) -> Option<Anchor> {
        let view = self.view();
        if top {
            let page = self.selected.min(self.sizes.len().checked_sub(1)?);
            return Some(Anchor {
                page,
                u: 0.5,
                v: 0.,
                x: f32::from(view.size.width) / 2.,
                y: PAD_TOP / 2. + 4.,
            });
        }
        self.anchor_at(view.center())
    }
    /// Keep this spot in place once the next layout happens.
    pub fn hold(&mut self, anchor: Option<Anchor>) {
        self.anchor = anchor;
        self.zoomed = Some(Instant::now());
    }
    // Scroll so the anchor's spot is where it was in the view.
    fn apply(&mut self, a: Anchor) {
        let count = self.sizes.len();
        if count == 0 {
            return;
        }
        let mut page = a.page.min(count - 1);
        let (pad, _) = self.pads(page);
        let h = self.sizes[page].1 * self.unit();
        let mut offset = pad + a.v * h - a.y;
        while offset < 0. && page > 0 {
            page -= 1;
            offset += self.row_height(page);
        }
        self.list.scroll_to(ListOffset {
            item_ix: page,
            offset_in_item: px(offset.max(0.)),
        });
        let w = self.sizes[a.page.min(count - 1)].0 * self.unit();
        let view = f32::from(self.view().size.width);
        let content = (self.widest * self.unit() + 2. * SIDE).max(view);
        let left = (content - w) / 2.;
        let x = (left + a.u * w - a.x).clamp(0., (content - view).max(0.));
        self.across.set_offset(point(px(-x), px(0.)));
    }
    /// Scrolls so a point on a page, in points from its top, is in view.
    pub fn reveal(&mut self, page: usize, y: f32) {
        self.reveal_rect(page, [f32::NAN, y, f32::NAN, y + 16.]);
    }
    /// Scrolls so a box on a page, in points, is in view: left alone when it
    /// already is, else a third of the way down, as main's reveal. A box
    /// without left and right scrolls only up and down.
    pub fn reveal_rect(&mut self, page: usize, rect: [f32; 4]) {
        self.selected = page;
        self.thumbs.scroll_to_item(page, ScrollStrategy::Nearest);
        let view = self.view();
        let (vh, vw) = (f32::from(view.size.height), f32::from(view.size.width));
        let size = self.sizes.get(page).copied().unwrap_or((612., 792.));
        if let Some(top) = self.spot_in_view(page, 0., rect[1] / size.1)
            && let Some(bottom) = self.spot_in_view(page, 0., rect[3] / size.1)
            && f32::from(top.y) >= 40.
            && f32::from(bottom.y) <= vh - 100.
        {
            return self.reveal_across(page, rect, size, vw);
        }
        let (pad, _) = self.pads(page);
        let y = pad + rect[1] * self.unit() - vh / 3.;
        let mut index = page;
        let mut offset = y;
        while offset < 0. && index > 0 {
            index -= 1;
            offset += self.row_height(index);
        }
        self.list.scroll_to(ListOffset {
            item_ix: index,
            offset_in_item: px(offset.max(0.)),
        });
        self.reveal_across(page, rect, size, vw)
    }
    fn reveal_across(&mut self, page: usize, rect: [f32; 4], size: (f32, f32), vw: f32) {
        let _ = page;
        if !rect[0].is_finite() {
            return;
        }
        let content = self.content_width();
        let left = (content - size.0 * self.unit()) / 2. + rect[0] * self.unit();
        let right = left + (rect[2] - rect[0]) * self.unit();
        let scrolled = -f32::from(self.across.offset().x);
        if left < scrolled || right > scrolled + vw {
            let x = (left - vw / 3.).clamp(0., (content - vw).max(0.));
            self.across.set_offset(point(px(-x), px(0.)));
        }
    }
    #[cfg(test)]
    fn bytes(&self) -> usize {
        self.bytes
    }
    /// Frees every page drawing, as a tab in the background does.
    pub fn release(&mut self) {
        self.cache.clear();
        self.bytes = 0;
        self.jobs.clear();
        self.thumb_jobs.clear();
        self.links.clear();
    }
    /// Whether a page is being drawn in the background.
    pub fn busy(&self) -> bool {
        !self.jobs.is_empty()
    }
    /// The first page as drawn for the screen, at least `width` pixels wide,
    /// for Home's preview. Not in dark colors, and not one from before an edit.
    pub fn first_page(&self, width: u32) -> Option<Arc<RenderImage>> {
        if crate::paint::dark::pdf_dark().is_some() {
            return None;
        }
        self.cache
            .iter()
            .filter(|(k, e)| k.page == 0 && k.width >= width && !e.stale)
            .min_by_key(|(k, _)| k.width)
            .map(|(_, e)| e.image.clone())
    }
    // A zoom of 0 fits the view by the zoom mode.
    /// How long the view has stood still.
    pub fn still(&self) -> Duration {
        self.moved.elapsed()
    }
    pub fn sync(&mut self, picture: &Picture<PictureImage>, zoom: f64) {
        self.frame += 1;
        self.missing = 0;
        self.shown = Instant::now();
        let top = self.list.logical_scroll_top();
        if top != self.top || self.zoom != zoom {
            self.top = top;
            self.moved = Instant::now();
        }
        // Drawn in other colors: dark pages turned on or off.
        let colors = crate::paint::dark::pdf_colors();
        if self.colors != colors {
            self.colors = colors;
            self.cache.clear();
            self.bytes = 0;
            self.jobs.clear();
            self.thumb_jobs.clear();
        }
        let edited = self.generation != picture.generation;
        let mut reshaped = false;
        if edited {
            self.forget(picture);
            let sizes = (0..picture.count)
                .map(|i| picture.page_size(i).unwrap_or((612., 792.)))
                .collect::<Vec<_>>();
            reshaped = sizes != self.sizes;
            self.sizes = sizes;
            self.widest = self.sizes.iter().map(|s| s.0).fold(1., f32::max);
        }
        let view = self.view().size;
        let (vw, vh) = (f32::from(view.width), f32::from(view.height));
        // Until the view has been measured, a fit zoom isn't known. Drawing
        // the pages at another zoom first would draw them twice on open.
        if self.zoom < 0. && zoom <= 0. && !(vw > 0. && vh > 0.) {
            return;
        }
        let scale = if zoom > 0. {
            zoom
        } else if vw > 0. && vh > 0. {
            let page = self.sizes.get(self.fit_page.min(picture.count - 1));
            fit_zoom(
                self.mode,
                page.copied().unwrap_or((612., 792.)),
                (vw, vh),
                self.widest,
            )
        } else {
            self.scale
        };
        let rescaled = (scale - self.scale).abs() > 1e-3;
        let first = self.zoom < 0.;
        // Remember the spot at the top of the view before the layout changes.
        let before = self.list.logical_scroll_top();
        let top_anchor = (!first && before.item_ix < self.sizes.len()).then(|| {
            let (pad, _) = self.pads(before.item_ix);
            let h = self.sizes[before.item_ix].1 * self.unit();
            Anchor {
                page: before.item_ix,
                u: 0.5,
                v: (f32::from(before.offset_in_item) - pad) / h,
                x: vw / 2.,
                y: 0.,
            }
        });
        self.generation = picture.generation;
        self.zoom = zoom;
        if first || rescaled || reshaped {
            let held = self.anchor.take();
            self.scale = scale;
            // With zero overdraw an unmeasured page has no scroll extent.
            // Use the fit page until each row reports its actual height.
            let estimate = self.row_height(self.fit_page.min(picture.count - 1));
            self.list
                .reset_with_uniform_height(picture.count, px(estimate));
            if first {
                self.selected = picture.page;
                self.list.scroll_to(ListOffset {
                    item_ix: picture.page,
                    offset_in_item: px(0.),
                });
            } else if let Some(a) = held.or(top_anchor) {
                self.apply(a);
            }
            if edited && reshaped && !first {
                self.keep_in_view(picture.page, vh);
            }
            self.selected = picture.page;
        } else {
            self.anchor = None;
        }
        if self.selected != picture.page {
            self.selected = picture.page;
            self.list.scroll_to(ListOffset {
                item_ix: picture.page,
                offset_in_item: px(0.),
            });
            self.thumbs
                .scroll_to_item(picture.page, ScrollStrategy::Nearest);
        }
    }
    // After an edit moves pages, the page it touched comes into view if the
    // anchor put it off screen.
    fn keep_in_view(&mut self, page: usize, view: f32) {
        let top = self.list.logical_scroll_top();
        let mut y = -f32::from(top.offset_in_item);
        let mut i = top.item_ix;
        while i < page && y < view {
            y += self.row_height(i);
            i += 1;
        }
        if page < top.item_ix || (i == page && y >= view) || i < page {
            self.list.scroll_to(ListOffset {
                item_ix: page,
                offset_in_item: px(0.),
            });
        }
    }
    // An edit replaces the document. Keep each untouched page's bitmap, and
    // show the old bitmap of an edited page until its new one is drawn.
    fn forget(&mut self, picture: &Picture<PictureImage>) {
        self.jobs.clear();
        self.thumb_jobs.clear();
        self.links.clear();
        let same = picture.count == self.sizes.len();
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
    /// The page taking up most of the view, which "Page 3 of 10" names.
    fn most_visible(&self, count: usize) -> Option<usize> {
        let view = self.view();
        let top = self.list.logical_scroll_top().item_ix;
        let mut best = None;
        let mut area = -1.;
        for i in top..(top + 64).min(count) {
            let Some(row) = self.list.bounds_for_item(i) else {
                break;
            };
            if row.top() >= view.bottom() {
                break;
            }
            let (pad, below) = self.pads(i);
            let shown = f32::from(view.bottom().min(row.bottom() - px(below)))
                - f32::from(view.top().max(row.top() + px(pad)));
            if shown > area + 1. {
                best = Some(i);
                area = shown;
            }
        }
        best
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
                let Some(index) = pages.most_visible(p.count) else {
                    return;
                };
                if index != p.page {
                    if let Err(e) = p.go(index) {
                        app.status = e.to_string();
                    }
                    pages.selected = p.page;
                    pages.thumbs.scroll_to_item(p.page, ScrollStrategy::Nearest);
                    pages.page_box = None;
                    cx.notify();
                }
            });
        });
    }
    pub fn render(&self, cx: &Context<Workspace>) -> Div {
        let weak = cx.entity().downgrade();
        let generation = self.generation;
        self.list.set_scroll_handler(move |_, w, _| {
            Self::after_scroll(weak.clone(), generation, w);
        });
        let view = cx.entity();
        let scale = self.unit();
        let count = self.sizes.len();
        let rows = gpui::list(self.list.clone(), move |index, w, cx| {
            view.update(cx, |app, cx| {
                let Some((size, image, _)) = app.page_image(index, None, w, cx) else {
                    return div().into_any_element();
                };
                // The first frame lays the pages out once the view is measured.
                let scale = app.pdf_unit().unwrap_or(scale);
                let links = app.page_links(index);
                let page = div()
                    .relative()
                    .flex_none()
                    .w(px(size.0 * scale))
                    .h(px(size.1 * scale))
                    .bg(page_paper())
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
                let page = page.child(app.page_overlay(index, cx));
                let page = page.children(links.iter().enumerate().map(|(i, link)| {
                    let [l, t, r, b] = link.rect;
                    let target = link.target.clone();
                    let tip = match &target {
                        crate::pdf_links::Target::Web(uri) => Some(SharedString::from(uri.clone())),
                        crate::pdf_links::Target::Page(..) => None,
                    };
                    div()
                        .id(("pdf-link", i))
                        .when_some(tip, |e, tip| {
                            e.tooltip(move |w, cx| {
                                gpui_component::tooltip::Tooltip::new(tip.clone()).build(w, cx)
                            })
                        })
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
                    .pt(px(if index == 0 { PAD_TOP } else { GAP / 2. }))
                    .pb(px(if index + 1 >= count {
                        PAD_BOTTOM
                    } else {
                        GAP / 2.
                    }))
                    .child(page)
                    .into_any_element()
            })
        })
        .w_full()
        .h_full();
        // Measures the view, takes Ctrl+wheel and pinch zoom before the list
        // scrolls, and runs the per-frame work for this tab.
        let cell = self.view.clone();
        let ws = cx.entity();
        let measure = ws.clone();
        let watcher = canvas(
            // Runs before the list lays out its rows, so the first frame can
            // fit the pages to the view it has just measured.
            move |b, _, cx| {
                cell.set(b);
                measure.update(cx, |a, _| a.pdf_measured());
            },
            move |b, _, w, cx| {
                let zoom = ws.clone();
                w.on_mouse_event(move |e: &ScrollEvent, phase, w, cx| {
                    if phase != DispatchPhase::Capture
                        || !(e.modifiers.control || e.modifiers.platform)
                        || !b.contains(&e.position)
                    {
                        return;
                    }
                    cx.stop_propagation();
                    let factor = wheel_factor(&e.delta);
                    let at = e.position;
                    zoom.update(cx, |a, cx| a.page_zoom_by(factor, Some(at), w, cx));
                });
                let pinch = ws.clone();
                w.on_mouse_event(move |e: &PinchEvent, phase, w, cx| {
                    if phase != DispatchPhase::Capture || !b.contains(&e.position) {
                        return;
                    }
                    cx.stop_propagation();
                    let factor = f64::from(1. + e.delta).clamp(0.5, 2.);
                    let at = e.position;
                    pinch.update(cx, |a, cx| a.page_zoom_by(factor, Some(at), w, cx));
                });
                // A text selection being dragged follows the pointer past
                // the pages too, and scrolls near the edges.
                if ws.read(cx).selecting() {
                    let drag = ws.clone();
                    w.on_mouse_event(move |e: &MouseMoveEvent, phase, w, cx| {
                        if phase == DispatchPhase::Bubble
                            && e.dragging()
                            && !b.contains(&e.position)
                        {
                            let at = e.position;
                            drag.update(cx, |a, cx| a.pdf_drag(at, e.modifiers.shift, w, cx));
                        }
                    });
                }
                ws.update(cx, |a, cx| a.pdf_tick(b, w, cx));
            },
        )
        .absolute()
        .inset_0();
        let measured = self.zoom >= 0.;
        div().size_full().relative().child(watcher).child(
            div()
                .size_full()
                .id("pdf-scroll")
                .overflow_x_scroll()
                .track_scroll(&self.across)
                .child(
                    div()
                        .min_w_full()
                        .when(measured, |d| d.w(px(self.widest * scale + 2. * SIDE)))
                        .h_full()
                        .child(rows),
                ),
        )
    }
}

/// The paper behind a page until its bitmap arrives: the dark page's color
/// while PDF pages are drawn dark.
fn page_paper() -> Hsla {
    match crate::paint::dark::pdf_dark() {
        Some((page, _)) => crate::paint::dark::rgba(page, 1.).into(),
        None => white(),
    }
}

// Draw the page with the same background as Surface::page, converted for GPUI
// in place: a page bitmap can be 16 MB, and a copy would double it.
fn draw(pdf: &hayro::hayro_syntax::Pdf, page: usize, width: u32) -> Result<Arc<RenderImage>> {
    let mut pixmap = crate::picture::pixmap(pdf, page, width as f32)?;
    // Dark pages in dark mode, on screen only.
    if let Some(colors) = crate::paint::dark::pdf_dark() {
        crate::paint::dark::turn_pixels(pixmap.data_as_u8_slice_mut(), colors);
    }
    let (w, h) = (u32::from(pixmap.width()), u32::from(pixmap.height()));
    // Pages are composited onto opaque paper, so premultiplied is plain RGBA.
    let mut bytes = pixmap.take_rgba8(hayro::vello_cpu::peniko::ImageAlphaType::AlphaPremultiplied);
    // GPUI takes BGRA.
    for pixel in bytes.as_chunks_mut::<4>().0 {
        pixel.swap(0, 2)
    }
    let image = image::RgbaImage::from_raw(w, h, bytes)
        .ok_or_else(|| anyhow::anyhow!("Invalid PDF image dimensions"))?;
    Ok(Arc::new(RenderImage::new([image::Frame::new(image)])))
}

impl Workspace {
    /// Zooms the active PDF by a factor, keeping the spot under `at` still.
    pub fn page_zoom_by(
        &mut self,
        factor: f64,
        at: Option<Point<Pixels>>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        let Some(pages) = &mut n.pages else { return };
        let zoom = clamp_zoom(pages.scale() * factor);
        let anchor = match at {
            Some(at) => pages.anchor_at(at),
            None => pages.anchor_middle(false),
        };
        pages.hold(anchor);
        n.fit = false;
        n.zoom = zoom;
        self.redraw(w, cx)
    }
    // Work for the shown PDF tab once a frame: put background tabs to sleep,
    // scroll while a text selection is dragged past the view, and start
    // searches and text recognition.
    fn pdf_tick(&mut self, view: Bounds<Pixels>, w: &mut Window, cx: &mut Context<Self>) {
        // The first frame measures the view; lay the pages out in the next.
        if let Some(File::Other(n)) = self.tabs.get(self.active)
            && let (Some(pages), Model::Picture(p)) = (&n.pages, &n.model)
            && pages.generation != p.generation
            && view.size.width > px(0.)
        {
            cx.notify();
        }
        self.sleep_tabs(cx);
        self.selection_autoscroll(view, cx.entity().downgrade(), w);
        self.pdf_background(cx);
    }
    fn pdf_background(&mut self, cx: &mut Context<Self>) {
        self.pump_find(cx);
        self.pump_ocr(cx);
    }
    fn sleep_tabs(&mut self, cx: &mut Context<Self>) {
        let active = self.active;
        let Some(File::Other(n)) = self.tabs.get_mut(active) else {
            return;
        };
        let Some(pages) = &mut n.pages else { return };
        if pages.sleeper.is_some() {
            return;
        }
        // One timer for every PDF tab: it stops once no tab is left to sleep.
        pages.sleeper = Some(cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(SLEEP_AFTER / 3).await;
                let Ok(more) = this.update(cx, |a, _| {
                    let active = a.active;
                    let mut awake = false;
                    for (i, tab) in a.tabs.iter_mut().enumerate() {
                        let File::Other(n) = tab else { continue };
                        let (Some(pages), Model::Picture(p)) = (&mut n.pages, &mut n.model) else {
                            continue;
                        };
                        if i == active {
                            continue;
                        }
                        if pages.shown.elapsed() >= SLEEP_AFTER {
                            if !pages.cache.is_empty() || p.search.is_some() {
                                pages.release();
                                // Page text comes back from the file when needed.
                                p.texts.clear();
                                p.search = None;
                                crate::pdf_find::forget(p);
                            }
                        } else {
                            awake = true;
                        }
                    }
                    awake
                }) else {
                    return;
                };
                if !more {
                    let _ = this.update(cx, |a, _| {
                        for tab in &mut a.tabs {
                            if let File::Other(n) = tab
                                && let Some(pages) = &mut n.pages
                            {
                                pages.sleeper = None;
                            }
                        }
                    });
                    return;
                }
            }
        }));
    }
    fn pdf_unit(&self) -> Option<f32> {
        match self.tabs.get(self.active) {
            Some(File::Other(n)) => n.pages.as_ref().map(|p| p.unit()),
            _ => None,
        }
    }
    // The view was just measured: lay out pages still waiting for it.
    fn pdf_measured(&mut self) {
        let Some(File::Other(n)) = self.tabs.get_mut(self.active) else {
            return;
        };
        let zoom = if n.fit { 0. } else { n.zoom };
        if let (Some(pages), Model::Picture(p)) = (&mut n.pages, &n.model)
            && pages.generation != p.generation
        {
            pages.sync(p, zoom);
        }
    }
    fn selecting(&self) -> bool {
        use crate::pdf_view::Gesture;
        matches!(self.tabs.get(self.active), Some(File::Other(n)) if matches!(&n.model,
            Model::Picture(p) if matches!(p.view.gesture, Some(Gesture::Select | Gesture::Highlight))))
    }
    // Near or past the top or bottom of the view, a text selection being
    // dragged scrolls the pages and follows the pointer, as on main.
    fn selection_autoscroll(
        &mut self,
        view: Bounds<Pixels>,
        weak: WeakEntity<Self>,
        w: &mut Window,
    ) {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return;
        };
        let (Some(pages), Model::Picture(p)) = (&n.pages, &n.model) else {
            return;
        };
        use crate::pdf_view::Gesture;
        if !matches!(p.view.gesture, Some(Gesture::Select | Gesture::Highlight)) {
            return;
        }
        let at = w.mouse_position();
        let edge = px(16.);
        let speed = |p: Pixels, lo: Pixels, hi: Pixels| {
            if p < lo + edge {
                f32::from(p - lo - edge).max(-40.)
            } else if p > hi - edge {
                f32::from(p - hi + edge).min(40.)
            } else {
                0.
            }
        };
        let dy = speed(at.y, view.top(), view.bottom());
        let dx = speed(at.x, view.left(), view.right());
        if dy == 0. && dx == 0. {
            return;
        }
        let list = pages.list.clone();
        let across = pages.across.clone();
        let generation = p.generation;
        w.on_next_frame(move |w, cx| {
            list.scroll_by(px(dy / 2.));
            if dx != 0. {
                let o = across.offset();
                let max = across.max_offset().x;
                across.set_offset(point((o.x - px(dx / 2.)).clamp(-max, px(0.)), o.y));
            }
            let _ = weak.update(cx, |a, cx| {
                a.pdf_drag(w.mouse_position(), false, w, cx);
                crate::pages::Pages::after_scroll(cx.entity().downgrade(), generation, w);
            });
        });
        w.request_animation_frame();
    }
    // Links on a page, while the pointer tool is active.
    fn page_links(&mut self, index: usize) -> Arc<[crate::pdf_links::Link]> {
        let Some(File::Other(n)) = self.tabs.get_mut(self.active) else {
            return Arc::new([]);
        };
        let (Some(pages), Model::Picture(p)) = (&mut n.pages, &n.model) else {
            return Arc::new([]);
        };
        // Links answer the pointer and highlighter, as main's annotation layer.
        if !matches!(
            p.view.tool,
            crate::annotation::Tool::Select | crate::annotation::Tool::Highlight
        ) {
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
            crate::pdf_links::Target::Page(page, y) => self.go_to_spot(*page, *y, w, cx),
            crate::pdf_links::Target::Web(uri) if crate::pdf_links::safe(uri) => cx.open_url(uri),
            crate::pdf_links::Target::Web(_) => self.status = "This link was blocked".into(),
        }
    }
    /// Goes to a page and, when given, a spot on it in points from its top.
    pub fn go_to_spot(
        &mut self,
        page: usize,
        y: Option<f32>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.page_cmd(crate::ui::pdf_nav::PageCmd::Go(page), w, cx);
        if let Some(y) = y
            && let Some(n) = self.tabs.get_mut(self.active).and_then(File::native)
            && let Some(pages) = &mut n.pages
        {
            let (pad, _) = pages.pads(page);
            pages.list.scroll_to(ListOffset {
                item_ix: page,
                offset_in_item: px((pad + y * pages.unit() - 8.).max(0.)),
            });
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
        let logical = thumbnail.unwrap_or(size.0 * pages.unit());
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
        // While a zoom goes on, show the nearest bitmap scaled.
        let settling = thumbnail.is_none()
            && found.is_some()
            && pages.zoomed.is_some_and(|t| t.elapsed() < SETTLE);
        if settling {
            let weak = cx.entity().downgrade();
            cx.spawn(async move |_, cx| {
                cx.background_executor().timer(SETTLE).await;
                let _ = weak.update(cx, |_, cx| cx.notify());
            })
            .detach();
        } else if !exact {
            if thumbnail.is_none() {
                pages.missing += 1;
            }
            // A thumbnail may use a slot of its own beside the pages'.
            let free = if thumbnail.is_some() {
                pages.thumb_jobs.len() < THUMB_JOBS && pages.jobs.len() < THUMB_JOBS + PAGE_JOBS
            } else {
                pages.jobs.len() < PAGE_JOBS
            };
            if !pages.jobs.contains(&key)
                && free
                && let Some(pdf) = p.document()
            {
                pages.jobs.insert(key);
                if thumbnail.is_some() {
                    pages.thumb_jobs.insert(key);
                }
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
        for (i, tab) in self.tabs.iter_mut().enumerate() {
            if let File::Other(n) = tab
                && let Some(pages) = &mut n.pages
                && pages.generation == generation
            {
                pages.jobs.remove(&key);
                pages.thumb_jobs.remove(&key);
                // A tab that went to sleep meanwhile keeps nothing.
                if i != self.active && pages.shown.elapsed() >= SLEEP_AFTER {
                    return;
                }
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
            return tile.bg(page_paper());
        };
        let fit = (THUMB_WIDTH / size.0).min(196. / size.1);
        tile.flex().items_center().justify_center().child(
            div()
                .w(px(size.0 * fit))
                .h(px(size.1 * fit))
                .bg(page_paper())
                .when_some(image, |e, image| {
                    e.child(img(image.for_display(w, cx)).size_full())
                }),
        )
    }
    /// Opens the page number box, where Enter goes to the page typed.
    pub fn open_page_box(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        let (Some(pages), Model::Picture(p)) = (&mut n.pages, &n.model) else {
            return;
        };
        let value = (p.page + 1).to_string();
        let input = cx.new(|cx| InputState::new(w, cx).default_value(value));
        input.focus_handle(cx).focus(w, cx);
        input.update(cx, |s, cx| s.select_all(w, cx));
        let events = cx.subscribe_in(&input, w, |a, input, e: &InputEvent, w, cx| {
            let typed = input.read(cx).value().trim().to_string();
            match e {
                InputEvent::PressEnter { .. } => {
                    let close = |a: &mut Workspace| {
                        if let Some(n) = a.tabs.get_mut(a.active).and_then(File::native)
                            && let Some(pages) = &mut n.pages
                        {
                            pages.page_box = None;
                        }
                    };
                    let count = match a.tabs.get(a.active) {
                        Some(File::Other(n)) => match &n.model {
                            Model::Picture(p) => p.count,
                            _ => 0,
                        },
                        _ => 0,
                    };
                    close(a);
                    // A number out of range puts the box back as it was.
                    if let Ok(page) = typed.parse::<usize>()
                        && (1..=count).contains(&page)
                    {
                        a.page_cmd(crate::ui::pdf_nav::PageCmd::Go(page - 1), w, cx);
                    }
                    a.focus.focus(w, cx);
                    a.redraw(w, cx)
                }
                InputEvent::Blur => {
                    if let Some(n) = a.tabs.get_mut(a.active).and_then(File::native)
                        && let Some(pages) = &mut n.pages
                    {
                        pages.page_box = None;
                    }
                    cx.notify()
                }
                _ => {}
            }
        });
        pages.page_box = Some((input, events));
        cx.notify()
    }
}

#[cfg(test)]
mod tests {
    // The gpui glob import brings its own test attribute.
    use super::{
        CACHE_BYTES, Entry, Key, Pages, ScrollDelta, ZoomMode, fit_zoom, step_zoom, wheel_factor,
    };
    use crate::{file::PictureImage, picture::Picture};
    use anyhow::Result;
    use gpui::{RenderImage, point, px};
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
    fn fit_matches_mains_layout() {
        let letter = (612., 792.);
        // A 1000 x 800 view: 968 px across for an 816 px page is 118.6%.
        let width = fit_zoom(ZoomMode::Width, letter, (1000., 800.), 612.);
        assert!((width - 968. / 816.).abs() < 1e-6, "{width}");
        // Auto stops at 125% on a wide view, and fits a short one by width.
        assert_eq!(fit_zoom(ZoomMode::Auto, letter, (2000., 2000.), 612.), 1.25);
        assert!((fit_zoom(ZoomMode::Auto, letter, (700., 2000.), 612.) - 668. / 816.).abs() < 1e-6);
        // Fit page fits the height: 760 px for 1056.
        let page = fit_zoom(ZoomMode::Page, letter, (1000., 800.), 612.);
        assert!((page - 760. / 1056.).abs() < 1e-6, "{page}");
        // A landscape page fits whole in Auto; a wider page elsewhere narrows the width.
        let wide = fit_zoom(ZoomMode::Auto, (792., 612.), (1000., 800.), 792.);
        assert!((wide - (968f64 / 1056.).min(760. / 816.)).abs() < 1e-6);
        assert!(fit_zoom(ZoomMode::Width, letter, (1000., 800.), 1224.) < width / 1.9);
        assert_eq!(fit_zoom(ZoomMode::Width, (0., 0.), (1000., 800.), 0.), 1.);
        assert_eq!(fit_zoom(ZoomMode::Width, letter, (10., 10.), 612.), 0.1);
        assert_eq!(step_zoom(1., true), 1.1);
        assert_eq!(step_zoom(0.1, false), 0.1);
        // A wheel notch is 20%; a trackpad's small steps follow e^(delta/100).
        let notch = ScrollDelta::Lines(point(0., 1.));
        assert!((wheel_factor(&notch) - 1.2).abs() < 1e-9);
        let back = ScrollDelta::Lines(point(0., -3.));
        assert!((wheel_factor(&back) - 1. / 1.2).abs() < 1e-9);
        let pad = ScrollDelta::Pixels(point(px(0.), px(10.)));
        assert!((wheel_factor(&pad) - 0.1f64.exp()).abs() < 1e-6);
    }

    #[test]
    fn cache_stays_under_its_limit_but_keeps_visible_pages() {
        let p = letter_pdf(1);
        let mut pages = Pages::new(400);
        pages.sync(&p, 1.);
        // 2000 x 2000 pixels is 16 MB, so the limit holds two.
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
        // A tab put to sleep keeps nothing.
        pages.release();
        assert!(pages.cache.is_empty() && pages.bytes() == 0);
    }

    #[test]
    fn a_blank_page_goes_in_after_the_one_picked_at_its_size() -> Result<()> {
        let mut p = letter_pdf(2);
        p.act_on(0, crate::picture::Action::InsertBlank)?;
        assert_eq!((p.count, p.page), (3, 1));
        assert_eq!(p.page_size(1), p.page_size(0));
        assert!(p.page_text(1).unwrap().text.is_empty());
        assert_eq!(p.page_text(2).unwrap().text, "Page 1");
        Ok(())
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
