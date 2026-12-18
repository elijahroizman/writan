// The Markdown preview, as main's MarkdownEditor.tsx shows it. The source
// editor owns edits, undo and the saved bytes. The preview parses a copy with
// main's typography (markdown_text.rs), draws math and front matter
// (markdown_math.rs), resolves pictures beside the file, follows links, finds
// text, and keeps its place with the source in split view.
use crate::markdown_text::{self, Heading, OffsetMap};
use crate::{File, Model, Workspace};
use gpui::*;
use gpui_base::text::{
    CaretAffinity, MarkdownExtensions, RangeHighlight, TextView, TextViewState, TextViewStyle,
};
use gpui_component::input::EditorState;
use std::{
    cell::RefCell,
    ops::Range,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{Arc, Mutex},
};

/// The pictures main shows. Anything else, such as /dev/zero, is never read.
const IMAGES: &[&str] = &[
    "png", "jpg", "jpeg", "gif", "webp", "avif", "bmp", "ico", "svg",
];
/// Pictures written into the text as data URLs, decoded once. Freed with the tab.
const DATA_IMAGES: usize = 16;
const DATA_BYTES: usize = 32 << 20;
type DataImages = Vec<(u64, Arc<Image>)>;

#[derive(Default)]
struct Inner {
    headings: Vec<Heading>,
    /// The editor changed since the preview last took its text.
    stale: bool,
    revision: u64,
    /// The heading at the top of the preview, for the outline.
    active: Option<usize>,
    /// The editor's first visible line the preview last followed.
    synced: Option<usize>,
    find: Find,
    /// `<details>` blocks opened, by where they start in the source.
    open: std::collections::HashSet<usize>,
}

#[derive(Default)]
struct Find {
    query: String,
    hits: Vec<Range<usize>>,
    index: usize,
    revision: u64,
}

pub struct Preview {
    pub view: Entity<TextViewState>,
    scroll: ScrollHandle,
    inner: Rc<RefCell<Inner>>,
    /// Shared with the preview's handlers, which may not hold an `Rc`.
    map: Arc<Mutex<OffsetMap>>,
    images: Arc<Mutex<DataImages>>,
}

/// What the editor's change handler keeps: a flag the next render reads.
#[derive(Clone)]
pub struct Stale(Rc<RefCell<Inner>>);
impl Stale {
    pub fn mark(&self) {
        self.0.borrow_mut().stale = true;
    }
}

fn wants_math(text: &str) -> bool {
    text.contains('$') || text.contains("\\(") || text.contains("\\[")
}

fn extensions() -> MarkdownExtensions {
    MarkdownExtensions::default()
        .frontmatter()
        .plugin(crate::markdown_math::InlineMath)
        .plugin(crate::markdown_math::Blocks)
        .parser_revision(1)
}

impl Preview {
    pub fn new(source: &str, cx: &mut App) -> Self {
        if wants_math(source) && !office_math::has_font() {
            office_math::set_font(crate::paint::math_font());
        }
        let (text, map) = markdown_text::render_source(source, &Default::default());
        let inner = Inner {
            headings: markdown_text::headings(source),
            ..Default::default()
        };
        Self {
            view: cx.new(|cx| {
                TextViewState::markdown(&text, cx)
                    .scrollable(false)
                    .selectable(true)
                    .hit_testable(true)
            }),
            scroll: ScrollHandle::new(),
            inner: Rc::new(RefCell::new(inner)),
            map: Arc::new(Mutex::new(map)),
            images: Default::default(),
        }
    }
    fn map(&self) -> std::sync::MutexGuard<'_, OffsetMap> {
        self.map.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn stale(&self) -> Stale {
        Stale(self.inner.clone())
    }
    pub fn revision(&self) -> u64 {
        self.inner.borrow().revision
    }
    /// Takes the editor's text if it changed. The outline needs it even
    /// while only the source shows.
    pub fn sync(&self, editor: &Entity<EditorState>, cx: &mut App) {
        let mut inner = self.inner.borrow_mut();
        if !inner.stale {
            return;
        }
        let source = editor.read(cx).value();
        let source = source.as_str();
        inner.stale = false;
        inner.revision += 1;
        if wants_math(source) && !office_math::has_font() {
            office_math::set_font(crate::paint::math_font());
        }
        let (text, map) = markdown_text::render_source(source, &inner.open);
        *self.map() = map;
        inner.headings = markdown_text::headings(source);
        self.view.update(cx, |v, cx| v.set_text(&text, cx));
    }
    pub fn headings(&self) -> std::cell::Ref<'_, [Heading]> {
        std::cell::Ref::map(self.inner.borrow(), |i| i.headings.as_slice())
    }
    pub fn active(&self) -> Option<usize> {
        self.inner.borrow().active
    }

    /// Scrolls the preview to a fraction of its height, for the probe.
    pub fn scroll_to(&self, fraction: f32) {
        let max = self.scroll.max_offset().y;
        self.scroll.set_offset(point(px(0.), -max * fraction));
    }
    /// Scrolls the preview to a source offset, as main's outline does.
    pub fn jump(&self, offset: usize, cx: &mut App) {
        let at = self.map().to_rendered(offset);
        let state = self.view.read(cx);
        if let Some(bounds) = state.bounds_for_source_offset(at, CaretAffinity::Downstream) {
            align(&self.scroll, bounds, px(20.));
        } else if let Some(range) = state.rendered_text().range_for_source(at..at + 1) {
            self.view.update(cx, |state, cx| {
                let _ = state.reveal_range(range, cx);
            });
        }
    }
    /// Split view: keeps the block at the top of the source at the top of
    /// the preview, as main's syncPreviewToSource does.
    pub fn follow(&self, editor: &Entity<EditorState>, cx: &mut App) {
        let Some(top) = editor.read(cx).visible_row_range().map(|r| r.start) else {
            return;
        };
        if self.inner.borrow().synced == Some(top) {
            return;
        }
        self.inner.borrow_mut().synced = Some(top);
        if top == 0 {
            self.scroll.set_offset(point(px(0.), px(0.)));
            return;
        }
        use gpui_base::input::RopeExt;
        let rope = editor.read(cx).text().clone();
        let state = self.view.read(cx);
        let map = self.map();
        // The first line from the top with text the preview draws.
        for row in top..(top + 64).min(rope.lines_len()) {
            let line = rope.slice_line(row).to_string();
            let at = map.to_rendered(rope.line_start_offset(row) + content_start(&line, 0));
            if let Some(bounds) = state.bounds_for_source_offset(at, CaretAffinity::Downstream) {
                align(&self.scroll, bounds, px(24.));
                return;
            }
        }
    }
    /// The heading at the top of the preview, which the outline marks.
    fn update_active(&self, cx: &App) {
        let top = self.scroll.bounds().origin.y + px(80.);
        let state = self.view.read(cx);
        let map = self.map();
        let mut inner = self.inner.borrow_mut();
        let mut active = None;
        for (i, h) in inner.headings.iter().enumerate() {
            let at = map.to_rendered(h.body);
            match state.bounds_for_source_offset(at, CaretAffinity::Downstream) {
                Some(b) if b.origin.y < top => active = Some(i),
                Some(_) => break,
                None => {}
            }
        }
        inner.active = active;
    }

    /// Find in the preview's text: highlights every match and shows the
    /// current one. Answers the current index and the count.
    pub fn find(&self, query: &str, step: Option<bool>, cx: &mut App) -> (usize, usize) {
        let text = self.view.read(cx).rendered_text();
        let mut inner = self.inner.borrow_mut();
        let revision = inner.revision;
        let f = &mut inner.find;
        if f.query != query || f.revision != revision {
            f.hits = find_all(text.as_str(), query);
            if f.query != query {
                f.index = 0;
            }
            f.query = query.to_owned();
            f.revision = revision;
        }
        let count = f.hits.len();
        if count == 0 {
            f.index = 0;
        } else {
            f.index = match step {
                Some(true) => (f.index + 1) % count,
                Some(false) => (f.index + count - 1) % count,
                None => f.index.min(count - 1),
            };
        }
        let (hits, index) = (f.hits.clone(), f.index);
        drop(inner);
        self.view.update(cx, |v, cx| {
            let marks = hits.iter().enumerate().map(|(i, r)| {
                RangeHighlight::new(
                    r.clone(),
                    if i == index {
                        rgba(0xff8c008c)
                    } else {
                        rgba(0xffc4004d)
                    },
                )
            });
            let _ = v.set_range_highlights(marks, cx);
            if step.is_some()
                && let Some(r) = hits.get(index)
            {
                let _ = v.reveal_range(r.clone(), cx);
            }
        });
        (index, count)
    }
    pub fn finding(&self) -> bool {
        !self.inner.borrow().find.query.is_empty()
    }
    pub fn clear_find(&self, cx: &mut App) {
        self.inner.borrow_mut().find = Find::default();
        self.view.update(cx, |v, cx| v.clear_range_highlights(cx));
    }

    pub fn render(
        &self,
        editor: &Entity<EditorState>,
        dir: Option<PathBuf>,
        cx: &mut Context<Workspace>,
    ) -> impl IntoElement + use<> {
        self.update_active(cx);
        let scroll = self.scroll.clone();
        let task_editor = editor.clone();
        let workspace = cx.entity().downgrade();
        let images = self.images.clone();
        let image_dir = dir.clone();
        let task_map = self.map.clone();
        let text = TextView::new(&self.view)
            .style(style())
            .markdown_extensions(extensions())
            .image_source(move |uri| image(uri, image_dir.as_deref(), &images))
            .code_block_highlighter(|block| {
                let Some(lang) = block.lang() else {
                    return vec![];
                };
                crate::source_highlight::preview_code(&lang, &block.code())
            })
            .on_reveal(move |bounds, w, _| {
                align(&scroll, bounds, px(20.));
                w.refresh();
            })
            .on_link_click(move |url, _, w, cx| {
                if let Some(slug) = url.strip_prefix('#') {
                    let slug = percent_decode(slug);
                    let workspace = workspace.clone();
                    w.defer(cx, move |_, cx| {
                        let _ = workspace.update(cx, |app, cx| app.markdown_anchor(&slug, cx));
                    });
                } else if crate::native::allowed_link(url)
                    || url.starts_with("mailto:") && !url.chars().any(char::is_control)
                {
                    cx.open_url(url);
                } else if let Some(path) = document_link(url, dir.as_deref()) {
                    // Links to other documents open as tabs.
                    let workspace = workspace.clone();
                    w.defer(cx, move |w, cx| {
                        let _ = workspace.update(cx, |app, cx| app.open(vec![path], w, cx));
                    });
                }
            })
            .on_task_toggle(move |event, w, cx| {
                // Validate the source range again in case a split-pane edit
                // happened while the Markdown parser was catching up.
                let range = task_map
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .range_to_source(event.marker_range());
                task_editor.update(cx, |input, cx| {
                    let source = input.value();
                    let replacement = match source.get(range.clone()) {
                        Some("[ ]") => "[x]",
                        Some("[x]" | "[X]") => "[ ]",
                        Some(" ") => "x",
                        Some("x" | "X") => " ",
                        _ => return,
                    };
                    input.set_selected_range(range, cx);
                    input.replace(replacement, w, cx);
                });
            });
        let view = self.view.clone();
        let map = self.map.clone();
        div()
            .id("preview")
            .h_full()
            .flex_1()
            .min_w_0()
            .overflow_y_scroll()
            .track_scroll(&self.scroll)
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(move |app, e: &MouseDownEvent, w, cx| {
                    if e.click_count != 2 {
                        return;
                    }
                    let hit = view.read(cx).source_offset_for_point(e.position);
                    let Some(atom) = hit.and_then(|h| h.atom()) else {
                        return;
                    };
                    let range = map
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .range_to_source(atom);
                    app.markdown_picture(range, w, cx);
                    cx.stop_propagation();
                }),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .mx_auto()
                    .w_full()
                    .max_w(px(760.))
                    .pt(px(48.))
                    .pb(px(140.))
                    .px(px(48.))
                    .text_size(px(crate::markdown_math::BODY))
                    .line_height(px(26.35))
                    .child(text),
            )
    }
}

fn align(scroll: &ScrollHandle, bounds: Bounds<Pixels>, margin: Pixels) {
    let mut offset = scroll.offset();
    offset.y += (scroll.bounds().origin.y + margin) - bounds.origin.y;
    offset.y = offset.y.clamp(-scroll.max_offset().y, px(0.));
    scroll.set_offset(offset);
}

/// Past a line's indentation, quote markers and heading or list markers,
/// where the preview draws its text.
pub fn content_start(source: &str, offset: usize) -> usize {
    let line = &source[offset.min(source.len())..];
    let line = &line[..line.find('\n').unwrap_or(line.len())];
    let mut i = 0;
    loop {
        let rest = &line[i..];
        let t = rest.trim_start_matches([' ', '\t', '>']);
        i += rest.len() - t.len();
        let marker = t.bytes().take_while(|&c| c == b'#').count();
        let marker = if marker > 0 && t[marker..].starts_with([' ', '\t']) {
            marker
        } else if t.starts_with(['-', '*', '+']) && t[1..].starts_with(' ') {
            1
        } else {
            0
        };
        if marker == 0 {
            break;
        }
        i += marker;
    }
    (offset + i).min(source.len())
}

/// Every case-insensitive match of `query` in `text`.
fn find_all(text: &str, query: &str) -> Vec<Range<usize>> {
    let q: Vec<char> = query.chars().flat_map(char::to_lowercase).collect();
    if q.is_empty() {
        return vec![];
    }
    let chars: Vec<(usize, char)> = text.char_indices().collect();
    let mut out = Vec::new();
    let mut i = 0;
    while i + q.len() <= chars.len() {
        let hit = q
            .iter()
            .zip(&chars[i..])
            .all(|(a, (_, b))| b.to_lowercase().eq(std::iter::once(*a)));
        if hit {
            let end = chars.get(i + q.len()).map_or(text.len(), |c| c.0);
            out.push(chars[i].0..end);
            i += q.len();
        } else {
            i += 1;
        }
    }
    out
}

fn percent_decode(s: &str) -> String {
    url::Url::parse(&format!("file:///{s}"))
        .ok()
        .and_then(|u| u.to_file_path().ok())
        .and_then(|p| p.file_name().map(|n| n.to_string_lossy().into_owned()))
        .unwrap_or_else(|| s.to_owned())
}

/// A link or picture address resolved beside the document, as main joins it
/// to the file's folder. `None` for web and data addresses.
fn local_path(url: &str, dir: Option<&Path>) -> Option<PathBuf> {
    let lower = url.to_ascii_lowercase();
    if lower.starts_with("http:") || lower.starts_with("https:") || lower.starts_with("data:") {
        return None;
    }
    let path = Path::new(url);
    if path.is_absolute() {
        return Some(path.to_owned());
    }
    let base = url::Url::from_directory_path(dir?).ok()?;
    let joined = base.join(url).ok()?;
    (joined.scheme() == "file")
        .then(|| joined.to_file_path().ok())
        .flatten()
}

fn has_extension(path: &Path, list: &[&str]) -> bool {
    path.extension()
        .is_some_and(|e| list.contains(&e.to_string_lossy().to_ascii_lowercase().as_str()))
}

/// A link to another document Writan opens.
fn document_link(url: &str, dir: Option<&Path>) -> Option<PathBuf> {
    let path = local_path(url, dir)?;
    has_extension(&path, crate::folders::EXTENSIONS).then_some(path)
}

/// Where a picture in the preview comes from: the web, a data URL decoded
/// once, or a picture file beside the document. Other files never load.
fn image(uri: &SharedUri, dir: Option<&Path>, cache: &Mutex<DataImages>) -> ImageSource {
    let url = uri.as_ref();
    let lower = url.get(..5).unwrap_or("").to_ascii_lowercase();
    if lower == "data:" {
        let key = blake3::hash(url.as_bytes());
        let key = u64::from_le_bytes(key.as_bytes()[..8].try_into().unwrap_or_default());
        let mut cache = cache.lock().unwrap_or_else(|e| e.into_inner());
        if let Some((_, image)) = cache.iter().find(|(k, _)| *k == key) {
            return ImageSource::Image(image.clone());
        }
        let Some(image) = data_image(url) else {
            return ImageSource::Resource(Resource::Path(PathBuf::new().into()));
        };
        cache.push((key, image.clone()));
        while cache.len() > DATA_IMAGES
            || cache.iter().map(|(_, i)| i.bytes().len()).sum::<usize>() > DATA_BYTES
        {
            if cache.len() <= 1 {
                break;
            }
            cache.remove(0);
        }
        return ImageSource::Image(image);
    }
    if lower.starts_with("http") {
        return ImageSource::Resource(Resource::Uri(uri.clone()));
    }
    match local_path(url, dir) {
        Some(path) if has_extension(&path, IMAGES) => {
            ImageSource::Resource(Resource::Path(path.into()))
        }
        _ => ImageSource::Resource(Resource::Path(PathBuf::new().into())),
    }
}

fn data_image(url: &str) -> Option<Arc<Image>> {
    let data = data_url::DataUrl::process(url).ok()?;
    let mime = data.mime_type();
    let format = ImageFormat::from_mime_type(&format!("{}/{}", mime.type_, mime.subtype))?;
    let (bytes, _) = data.decode_to_vec().ok()?;
    Some(Arc::new(Image::from_bytes(format, bytes)))
}

fn style() -> TextViewStyle {
    let code_bg = rgb(0xf1f1f1);
    let line = rgb(0xe4e4e4);
    const LINE: u32 = 0xe4e4e4;
    TextViewStyle::default()
        .with_foreground(rgb(0x18181a).into())
        .with_muted_foreground(rgb(0x66666d).into())
        .with_border(line.into())
        .with_link(rgb(0x2f6fec).into())
        .with_code_background(code_bg.into())
        .with_paragraph_gap(rems(1.065625))
        .with_heading(|level| {
            let size = 15.5
                * match level {
                    1 => 2.,
                    2 => 1.5,
                    3 => 1.22,
                    4 => 1.05,
                    _ => 0.95,
                };
            let mut h = StyleRefinement::default()
                .text_size(px(size))
                .line_height(px(size * 1.25))
                .font_weight(FontWeight(650.))
                .pb(px(size * 0.6));
            if level == 2 {
                h = h
                    .mt(px(17.))
                    .border_b_1()
                    .border_color(rgb(LINE))
                    .pb(px(size * 0.3))
                    .mb(px(size * 0.6));
            }
            h
        })
        .with_inline_code_style(
            StyleRefinement::default()
                .text_size(px(13.95))
                .text_color(rgb(0x24292f))
                .bg(code_bg),
        )
        .with_code_block(
            StyleRefinement::default()
                .px(px(18.))
                .py(px(14.))
                .rounded(px(8.))
                .text_size(px(13.02))
                .line_height(px(20.18))
                .text_color(rgb(0x24292f))
                .bg(code_bg),
        )
        .with_table_head(
            StyleRefinement::default()
                .bg(code_bg)
                .font_weight(FontWeight(650.)),
        )
        .with_table_cell(StyleRefinement::default().py(px(6.)).px(px(12.)))
}

/// Spelling for Markdown and plain text, through the platform's checker as
/// slide notes have it. Markdown leaves code, addresses and HTML alone, as
/// main's markdownProse does. A file over 256 KB isn't checked, as each change
/// checks the whole text. The source editor draws misspellings only as
/// diagnostics, so `underline` hands them over after each change; the
/// editor's context menu asks the same checker for corrections.
#[derive(Clone)]
pub struct Spelling {
    field: Rc<crate::slides_spelling::FieldSpelling>,
    markdown: bool,
    /// The next check, which waits for typing to pause.
    pending: Rc<RefCell<Option<Task<()>>>>,
}
const SPELL_LIMIT: usize = 256 << 10;

impl Spelling {
    pub fn new(markdown: bool) -> Self {
        Self {
            field: Default::default(),
            markdown,
            pending: Default::default(),
        }
    }
    /// Checks once typing has paused for `wait`, so neither opening a file
    /// nor a keystroke waits for the checker. Linux loads its dictionary on
    /// another thread meanwhile.
    pub fn schedule(&self, editor: &Entity<EditorState>, wait: std::time::Duration, cx: &mut App) {
        #[cfg(target_os = "linux")]
        cx.background_executor()
            .spawn(async {
                let _ = crate::spelling::linux_speller();
            })
            .detach();
        let editor = editor.downgrade();
        let this = self.clone();
        let task = cx.spawn(async move |cx| {
            cx.background_executor().timer(wait).await;
            cx.update(|cx| {
                if let Some(editor) = editor.upgrade() {
                    this.underline(&editor, cx)
                }
            });
        });
        *self.pending.borrow_mut() = Some(task);
    }
    /// Underlines the misspelled words, except one being typed at the cursor.
    fn underline(&self, editor: &Entity<EditorState>, cx: &mut App) {
        use gpui_base::input::{Diagnostic, DiagnosticSeverity, RopeExt};
        use gpui_component::input::SpellChecker;
        let (text, cursor, typing) = {
            let e = editor.read(cx);
            (e.text().clone(), e.cursor(), e.selected_range().is_empty())
        };
        let words = if text.len() > SPELL_LIMIT {
            vec![]
        } else {
            self.misspelled_words(&text.to_string(), cx)
        };
        editor.update(cx, |e, cx| {
            let Some(set) = e.diagnostics_mut() else {
                return;
            };
            set.reset(&text);
            set.extend(
                words
                    .into_iter()
                    .filter(|r| !(typing && r.end == cursor))
                    .map(|r| {
                        Diagnostic::new(
                            text.offset_to_position(r.start)..text.offset_to_position(r.end),
                            "Not in the dictionary. Right-click for suggestions.",
                        )
                        .with_severity(DiagnosticSeverity::Error)
                    }),
            );
            cx.notify();
        });
    }
}

impl gpui_component::input::SpellChecker for Spelling {
    fn misspelled_words(&self, text: &str, cx: &App) -> Vec<Range<usize>> {
        if text.len() > SPELL_LIMIT {
            return vec![];
        }
        if self.markdown {
            self.field.misspelled_words(&markdown_text::prose(text), cx)
        } else {
            self.field.misspelled_words(text, cx)
        }
    }
    fn guesses(&self, word: &str, cx: &App) -> Vec<SharedString> {
        self.field.guesses(word, cx)
    }
    fn learn(&self, word: &str, cx: &mut App) {
        self.field.learn(word, cx)
    }
}

/// The source editor for prose: its right-click menu offers spelling and
/// editing, as a browser's does on main, without the code editor's
/// definition and code action items.
pub fn prose_editor(state: &Entity<EditorState>) -> gpui_component::input::Editor {
    let editor = state.clone();
    gpui_component::input::Editor::new(state).context_menu(move |menu, _, cx| {
        use gpui_base::input::{Copy, Cut, Paste, SelectAll};
        let misspelling = editor.read(cx).context_menu_misspelling(cx);
        gpui_component::input::spelling_context_menu(menu, misspelling.as_ref())
            .menu("Cut", Box::new(Cut))
            .menu("Copy", Box::new(Copy))
            .menu("Paste", Box::new(Paste))
            .separator()
            .menu("Select All", Box::new(SelectAll))
    })
}

/// Plain base64, for a picture written back into the text.
fn base64(bytes: &[u8]) -> String {
    const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(bytes.len().div_ceil(3) * 4);
    for c in bytes.chunks(3) {
        let n = (c[0] as u32) << 16
            | (*c.get(1).unwrap_or(&0) as u32) << 8
            | *c.get(2).unwrap_or(&0) as u32;
        for i in 0..4 {
            if i <= c.len() {
                out.push(T[(n >> (18 - 6 * i) & 63) as usize] as char);
            } else {
                out.push('=');
            }
        }
    }
    out
}

/// The address in a picture's source, `![alt](address "title")` or
/// `<img src="address">`, and where it is.
fn picture_address(source: &str, range: Range<usize>) -> Option<Range<usize>> {
    let s = source.get(range.clone())?;
    if let Some(open) = s.find("](") {
        let rest = &s[open + 2..];
        let (lead, rest) = match rest.strip_prefix('<') {
            Some(r) => (1, r),
            None => (0, rest),
        };
        let end = rest
            .find(|c: char| c.is_whitespace() || c == ')' || c == '>')
            .unwrap_or(rest.len());
        let start = range.start + open + 2 + lead;
        return Some(start..start + end);
    }
    let lower = s.to_ascii_lowercase();
    let at = lower.find("src=")? + 4;
    let quote = s[at..].chars().next()?;
    let (start, len) = if quote == '"' || quote == '\'' {
        (at + 1, s[at + 1..].find(quote)?)
    } else {
        (
            at,
            s[at..]
                .find(|c: char| c.is_whitespace() || c == '>')
                .unwrap_or(s.len() - at),
        )
    };
    Some(range.start + start..range.start + start + len)
}

impl Workspace {
    /// Follows a `#slug` link to its heading.
    fn markdown_anchor(&mut self, slug: &str, cx: &mut Context<Self>) {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return;
        };
        let Model::Source {
            preview: Some(p), ..
        } = &n.model
        else {
            return;
        };
        if let Some(at) = slug
            .strip_prefix("writan-details-")
            .and_then(|n| n.parse::<usize>().ok())
        {
            let mut inner = p.inner.borrow_mut();
            if !inner.open.remove(&at) {
                inner.open.insert(at);
            }
            inner.stale = true;
            cx.notify();
            return;
        }
        let body = p.headings().iter().find(|h| h.slug == slug).map(|h| h.body);
        if let Some(body) = body {
            p.jump(body, cx);
            cx.notify();
        }
    }
    /// A double-clicked picture: one written into the text opens in the
    /// Images editor and comes back as one change; a picture file opens as
    /// itself, as main does.
    fn markdown_picture(&mut self, range: Range<usize>, w: &mut Window, cx: &mut Context<Self>) {
        let Some(File::Other(n)) = self.tabs.get(self.active) else {
            return;
        };
        let Model::Source { state, .. } = &n.model else {
            return;
        };
        let dir = self.tabs[self.active]
            .path()
            .and_then(|p| p.parent())
            .map(Path::to_owned);
        let source = state.read(cx).value().to_string();
        let Some(address) = picture_address(&source, range) else {
            return;
        };
        let url = source[address.clone()].to_owned();
        if let Some(data) = data_image(&url) {
            let ext = match data.format() {
                ImageFormat::Jpeg => "jpg",
                ImageFormat::Gif => "gif",
                ImageFormat::Webp => "webp",
                ImageFormat::Bmp => "bmp",
                ImageFormat::Svg => "svg",
                _ => "png",
            };
            let editor = state.downgrade();
            let from = self.tabs[self.active].name().to_owned();
            let done: crate::pdf_view::Done = Box::new(move |app, bytes, ext, w, cx| {
                let Some(editor) = editor.upgrade() else {
                    return;
                };
                let mime = match ext.as_str() {
                    "jpg" | "jpeg" => "image/jpeg".to_owned(),
                    "svg" => "image/svg+xml".to_owned(),
                    other => format!("image/{other}"),
                };
                let next = format!("data:{mime};base64,{}", base64(&bytes));
                let ok = editor.update(cx, |e, cx| {
                    let text = e.value();
                    // The picture may have moved: take the copy nearest its old place.
                    let found = text
                        .match_indices(url.as_str())
                        .map(|(i, _)| i)
                        .min_by_key(|i| i.abs_diff(address.start));
                    let Some(at) = found else { return false };
                    e.set_selected_range(at..at + url.len(), cx);
                    e.replace(&next, w, cx);
                    true
                });
                if !ok {
                    app.status =
                        "The picture changed in the note, so the edit wasn't put back".into();
                }
                for (i, tab) in app.tabs.iter().enumerate() {
                    if let File::Other(n) = tab
                        && let Model::Source { state, .. } = &n.model
                        && state == &editor
                    {
                        app.active = i;
                    }
                }
                cx.notify();
            });
            if let Err(e) = self.edit_picture_bytes(
                &format!("picture.{ext}"),
                data.bytes().to_vec(),
                &from,
                done,
                w,
                cx,
            ) {
                self.status = e.to_string();
            }
        } else if let Some(path) = local_path(&url, dir.as_deref())
            && has_extension(&path, IMAGES)
        {
            self.open(vec![path], w, cx);
        }
        cx.notify();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use core::prelude::v1::test;

    #[test]
    fn find_is_case_insensitive_over_utf8() {
        let text = "Straße and STRASSE, Ωmega ωMEGA";
        let hits = find_all(text, "ωmega");
        assert_eq!(
            hits.iter().map(|r| &text[r.clone()]).collect::<Vec<_>>(),
            ["Ωmega", "ωMEGA"]
        );
        assert!(find_all(text, "").is_empty());
    }

    #[test]
    fn addresses_resolve_beside_the_document() {
        let notes = std::env::temp_dir().join("notes");
        let dir = notes.join("sub");
        assert_eq!(
            local_path("pic%20one.png", Some(&dir)),
            Some(dir.join("pic one.png"))
        );
        assert_eq!(
            local_path("../a.md#part", Some(&dir)),
            Some(notes.join("a.md"))
        );
        let absolute = dir.join("b.png");
        assert_eq!(
            local_path(&absolute.to_string_lossy(), None),
            Some(absolute)
        );
        assert_eq!(local_path("https://x.org/a.png", Some(&dir)), None);
        assert_eq!(local_path("rel.png", None), None);
        assert!(document_link("other.docx", Some(&dir)).is_some());
        assert!(document_link("notes.zip", Some(&dir)).is_none());
    }

    #[test]
    fn picture_addresses_and_base64() {
        let src = "x ![a](data:image/png;base64,AAAA \"t\") <img src='b.png'>";
        let md = src.find("![").unwrap()..src.find(')').unwrap() + 1;
        assert_eq!(
            &src[picture_address(src, md).unwrap()],
            "data:image/png;base64,AAAA"
        );
        let html = src.find("<img").unwrap()..src.len();
        assert_eq!(&src[picture_address(src, html).unwrap()], "b.png");
        assert_eq!(base64(b"Man"), "TWFu");
        assert_eq!(base64(b"Ma"), "TWE=");
        assert_eq!(base64(b"M"), "TQ==");
    }

    #[test]
    fn heading_content_starts_after_markers() {
        let src = "> ## Title\n- item";
        assert_eq!(
            &src[content_start(src, 0)..content_start(src, 0) + 5],
            "Title"
        );
        assert_eq!(&src[content_start(src, 11)..], "item");
    }
}
