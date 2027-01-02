//! Word documents in the app, as WebAssembly: `WordDoc` opens bytes, draws pages as display
//! lists (JSON), takes editing commands and saves. Only Word's reader and writer are linked.

#[cfg(test)]
mod command;

use office_engine::pos::{Path, Pos, Selection};
use office_word::view::{on_demand, BorderScope, Move, ParaIndents, SpellDelta, TableOp, Toggle, WordView};
use office_word::{ListKind, NoteKind, StoryKind};
use serde::Deserialize;
use wasm_bindgen::prelude::*;

use office_wasm::{byte_array, byte_offset, err, json, resolve_media, shared_bytes, utf16_offset, Host, JsMeasurer};

#[wasm_bindgen]
pub struct WordDoc {
    view: WordView,
    host: Host,
    /// The last find's matches, for stepping and replacing.
    matches: Vec<(Path, u32, u32)>,
    /// A hash of each page as last drawn, so a page that didn't change isn't sent again.
    drawn: std::collections::HashMap<usize, u64>,
    /// Only a prefix of a large document has been laid out for its first paint.
    progressive: bool,
}

/// What a command on a style answers: `{ id }`, or why not in `error`.
fn styled(done: Result<String, &str>) -> serde_json::Value {
    match done {
        Ok(id) => serde_json::json!({ "id": id }),
        Err(why) => serde_json::json!({ "error": why }),
    }
}

/// A paragraph for `insertParagraphs`: its text, and its style id if it has one of its own.
#[derive(Deserialize)]
#[cfg_attr(test, derive(Debug))]
struct NewPara {
    text: String,
    #[serde(default)]
    style: Option<String>,
}

/// The commands, and for the tests the same ones as serde reads them with a tag (see `command`).
macro_rules! commands {
    ($($commands:tt)*) => {
        #[derive(Deserialize)]
        #[cfg_attr(test, derive(Debug))]
        #[serde(rename_all = "camelCase", rename_all_fields = "camelCase")]
        enum Cmd { $($commands)* }

        #[cfg(test)]
        mod tagged {
            use super::*;

            #[derive(Debug, Deserialize)]
            #[serde(tag = "cmd", rename_all = "camelCase", rename_all_fields = "camelCase")]
            #[allow(dead_code)]
            pub enum Cmd { $($commands)* }
        }
    };
}

// The commands from the editor: `{ "cmd": "find", "query": … }`.
commands! {
    Click {
        page: usize,
        x: f64,
        y: f64,
        extend: bool,
        count: u32,
    },
    Drag {
        page: usize,
        x: f64,
        y: f64,
    },
    Move {
        to: Move,
        extend: bool,
    },
    SelectAll,
    InsertText {
        text: String,
    },
    Backspace {
        word: bool,
    },
    Delete {
        word: bool,
    },
    Enter,
    LineBreak,
    PageBreak,
    ColumnBreak,
    Tab {
        shift: bool,
    },
    Toggle {
        what: Toggle,
    },
    Font {
        family: String,
    },
    Size {
        half_points: u32,
    },
    Color {
        hex: String,
    },
    Highlight {
        name: String,
    },
    ClearFormatting,
    /// How the selection looks, for `PaintFormat`; answers null when there's nothing to copy.
    CopyFormat,
    /// Makes the selection look so. `elsewhere`: it was copied in another document.
    PaintFormat {
        look: String,
        elsewhere: bool,
    },
    Align {
        to: String,
    },
    Direction {
        rtl: bool,
    },
    Style {
        id: String,
    },
    /// Makes a style of the selection's look, or changes or deletes one.
    SaveStyle {
        draft: serde_json::Value,
    },
    /// Tab stops, borders, shading and what keeps the selected paragraphs together.
    ParaFormat {
        set: serde_json::Value,
    },
    /// The levels of the list the caret is in, or of a new one for the selected paragraphs.
    SaveList {
        draft: serde_json::Value,
    },
    /// Starts the caret's list again from `at` here, or without it goes on from the list before.
    RestartList {
        #[serde(default)]
        at: Option<u32>,
    },
    /// Closes the blank page or large gap that `pageGaps` lists for a page.
    CloseGap {
        page: usize,
    },
    /// Merges or splits a table's cells, or changes its columns' widths or header rows.
    TableCells {
        set: serde_json::Value,
    },
    /// Puts the caret's table in a style, or turns the look of one of its parts on or off.
    TableLook {
        #[serde(default)]
        style: Option<String>,
        #[serde(default)]
        part: Option<String>,
        #[serde(default)]
        on: bool,
    },
    /// The space between letters, in twentieths of a point.
    Spacing {
        value: i64,
    },
    LineSpacing {
        value: f64,
    },
    List {
        kind: String,
    },
    Indent {
        delta: i32,
    },
    /// Indents and spacing in twentieths of a point; the ones left out stay as they are.
    Indents {
        set: ParaIndents<Option<i64>>,
    },
    Undo,
    Redo,
    BeginGroup,
    EndGroup,
    Paste {
        text: String,
        json: Option<String>,
    },
    PasteRich {
        rich: Vec<office_engine::rich::RichPara>,
    },
    Cut,
    Copy,
    SetLink {
        url: String,
    },
    RemoveLink,
    Find {
        query: String,
        match_case: bool,
        whole_word: bool,
    },
    SelectMatch {
        index: usize,
    },
    ReplaceMatch {
        index: usize,
        text: String,
    },
    ReplaceAll {
        text: String,
    },
    GoTo {
        path: Vec<u32>,
    },
    InsertTable {
        rows: u32,
        cols: u32,
    },
    Table {
        op: String,
        color: Option<String>,
    },
    ImageSize {
        width_emu: i64,
        height_emu: i64,
    },
    CropImage {
        left: f64,
        top: f64,
        right: f64,
        bottom: f64,
        width_emu: i64,
        height_emu: i64,
        /// How far the corner of a picture beside the text moves.
        dx: Option<i64>,
        dy: Option<i64>,
    },
    ResetImageSize,
    /// The selected picture's or drawing's alt text.
    AltText {
        alt: office_core::drawing::AltText,
    },
    /// Turns the selected drawing to this many degrees.
    TurnDrawing {
        rot: f64,
    },
    /// Moves the selected drawing to a place on a page and gives it a size, in pixels.
    PlaceDrawing {
        page: usize,
        x: f64,
        y: f64,
        w: f64,
        h: f64,
    },
    NudgeDrawing {
        dx: f64,
        dy: f64,
    },
    /// From the text of a box back to the box.
    LeaveTextBox,
    /// Changes sections, columns, which headers there are, or the watermark, as a `LayoutDraft` says.
    Layout {
        draft: serde_json::Value,
    },
    InsertNote {
        kind: NoteKind,
    },
    /// The selected drawing's wrapping and look, or a new shape, as a `ShapeDraft` says.
    Shape {
        draft: serde_json::Value,
    },
    /// Fills, makes, changes or takes away a content control, as a `ControlDraft` says.
    Control {
        draft: serde_json::Value,
    },
    /// Restricts what can be done with the document, or stops that, as a `RestrictionDraft` says.
    Restrict {
        draft: serde_json::Value,
    },
    /// Picks the shape at a point of the selected group.
    PickInside {
        page: usize,
        x: f64,
        y: f64,
    },
    /// Captions, cross-references, bookmarks and tables of figures, as a `RefDraft` says.
    References {
        draft: serde_json::Value,
    },
    UpdateFields,
    InsertContents,
    /// The table of contents in this block of the body: all of it, or only its page numbers.
    UpdateContents {
        block: usize,
        pages_only: bool,
    },
    RemoveContents {
        block: usize,
    },
    GoToBookmark {
        name: String,
    },
    EditNote {
        page: usize,
        x: f64,
        y: f64,
    },
    EditHeaderFooter {
        page: usize,
        which: String,
    },
    ExitHeaderFooter,
    RemoveHeaderFooter,
    PageField {
        field: String,
    },
    MarkSaved,
    /// Paragraphs into a list of blocks, replacing nothing: see `WordView::insert_paragraphs`.
    InsertParagraphs {
        container: Vec<u32>,
        index: u32,
        like: Vec<u32>,
        paras: Vec<NewPara>,
    },
    DeleteBlocks {
        container: Vec<u32>,
        from: u32,
        to: u32,
    },
    Select {
        anchor: (Vec<u32>, u32),
        focus: (Vec<u32>, u32),
    },
    ClearFind,
    /// Highlights ranges of body text: each (id, path, start, end), offsets in UTF-16 units
    /// of the paragraph's text as `paragraphs()` gives it.
    SetMarks {
        set: String,
        marks: Vec<(String, Vec<u32>, u32, u32)>,
    },
    /// Incrementally updates marks in `set`: removes marks in top-level blocks `from..oldEnd`
    /// (and any ids in `removeIds`), shifts surviving marks at `>= oldEnd` by `+delta`, and
    /// appends `marks` (UTF-16 offsets).
    PatchMarks {
        set: String,
        from: u32,
        old_end: u32,
        delta: i64,
        #[serde(default)]
        remove_ids: Vec<String>,
        marks: Vec<(String, Vec<u32>, u32, u32)>,
    },
    /// Accepts (`accept`) or rejects every tracked change; answers how many there were.
    ResolveRevisions {
        accept: bool,
    },
    /// Accepts (`accept`) or rejects the tracked change at `index`; answers how many marks went.
    ResolveRevision {
        index: usize,
        accept: bool,
    },
    /// Records a host-owned change in undo history; the payload is opaque to the engine.
    RecordExternal {
        payload: String,
    },
    /// Turns recording tracked changes on or off (the document's setting).
    SetTracking {
        on: bool,
    },
    /// Shows tracked changes with their marks, or the text as it would be with them accepted.
    ShowMarkup {
        show: bool,
    },
    /// Whose edits these are, for the tracked changes they make.
    SetAuthor {
        name: String,
    },
    /// Selects the tracked change at `index`; answers whether it's somewhere to go.
    SelectRevision {
        index: usize,
    },
}

fn fnv(bytes: &[u8]) -> u64 {
    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for b in bytes {
        h ^= *b as u64;
        h = h.wrapping_mul(0x100_0000_01b3);
    }
    h
}

/// Converts UTF-16 `(id, path, start, end)` marks into UTF-8 `Pos` pairs, reusing the last
/// paragraph's flat text when consecutive marks fall in the same paragraph.
fn resolve_marks(blocks: &[office_core::model::Block], marks: Vec<(String, Vec<u32>, u32, u32)>) -> Vec<(String, Pos, Pos)> {
    let mut cached: Option<(Path, String)> = None;
    let mut out = Vec::with_capacity(marks.len());
    for (id, raw_path, a, b) in marks {
        let path = Path(raw_path);
        let text = if let Some((ref cp, ref ct)) = cached {
            if *cp == path {
                ct.as_str()
            } else {
                let Some(p) = office_engine::pos::para(blocks, &path) else { continue };
                cached = Some((path.clone(), office_engine::text::flat(p).text));
                cached.as_ref().unwrap().1.as_str()
            }
        } else {
            let Some(p) = office_engine::pos::para(blocks, &path) else { continue };
            cached = Some((path.clone(), office_engine::text::flat(p).text));
            cached.as_ref().unwrap().1.as_str()
        };
        out.push((id, Pos::new(path.clone(), byte_offset(text, a)), Pos::new(path, byte_offset(text, b))));
    }
    out
}

#[inline(never)]
fn parse_cmd(cmd: &str) -> Result<Cmd, serde_json::Error> {
    office_wasm::command::read(cmd)
}

#[wasm_bindgen]
impl WordDoc {
    /// Opens a Word file, or makes a new document when `bytes` is empty: on US Letter for
    /// `letter`, else on A4.
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: js_sys::Uint8Array, host: Host, letter: Option<bool>) -> Result<WordDoc, JsError> {
        let bytes = shared_bytes(&bytes);
        let view = if bytes.is_empty() { WordView::blank(letter.unwrap_or(false)) } else { WordView::open_arc(bytes).map_err(err)? };
        Ok(WordDoc { view, host, matches: Vec::new(), drawn: Default::default(), progressive: false })
    }

    /// Finishes a progressive layout, if one is in progress.
    fn complete_layout(&mut self) {
        if !self.progressive {
            return;
        }
        self.progressive = false;
        let mut m = JsMeasurer(&self.host);
        self.view.layout_full(&mut m);
    }

    /// Lays the document out and returns every page's size: `[[w, h], …]`.
    pub fn layout(&mut self) -> String {
        // Asking for layout asks for the real thing: a progressive prefix is only a first-paint
        // convenience, never a lesser answer a caller can accidentally keep.
        self.complete_layout();
        let mut m = JsMeasurer(&self.host);
        self.view.layout(&mut m);
        json(&self.view.page_sizes())
    }

    /// Lays the document out without serializing page sizes, returning `pagination_version`.
    #[wasm_bindgen(js_name = layoutStep)]
    pub fn layout_step(&mut self) -> f64 {
        self.complete_layout();
        let mut m = JsMeasurer(&self.host);
        self.view.layout(&mut m);
        self.view.pagination_version() as f64
    }

    /// The selected text with how it looks, for other documents and apps (src/lib/richText.ts), or `[]`.
    #[wasm_bindgen(js_name = copyRich)]
    pub fn copy_rich(&self) -> String {
        json(&self.view.copy_rich())
    }

    /// Every page's size as `[[w, h], …]` without re-running layout.
    #[wasm_bindgen(js_name = pageSizes)]
    pub fn page_sizes(&self) -> String {
        json(&self.view.page_sizes())
    }

    /// Inserts text directly at the selection without JSON command round-tripping.
    #[wasm_bindgen(js_name = insertText)]
    pub fn insert_text(&mut self, text: &str) {
        self.complete_layout();
        #[cfg(target_arch = "wasm32")]
        if self.view.tracking() {
            let now: String = js_sys::Date::new_0().to_iso_string().into();
            self.view.set_now(&format!("{}Z", now.split('.').next().unwrap_or(&now).trim_end_matches('Z')));
        }
        self.view.insert_text(text);
    }

    /// Lays only the first blocks of a large single-section document and answers its temporary
    /// page sizes. Answers `null` when progressive opening doesn't apply or adds nothing.
    #[wasm_bindgen(js_name = startProgressive)]
    pub fn start_progressive(&mut self, threshold: u32, max_blocks: u32) -> String {
        if self.progressive || self.view.section_count() != 1 || self.view.body_block_count() <= threshold.max(max_blocks) as usize {
            return "null".into();
        }
        let mut m = JsMeasurer(&self.host);
        self.view.layout_prefix(&mut m, max_blocks);
        self.progressive = true;
        json(&self.view.page_sizes())
    }

    /// Replaces a progressive prefix with the whole document and answers its page sizes.
    #[wasm_bindgen(js_name = layoutComplete)]
    pub fn layout_complete(&mut self) -> String {
        if !self.progressive {
            return "null".into();
        }
        self.complete_layout();
        json(&self.view.page_sizes())
    }

    fn paint_inner(&mut self, page: usize, force: bool, track: bool) -> String {
        let mut m = JsMeasurer(&self.host);
        let p = self.view.paint(&mut m, page);
        let items = json(&p.items);
        let hash = fnv(items.as_bytes()) ^ (p.width.to_bits().rotate_left(7)) ^ p.height.to_bits();
        if track {
            if !force && self.drawn.get(&page) == Some(&hash) {
                return "null".into();
            }
            self.drawn.insert(page, hash);
        }
        let styles = json(&self.view.new_styles());
        let w = if p.width.is_finite() { p.width } else { 0.0 };
        let h = if p.height.is_finite() { p.height } else { 0.0 };
        format!("{{\"width\":{w},\"height\":{h},\"items\":{items},\"styles\":{styles}}}")
    }

    /// Draws a page: `{ width, height, items, styles }`, where `styles` are paint styles the
    /// app hasn't been sent before (numbered on from the last ones sent). Answers `null` when the
    /// page is drawn the same as last time, unless `force` (the app dropped what it drew).
    pub fn paint(&mut self, page: usize, force: bool) -> String {
        self.paint_inner(page, force, true)
    }

    /// Draws a page for a consumer outside the editor's page view. This always answers the page
    /// and does not mark it as drawn there: printing must not make the editor keep stale HTML.
    #[wasm_bindgen(js_name = paintStandalone)]
    pub fn paint_standalone(&mut self, page: usize) -> String {
        self.paint_inner(page, true, false)
    }

    /// Draws a page directly to escaped HTML, returning `undefined` when unchanged (unless `force`).
    /// Call `takeNewStyles()` afterwards to append any newly registered CSS rules.
    #[wasm_bindgen(js_name = paintHtml)]
    pub fn paint_html(&mut self, page: usize, force: bool, prefix: &str, media_cb: &js_sys::Function) -> Option<String> {
        let mut m = JsMeasurer(&self.host);
        let (w, h, html) = self.view.paint_html(&mut m, page, prefix, &mut |id| resolve_media(media_cb, id));
        let hash = fnv(html.as_bytes()) ^ (w.to_bits().rotate_left(7)) ^ h.to_bits();
        if !force && self.drawn.get(&page) == Some(&hash) {
            return None;
        }
        self.drawn.insert(page, hash);
        Some(html)
    }

    /// Returns any newly registered paint styles as a JSON array, or `""` if none were added.
    #[wasm_bindgen(js_name = takeNewStyles)]
    pub fn take_new_styles(&mut self) -> String {
        let styles = self.view.new_styles();
        if styles.is_empty() {
            String::new()
        } else {
            json(&styles)
        }
    }

    /// The caret, selection, and all body marks on the pages.
    pub fn overlay(&mut self) -> String {
        let mut m = JsMeasurer(&self.host);
        json(&self.view.overlay(&mut m))
    }

    /// The caret, selection, picture frame, and focus-mode paragraph band (without body marks),
    /// plus `marksKey` when body marks exist so the host only fetches windowed marks when layout,
    /// marks, or the visible page window changes.
    #[wasm_bindgen(js_name = overlayCore)]
    pub fn overlay_core(&mut self) -> String {
        #[derive(serde::Serialize)]
        struct Core<'a> {
            #[serde(skip_serializing_if = "Option::is_none")]
            caret: Option<(usize, f64, f64, f64)>,
            #[serde(rename = "caretW", skip_serializing_if = "Option::is_none")]
            caret_w: Option<f64>,
            rects: &'a [(usize, f64, f64, f64, f64)],
            #[serde(skip_serializing_if = "Option::is_none")]
            image: Option<(usize, f64, f64, f64, f64)>,
            #[serde(skip_serializing_if = "Option::is_none")]
            drawing: Option<office_word::view::DrawingBox>,
            #[serde(skip_serializing_if = "Option::is_none")]
            editing: Option<office_word::view::DrawingBox>,
            #[serde(skip_serializing_if = "Option::is_none")]
            turned: Option<(f64, f64, f64, f64, f64)>,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            paragraph: &'a Vec<(usize, f64, f64, f64, f64)>,
            #[serde(skip_serializing_if = "Vec::is_empty")]
            control: &'a Vec<(usize, f64, f64, f64, f64)>,
            #[serde(rename = "marksKey", skip_serializing_if = "Option::is_none")]
            marks_key: Option<String>,
        }
        let mut m = JsMeasurer(&self.host);
        let ov = self.view.overlay_core(&mut m);
        let marks_key = self.view.marks_key().map(|(r, v)| format!("{r}:{v}"));
        json(&Core {
            caret: ov.caret,
            caret_w: (ov.caret_w > 0.0).then_some(ov.caret_w),
            rects: &ov.rects,
            image: ov.image,
            drawing: ov.drawing,
            editing: ov.editing,
            turned: ov.turned,
            paragraph: &ov.paragraph,
            control: &ov.control,
            marks_key,
        })
    }

    /// What the selected drawing's element on its page is called (`data-id`).
    #[wasm_bindgen(js_name = selectedDrawing)]
    pub fn selected_drawing(&self) -> Option<String> {
        self.view.selected_drawing().map(|id| id.name())
    }

    /// Whether a click at a point on a page selects a drawing (1) or goes in a box's text (2).
    #[wasm_bindgen(js_name = overDrawing)]
    pub fn over_drawing(&mut self, page: usize, x: f64, y: f64) -> u8 {
        let mut m = JsMeasurer(&self.host);
        self.view.over_drawing(&mut m, page, x, y)
    }

    /// Whether a click at a point on a page selects a picture.
    #[wasm_bindgen(js_name = overPicture)]
    pub fn over_picture(&mut self, page: usize, x: f64, y: f64) -> bool {
        let mut m = JsMeasurer(&self.host);
        self.view.over_picture(&mut m, page, x, y)
    }

    /// Body marks intersecting pages `from_page..=to_page` (0-based), as
    /// `[[page, x, y, width, height, set, id], ...]`.
    #[wasm_bindgen(js_name = marksInPages)]
    pub fn marks_in_pages(&mut self, from_page: usize, to_page: usize) -> String {
        let mut m = JsMeasurer(&self.host);
        json(&self.view.marks_in_pages(&mut m, from_page, to_page))
    }

    /// The toolbar and inspector state.
    pub fn state(&mut self) -> String {
        let mut s = json(&self.view.state());
        if s.ends_with('}') {
            use std::fmt::Write as _;
            s.pop();
            let _ = write!(s, ",\"pages\":{}}}", self.view.page_count());
        }
        s
    }

    #[wasm_bindgen(js_name = wordCount)]
    pub fn word_count(&self) -> usize {
        self.view.word_count()
    }

    /// Goes up when the pages need drawing again.
    pub fn revision(&self) -> f64 {
        self.view.revision() as f64
    }

    /// A font finished loading: everything is measured again at the next layout.
    #[wasm_bindgen(js_name = fontsChanged)]
    pub fn fonts_changed(&mut self) {
        self.view.fonts_changed();
        self.drawn.clear();
    }

    #[wasm_bindgen(js_name = styleOptions)]
    pub fn style_options(&self) -> String {
        json(&self.view.style_options())
    }

    /// What a style `draft` (a `StyleDraft`) makes would be like, as JSON, or nothing when it can't be made
    /// or its code isn't here (`hasOnDemand`).
    #[wasm_bindgen(js_name = styleInfo)]
    pub fn style_info(&self, draft: &str) -> Option<String> {
        on_demand::style_info(&self.view, draft)
    }

    /// The selected paragraphs' tab stops, borders, shading and what keeps them together (a `ParaFormat`), as
    /// JSON, or nothing when the code for it isn't here.
    #[wasm_bindgen(js_name = paraFormat)]
    pub fn para_format(&self) -> Option<String> {
        on_demand::para_format(&self.view)
    }

    /// The levels of the list the caret is in, as JSON, or nothing outside one or when the code isn't here.
    #[wasm_bindgen(js_name = listLook)]
    pub fn list_look(&self) -> Option<String> {
        on_demand::list_look(&self.view)
    }

    /// The document's list styles, as JSON, or nothing when the code isn't here.
    #[wasm_bindgen(js_name = listStyles)]
    pub fn list_styles(&self) -> Option<String> {
        on_demand::list_styles(&self.view)
    }

    /// The table styles there are to pick, as JSON, or nothing when the code isn't here.
    #[wasm_bindgen(js_name = tableStyles)]
    pub fn table_styles(&self) -> Option<String> {
        on_demand::table_styles(&self.view)
    }

    /// Adds a picture for bullets, and returns its id for `saveList`.
    #[wasm_bindgen(js_name = addBulletPicture)]
    pub fn add_bullet_picture(&mut self, bytes: Vec<u8>, content_type: &str) -> Option<String> {
        on_demand::add_bullet_picture(&mut self.view, bytes, content_type)
    }

    /// What Enter gives after each paragraph style, as `{ styleId: nextStyleId }`.
    #[wasm_bindgen(js_name = styleNexts)]
    pub fn style_nexts(&self) -> String {
        json(&self.view.style_nexts())
    }

    /// The content control the caret is in, or with `all` every one there is (`ControlInfo`), as JSON, or nothing when
    /// the code isn't here.
    pub fn controls(&self, all: bool) -> Option<String> {
        on_demand::controls(&self.view, all)
    }

    /// What the password of the document's restriction is checked with (`hash`, `salt`, `spins`, `algorithm`), as JSON, or
    /// nothing when it has none or the code isn't here.
    #[wasm_bindgen(js_name = passwordCheck)]
    pub fn password_check(&self) -> Option<String> {
        on_demand::password_check(&self.view)
    }

    /// Whether the document lets people comment on it.
    #[wasm_bindgen(js_name = mayComment)]
    pub fn may_comment(&self) -> bool {
        self.view.may_comment()
    }

    /// Puts a picture in a picture control: the one with `key`, or the caret's.
    #[wasm_bindgen(js_name = fillPicture)]
    pub fn fill_picture(&mut self, key: Option<String>, bytes: Vec<u8>, content_type: &str, width: f64, height: f64) -> bool {
        on_demand::fill_picture(&mut self.view, key.as_deref(), bytes, content_type, (width, height))
    }

    /// The document's watermark, as JSON, or null.
    pub fn watermark(&self) -> Option<String> {
        on_demand::watermark(&self.view)
    }

    /// Adds a picture for a watermark, and returns what it goes by.
    #[wasm_bindgen(js_name = addWatermarkPicture)]
    pub fn add_watermark_picture(&mut self, bytes: Vec<u8>, content_type: &str) -> Option<String> {
        on_demand::add_watermark_picture(&mut self.view, bytes, content_type)
    }

    #[wasm_bindgen(js_name = pageSetup)]
    pub fn page_setup(&self) -> String {
        json(&self.view.page_setup_state())
    }

    /// Whether the document shows something whose code loads on demand: the app loads it before
    /// laying the document out.
    #[wasm_bindgen(js_name = needsOnDemand)]
    pub fn needs_on_demand(&self) -> bool {
        on_demand::needed(&self.view.doc)
    }

    /// Whether the document has an equation: the app sends the math font before laying it out.
    #[wasm_bindgen(js_name = hasMath)]
    pub fn has_math(&self) -> bool {
        self.view.has_math()
    }

    #[wasm_bindgen(js_name = documentFonts)]
    pub fn document_fonts(&self) -> String {
        json(&self.view.document_fonts())
    }

    /// For the layout check: body paragraphs that break across pages, as
    /// `[{ path, pages: [[page, lines], …] }]`, pages from 0. Lays out the whole document first.
    #[wasm_bindgen(js_name = splitParagraphs)]
    pub fn split_paragraphs(&mut self) -> String {
        self.complete_layout();
        let out: Vec<_> = self
            .view
            .split_paragraphs()
            .into_iter()
            .map(|s| serde_json::json!({ "path": s.path.0, "pages": s.pages, "fits": s.fits }))
            .collect();
        json(&out)
    }

    /// For the layout check: the blank pages and large gaps, and what causes each, as
    /// `[{ page, blank, why, top, bottom, path, count, fixable }]`, or nothing when the code isn't here.
    #[wasm_bindgen(js_name = pageGaps)]
    pub fn page_gaps(&mut self) -> Option<String> {
        self.complete_layout();
        let mut m = JsMeasurer(&self.host);
        self.view.layout(&mut m);
        on_demand::page_gaps(&self.view)
    }

    /// For the layout check: each body paragraph's fonts and sizes set on its text, as
    /// `[{ path, chars, fonts: [[font | null, chars], …], sizes: [[hundredths of a point | null, chars], …] }]`.
    #[wasm_bindgen(js_name = directLooks)]
    pub fn direct_looks(&self) -> String {
        json(&self.view.direct_looks())
    }

    pub fn outline(&self) -> String {
        let items: Vec<_> = self
            .view
            .outline()
            .into_iter()
            .map(|(text, depth, path)| serde_json::json!({ "text": text, "depth": depth, "path": path.0 }))
            .collect();
        json(&items)
    }

    /// The footnote or endnote painted at a point on a page, by index.
    #[wasm_bindgen(js_name = noteAt)]
    pub fn note_at(&self, page: usize, x: f64, y: f64) -> Option<usize> {
        self.view.note_at(page, x, y)
    }

    /// The selected drawing's wrapping and look, as JSON, once its code is here.
    #[wasm_bindgen(js_name = shapeInfo)]
    pub fn shape_info(&self) -> Option<String> {
        on_demand::shape_info(&self.view)
    }

    /// Every preset shape's outline in a box `w` by `h`, as JSON, for the gallery.
    #[wasm_bindgen(js_name = shapeOutlines)]
    pub fn shape_outlines(&self, w: f64, h: f64) -> Option<String> {
        on_demand::shape_outlines(w, h)
    }

    /// What there is to refer to, and what the caret is in (`References`), once the code for it is here.
    pub fn references(&self) -> Option<String> {
        on_demand::references(&self.view)
    }

    /// The bookmark the cross-reference at a point of a page goes to, if it's a link.
    #[wasm_bindgen(js_name = referenceAt)]
    pub fn reference_at(&mut self, page: usize, x: f64, y: f64) -> Option<String> {
        let mut m = JsMeasurer(&self.host);
        self.view.reference_at(&mut m, page, x, y)
    }

    /// The table of contents or of figures at a point on a page, by the block of the body it's in.
    #[wasm_bindgen(js_name = contentsAt)]
    pub fn contents_at(&self, page: usize, x: f64, y: f64) -> Option<usize> {
        self.view.table_at(page, x, y)
    }

    /// What the table `contentsAt` found is: `index`, `bibliography` or `table`.
    #[wasm_bindgen(js_name = contentsKind)]
    pub fn contents_kind(&self, block: usize) -> String {
        self.view.table_kind(block).to_string()
    }

    /// The line at the side of a table's columns within `near` pixels of a point on a page (a `TableEdge`), as JSON.
    #[wasm_bindgen(js_name = tableEdgeAt)]
    pub fn table_edge_at(&self, page: usize, x: f64, y: f64, near: f64) -> Option<String> {
        self.view.table_edge_at(page, x, y, near).map(|e| json(&e))
    }

    /// Whether a point on a page is in its header (`header`) or footer (`footer`) area.
    #[wasm_bindgen(js_name = headerFooterAt)]
    pub fn header_footer_at(&self, page: usize, y: f64) -> Option<String> {
        self.view.in_header_footer(page, y).map(|k| if k == StoryKind::Header { "header".into() } else { "footer".into() })
    }

    /// The body's paragraphs in reading order (table cells included): `[{ path, text, paraId,
    /// style, next }]` (style and next as `para_style` gives them), with
    /// U+FFFC for each picture or other object. `marks` has the ones that show nothing, such as a field's.
    pub fn paragraphs(&self) -> String {
        let blocks = self.view.body();
        let mut out = Vec::new();
        let mut at = office_engine::pos::story_start(blocks).map(|p| p.path);
        while let Some(path) = at {
            if let Some(p) = office_engine::pos::para(blocks, &path) {
                // Word's w14:paraId, which comments key their anchors by.
                let para_id = p.origin.get().and_then(|o| o.attrs.iter().find(|a| a.local == "paraId").map(|a| a.value.clone()));
                // Its style's name (none for Normal), and what Enter after it gives, for agents.
                let (style, next) = self.view.para_style(p);
                let mut found = serde_json::json!({ "path": path.0, "text": office_engine::text::flat(p).text, "paraId": para_id, "style": style, "next": next, "startsPage": self.view.starts_page(p) });
                let marks = WordView::hidden_marks(p);
                if !marks.is_empty() {
                    found["marks"] = marks.into();
                }
                out.push(found);
            }
            at = office_engine::pos::next_para(blocks, &path);
        }
        json(&out)
    }

    /// The alt text of what's in each U+FFFC of a paragraph's text, a list for each: null for one that
    /// can't have any, and what it says for text.
    #[wasm_bindgen(js_name = altTexts)]
    pub fn alt_texts(&self, path: Vec<u32>) -> String {
        json(&self.view.alt_texts(&office_engine::pos::Path(path)))
    }

    /// How wide the columns of the table a paragraph is in are, in twips.
    #[wasm_bindgen(js_name = tableColumns)]
    pub fn table_columns(&self, path: Vec<u32>) -> String {
        json(&self.view.table_columns(&office_engine::pos::Path(path)))
    }

    /// The alt text of the table a paragraph is in, if it can have any.
    #[wasm_bindgen(js_name = tableAltText)]
    pub fn table_alt_text(&self, path: Vec<u32>) -> String {
        json(&self.view.table_alt_text(&office_engine::pos::Path(path)))
    }

    /// Takes a selected anchor for the `nth` drawing it holds, as a click on the drawing does.
    #[wasm_bindgen(js_name = pickDrawing)]
    pub fn pick_drawing(&mut self, nth: usize) {
        self.view.pick_anchored(nth);
    }

    /// Peeks what changed in the body since `ackSpellDelta()` was last called:
    /// `{ kind: "clean" | "full", blockCount }` or
    /// `{ kind: "blocks", first, end, oldEnd, delta, blockCount, paragraphs: [[path, text], ...] }`.
    #[wasm_bindgen(js_name = spellDelta)]
    pub fn spell_delta(&self) -> String {
        match self.view.spell_delta() {
            SpellDelta::Clean { block_count } => json(&serde_json::json!({
                "kind": "clean",
                "blockCount": block_count,
            })),
            SpellDelta::Full { block_count } => json(&serde_json::json!({
                "kind": "full",
                "blockCount": block_count,
            })),
            SpellDelta::Blocks { first, end, old_end, delta, block_count } => {
                let paragraphs = self.view.paragraphs_in_blocks(first, end);
                json(&serde_json::json!({
                    "kind": "blocks",
                    "first": first,
                    "end": end,
                    "oldEnd": old_end,
                    "delta": delta,
                    "blockCount": block_count,
                    "paragraphs": paragraphs,
                }))
            }
        }
    }

    /// Acknowledges that the spellchecker committed its results for the current body state.
    #[wasm_bindgen(js_name = ackSpellDelta)]
    pub fn ack_spell_delta(&mut self) {
        self.view.ack_spell_dirty();
    }

    /// Body paragraphs inside top-level blocks `from..to` as `[[path, text], ...]`.
    #[wasm_bindgen(js_name = paragraphsInRange)]
    pub fn paragraphs_in_range(&self, from: u32, to: u32) -> String {
        json(&self.view.paragraphs_in_blocks(from, to))
    }

    /// Top-level body block range `[start, end)` visible on pages `from_page..=to_page` (0-based),
    /// or `null` if no pages are laid out yet.
    #[wasm_bindgen(js_name = pageBlockRange)]
    pub fn page_block_range(&self, from_page: usize, to_page: usize) -> String {
        match self.view.page_block_range(from_page, to_page) {
            Some((start, end)) => json(&(start, end)),
            None => "null".into(),
        }
    }

    /// The selection: `{ anchor: [path, offset], focus: [path, offset], story }`, offsets in
    /// UTF-16 units of the paragraphs' text.
    pub fn selection(&self) -> String {
        let s = self.view.selection();
        let blocks = self.view.current_blocks();
        let conv = |p: &Pos| -> serde_json::Value {
            let text = office_engine::pos::para(blocks, &p.path).map(|q| office_engine::text::flat(q).text).unwrap_or_default();
            serde_json::json!([p.path.0, utf16_offset(&text, p.offset)])
        };
        json(
            &serde_json::json!({ "anchor": conv(&s.anchor), "focus": conv(&s.focus), "body": self.view.story() == office_word::view::StoryId::Body }),
        )
    }

    /// Whether a page has a header (`header`) or footer (`footer`).
    #[wasm_bindgen(js_name = hasHeaderFooter)]
    pub fn has_header_footer(&self, page: usize, which: &str) -> bool {
        self.view.page_has_story(page, if which == "footer" { StoryKind::Footer } else { StoryKind::Header })
    }

    /// What the header or footer on `page` says, with `{page}` and `{pages}` for page numbers.
    #[wasm_bindgen(js_name = headerFooterText)]
    pub fn header_footer_text(&self, page: usize, which: &str) -> Option<String> {
        self.view.header_footer_text(page, if which == "footer" { StoryKind::Footer } else { StoryKind::Header })
    }

    /// Puts a picture in at the selection, `width` by `height` pixels (shrunk to fit the page).
    #[wasm_bindgen(js_name = insertImage)]
    pub fn insert_image(&mut self, bytes: &js_sys::Uint8Array, content_type: &str, width: f64, height: f64) {
        self.view.insert_image(shared_bytes(bytes), content_type, width, height);
    }

    /// The theme's colors to pick from, `[[name, "#rrggbb"], …]`.
    #[wasm_bindgen(js_name = themeColors)]
    pub fn theme_colors(&self) -> String {
        json(&self.view.theme_colors())
    }

    /// Adds a picture to fill a shape with, and gives its media id.
    #[wasm_bindgen(js_name = addPicture)]
    pub fn add_picture(&mut self, bytes: Vec<u8>, content_type: &str) -> Option<String> {
        self.view.add_picture(bytes, content_type)
    }

    /// Inserts a linked Excel table tagged with `tag`. `rows_json` is `RangeCellSnapshot[][]`.
    #[wasm_bindgen(js_name = insertLinkedTable)]
    pub fn insert_linked_table(&mut self, tag: &str, rows_json: &str) -> Result<(), JsError> {
        let rows: Vec<Vec<office_word::view::LinkedCell>> = serde_json::from_str(rows_json).map_err(err)?;
        self.view.insert_linked_table(tag, &rows);
        Ok(())
    }

    /// Updates a linked Excel table in place; returns whether it was found.
    #[wasm_bindgen(js_name = updateLinkedTable)]
    pub fn update_linked_table(&mut self, tag: &str, rows_json: &str) -> Result<bool, JsError> {
        let rows: Vec<Vec<office_word::view::LinkedCell>> = serde_json::from_str(rows_json).map_err(err)?;
        Ok(self.view.update_linked_table(tag, &rows))
    }

    /// Inserts a linked Excel chart picture tagged with `tag`.
    #[wasm_bindgen(js_name = insertLinkedImage)]
    pub fn insert_linked_image(&mut self, tag: &str, bytes: &js_sys::Uint8Array, content_type: &str, width: f64, height: f64, name: &str) {
        self.view.insert_linked_image(tag, shared_bytes(bytes), content_type, width, height, name);
    }

    /// Replaces the image bytes of a linked Excel chart in place; returns whether it was found.
    #[wasm_bindgen(js_name = updateLinkedImage)]
    pub fn update_linked_image(&mut self, tag: &str, bytes: &js_sys::Uint8Array, content_type: &str) -> bool {
        self.view.update_linked_image(tag, shared_bytes(bytes), content_type)
    }

    /// Puts `bytes` in place of the picture `media` (an edit made in the image editor) as one
    /// undoable change. `reshape` is the new height over width when the picture's shape changed,
    /// 0 when it didn't. Returns the new picture's media id, or undefined if no picture shows `media`.
    #[wasm_bindgen(js_name = replaceMedia)]
    pub fn replace_media(&mut self, media: &str, bytes: &js_sys::Uint8Array, content_type: &str, reshape: f64) -> Option<String> {
        self.view.replace_media(media, shared_bytes(bytes), content_type, (reshape > 0.0).then_some(reshape))
    }

    /// Removes a link tag from its table or image without deleting the content.
    #[wasm_bindgen(js_name = clearLinkTag)]
    pub fn clear_link_tag(&mut self, tag: &str) -> bool {
        self.view.clear_link_tag(tag)
    }

    /// JSON array of all `writan:excel-link:*` tags currently in the document.
    #[wasm_bindgen(js_name = linkedTags)]
    pub fn linked_tags(&self) -> String {
        json(&self.view.linked_tags())
    }

    /// Inserts an inline Office Math (`m:oMath` / `m:oMathPara`) equation tagged with `tag`.
    #[wasm_bindgen(js_name = insertMath)]
    pub fn insert_math(&mut self, tag: &str, omml_xml: &str) -> bool {
        self.view.insert_math(tag, omml_xml)
    }

    /// Updates the currently selected inline LaTeX Office Math equation in place.
    #[wasm_bindgen(js_name = updateSelectedMath)]
    pub fn update_selected_math(&mut self, tag: &str, omml_xml: &str) -> bool {
        self.view.update_selected_math(tag, omml_xml)
    }

    /// Whether the document has comments.
    #[wasm_bindgen(js_name = hasComments)]
    pub fn has_comments(&self) -> bool {
        office_word::word(&self.view.doc).is_some_and(|w| !w.comments.is_empty())
    }

    /// Starts keeping the file's comments, as the first new one does too.
    #[wasm_bindgen(js_name = keepComments)]
    pub fn keep_comments(&mut self) {
        self.view.comments_start();
    }

    /// The comments (see the view's `comments`), once they're kept.
    pub fn comments(&self) -> Option<String> {
        self.view.comments().map(|c| json(&c))
    }

    /// Does something to a comment (the view's `comment`): `op` is JSON.
    /// Returns the comment's id, or nothing when it isn't there any more.
    pub fn comment(&mut self, op: &str) -> Option<String> {
        self.view.comment(serde_json::from_str(op).ok()?)
    }

    /// Two numbers that go up when a comment changes, and when one changes or moves.
    #[wasm_bindgen(js_name = commentsVersion)]
    pub fn comments_version(&self) -> Option<Vec<f64>> {
        self.view.comments_version().map(|(said, moved)| vec![said as f64, moved as f64])
    }

    /// Goes up whenever `revisions` may give a different list, so the host can keep the one it has.
    #[wasm_bindgen(js_name = revisionsVersion)]
    pub fn revisions_version(&mut self) -> f64 {
        self.view.revisions_version() as f64
    }

    /// The document's tracked changes: `[{ kind, author, date?, text, color }]`, `color` being the
    /// author's on the page.
    pub fn revisions(&mut self) -> String {
        let list: Vec<serde_json::Value> = self
            .view
            .revisions()
            .into_iter()
            .map(|r| {
                let color = format!("#{}", self.view.author_color(&r.author));
                let mut v = serde_json::to_value(r).unwrap_or_default();
                v["color"] = color.into();
                v
            })
            .collect();
        json(&list)
    }

    /// Host-owned payloads returned by the last undo/redo, clearing them.
    #[wasm_bindgen(js_name = takeExternalSteps)]
    pub fn take_external_steps(&mut self) -> String {
        json(&self.view.take_external_steps())
    }

    /// Runs an editing command (JSON); returns its result as JSON (`null` for most).
    pub fn command(&mut self, cmd: &str) -> Result<String, JsError> {
        let cmd: Cmd = parse_cmd(cmd).map_err(err)?;
        // Overlay-only marks do not move text and must not force a progressively opened
        // document through a complete layout just to underline spelling or comments.
        if !matches!(cmd, Cmd::SetMarks { .. } | Cmd::PatchMarks { .. }) {
            self.complete_layout();
        }
        // Tracked changes an edit makes carry the time it was made.
        #[cfg(target_arch = "wasm32")]
        if self.view.tracking() {
            let now: String = js_sys::Date::new_0().to_iso_string().into();
            // Word writes whole seconds.
            self.view.set_now(&format!("{}Z", now.split('.').next().unwrap_or(&now).trim_end_matches('Z')));
        }
        let mut out = serde_json::Value::Null;
        match cmd {
            // Hot typing & navigation arms stay inline in `command`.
            Cmd::InsertText { text } => self.view.insert_text(&text),
            Cmd::Backspace { word } => self.view.backspace(word),
            Cmd::Delete { word } => self.view.delete_forward(word),
            Cmd::Move { to, extend } => {
                let mut m = JsMeasurer(&self.host);
                self.view.move_caret(&mut m, to, extend);
            }
            Cmd::Enter => self.view.enter(),
            Cmd::LineBreak => self.view.line_break(),
            Cmd::PageBreak => self.view.page_break(),
            Cmd::ColumnBreak => self.view.column_break(),
            Cmd::Tab { shift } => self.view.tab(shift),
            Cmd::SelectAll => self.view.select_all(),
            Cmd::Toggle { what } => self.view.toggle(what),
            Cmd::Undo => out = serde_json::json!(self.view.undo()),
            Cmd::Redo => out = serde_json::json!(self.view.redo()),
            Cmd::BeginGroup => self.view.begin_group(),
            Cmd::EndGroup => self.view.end_group(),
            Cmd::MarkSaved => self.view.mark_saved(),
            // Cold arms live in outlined `#[inline(never)]` helpers so `worddoc_command` stays
            // compact and cheap for browser JITs to optimize.
            Cmd::Click { .. }
            | Cmd::Drag { .. }
            | Cmd::PlaceDrawing { .. }
            | Cmd::TurnDrawing { .. }
            | Cmd::NudgeDrawing { .. }
            | Cmd::LeaveTextBox
            | Cmd::PickInside { .. } => out = self.cmd_pointer(cmd),
            Cmd::Paste { .. } | Cmd::PasteRich { .. } | Cmd::Cut | Cmd::Copy => out = self.cmd_clipboard(cmd),
            Cmd::InsertTable { .. }
            | Cmd::Table { .. }
            | Cmd::ImageSize { .. }
            | Cmd::CropImage { .. }
            | Cmd::AltText { .. }
            | Cmd::ResetImageSize => out = self.cmd_table_image(cmd)?,
            Cmd::Find { .. } | Cmd::SelectMatch { .. } | Cmd::ReplaceMatch { .. } | Cmd::ReplaceAll { .. } | Cmd::ClearFind => {
                out = self.cmd_find(cmd)
            }
            Cmd::SetMarks { .. }
            | Cmd::PatchMarks { .. }
            | Cmd::InsertParagraphs { .. }
            | Cmd::DeleteBlocks { .. }
            | Cmd::Select { .. }
            | Cmd::GoTo { .. } => out = self.cmd_marks_blocks(cmd),
            Cmd::InsertNote { .. }
            | Cmd::EditNote { .. }
            | Cmd::EditHeaderFooter { .. }
            | Cmd::ExitHeaderFooter
            | Cmd::RemoveHeaderFooter
            | Cmd::PageField { .. }
            | Cmd::SetLink { .. }
            | Cmd::RemoveLink
            | Cmd::GoToBookmark { .. }
            | Cmd::ResolveRevisions { .. }
            | Cmd::ResolveRevision { .. }
            | Cmd::RecordExternal { .. }
            | Cmd::SetTracking { .. }
            | Cmd::ShowMarkup { .. }
            | Cmd::SetAuthor { .. }
            | Cmd::SelectRevision { .. } => out = self.cmd_stories_revs(cmd),
            other => out = self.cmd_format(other),
        }
        Ok(json(&out))
    }

    #[inline(never)]
    fn cmd_pointer(&mut self, cmd: Cmd) -> serde_json::Value {
        let mut m = JsMeasurer(&self.host);
        let v = &mut self.view;
        match cmd {
            Cmd::Click { page, x, y, extend, count } => serde_json::json!(v.click(&mut m, page, x, y, extend, count)),
            Cmd::Drag { page, x, y } => {
                v.drag(&mut m, page, x, y);
                serde_json::Value::Null
            }
            Cmd::PlaceDrawing { page, x, y, w, h } => {
                v.place_drawing(&mut m, page, (x, y), (w, h));
                serde_json::Value::Null
            }
            Cmd::TurnDrawing { rot } => {
                v.turn_drawing(rot);
                serde_json::Value::Null
            }
            Cmd::NudgeDrawing { dx, dy } => {
                v.nudge_drawing(&mut m, dx, dy);
                serde_json::Value::Null
            }
            Cmd::LeaveTextBox => {
                v.leave_box(true);
                serde_json::Value::Null
            }
            Cmd::PickInside { page, x, y } => serde_json::json!(v.pick_inside(&mut m, page, x, y)),
            _ => serde_json::Value::Null,
        }
    }

    #[inline(never)]
    fn cmd_clipboard(&mut self, cmd: Cmd) -> serde_json::Value {
        let v = &mut self.view;
        match cmd {
            Cmd::Paste { text, json: j } => {
                v.paste(&text, j.as_deref());
                serde_json::Value::Null
            }
            Cmd::PasteRich { rich } => {
                v.paste_rich(&rich);
                serde_json::Value::Null
            }
            Cmd::Cut => {
                let (text, j) = v.cut();
                serde_json::json!({ "text": text, "json": j })
            }
            Cmd::Copy => {
                let (text, j) = v.copy();
                serde_json::json!({ "text": text, "json": j })
            }
            _ => serde_json::Value::Null,
        }
    }

    #[inline(never)]
    fn cmd_table_image(&mut self, cmd: Cmd) -> Result<serde_json::Value, JsError> {
        let mut m = JsMeasurer(&self.host);
        let v = &mut self.view;
        match cmd {
            Cmd::InsertTable { rows, cols } => v.insert_table(rows, cols),
            Cmd::Table { op, color } => {
                let op = match op.as_str() {
                    "insertRowAbove" => TableOp::InsertRow { below: false },
                    "insertRowBelow" => TableOp::InsertRow { below: true },
                    "deleteRow" => TableOp::DeleteRow,
                    "insertColumnLeft" => TableOp::InsertColumn { right: false },
                    "insertColumnRight" => TableOp::InsertColumn { right: true },
                    "deleteColumn" => TableOp::DeleteColumn,
                    "fill" => TableOp::Fill(color),
                    "bordersAll" => TableOp::Borders(BorderScope::All),
                    "bordersOutside" => TableOp::Borders(BorderScope::Outside),
                    "bordersNone" => TableOp::Borders(BorderScope::None),
                    "delete" => TableOp::Delete,
                    other => return Err(err(format!("no such table change: {other}"))),
                };
                v.table_op(op);
            }
            Cmd::ImageSize { width_emu, height_emu } => v.set_image_size(width_emu, height_emu),
            Cmd::CropImage { left, top, right, bottom, width_emu, height_emu, dx, dy } => {
                v.crop_picture(&mut m, [left, top, right, bottom], (width_emu, height_emu), (dx.unwrap_or(0), dy.unwrap_or(0)))
            }
            Cmd::AltText { alt } => v.set_alt_text(&alt),
            Cmd::ResetImageSize => v.reset_image_size(),
            _ => {}
        }
        Ok(serde_json::Value::Null)
    }

    #[inline(never)]
    fn cmd_find(&mut self, cmd: Cmd) -> serde_json::Value {
        let v = &mut self.view;
        match cmd {
            Cmd::ClearFind => {
                self.matches.clear();
                v.set_marks("search", Vec::new());
                serde_json::Value::Null
            }
            Cmd::Find { query, match_case, whole_word } => {
                self.matches = v.find(&query, match_case, whole_word);
                v.set_marks(
                    "search",
                    self.matches.iter().map(|(p, a, b)| (String::new(), Pos::new(p.clone(), *a), Pos::new(p.clone(), *b))).collect(),
                );
                let caret = v.selection().start().clone();
                let first = self.matches.iter().position(|(p, s, _)| Pos::new(p.clone(), *s) >= caret).unwrap_or(0);
                serde_json::json!({ "count": self.matches.len(), "first": first })
            }
            Cmd::SelectMatch { index } => {
                if let Some((p, a, b)) = self.matches.get(index).cloned() {
                    v.set_selection(Selection { anchor: Pos::new(p.clone(), a), focus: Pos::new(p, b) });
                }
                serde_json::Value::Null
            }
            Cmd::ReplaceMatch { index, text } => {
                if let Some(mt) = self.matches.get(index).cloned() {
                    v.replace(&[mt], &text);
                }
                serde_json::Value::Null
            }
            Cmd::ReplaceAll { text } => {
                let all = std::mem::take(&mut self.matches);
                v.replace(&all, &text);
                serde_json::json!(all.len())
            }
            _ => serde_json::Value::Null,
        }
    }

    #[inline(never)]
    fn cmd_marks_blocks(&mut self, cmd: Cmd) -> serde_json::Value {
        let v = &mut self.view;
        match cmd {
            Cmd::SetMarks { set, marks } => {
                let resolved = resolve_marks(v.body(), marks);
                v.set_marks(&set, resolved);
                serde_json::Value::Null
            }
            Cmd::PatchMarks { set, from, old_end, delta, remove_ids, marks } => {
                let resolved = resolve_marks(v.body(), marks);
                v.patch_marks(&set, from, old_end, delta, &remove_ids, resolved);
                serde_json::Value::Null
            }
            Cmd::GoTo { path } => {
                v.set_selection(Selection::caret(Pos::new(Path(path), 0)));
                serde_json::Value::Null
            }
            Cmd::InsertParagraphs { container, index, like, paras } => {
                let paras: Vec<_> = paras.into_iter().map(|p| (p.text, p.style)).collect();
                serde_json::json!(v.insert_paragraphs(&container, index, &like, &paras).err().unwrap_or("ok"))
            }
            Cmd::DeleteBlocks { container, from, to } => {
                serde_json::json!(v.delete_blocks(&container, from, to).err().unwrap_or("ok"))
            }
            Cmd::Select { anchor, focus } => {
                let (anchor, focus) = {
                    let blocks = v.current_blocks();
                    let conv = |(path, units): (Vec<u32>, u32)| {
                        let path = Path(path);
                        let text = office_engine::pos::para(blocks, &path).map(|q| office_engine::text::flat(q).text).unwrap_or_default();
                        Pos::new(path, byte_offset(&text, units))
                    };
                    (conv(anchor), conv(focus))
                };
                v.set_selection(Selection { anchor, focus });
                serde_json::Value::Null
            }
            _ => serde_json::Value::Null,
        }
    }

    #[inline(never)]
    fn cmd_stories_revs(&mut self, cmd: Cmd) -> serde_json::Value {
        let mut m = JsMeasurer(&self.host);
        let v = &mut self.view;
        match cmd {
            Cmd::SetLink { url } => {
                v.set_link(&url);
                serde_json::Value::Null
            }
            Cmd::RemoveLink => {
                v.remove_link();
                serde_json::Value::Null
            }
            Cmd::GoToBookmark { name } => serde_json::json!(v.go_to_mark(&name)),
            Cmd::InsertNote { kind } => serde_json::json!(v.insert_note(&mut m, kind)),
            Cmd::EditNote { page, x, y } => serde_json::json!(v.edit_note(&mut m, page, x, y)),
            Cmd::EditHeaderFooter { page, which } => {
                let kind = if which == "footer" { StoryKind::Footer } else { StoryKind::Header };
                serde_json::json!(v.edit_header_footer(page, kind))
            }
            Cmd::ExitHeaderFooter => {
                v.exit_header_footer();
                serde_json::Value::Null
            }
            Cmd::RemoveHeaderFooter => {
                v.remove_header_footer();
                serde_json::Value::Null
            }
            Cmd::PageField { field } => {
                v.insert_page_field(&field);
                serde_json::Value::Null
            }
            Cmd::ResolveRevisions { accept } => serde_json::json!(v.resolve_revisions(accept)),
            Cmd::ResolveRevision { index, accept } => serde_json::json!(v.resolve_revision(index, accept)),
            Cmd::RecordExternal { payload } => {
                v.record_external(payload);
                serde_json::Value::Null
            }
            Cmd::SetTracking { on } => {
                v.set_tracking(on);
                serde_json::Value::Null
            }
            Cmd::ShowMarkup { show } => {
                v.show_markup(show);
                serde_json::Value::Null
            }
            Cmd::SetAuthor { name } => {
                v.set_author(&name);
                serde_json::Value::Null
            }
            Cmd::SelectRevision { index } => serde_json::json!(v.select_revision(index)),
            _ => serde_json::Value::Null,
        }
    }

    #[inline(never)]
    fn cmd_format(&mut self, cmd: Cmd) -> serde_json::Value {
        let mut m = JsMeasurer(&self.host);
        let v = &mut self.view;
        let mut out = serde_json::Value::Null;
        match cmd {
            Cmd::Font { family } => v.set_font(&family),
            Cmd::Size { half_points } => v.set_size(half_points),
            Cmd::Color { hex } => v.set_color(&hex),
            Cmd::Highlight { name } => v.set_highlight(&name),
            Cmd::ClearFormatting => v.clear_formatting(),
            Cmd::CopyFormat => out = serde_json::json!(v.copy_format()),
            Cmd::PaintFormat { look, elsewhere } => out = serde_json::json!(v.paint_format(&look, elsewhere)),
            Cmd::Align { to } => v.align(&to),
            Cmd::Direction { rtl } => v.set_direction(rtl),
            Cmd::Style { id } => v.set_style(&id),
            Cmd::SaveStyle { draft } => out = styled(on_demand::save_style(v, &draft)),
            Cmd::ParaFormat { set } => out = serde_json::json!(on_demand::set_para_format(v, &set)),
            Cmd::SaveList { draft } => out = serde_json::json!(on_demand::save_list(v, &draft)),
            Cmd::RestartList { at } => out = serde_json::json!(on_demand::restart_list(v, at)),
            Cmd::CloseGap { page } => out = serde_json::json!(on_demand::close_gap(v, &mut m, page)),
            Cmd::TableCells { set } => out = serde_json::json!(on_demand::change_cells(v, &mut m, &set)),
            Cmd::TableLook { style, part, on } => {
                out = serde_json::json!(on_demand::set_table_look(v, style.as_deref(), part.as_deref().map(|p| (p, on))))
            }
            Cmd::Spacing { value } => v.set_spacing(value),
            Cmd::LineSpacing { value } => v.line_spacing(value),
            Cmd::List { kind } => v.list(match kind.as_str() {
                "bullet" => Some(ListKind::Bullets),
                "numbered" => Some(ListKind::Numbers),
                _ => None,
            }),
            Cmd::Indent { delta } => v.indent(delta),
            Cmd::Indents { set } => v.set_indents(set),
            Cmd::Layout { draft } => out = serde_json::json!(on_demand::change_layout(v, &draft)),
            Cmd::Shape { draft } => out = serde_json::json!(on_demand::change_shape(v, &mut m, &draft)),
            Cmd::Control { draft } => out = serde_json::json!(on_demand::change_control(v, &draft)),
            Cmd::Restrict { draft } => out = serde_json::json!(on_demand::restrict(v, &draft)),
            Cmd::References { draft } => out = serde_json::json!(on_demand::change_references(v, &mut m, &draft)),
            Cmd::UpdateFields => out = serde_json::json!(on_demand::update_fields(v, &mut m)),
            Cmd::InsertContents => out = serde_json::json!(on_demand::change_contents(v, &mut m, None)),
            Cmd::UpdateContents { block, pages_only } => out = serde_json::json!(on_demand::update_contents(v, &mut m, block, pages_only)),
            Cmd::RemoveContents { block } => out = serde_json::json!(on_demand::change_contents(v, &mut m, Some(block))),
            _ => {}
        }
        out
    }

    /// A picture's bytes, by media id.
    pub fn media(&self, id: &str) -> Option<js_sys::Uint8Array> {
        // Pictures read into the model are media; floating ones are drawn straight from their part.
        let bytes = self.view.doc.media_bytes(id).ok().or_else(|| self.view.doc.package.as_ref()?.part_arc(id).ok())?;
        Some(byte_array(&bytes))
    }

    /// A picture's media type.
    #[wasm_bindgen(js_name = mediaType)]
    pub fn media_type(&self, id: &str) -> Option<String> {
        if let Some(m) = self.view.doc.media(id) {
            return Some(m.content_type.clone());
        }
        self.view.doc.package.as_ref().and_then(|p| p.content_type(id)).map(str::to_string)
    }
}

office_wasm::impl_wasm_doc_common!(WordDoc, presence);

// ---- one paragraph's history (office_word::view::history) ----

/// `{ paraId: hash }` for each body paragraph with an id, from a saved version's bytes. Hashes
/// are hex: equal when the paragraph reads and looks the same.
#[wasm_bindgen(js_name = paragraphStates)]
pub fn paragraph_states(bytes: &[u8]) -> Result<String, JsError> {
    let states = office_word::view::history::paragraph_states(bytes).map_err(err)?;
    Ok(states_json(states))
}

/// The text of the paragraph with Word id `id` in a saved version's bytes (U+FFFC for each
/// picture or other object), or undefined if that version hasn't got it.
#[wasm_bindgen(js_name = paragraphText)]
pub fn paragraph_text(bytes: &[u8], id: &str) -> Result<Option<String>, JsError> {
    office_word::view::history::paragraph_text(bytes, id).map_err(err)
}

fn states_json(states: Vec<(String, u64)>) -> String {
    let map: serde_json::Map<String, serde_json::Value> =
        states.into_iter().map(|(id, h)| (id, serde_json::Value::String(format!("{h:016x}")))).collect();
    json(&map)
}

#[wasm_bindgen]
impl WordDoc {
    /// `{ paraId: hash }` for the document as it is now, as `paragraphStates` gives a saved
    /// version's. Gives paragraphs without an id one first.
    #[wasm_bindgen(js_name = paragraphStates)]
    pub fn live_paragraph_states(&mut self) -> String {
        self.view.assign_para_ids();
        states_json(self.view.paragraph_states())
    }

    /// The body paragraph at a point on a page: `{ id, path }`, or `null` outside the body text.
    /// Gives paragraphs without an id one first.
    #[wasm_bindgen(js_name = paragraphAt)]
    pub fn paragraph_at(&mut self, page: usize, x: f64, y: f64) -> String {
        if !self.view.in_body() {
            return "null".into();
        }
        self.complete_layout();
        let mut m = JsMeasurer(&self.host);
        let Some(at) = self.view.hit(&mut m, page, x, y) else { return "null".into() };
        self.view.assign_para_ids();
        let Some(p) = office_engine::pos::para(self.view.body(), &at.path) else { return "null".into() };
        match office_word::view::history::para_id(p) {
            Some(id) => json(&serde_json::json!({ "id": id, "path": at.path.0 })),
            None => "null".into(),
        }
    }

    /// Puts back the paragraph with Word id `id` as it is in a saved version's bytes, as one
    /// change: `"done"`, `"same"` (nothing to change), or why it can't (`"notInVersion"`,
    /// `"notInDocument"`, `"hasParts"`).
    #[wasm_bindgen(js_name = restoreParagraph)]
    pub fn restore_paragraph(&mut self, bytes: &[u8], id: &str) -> String {
        use office_word::view::history::RestoreError;
        self.complete_layout();
        match self.view.restore_paragraph(bytes, id) {
            Ok(true) => "done",
            Ok(false) => "same",
            Err(RestoreError::NotInVersion) => "notInVersion",
            Err(RestoreError::NotInDocument) => "notInDocument",
            Err(RestoreError::HasParts) => "hasParts",
        }
        .into()
    }
}

/// A closed document's equations leave the layout cache (an open one lays its out again).
impl Drop for WordDoc {
    fn drop(&mut self) {
        office_math::clear_cache();
    }
}

/// Takes the math font's bytes (`office_math`), for drawing equations as built-up math. False if
/// they aren't one, or the code for equations isn't here yet (`hasOnDemand`).
#[wasm_bindgen(js_name = setMathFont)]
pub fn set_math_font(bytes: Vec<u8>) -> bool {
    on_demand::set_math_font(bytes)
}

/// Whether the module has the math font.
#[wasm_bindgen(js_name = hasMathFont)]
pub fn has_math_font() -> bool {
    office_math::has_font()
}

/// Whether an equation was laid out before the math font arrived: the app then sends it and
/// lays the document out again.
#[wasm_bindgen(js_name = mathFontWanted)]
pub fn math_font_wanted() -> bool {
    office_math::font_wanted()
}

/// Whether the module's second file is here (`office_word::view::on_demand`).
#[wasm_bindgen(js_name = hasOnDemand)]
pub fn has_on_demand() -> bool {
    on_demand::is_here()
}

/// Whether something was drawn before the second file arrived: the app then loads it and lays the
/// document out again.
#[wasm_bindgen(js_name = onDemandWanted)]
pub fn on_demand_wanted() -> bool {
    on_demand::wanted()
}

/// The app has started the second file. Only true once it has: calling into it would fail.
#[wasm_bindgen(js_name = onDemandArrived)]
pub fn on_demand_arrived() {
    on_demand::arrived();
}
