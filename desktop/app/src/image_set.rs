//! Pictures opened together, as main's ImageSet.tsx, lib/imageSet.ts and the groups in
//! state/workspace.ts. Opening several pictures at once puts them in one set, in name order
//! (1, 2, 10). The set has one tab in the tab bar, titled "N images", and a sidebar with each
//! picture's thumbnail, in the order Export as PDF puts them. Click one to bring it to the front,
//! drag one to move it, ↑ and ↓ step through them, and Export as PDF makes a PDF with a page for
//! each, with the edits made to each. The set's pictures sit next to each other in the tabs, in
//! its order, so a set is just which tabs are in it.
use super::*;
use crate::icons::icon;
use std::cmp::Ordering;
use std::collections::HashMap;
use std::sync::Arc;

fn row() -> Div {
    div().flex().flex_row().items_center()
}
fn col() -> Div {
    div().flex().flex_col()
}

/// Each row of the sidebar: the thumbnail, its name and the gap.
const ROW: f32 = 158.;
/// The box a thumbnail fits in.
const THUMB_BOX: (f32, f32) = (200., 120.);
/// A small copy's longest side.
const THUMB: u32 = 480;
/// Pictures with more pixels than this show a small decoded copy, as on main, so a dozen big
/// photos don't each hold their full size while their thumbnails show.
const DECODE_PIXELS: u64 = 1_000_000;
/// How long after the last edit a thumbnail redraws: making a picture's copy decodes all of it.
const REDRAW_AFTER_EDIT: std::time::Duration = std::time::Duration::from_millis(700);

struct Set {
    id: u64,
    /// The pictures, by `picture_key`, in tab order.
    members: Vec<usize>,
    /// The picture last in front, which the set's tab comes back to.
    front: usize,
}

struct Thumb {
    revision: u64,
    image: Option<Arc<Image>>,
    busy: bool,
}

#[derive(Clone, Copy, PartialEq)]
struct Drag {
    key: usize,
    from: usize,
    to: usize,
    start: Point<Pixels>,
    at: Point<Pixels>,
    moved: bool,
}

#[derive(Default)]
pub struct Sets {
    list: Vec<Set>,
    next: u64,
    /// Small copies of big pictures, by `picture_key`. A picture's goes when it closes.
    thumbs: HashMap<usize, Thumb>,
    drag: Option<Drag>,
    exporting: bool,
    scroll: UniformListScrollHandle,
    focus: Option<FocusHandle>,
}

/// One tab in the tab bar: a document, or a set's picture in front.
pub struct Entry {
    pub title: String,
    pub dirty: bool,
    pub active: bool,
    pub set: Option<u64>,
}

/// A picture tab's address, which stays put while it is open. PDFs aren't pictures here.
pub fn picture_key(f: &File) -> Option<usize> {
    match f {
        File::Other(n) if matches!(&n.model, Model::Picture(p) if !p.pdf()) => {
            Some(std::ptr::from_ref(&**n) as usize)
        }
        _ => None,
    }
}

/// Names in the order main sorts them: numbers by their value, letters without case.
fn natural(a: &str, b: &str) -> Ordering {
    let (mut a, mut b) = (a.chars().peekable(), b.chars().peekable());
    loop {
        match (a.peek().copied(), b.peek().copied()) {
            (None, None) => return Ordering::Equal,
            (None, _) => return Ordering::Less,
            (_, None) => return Ordering::Greater,
            (Some(x), Some(y)) if x.is_ascii_digit() && y.is_ascii_digit() => {
                let number = |s: &mut std::iter::Peekable<std::str::Chars>| {
                    let mut digits = String::new();
                    while let Some(c) = s.peek().copied().filter(char::is_ascii_digit) {
                        digits.push(c);
                        s.next();
                    }
                    digits.trim_start_matches('0').to_owned()
                };
                let (n, m) = (number(&mut a), number(&mut b));
                match n.len().cmp(&m.len()).then_with(|| n.cmp(&m)) {
                    Ordering::Equal => {}
                    o => return o,
                }
            }
            (Some(x), Some(y)) => {
                let (x, y) = (x.to_lowercase().next(), y.to_lowercase().next());
                match x.cmp(&y) {
                    Ordering::Equal => {
                        a.next();
                        b.next();
                    }
                    o => return o,
                }
            }
        }
    }
}

/// A small copy of an encoded picture, as a JPEG, or a PNG when it has transparency.
fn small_copy(bytes: &[u8]) -> Option<Arc<Image>> {
    let small = crate::picture::decode(bytes).ok()?.thumbnail(THUMB, THUMB);
    let opaque = !small.color().has_alpha() || small.to_rgba8().pixels().all(|p| p.0[3] == 255);
    let mut out = Vec::new();
    if opaque {
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85)
            .encode_image(&small.to_rgb8())
            .ok()?;
        Some(Arc::new(Image::from_bytes(ImageFormat::Jpeg, out)))
    } else {
        small
            .write_to(&mut std::io::Cursor::new(&mut out), image::ImageFormat::Png)
            .ok()?;
        Some(Arc::new(Image::from_bytes(ImageFormat::Png, out)))
    }
}

/// A PDF with a page for each picture, at 96 pixels to the inch, as main's exportImagesToPdf.
fn images_pdf(images: Vec<(Vec<u8>, &str)>) -> Result<Vec<u8>> {
    let mut pages = Vec::new();
    let mut media = HashMap::new();
    for (n, (bytes, mime)) in images.into_iter().enumerate() {
        let (width, height) = image::ImageReader::new(std::io::Cursor::new(&bytes[..]))
            .with_guessed_format()?
            .into_dimensions()?;
        let key = format!("image{n}");
        pages.push(office_pdf::ImagePdfPageInput {
            media_key: key.clone(),
            mime: mime.into(),
            width_pt: f64::from(width) * 0.75,
            height_pt: f64::from(height) * 0.75,
            ocr_layer: None,
        });
        media.insert(key, bytes);
    }
    office_pdf::images_to_pdf(&pages, &media, &Default::default()).map_err(anyhow::Error::msg)
}

impl Sets {
    fn of(&self, key: usize) -> Option<&Set> {
        self.list.iter().find(|s| s.members.contains(&key))
    }
}

impl Workspace {
    fn key_at(&self, i: usize) -> Option<usize> {
        self.tabs.get(i).and_then(picture_key)
    }

    fn index_of(&self, key: usize) -> Option<usize> {
        self.tabs.iter().position(|t| picture_key(t) == Some(key))
    }

    /// The set the tab at `i` is in, with its pictures still open, in tab order.
    fn set_members(&self, i: usize) -> Option<(u64, Vec<usize>)> {
        let set = self.collab.sets.of(self.key_at(i)?)?;
        let mut open: Vec<usize> = set
            .members
            .iter()
            .filter_map(|k| self.index_of(*k))
            .collect();
        open.sort_unstable();
        Some((set.id, open))
    }

    /// Puts the pictures among the tabs from `from` on, opened together, in one set when there
    /// are several, in name order after the other files, and brings the first one to the front.
    pub fn group_opened(&mut self, from: usize, w: &mut Window, cx: &mut Context<Self>) {
        if from >= self.tabs.len() {
            return;
        }
        let opened: Vec<File> = self.tabs.drain(from..).collect();
        let (mut pictures, others): (Vec<File>, Vec<File>) =
            opened.into_iter().partition(|t| picture_key(t).is_some());
        if pictures.len() < 2 {
            self.tabs.extend(others);
            self.tabs.extend(pictures);
            // The tabs keep their order when they aren't a set.
            return;
        }
        pictures.sort_by(|a, b| natural(&a.title(), &b.title()));
        self.tabs.extend(others);
        let first = self.tabs.len();
        let members: Vec<usize> = pictures.iter().filter_map(picture_key).collect();
        self.tabs.extend(pictures);
        let sets = &mut self.collab.sets;
        sets.next += 1;
        sets.list.push(Set {
            id: sets.next,
            front: members[0],
            members,
        });
        self.activate(first, w, cx)
    }

    /// Keeps the set's tab on the picture in front. Called when a tab comes to the front.
    pub fn set_front(&mut self, i: usize) {
        let Some(key) = self.key_at(i) else { return };
        if let Some(set) = self
            .collab
            .sets
            .list
            .iter_mut()
            .find(|s| s.members.contains(&key))
        {
            set.front = key
        }
    }

    /// Drops closed pictures from their sets, and their thumbnails.
    fn tidy_sets(&mut self) {
        let open: std::collections::HashSet<usize> =
            self.tabs.iter().filter_map(picture_key).collect();
        let sets = &mut self.collab.sets;
        for set in &mut sets.list {
            set.members.retain(|k| open.contains(k));
        }
        sets.list.retain(|s| !s.members.is_empty());
        sets.thumbs.retain(|k, _| open.contains(k));
    }

    /// The tab bar's entry for the tab at `i`: a set shows once, as its picture in front.
    pub fn strip_entry(&self, i: usize, cx: &App) -> Option<Entry> {
        let t = self.tabs.get(i)?;
        let Some((id, members)) = self.set_members(i) else {
            return Some(Entry {
                title: t.title(),
                dirty: t.dirty(cx),
                active: i == self.active,
                set: None,
            });
        };
        let set = self.collab.sets.list.iter().find(|s| s.id == id)?;
        let front = if members.contains(&self.active) {
            self.active
        } else {
            self.index_of(set.front)
                .filter(|f| members.contains(f))
                .unwrap_or(members[0])
        };
        (front == i).then(|| Entry {
            title: if members.len() == 1 {
                "1 image".into()
            } else {
                format!("{} images", members.len())
            },
            dirty: members.iter().any(|m| self.tabs[*m].dirty(cx)),
            active: members.contains(&self.active),
            set: Some(id),
        })
    }

    /// Where the front goes when the tab at `i` closes: the next picture in its set, or the one
    /// before, as an index once `i` is gone.
    pub fn set_neighbour(&self, i: usize) -> Option<usize> {
        let (_, members) = self.set_members(i)?;
        if members.contains(&(i + 1)) {
            Some(i)
        } else {
            members.contains(&i.checked_sub(1)?).then(|| i - 1)
        }
    }

    /// Closes every picture in set `id`. Each unsaved one asks first, and Cancel leaves it and
    /// the rest open, as main's closeGroup.
    pub fn close_set(&mut self, id: u64, w: &mut Window, cx: &mut Context<Self>) {
        self.tidy_sets();
        let Some(set) = self.collab.sets.list.iter().find(|s| s.id == id) else {
            return;
        };
        let keys = set.members.clone();
        let Some(unsaved) = keys
            .iter()
            .filter_map(|k| self.index_of(*k))
            .find(|i| self.tabs[*i].dirty(cx))
        else {
            for k in keys {
                if let Some(i) = self.index_of(k) {
                    self.activate(i, w, cx);
                    self.action("Discard", w, cx);
                }
            }
            return self.tidy_sets();
        };
        self.activate(unsaved, w, cx);
        let question = prompt::Ask::save_changes(&self.tabs[unsaved].title());
        self.ask(question, w, cx, move |this, answer, w, cx| {
            match answer {
                0 => this.action("Discard", w, cx),
                2 => {
                    this.save("Save", w, cx);
                    if this.tabs[this.active].dirty(cx) {
                        return;
                    }
                    this.action("Discard", w, cx)
                }
                _ => return,
            }
            this.close_set(id, w, cx)
        });
    }

    /// Export as PDF: one PDF with a page for each picture in set `id`, in its order, with the
    /// edits made to each, saved where the person picks and opened in a tab.
    fn export_set(&mut self, id: u64, w: &mut Window, cx: &mut Context<Self>) {
        self.tidy_sets();
        let Some(set) = self.collab.sets.list.iter().find(|s| s.id == id) else {
            return;
        };
        let mut indexes: Vec<usize> = set
            .members
            .iter()
            .filter_map(|k| self.index_of(*k))
            .collect();
        indexes.sort_unstable();
        let Some(first) = indexes.first() else { return };
        let name = format!("{}.pdf", self.tabs[*first].title());
        let dir = self.tabs[*first]
            .path()
            .and_then(|p| p.parent())
            .map(std::path::Path::to_path_buf)
            .or_else(std::env::home_dir)
            .unwrap_or_default();
        self.collab.sets.exporting = true;
        cx.notify();
        let pick = cx.prompt_for_new_path(&dir, Some(&name));
        cx.spawn_in(w, async move |this, cx| {
            let picked = pick.await;
            let _ = this.update_in(cx, |a, w, cx| {
                let Ok(Ok(Some(mut path))) = picked else {
                    a.collab.sets.exporting = false;
                    return cx.notify();
                };
                // A name typed with another file type's extension mustn't be written over.
                let renamed = !path
                    .extension()
                    .is_some_and(|e| e.eq_ignore_ascii_case("pdf"));
                if renamed {
                    path.as_mut_os_string().push(".pdf");
                }
                if renamed && path.exists() {
                    let shown = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    let message = format!("“{shown}” already exists. Exporting replaces it.");
                    let question =
                        prompt::Ask::confirm("Replace file?", Some(&message), "Replace", true);
                    return a.ask(question, w, cx, move |a, answer, w, cx| {
                        if answer == 1 {
                            a.write_set_pdf(id, path, w, cx)
                        } else {
                            a.collab.sets.exporting = false
                        }
                    });
                }
                a.write_set_pdf(id, path, w, cx)
            });
        })
        .detach();
    }

    fn write_set_pdf(&mut self, id: u64, path: PathBuf, w: &mut Window, cx: &mut Context<Self>) {
        self.collab.sets.exporting = false;
        let result = self
            .set_pdf(id)
            .and_then(|pdf| Ok(std::fs::write(&path, pdf)?));
        if let Err(e) = result {
            let question = prompt::Ask::error("Couldn’t export the images")
                .message(e.to_string())
                .cancel("OK");
            return self.ask(question, w, cx, |_, _, _, _| {});
        }
        // Exported over a PDF that's open: show what was just written.
        if let Some(i) = self.tabs.iter().position(|t| t.path() == Some(&path))
            && !self.tabs[i].dirty(cx)
        {
            self.activate(i, w, cx);
            self.action("Discard", w, cx);
        }
        self.open(vec![path], w, cx)
    }

    /// The set's pictures as a PDF, JPEGs and PNGs as they are and others as PNG.
    fn set_pdf(&self, id: u64) -> Result<Vec<u8>> {
        let set = self
            .collab
            .sets
            .list
            .iter()
            .find(|s| s.id == id)
            .ok_or_else(|| anyhow::anyhow!("The images are closed."))?;
        let mut indexes: Vec<usize> = set
            .members
            .iter()
            .filter_map(|k| self.index_of(*k))
            .collect();
        indexes.sort_unstable();
        let mut images = Vec::new();
        for i in indexes {
            let File::Other(f) = &self.tabs[i] else {
                continue;
            };
            let Model::Picture(p) = &f.model else {
                continue;
            };
            let ext = file::extension(&f.name);
            let (bytes, mime) = match ext.as_str() {
                "jpg" | "jpeg" => (p.bytes(&ext)?, "image/jpeg"),
                "png" => (p.bytes(&ext)?, "image/png"),
                _ => (
                    crate::image_edit::encode(&p.raster()?.into_rgba8(), image::ImageFormat::Png)?,
                    "image/png",
                ),
            };
            images.push((bytes, mime));
        }
        images_pdf(images)
    }

    /// The thumbnail of the picture `key`: the picture itself when it's small, or a small copy.
    fn set_thumb(&mut self, key: usize, w: &mut Window, cx: &mut Context<Self>) -> AnyElement {
        let empty = || {
            div()
                .size_full()
                .flex()
                .items_center()
                .justify_center()
                .text_color(tc().fg_faint)
                .child(icon("Image").size(px(28.)))
                .into_any_element()
        };
        let Some(i) = self.index_of(key) else {
            return empty();
        };
        let File::Other(n) = &self.tabs[i] else {
            return empty();
        };
        let Model::Picture(p) = &n.model else {
            return empty();
        };
        let (width, height) = p.dimensions;
        // Fitted to the thumbnail's box, as CSS's object-fit: contain.
        let k = (THUMB_BOX.0 / width.max(1) as f32).min(THUMB_BOX.1 / height.max(1) as f32);
        let fit = (width as f32 * k, height as f32 * k);
        if u64::from(width) * u64::from(height) <= DECODE_PIXELS {
            return img(p.image.for_display(w, cx))
                .w(px(fit.0))
                .h(px(fit.1))
                .into_any_element();
        }
        let revision = p.revision;
        let crate::file::PictureImage::Encoded(shown) = &p.image else {
            return empty();
        };
        let shown = shown.clone();
        let thumb = self.collab.sets.thumbs.entry(key).or_insert(Thumb {
            revision,
            image: None,
            busy: false,
        });
        let stale = thumb.image.is_none() || thumb.revision != revision;
        if stale && !thumb.busy {
            thumb.busy = true;
            let wait = thumb.image.is_some();
            cx.spawn(async move |this, cx| {
                if wait {
                    cx.background_executor().timer(REDRAW_AFTER_EDIT).await;
                }
                let small = cx
                    .background_executor()
                    .spawn(async move { small_copy(&shown.bytes) })
                    .await;
                let _ = this.update(cx, |a, cx| {
                    if let Some(t) = a.collab.sets.thumbs.get_mut(&key) {
                        t.busy = false;
                        if small.is_some() {
                            t.image = small;
                            t.revision = revision;
                        }
                    }
                    cx.notify()
                });
            })
            .detach();
        }
        match &thumb.image {
            Some(image) => img(image.clone())
                .w(px(fit.0))
                .h(px(fit.1))
                .into_any_element(),
            None => empty(),
        }
    }

    fn step_set(&mut self, by: isize, w: &mut Window, cx: &mut Context<Self>) {
        let Some((_, members)) = self.set_members(self.active) else {
            return;
        };
        let at = members.iter().position(|m| *m == self.active).unwrap_or(0);
        if let Some(next) = at.checked_add_signed(by).and_then(|j| members.get(j)) {
            self.activate(*next, w, cx);
            self.collab
                .sets
                .scroll
                .scroll_to_item(at.wrapping_add_signed(by), ScrollStrategy::Nearest);
            if let Some(f) = &self.collab.sets.focus {
                f.focus(w, cx)
            }
        }
    }

    /// Where a picture dragged to `at` goes: before the one under it, or after it past its middle.
    fn set_target(&self, at: Point<Pixels>, count: usize) -> usize {
        let handle = self.collab.sets.scroll.0.borrow().base_handle.clone();
        let y = f32::from(at.y - handle.bounds().top() - handle.offset().y) - 10.;
        let i = (y / ROW).floor().clamp(0., count.saturating_sub(1) as f32);
        let past = y - i * ROW > ROW / 2.;
        (i as usize + usize::from(past)).min(count)
    }

    fn set_drag(&mut self, at: Point<Pixels>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(mut d) = self.collab.sets.drag else {
            return;
        };
        let count = self.set_members(self.active).map_or(0, |m| m.1.len());
        d.at = at;
        if !d.moved && (at.y - d.start.y).abs() < px(6.) {
            self.collab.sets.drag = Some(d);
            return;
        }
        d.moved = true;
        d.to = self.set_target(at, count);
        if self.collab.sets.drag != Some(d) {
            self.collab.sets.drag = Some(d);
            self.redraw(w, cx)
        }
    }

    // Near the top or bottom of the list, a dragged picture scrolls it.
    fn set_autoscroll(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(mut d) = self.collab.sets.drag.filter(|d| d.moved) else {
            return;
        };
        let handle = self.collab.sets.scroll.0.borrow().base_handle.clone();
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
        let count = self.set_members(self.active).map_or(0, |m| m.1.len());
        d.to = self.set_target(d.at, count);
        self.collab.sets.drag = Some(d);
        self.redraw(w, cx)
    }

    // A press without a drag brings the picture to the front; a drag moves it in the set.
    fn set_drop(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let Some(d) = self.collab.sets.drag.take() else {
            return;
        };
        let Some((_, members)) = self.set_members(self.active) else {
            return;
        };
        if !d.moved {
            if let Some(i) = self.index_of(d.key) {
                self.activate(i, w, cx);
            }
            if let Some(f) = &self.collab.sets.focus {
                f.focus(w, cx)
            }
            return;
        }
        let to = if d.to > d.from { d.to - 1 } else { d.to };
        if to != d.from && to < members.len() {
            let active = picture_key(&self.tabs[self.active]);
            let tab = self.tabs.remove(members[d.from]);
            self.tabs.insert(members[to], tab);
            if let Some(i) = active.and_then(|k| self.index_of(k)) {
                self.active = i;
            }
        }
        self.redraw(w, cx)
    }

    /// The sidebar of the set the picture in front is in.
    pub fn image_set_sidebar(&mut self, cx: &mut Context<Self>) -> Option<Div> {
        self.tidy_sets();
        let (id, members) = self.set_members(self.active)?;
        let focus = self
            .collab
            .sets
            .focus
            .get_or_insert_with(|| cx.focus_handle())
            .clone();
        let count = members.len();
        let keys: Vec<usize> = members.iter().filter_map(|i| self.key_at(*i)).collect();
        let current = keys
            .iter()
            .position(|k| Some(*k) == self.key_at(self.active));
        let drag = self.collab.sets.drag.filter(|d| d.moved);
        let view = cx.entity();
        let list = uniform_list("image-set", count, move |range, w, cx| {
            range
                .map(|j| {
                    let key = keys[j];
                    let (thumb, title, dirty) = view.update(cx, |a, cx| {
                        let thumb = a.set_thumb(key, w, cx);
                        let t = a.index_of(key).map(|i| &a.tabs[i]);
                        (
                            thumb,
                            t.map(|t| t.title()).unwrap_or_default(),
                            t.is_some_and(|t| t.dirty(cx)),
                        )
                    });
                    let on = current == Some(j);
                    let press = view.clone();
                    let up = view.clone();
                    let close = view.clone();
                    let before = drag.is_some_and(|d| d.to == j);
                    let after = drag.is_some_and(|d| d.to == count && j + 1 == count);
                    col()
                        .id(("image-set-item", j))
                        .role(Role::ListItem)
                        .aria_label(SharedString::from(title.clone()))
                        .aria_selected(on)
                        .group("image-set-item")
                        .relative()
                        .w_full()
                        .h(px(ROW - 4.))
                        .mb(px(4.))
                        .p(px(6.))
                        .gap(px(6.))
                        .rounded(px(8.))
                        .cursor_pointer()
                        .border_color(tc().accent)
                        .when(before, |e| e.border_t_2())
                        .when(after, |e| e.border_b_2())
                        .when(on, |e| e.bg(tc().accent_soft))
                        .when(!on, |e| e.hover(|s| s.bg(tc().hover)))
                        .when(drag.is_some_and(|d| d.key == key), |e| e.opacity(0.5))
                        .child(
                            div()
                                .h(px(THUMB_BOX.1))
                                .w_full()
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(6.))
                                .overflow_hidden()
                                .bg(tc().field)
                                .child(thumb),
                        )
                        .child(
                            row()
                                .gap(px(6.))
                                .text_size(px(12.))
                                .text_color(if on { tc().accent_ink } else { tc().fg_muted })
                                .when(dirty, |r| {
                                    r.child(div().size(px(6.)).rounded_full().bg(tc().accent))
                                })
                                .child(div().min_w_0().truncate().child(title.clone())),
                        )
                        .child(
                            div()
                                .id(("image-set-close", j))
                                .role(Role::Button)
                                .aria_label(SharedString::from(format!("Close {title}")))
                                .absolute()
                                .top(px(10.))
                                .right(px(10.))
                                .size(px(20.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .rounded(px(5.))
                                .bg(tc().raised)
                                .opacity(0.)
                                .group_hover("image-set-item", |s| s.opacity(1.))
                                .tooltip(|w, cx| {
                                    gpui_component::tooltip::Tooltip::new("Close this image")
                                        .build(w, cx)
                                })
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .on_click(move |_, w, cx| {
                                    cx.stop_propagation();
                                    close.update(cx, |a, cx| {
                                        if let Some(i) = a.index_of(key) {
                                            a.activate(i, w, cx);
                                            a.action("Close", w, cx)
                                        }
                                    })
                                })
                                .child(icon("X").size(px(12.))),
                        )
                        .on_mouse_down(MouseButton::Left, move |e, _, cx| {
                            let at = e.position;
                            press.update(cx, |a, _| {
                                a.collab.sets.drag = Some(Drag {
                                    key,
                                    from: j,
                                    to: j,
                                    start: at,
                                    at,
                                    moved: false,
                                })
                            })
                        })
                        .on_mouse_up(MouseButton::Left, move |_, w, cx| {
                            up.update(cx, |a, cx| a.set_drop(w, cx))
                        })
                })
                .collect::<Vec<_>>()
        })
        .track_scroll(&self.collab.sets.scroll)
        .flex_1()
        .min_h_0()
        .px(px(8.))
        .pt(px(10.));
        // While a picture is dragged, the window's pointer moves it, past the list's edges too.
        let dragging = self.collab.sets.drag.is_some();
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
                        moving.update(cx, |a, cx| a.set_drag(at, w, cx));
                    }
                });
                let up = ws.clone();
                w.on_mouse_event(move |e: &MouseUpEvent, phase, w, cx| {
                    if phase == DispatchPhase::Bubble && e.button == MouseButton::Left {
                        up.update(cx, |a, cx| a.set_drop(w, cx));
                    }
                });
                let step = ws.clone();
                w.on_next_frame(move |w, cx| step.update(cx, |a, cx| a.set_autoscroll(w, cx)));
            },
        )
        .absolute()
        .size_0();
        let exporting = self.collab.sets.exporting;
        let panel = col()
            .flex_1()
            .min_h_0()
            .w_full()
            .bg(tc().block)
            .rounded(px(11.))
            .track_focus(&focus)
            .on_key_down(cx.listener(|a, e: &KeyDownEvent, w, cx| {
                let by = match e.keystroke.key.as_str() {
                    "down" => 1,
                    "up" => -1,
                    _ => return,
                };
                cx.stop_propagation();
                a.step_set(by, w, cx)
            }))
            .child(
                row()
                    .h(px(36.))
                    .px(px(12.))
                    .gap(px(8.))
                    .text_size(px(12.5))
                    .font_weight(FontWeight::MEDIUM)
                    .child(icon("Image").size(px(14.)).text_color(tc().fg_muted))
                    .child(if count == 1 {
                        "1 image".to_string()
                    } else {
                        format!("{count} images")
                    }),
            )
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .child(list)
                    .child(watcher),
            )
            .child(
                div().p(px(8.)).child(
                    row()
                        .id("export-image-set")
                        .role(Role::Button)
                        .aria_label("Export as PDF")
                        .h(px(32.))
                        .w_full()
                        .gap(px(6.))
                        .justify_center()
                        .rounded(px(8.))
                        .bg(tc().accent)
                        .text_color(tc().accent_fg)
                        .text_size(px(13.))
                        .when(exporting, |e| e.opacity(0.6))
                        .when(!exporting, |e| e.cursor_pointer())
                        .tooltip(|w, cx| {
                            gpui_component::tooltip::Tooltip::new(
                                "One PDF with a page for each image, in this order",
                            )
                            .build(w, cx)
                        })
                        .when(!exporting, |e| {
                            e.on_click(cx.listener(move |a, _, w, cx| a.export_set(id, w, cx)))
                        })
                        .child(icon("Download").size(px(14.)))
                        .child(if exporting {
                            "Exporting…"
                        } else {
                            "Export as PDF…"
                        }),
                ),
            );
        Some(col().h_full().w(px(244.)).p(px(8.)).child(panel))
    }
}

#[cfg(test)]
mod tests {
    use super::{images_pdf, natural};
    use std::cmp::Ordering;

    #[test]
    fn export_as_pdf_makes_a_page_for_each_picture_in_order() {
        let encode = |w: u32, h: u32, format: image::ImageFormat| {
            let mut out = Vec::new();
            image::DynamicImage::new_rgb8(w, h)
                .write_to(&mut std::io::Cursor::new(&mut out), format)
                .unwrap();
            out
        };
        let pdf = images_pdf(vec![
            (encode(40, 20, image::ImageFormat::Png), "image/png"),
            (encode(30, 60, image::ImageFormat::Jpeg), "image/jpeg"),
        ])
        .unwrap();
        let pdf = hayro::hayro_syntax::Pdf::new(pdf).unwrap();
        let sizes: Vec<(f32, f32)> = pdf.pages().iter().map(|p| p.render_dimensions()).collect();
        assert_eq!(sizes, [(30., 15.), (22.5, 45.)]);
    }

    #[test]
    fn pictures_go_in_name_order_with_numbers_by_value() {
        let mut names = vec!["IMG 10", "img 2", "IMG 1", "photo", "IMG 02b"];
        names.sort_by(|a, b| natural(a, b));
        assert_eq!(names, ["IMG 1", "img 2", "IMG 02b", "IMG 10", "photo"]);
        assert_eq!(natural("a", "A"), Ordering::Equal);
    }
}
