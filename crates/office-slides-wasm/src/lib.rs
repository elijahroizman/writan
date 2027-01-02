//! PowerPoint presentations in the app, as WebAssembly: `SlidesDoc` opens bytes, draws slides
//! as display lists (JSON), takes editing commands and saves. Only PowerPoint's reader and
//! writer are linked.

mod command;

use office_slides::view::{on_demand, Boxed, SlidesView, TextPatch};
use serde::Deserialize;
use wasm_bindgen::prelude::*;

use office_engine::pos::{Path, Pos, Selection};

use office_wasm::{byte_array, byte_offset, err, json, resolve_media, shared_bytes, Host, JsMeasurer};

#[wasm_bindgen]
pub struct SlidesDoc {
    view: SlidesView,
    host: Host,
    /// The last find's matches: the slide's id, as it can move meanwhile, and the frame's, or none for speaker notes.
    matches: Vec<(Option<String>, Option<u32>)>,
    query: String,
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

// A command from the editor: `{ "cmd": "find", "query": … }`.
commands! {
    SetActive { index: usize },
    Press { x: f64, y: f64, additive: bool },
    SelectFrames { ids: Vec<u32> },
    SelectIn { x0: f64, y0: f64, x1: f64, y1: f64, additive: bool },
    MoveFrames { ids: Vec<u32>, dx: f64, dy: f64 },
    Comment { index: usize, op: serde_json::Value },
    EditChart { id: u32, edit: serde_json::Value },
    SetBox { id: u32, x: f64, y: f64, w: f64, h: f64, rot: f64 },
    Flip { horizontal: bool },
    Crop { id: u32, left: f64, top: f64, right: f64, bottom: f64, x: f64, y: f64, w: f64, h: f64 },
    Delete,
    Duplicate,
    PasteFrames { json: String },
    Restack { how: String },
    Align { how: String, to_slide: Option<bool> },
    Distribute { horizontal: bool },
    Group,
    Ungroup,
    TextStyle { patch: TextPatch },
    TextColumns { count: Option<usize>, gap: Option<f64> },
    MergeCells,
    SplitCell { rows: usize, cols: usize },
    CellFill { fill: serde_json::Value },
    CellBorders { sides: Vec<String>, #[serde(default)] line: serde_json::Value },
    CopyFormat,
    PaintFormat { look: String, elsewhere: bool },
    Link { id: u32, url: Option<String> },
    Jump { id: u32, place: Option<String>, slide: Option<usize> },
    AltText { id: u32, alt: office_core::drawing::AltText },
    Bullets { kind: String },
    ListLevel { by: i8 },
    InsertClip { clip: serde_json::Value },
    PlayClip { id: u32, how: serde_json::Value },
    Poster { id: u32, media: String },
    Fill { hex: Option<String> },
    Line { hex: Option<String>, width: Option<f64> },
    Looks { patch: serde_json::Value },
    InsertTextBox,
    InsertShape { preset: String, square: Option<bool>, ends: Option<[bool; 2]> },
    LineEnd { id: u32, side: usize, x: f64, y: f64, to: Option<(u32, usize)> },
    ChangeShape { preset: String },
    Adjust { id: u32, values: Vec<(String, f64)> },
    InsertTable { rows: u32, cols: u32 },
    InsertChart { kind: serde_json::Value, #[serde(default)] grouping: serde_json::Value },
    Table { op: String, value: Option<String> },
    AddSlide { after: usize, layout: Option<String> },
    AddTemplate { after: usize, template: String },
    DuplicateSlides { indexes: Vec<usize> },
    DeleteSlides { indexes: Vec<usize> },
    MoveSlide { from: usize, to: usize, section: Option<String> },
    AddSection { index: usize, name: Option<String> },
    RenameSection { id: String, name: String },
    MoveSection { id: String, to: usize },
    RemoveSection { id: String, slides: bool },
    RemoveAllSections,
    ToggleHidden { indexes: Vec<usize> },
    ApplyLayout { layout: String },
    ApplyTheme { name: String },
    EditDesigns,
    LoadDesigns,
    RenameDesign { index: usize, name: String },
    InsertPlaceholder { kind: String },
    AddLayout { index: usize, copy: bool },
    CopyMaster { index: usize },
    DeleteMaster { index: usize },
    MoveMaster { index: usize, to: usize },
    ThemeColor { index: usize, slot: String, hex: String },
    ThemeFont { index: usize, which: String, name: String },
    MoveLayout { index: usize, to: usize },
    DeleteLayout { index: usize },
    Background { indexes: Vec<usize>, #[serde(default)] fill: serde_json::Value },
    MasterShapes { indexes: Vec<usize>, show: bool },
    Notes { index: usize, text: String },
    SlideSize { width: i64, height: i64, fill: bool },
    Footers { indexes: Vec<usize>, show: office_slides::view::Footers },
    FootersOnTitles { on: bool },
    FirstNumber { number: u32 },
    Animate { index: usize, op: serde_json::Value },
    Transition { indexes: Vec<usize>, transition: Option<office_slides::Transition> },
    BeginEdit { id: u32, x: Option<f64>, y: Option<f64> },
    EndEdit,
    TextClick { x: f64, y: f64, extend: bool, count: u32 },
    TextDrag { x: f64, y: f64 },
    InsertText { text: String },
    PasteText { text: String },
    PasteRich { rich: Vec<office_engine::rich::RichPara>, text: Option<serde_json::Value> },
    Backspace { word: bool },
    DeleteText { word: bool },
    Enter,
    LineBreak,
    Tab { shift: bool },
    PickEquation { id: u32, x: f64, y: f64 },
    UpdateEquation { was: String, omml: String, display: bool },
    SelectAllText,
    MoveCaret { to: String, extend: bool },
    Undo,
    Redo,
    BeginGroup,
    EndGroup,
    MarkSaved,
    SelectText { id: u32, anchor: (Vec<u32>, u32), focus: (Vec<u32>, u32) },
    ReplaceText { id: u32, anchor: (Vec<u32>, u32), focus: (Vec<u32>, u32), text: String },
    Find { query: String },
    ReplaceMatch { index: usize, text: String },
    ReplaceAll { text: String },
}

fn open_view(bytes: std::sync::Arc<[u8]>) -> office_core::Result<SlidesView> {
    SlidesView::open_arc(bytes)
}

#[wasm_bindgen]
impl SlidesDoc {
    /// Opens a PowerPoint file, or makes a new deck when `bytes` is empty.
    #[wasm_bindgen(constructor)]
    pub fn new(bytes: js_sys::Uint8Array, host: Host) -> Result<SlidesDoc, JsError> {
        let bytes = shared_bytes(&bytes);
        let view = if bytes.is_empty() { SlidesView::blank() } else { open_view(bytes).map_err(err)? };
        Ok(SlidesDoc { view, host, matches: Vec::new(), query: String::new() })
    }

    /// `{ width, height, firstNumber, footersOnTitles }`: a slide's size in pixels, the first one's
    /// number, and whether title slides show footers. Read again with the theme.
    pub fn setup(&self) -> String {
        let (w, h) = self.view.size();
        let (first, titles) = (self.view.first_number(), self.view.on_titles());
        json(&serde_json::json!({ "width": w, "height": h, "firstNumber": first, "footersOnTitles": titles }))
    }

    /// Every slide: id, hidden, layout, notes, transition, revision.
    pub fn slides(&self) -> String {
        json(&self.view.slide_infos())
    }

    /// The sections in order, `[{ id, name, count }]`: each has the next `count` slides.
    pub fn sections(&self) -> String {
        json(&self.view.sections())
    }

    /// Whether a slide has an equation: the app sends the math font before drawing.
    #[wasm_bindgen(js_name = hasMath)]
    pub fn has_math(&self) -> bool {
        self.view.has_math()
    }

    /// Whether opening this deck needs `office_slides_on_demand.wasm` before first paint.
    #[wasm_bindgen(js_name = needsOnDemand)]
    pub fn needs_on_demand(&self) -> bool {
        self.view.needs_on_demand()
    }

    pub fn theme(&self) -> String {
        self.theme_json(self.view.doc.theme.clone())
    }

    /// The theme the slide, layout or master at `index` is on, as [`Self::theme`] gives the deck's.
    #[wasm_bindgen(js_name = themeAt)]
    pub fn theme_at(&self, index: usize) -> String {
        self.theme_json(self.view.theme_at(index).cloned())
    }

    fn theme_json(&self, theme: Option<office_core::drawing::Theme>) -> String {
        let theme = theme.unwrap_or_else(office_core::drawing::Theme::office);
        let colors: std::collections::BTreeMap<_, _> = office_core::drawing::theme::SLOTS
            .iter()
            .map(|slot| (*slot, format!("#{}", theme.scheme_color(slot).unwrap_or(office_core::drawing::Rgb::BLACK).hex())))
            .collect();
        json(
            &serde_json::json!({ "name": theme.name, "heading": theme.fonts.major.latin, "body": theme.fonts.minor.latin, "colors": colors }),
        )
    }

    /// The theme's colors to pick from on the slide, layout or master at `index`, `[[name, "#rrggbb"], …]`.
    #[wasm_bindgen(js_name = themeColors)]
    pub fn theme_colors(&self, index: usize) -> String {
        json(&self.view.theme_colors(index))
    }

    pub fn themes(&self) -> String {
        json(&SlidesView::theme_names())
    }

    #[wasm_bindgen(js_name = applyThemeBytes)]
    pub fn apply_theme_bytes(&mut self, name: &str, bytes: &js_sys::Uint8Array) -> Result<bool, JsError> {
        on_demand::apply_theme_bytes(&mut self.view, name, shared_bytes(bytes)).map_err(err)
    }

    /// Adds the master of a built-in theme, with its layouts.
    #[wasm_bindgen(js_name = newMaster)]
    pub fn new_master(&mut self, bytes: &js_sys::Uint8Array) -> Result<bool, JsError> {
        on_demand::new_master(&mut self.view, &bytes.to_vec()).map_err(err)
    }

    /// Adds a picture to fill something with, and gives its media id.
    #[wasm_bindgen(js_name = addPicture)]
    pub fn add_picture(&mut self, bytes: &js_sys::Uint8Array, content_type: &str) -> String {
        self.view.add_picture(shared_bytes(bytes), content_type)
    }

    /// The fill, line and effects of what's selected, each `null` where that's not alike.
    #[wasm_bindgen(js_name = selectedLooks)]
    pub fn selected_looks(&self) -> String {
        on_demand::selected_looks(&self.view).unwrap_or_else(|| "null".into())
    }

    /// Monotonic version counters: `[theme_ver, layouts_ver, slides_meta_ver, elements_ver, slides_rev_ver]`.
    pub fn versions(&self) -> String {
        json(&self.view.versions())
    }

    /// Each slide's drawing revision, for updating changed slide revisions without serializing
    /// full slide metadata on every edit.
    #[wasm_bindgen(js_name = slideRevisions)]
    pub fn slide_revisions(&self) -> Vec<f64> {
        self.view.revisions().iter().map(|&r| r as f64).collect()
    }

    pub fn layouts(&self) -> String {
        json(&self.view.layout_infos())
    }

    /// The layouts and masters to edit, each master before its layouts: empty until `editDesigns`.
    /// They're drawn and edited as slides are, by their `index`.
    pub fn designs(&self) -> String {
        json(&self.view.design_infos())
    }

    /// What a slide, layout or master shows behind everything, or `null`.
    pub fn background(&self, index: usize) -> String {
        self.view.background_json(index)
    }

    /// Draws a slide: `{ width, height, items, styles }` (styles: paint styles not sent before).
    pub fn paint(&mut self, index: usize, standalone: Option<bool>) -> String {
        #[derive(serde::Serialize)]
        struct SlidePaintOut<'a> {
            width: f64,
            height: f64,
            items: &'a [office_engine::display::Item],
            styles: &'a [office_engine::style::PaintStyle],
        }
        let mut m = JsMeasurer(&self.host);
        let p = if standalone.unwrap_or(false) { self.view.paint_standalone(&mut m, index) } else { self.view.paint(&mut m, index) };
        let styles = self.view.new_styles();
        json(&SlidePaintOut { width: p.width, height: p.height, items: &p.items, styles: &styles })
    }

    /// Draws a slide directly to escaped HTML, bypassing JSON display-list serialization.
    #[wasm_bindgen(js_name = paintHtml)]
    pub fn paint_html(&mut self, index: usize, prefix: &str, media_cb: &js_sys::Function) -> String {
        let mut m = JsMeasurer(&self.host);
        self.view.paint_html(&mut m, index, prefix, &mut |id| resolve_media(media_cb, id))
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

    /// The texts of WordArt drawn without their outlines so far, `[{ font, text, rtl }]`, or `""` for
    /// none. `all` asks for the whole deck's first.
    #[wasm_bindgen(js_name = takeWantedOutlines)]
    pub fn take_wanted_outlines(&mut self, all: bool) -> String {
        if all {
            self.view.want_outlines(&mut JsMeasurer(&self.host));
        }
        let wanted = self.view.take_wanted_outlines();
        if wanted.is_empty() {
            String::new()
        } else {
            json(&wanted)
        }
    }

    /// The outlines of `requests` (from `takeWantedOutlines`), `[{ width, d } | null]`. The slides
    /// have to be drawn again after.
    #[wasm_bindgen(js_name = giveOutlines)]
    pub fn give_outlines(&mut self, requests: &str, outlines: &str) -> Result<(), JsError> {
        self.view.give_outlines(serde_json::from_str(requests).map_err(err)?, serde_json::from_str(outlines).map_err(err)?);
        Ok(())
    }

    /// The frames on a slide, as the inspector reads them.
    pub fn elements(&mut self, index: usize) -> String {
        let mut m = JsMeasurer(&self.host);
        json(&self.view.elements(&mut m, index))
    }

    /// Incremental patch `[[indexInSlide, Element], ...]` when only a few frames changed on
    /// `index`, or `undefined` when a full `elements(index)` fetch is needed.
    #[wasm_bindgen(js_name = elementsPatch)]
    pub fn elements_patch(&mut self, index: usize) -> Option<String> {
        let mut m = JsMeasurer(&self.host);
        self.view.elements_patch(&mut m, index).map(|patch| json(&patch))
    }

    /// What a comment added now would be on, `{ frame, range, quote }`: the words selected, or else the shape
    /// picked, or the slide.
    #[wasm_bindgen(js_name = commentTarget)]
    pub fn comment_target(&self) -> String {
        on_demand::comment_target(&self.view).unwrap_or_else(|| "null".into())
    }

    /// Where the words with comments on the active slide are, as `textRanges` gives them: `range` is the
    /// comment's place in the slide's list.
    #[wasm_bindgen(js_name = commentedWords)]
    pub fn commented_words(&mut self) -> String {
        on_demand::commented_words(&mut self.view, &mut JsMeasurer(&self.host))
    }

    /// A slide's animations in the order they play, `[{ trigger, effects }]`: the slide's own clicks' first,
    /// then what a click on each shape starts.
    pub fn animations(&self, index: usize) -> String {
        on_demand::animations(&self.view, index)
    }

    #[wasm_bindgen(js_name = chartInfo)]
    pub fn chart_info(&self, slide: usize, id: u32) -> String {
        on_demand::chart_info(&self.view, slide, id).unwrap_or_else(|| "null".into())
    }

    /// `{ active, frames, editing, canUndo, canRedo, dirty, boxes, handles, text }`: what's selected, the
    /// selected frames' boxes, the handles that change the one shape selected, and the caret and selection while text is edited.
    pub fn state(&mut self) -> String {
        let mut m = JsMeasurer(&self.host);
        let boxes: Vec<_> = self
            .view
            .selected_boxes(&mut m)
            .into_iter()
            .map(|(id, b)| serde_json::json!({ "id": id.to_string(), "x": b.x, "y": b.y, "w": b.w, "h": b.h, "rot": b.rot }))
            .collect();
        let text = self.view.text_overlay(&mut m);
        let handles = self.view.adjust_handles(&mut m);
        let sel = self.view.selection();
        let restack: Vec<&str> = ["front", "forward", "backward", "back"].into_iter().filter(|h| self.view.can_restack(h)).collect();
        json(&serde_json::json!({
            "active": sel.active,
            "frames": sel.frames.iter().map(|f| f.to_string()).collect::<Vec<_>>(),
            "editing": sel.editing.as_ref().map(|e| e.frame.to_string()),
            "canUndo": self.view.can_undo(),
            "canRedo": self.view.can_redo(),
            "dirty": self.view.is_dirty(),
            "boxes": boxes,
            "handles": handles,
            "text": text,
            "restack": restack,
        }))
    }

    /// The text of each frame on the current slide, for spelling: `[{ frame, path, text }]`.
    #[wasm_bindgen(js_name = slideText)]
    pub fn slide_text(&self) -> String {
        let out: Vec<_> = self
            .view
            .slide_text()
            .into_iter()
            .map(|(f, p, t)| serde_json::json!({ "frame": f.to_string(), "path": p.0, "text": t }))
            .collect();
        json(&out)
    }

    /// Where ranges of text on the current slide are, to underline them. `ranges` is
    /// `[[frame, path, start, end]]` with UTF-16 offsets into `slideText`'s text; the answer is
    /// `[{ frame, x, y, w, h, rot, rects: [[range, x, y, w, h]] }]`, rectangles inside the frame.
    #[wasm_bindgen(js_name = textRanges)]
    pub fn text_ranges(&mut self, ranges: &str) -> Result<String, JsError> {
        let ranges: Vec<(String, Vec<u32>, u32, u32)> = serde_json::from_str(ranges).map_err(err)?;
        let texts = self.view.slide_text();
        let ranges: Vec<(u32, Pos, Pos)> = ranges
            .into_iter()
            .map(|(frame, path, a, b)| {
                let id = frame.parse().unwrap_or(u32::MAX);
                let text = texts.iter().find(|(f, p, _)| *f == id && p.0 == path).map(|(_, _, t)| t.as_str()).unwrap_or("");
                (id, Pos::new(Path(path.clone()), byte_offset(text, a)), Pos::new(Path(path), byte_offset(text, b)))
            })
            .collect();
        let mut m = JsMeasurer(&self.host);
        Ok(json(&self.view.text_ranges(&mut m, &ranges)))
    }

    /// The topmost frame at a slide point, if any.
    #[wasm_bindgen(js_name = frameAt)]
    pub fn frame_at(&mut self, x: f64, y: f64) -> Option<String> {
        let mut m = JsMeasurer(&self.host);
        self.view.frame_at(&mut m, x, y).map(|id| id.to_string())
    }

    /// The outline of each preset shape in a box `w` by `h` pixels, `{ name: [[path, filled, drawn]] }`, for
    /// choosing one.
    #[wasm_bindgen(js_name = shapeOutlines)]
    pub fn shape_outlines(&self, w: f64, h: f64) -> String {
        on_demand::shape_outlines(w, h).unwrap_or_else(|| "{}".into())
    }

    /// The selected shape with one of its handles dragged to a point on the slide: `{ values, path, handles }`,
    /// or `null`.
    pub fn adjusting(&mut self, handle: usize, x: f64, y: f64) -> String {
        json(&on_demand::adjusting(&mut self.view, &mut JsMeasurer(&self.host), handle, x, y))
    }

    /// A shape's adjustments, `[[name, value]]`, or what they'd be if it was the shape `preset`.
    pub fn adjustments(&self, id: u32, preset: Option<String>) -> String {
        json(&on_demand::adjustments(&self.view, id, preset.as_deref()))
    }

    /// What lines can be attached to on the slide shown: `[id, box, [[x, y], …]]` for each shape.
    #[wasm_bindgen(js_name = lineSites)]
    pub fn line_sites(&self) -> String {
        json(&self.view.sites())
    }

    /// A line with an end (0 or 1) dragged to a point, or attached to a shape's site: its box, and its outline there.
    #[wasm_bindgen(js_name = lineDragged)]
    pub fn line_dragged(&self, id: u32, side: usize, x: f64, y: f64, shape: Option<u32>, site: Option<usize>) -> String {
        json(&self.view.end_dragged(id, side, [x, y], shape.zip(site)))
    }

    /// The lines that go along when frames (a JSON list of ids) move by (`dx`, `dy`) pixels, as `lineDragged` has one.
    #[wasm_bindgen(js_name = linesFollowing)]
    pub fn lines_following(&self, ids: &str, dx: f64, dy: f64) -> String {
        json(&self.view.following(&serde_json::from_str::<Vec<u32>>(ids).unwrap_or_default(), dx, dy))
    }

    /// The selected table's cells, or the ones selected in it: `{ canMerge, one, borders, fill }`, or `null`.
    #[wasm_bindgen(js_name = tableCells)]
    pub fn table_cells(&self) -> String {
        on_demand::table_cells(&self.view).unwrap_or_else(|| "null".into())
    }

    /// How the selected text looks, or all of it in the shapes picked: `null` where that's not alike, and as a
    /// whole when there's none.
    #[wasm_bindgen(js_name = selectedText)]
    pub fn selected_text(&self) -> String {
        json(&self.view.selected_text())
    }

    /// The selected frames, for the clipboard.
    #[wasm_bindgen(js_name = copyFrames)]
    pub fn copy_frames(&self) -> String {
        self.view.copy_frames()
    }

    /// The slides at `indexes`, as bytes for `pasteSlides` here or in another presentation.
    #[wasm_bindgen(js_name = copySlides)]
    pub fn copy_slides(&self, indexes: Vec<u32>) -> Option<Vec<u8>> {
        self.view.copy_slides(&indexes.into_iter().map(|i| i as usize).collect::<Vec<_>>())
    }

    /// Puts copied slides after the one at `after`, and shows the first. Returns how many there are.
    #[wasm_bindgen(js_name = pasteSlides)]
    pub fn paste_slides(&mut self, copy: &js_sys::Uint8Array, after: usize) -> Option<usize> {
        let count = on_demand::paste_slides(&mut self.view, shared_bytes(copy), after);
        self.view.sync_caret();
        count
    }

    /// The selected text while editing.
    #[wasm_bindgen(js_name = copyText)]
    pub fn copy_text(&self) -> String {
        self.view.copy_text()
    }

    /// The selected text, or all of it in the shapes picked, with how it looks: `{ rich, text }`, or `""` for none.
    /// `rich` is for other documents and apps (src/lib/richText.ts), and `text` for `pasteRich` on a slide.
    #[wasm_bindgen(js_name = copyRich)]
    pub fn copy_rich(&self) -> String {
        self.view.copy_rich().map(|c| json(&c)).unwrap_or_default()
    }

    /// Puts a picture in the middle of the active slide.
    #[wasm_bindgen(js_name = insertImage)]
    pub fn insert_image(&mut self, bytes: &js_sys::Uint8Array, content_type: &str, width: f64, height: f64, name: &str) -> String {
        self.view.insert_image(shared_bytes(bytes), content_type, width, height, name).to_string()
    }

    /// Inserts a linked Excel table on the active slide, tagged with `tag`. Returns its frame id.
    #[wasm_bindgen(js_name = insertLinkedTable)]
    pub fn insert_linked_table(&mut self, tag: &str, rows_json: &str, name: &str) -> Result<String, JsError> {
        let rows: Vec<Vec<office_slides::view::LinkedCell>> = serde_json::from_str(rows_json).map_err(err)?;
        Ok(self.view.insert_linked_table(tag, &rows, name).to_string())
    }

    /// Updates a linked Excel table in place across all slides; returns whether it was found.
    #[wasm_bindgen(js_name = updateLinkedTable)]
    pub fn update_linked_table(&mut self, tag: &str, rows_json: &str) -> Result<bool, JsError> {
        let rows: Vec<Vec<office_slides::view::LinkedCell>> = serde_json::from_str(rows_json).map_err(err)?;
        Ok(self.view.update_linked_table(tag, &rows))
    }

    /// Inserts a linked Excel chart picture on the active slide, tagged with `tag`. Returns its frame id.
    #[wasm_bindgen(js_name = insertLinkedImage)]
    pub fn insert_linked_image(
        &mut self,
        tag: &str,
        bytes: &js_sys::Uint8Array,
        content_type: &str,
        width: f64,
        height: f64,
        name: &str,
    ) -> String {
        self.view.insert_linked_image(tag, shared_bytes(bytes), content_type, width, height, name).to_string()
    }

    /// Puts `bytes` in place of the picture `media` (an edit made in the image editor) as one
    /// undoable change. `reshape` is the new height over width when the picture's shape changed,
    /// 0 when it didn't. Returns the new picture's media id, or undefined if no slide shows `media`.
    #[wasm_bindgen(js_name = replaceMedia)]
    pub fn replace_media(&mut self, media: &str, bytes: &js_sys::Uint8Array, content_type: &str, reshape: f64) -> Option<String> {
        self.view.replace_media(media, shared_bytes(bytes), content_type, (reshape > 0.0).then_some(reshape))
    }

    /// Replaces the image bytes of a linked Excel chart across all slides; returns whether it was found.
    #[wasm_bindgen(js_name = updateLinkedImage)]
    pub fn update_linked_image(&mut self, tag: &str, bytes: &js_sys::Uint8Array, content_type: &str) -> bool {
        self.view.update_linked_image(tag, shared_bytes(bytes), content_type)
    }

    /// Removes `tag` from its frame without deleting the frame.
    #[wasm_bindgen(js_name = clearLinkTag)]
    pub fn clear_link_tag(&mut self, tag: &str) -> bool {
        self.view.clear_link_tag(tag)
    }

    /// JSON array of `{ slide, frameId, tag }` for every linked Excel frame in the deck.
    #[wasm_bindgen(js_name = linkedTags)]
    pub fn linked_tags(&mut self) -> String {
        let items: Vec<_> = self
            .view
            .linked_tags()
            .into_iter()
            .map(|(slide, frame_id, tag)| serde_json::json!({ "slide": slide, "frameId": frame_id.to_string(), "tag": tag }))
            .collect();
        json(&items)
    }

    /// Inserts a native PowerPoint Office Math (`a14:m`) frame on the active slide, returning its frame id.
    #[wasm_bindgen(js_name = insertMath)]
    pub fn insert_math(&mut self, tag: &str, omml_xml: &str, fallback_text: &str, width: f64, height: f64) -> String {
        self.view.insert_math(tag, omml_xml, fallback_text, width, height).to_string()
    }

    /// Updates a LaTeX Office Math frame in place on the active slide.
    #[wasm_bindgen(js_name = updateMath)]
    pub fn update_math(&mut self, id: u32, tag: &str, omml_xml: &str, fallback_text: &str, width: f64, height: f64) -> bool {
        self.view.update_math(id, tag, omml_xml, fallback_text, width, height)
    }

    /// The LaTeX tag of the equation in text that's picked, or nothing.
    #[wasm_bindgen(js_name = selectedEquation)]
    pub fn selected_equation(&self) -> String {
        self.view.selected_equation().unwrap_or_default()
    }

    pub fn dirty(&self) -> bool {
        self.view.is_dirty()
    }

    #[wasm_bindgen(js_name = fontsChanged)]
    pub fn fonts_changed(&mut self) {
        self.view.fonts_changed();
    }

    /// Invalidates cached drawings and metadata that may hold fallbacks from before
    /// `office_slides_on_demand.wasm` arrived.
    #[wasm_bindgen(js_name = onDemandReady)]
    pub fn on_demand_ready(&mut self) {
        self.view.on_demand_arrived();
    }

    /// Whether drawing since `resetDrawFallback` used any on-demand placeholder/fallback for this deck.
    #[wasm_bindgen(js_name = hadDrawFallback)]
    pub fn had_draw_fallback(&self) -> bool {
        self.view.had_draw_fallback()
    }

    /// Direct fast paths for hot typing and caret movement, bypassing JSON command serialization.
    #[wasm_bindgen(js_name = insertText)]
    pub fn insert_text(&mut self, text: &str) {
        self.view.insert_text(text);
        self.after_edit();
    }

    #[wasm_bindgen(js_name = moveCaret)]
    pub fn move_caret(&mut self, to: &str, extend: bool) {
        let mut m = JsMeasurer(&self.host);
        self.view.move_caret(&mut m, to, extend);
        self.view.sync_caret();
    }

    pub fn backspace(&mut self, word: bool) {
        self.view.backspace(word);
        self.after_edit();
    }

    #[wasm_bindgen(js_name = deleteText)]
    pub fn delete_text(&mut self, word: bool) {
        self.view.delete_forward(word);
        self.after_edit();
    }

    fn after_edit(&mut self) {
        let mut m = JsMeasurer(&self.host);
        self.view.fit_text(&mut m);
        self.view.sync_caret();
    }

    /// Runs an editing command (JSON); returns its result as JSON.
    pub fn command(&mut self, cmd: &str) -> Result<String, JsError> {
        let cmd: Cmd = command::read(cmd).map_err(err)?;
        let out = self.dispatch_cmd(cmd)?;
        let mut m = JsMeasurer(&self.host);
        self.view.fit_text(&mut m);
        self.view.sync_caret();
        Ok(json(&out))
    }

    fn dispatch_cmd(&mut self, cmd: Cmd) -> Result<serde_json::Value, JsError> {
        let mut m = JsMeasurer(&self.host);
        let v = &mut self.view;
        let mut out = serde_json::Value::Null;
        match cmd {
            Cmd::SetActive { index } => v.set_active(index),
            Cmd::Press { x, y, additive } => out = serde_json::json!(v.press(&mut m, x, y, additive).map(|id| id.to_string())),
            Cmd::SelectFrames { ids } => v.select_frames(ids),
            Cmd::MoveFrames { ids, dx, dy } => v.move_frames(&mut m, &ids, dx, dy),
            Cmd::SetBox { id, x, y, w, h, rot } => v.set_box(&mut m, id, Boxed { x, y, w, h, rot, ..Default::default() }),
            Cmd::BeginEdit { id, x, y } => out = serde_json::json!(v.begin_edit(&mut m, id, x.zip(y))),
            Cmd::EndEdit => v.end_edit(),
            Cmd::TextClick { x, y, extend, count } => v.text_click(&mut m, x, y, extend, count),
            Cmd::TextDrag { x, y } => v.text_drag(&mut m, x, y),
            Cmd::InsertText { text } => v.insert_text(&text),
            Cmd::PasteText { text } => v.paste_text(&mut m, &text),
            Cmd::PasteRich { rich, text } => v.paste_rich(&mut m, &rich, text.as_ref()),
            Cmd::Backspace { word } => v.backspace(word),
            Cmd::DeleteText { word } => v.delete_forward(word),
            Cmd::Enter => v.enter(),
            Cmd::LineBreak => v.line_break(),
            Cmd::PickEquation { id, x, y } => out = serde_json::json!(v.pick_equation(&mut m, id, x, y)),
            Cmd::UpdateEquation { was, omml, display } => out = serde_json::json!(v.update_equation(&was, &omml, display)),
            Cmd::ListLevel { by } => v.change_level(by),
            Cmd::Tab { shift } => v.tab(shift),
            Cmd::SelectAllText => v.select_all_text(),
            Cmd::MoveCaret { to, extend } => v.move_caret(&mut m, &to, extend),
            Cmd::Undo => out = serde_json::json!(v.undo()),
            Cmd::Redo => out = serde_json::json!(v.redo()),
            Cmd::BeginGroup => v.begin_group(),
            Cmd::EndGroup => v.end_group(),
            Cmd::MarkSaved => v.mark_saved(),
            other => return self.dispatch_other(other),
        }
        Ok(out)
    }

    #[inline(never)]
    fn dispatch_other(&mut self, cmd: Cmd) -> Result<serde_json::Value, JsError> {
        let mut m = JsMeasurer(&self.host);
        let v = &mut self.view;
        let mut out = serde_json::Value::Null;
        match cmd {
            Cmd::SelectIn { x0, y0, x1, y1, additive } => v.select_in(&mut m, x0, y0, x1, y1, additive),
            Cmd::Comment { index, op } => {
                if let Err(error) = on_demand::comment(v, index, &op) {
                    out = serde_json::json!({ "error": error });
                }
            }
            Cmd::EditChart { id, edit } => out = serde_json::json!(on_demand::edit_chart(v, id, &edit)),
            Cmd::Crop { id, left, top, right, bottom, x, y, w, h } => {
                v.crop_picture(id, [left, top, right, bottom], Boxed { x, y, w, h, ..Default::default() })
            }
            Cmd::Flip { horizontal } => v.flip(&mut m, horizontal),
            Cmd::Delete => v.delete_frames(),
            Cmd::Duplicate => v.duplicate_frames(),
            Cmd::PasteFrames { json: j } => out = serde_json::json!(v.paste_frames(&j)),
            Cmd::Restack { how } => v.restack(&how),
            Cmd::Align { how, to_slide } => v.align_frames(&mut m, &how, to_slide == Some(true)),
            Cmd::Distribute { horizontal } => v.distribute(&mut m, horizontal),
            Cmd::Group => v.group(&mut m),
            Cmd::Ungroup => v.ungroup(),
            Cmd::TextStyle { patch } => v.text_style(&patch),
            Cmd::TextColumns { count, gap } => v.set_columns(count, gap),
            Cmd::MergeCells => out = serde_json::json!(on_demand::merge_cells(v)),
            Cmd::SplitCell { rows, cols } => out = serde_json::json!(on_demand::split_cell(v, rows, cols)),
            Cmd::CellFill { fill } => out = serde_json::json!(on_demand::fill_cells(v, &fill)),
            Cmd::CellBorders { sides, line } => out = serde_json::json!(on_demand::set_borders(v, &sides, &line)),
            Cmd::CopyFormat => out = serde_json::json!(on_demand::copy_format(v)),
            Cmd::PaintFormat { look, elsewhere } => out = serde_json::json!(on_demand::paint_format(v, &look, elsewhere)),
            Cmd::Link { id, url } => v.set_link(id, url.as_deref()),
            Cmd::Jump { id, place, slide } => out = serde_json::json!(v.set_jump(id, place.as_deref(), slide)),
            Cmd::AltText { id, alt } => v.set_alt_text(id, &alt),
            Cmd::Bullets { kind } => v.toggle_bullets(&kind),
            Cmd::InsertClip { clip } => out = serde_json::json!(on_demand::insert_clip(v, &clip)),
            Cmd::PlayClip { id, how } => out = serde_json::json!(on_demand::play_clip(v, id, &how)),
            Cmd::Poster { id, media } => out = serde_json::json!(on_demand::set_poster(v, id, &media)),
            Cmd::Fill { hex } => on_demand::set_fill(v, hex.as_deref()),
            Cmd::Line { hex, width } => on_demand::set_line(v, hex.as_deref(), width),
            Cmd::Looks { patch } => out = serde_json::json!(on_demand::set_looks(v, &patch)),
            Cmd::InsertTextBox => out = serde_json::json!(v.insert_text_box().to_string()),
            Cmd::InsertShape { preset, square, ends } => {
                out = serde_json::json!(v.insert_shape(&preset, square.unwrap_or(false), ends.unwrap_or_default()).to_string());
            }
            Cmd::LineEnd { id, side, x, y, to } => out = serde_json::json!(v.set_end(id, side, [x, y], to)),
            Cmd::ChangeShape { preset } => on_demand::change_shape(v, &preset),
            Cmd::Adjust { id, values } => out = serde_json::json!(on_demand::adjust(v, id, &values)),
            Cmd::InsertTable { rows, cols } => out = serde_json::json!(v.insert_table(rows, cols).to_string()),
            Cmd::InsertChart { kind, grouping } => {
                out = serde_json::json!(on_demand::insert_chart(v, &kind, &grouping).unwrap_or_else(|| "0".into()));
            }
            Cmd::Table { op, value } => v.table_op(&op, value.as_deref()),
            Cmd::AddSlide { after, layout } => v.add_slide(after, layout.as_deref()),
            Cmd::AddTemplate { after, template } => on_demand::add_template(v, after, &template),
            Cmd::DuplicateSlides { indexes } => v.duplicate_slides(&indexes),
            Cmd::DeleteSlides { indexes } => v.delete_slides(&indexes),
            Cmd::MoveSlide { from, to, section } => v.move_slide_to(from, to, section.as_deref()),
            Cmd::AddSection { index, name } => out = serde_json::json!(v.add_section(index, name.as_deref())),
            Cmd::RenameSection { id, name } => v.rename_section(&id, &name),
            Cmd::MoveSection { id, to } => v.move_section(&id, to),
            Cmd::RemoveSection { id, slides } => v.remove_section(&id, slides),
            Cmd::RemoveAllSections => v.remove_all_sections(),
            Cmd::ToggleHidden { indexes } => v.toggle_hidden(&indexes),
            Cmd::ApplyLayout { layout } => v.apply_layout(&layout),
            Cmd::ApplyTheme { name } => out = serde_json::json!(on_demand::apply_theme(v, &name).map_err(err)?),
            Cmd::LoadDesigns => v.load_designs(),
            Cmd::EditDesigns => out = serde_json::json!(on_demand::edit_designs(v)),
            Cmd::RenameDesign { index, name } => on_demand::rename_design(v, index, &name),
            Cmd::InsertPlaceholder { kind } => out = serde_json::json!(on_demand::insert_placeholder(v, &kind).map(|id| id.to_string())),
            Cmd::AddLayout { index, copy } => out = serde_json::json!(on_demand::add_layout(v, index, copy)),
            Cmd::CopyMaster { index } => out = serde_json::json!(on_demand::copy_master(v, index)),
            Cmd::MoveMaster { index, to } => out = serde_json::json!(on_demand::move_master(v, index, to)),
            Cmd::DeleteMaster { index } => out = serde_json::json!(on_demand::delete_master(v, index)),
            Cmd::ThemeColor { index, slot, hex } => out = serde_json::json!(on_demand::set_theme_color(v, index, &slot, &hex)),
            Cmd::ThemeFont { index, which, name } => out = serde_json::json!(on_demand::set_theme_font(v, index, &which, &name)),
            Cmd::MoveLayout { index, to } => on_demand::move_layout(v, index, to),
            Cmd::DeleteLayout { index } => out = serde_json::json!(on_demand::delete_layout(v, index)),
            Cmd::Background { indexes, fill } => on_demand::set_background(v, &indexes, &fill),
            Cmd::MasterShapes { indexes, show } => v.show_master_shapes(&indexes, show),
            Cmd::Notes { index, text } => v.set_notes(index, &text),
            Cmd::SlideSize { width, height, fill } => out = serde_json::json!(on_demand::set_size(v, width, height, fill)),
            Cmd::Footers { indexes, show } => v.set_footers(&indexes, &show),
            Cmd::FootersOnTitles { on } => v.set_title_footers(on),
            Cmd::FirstNumber { number } => v.set_first_number(number),
            Cmd::Animate { index, op } => {
                out = match on_demand::animate(v, index, &op) {
                    Ok(places) => serde_json::json!({ "places": places }),
                    Err(error) => serde_json::json!({ "error": error }),
                };
            }
            Cmd::Transition { indexes, transition } => v.set_transition(&indexes, transition),
            // Edits frame `id` with a range selected: (paragraph path, UTF-16 offset) at each
            // end, as `slideText` gives the paragraphs.
            Cmd::SelectText { id, anchor, focus } => {
                let texts = v.slide_text();
                let conv = |at| text_pos(&texts, id, at);
                out = serde_json::json!(v.select_text(id, Selection { anchor: conv(anchor), focus: conv(focus) }));
            }
            // Replaces a range of frame `id`'s text, in a group too, given as `SelectText` gives
            // it, as one undo step.
            Cmd::ReplaceText { id, anchor, focus, text } => {
                let texts = v.slide_text();
                let conv = |at| text_pos(&texts, id, at);
                out = serde_json::json!(v.replace_text(id, conv(anchor), conv(focus), &text));
            }
            Cmd::Find { query } => {
                let found = v.find(&query);
                self.matches = found.iter().map(|&(slide, frame)| (v.slide_id(slide), frame)).collect();
                self.query = query;
                out = found.iter().map(|(s, f)| serde_json::json!({ "slide": s, "id": f.map(|id| id.to_string()) })).collect();
            }
            Cmd::ReplaceMatch { index, text } => {
                // Nothing when the slide is gone, or is a new one that changed: then only another Find can tell which it is.
                let slide = |id: &Option<String>| (0..v.slides().len()).find(|&i| v.slide_id(i) == *id);
                let now = self.matches.get(index).and_then(|(id, frame)| Some((slide(id)?, *frame)));
                out = serde_json::json!(now.map_or(0, |m| v.replace(&[m], &self.query, &text)));
            }
            Cmd::ReplaceAll { text } => {
                let all = v.find(&self.query);
                out = serde_json::json!({ "matched": all.len(), "changed": v.replace(&all, &self.query, &text) });
            }
            _ => {}
        }
        Ok(out)
    }

    pub fn media(&self, id: &str) -> Option<js_sys::Uint8Array> {
        // Straight to JavaScript's memory, unless that would be a lot on the file's word alone.
        const PLENTY: usize = 64 << 20;
        let (mut out, mut at) = (None::<js_sys::Uint8Array>, 0);
        let read = self.view.read_media(id, &mut |total, bytes| {
            if total > PLENTY {
                return false;
            }
            let out = out.get_or_insert_with(|| js_sys::Uint8Array::new_with_length(total as u32));
            out.subarray(at, at + bytes.len() as u32).copy_from(bytes);
            at += bytes.len() as u32;
            true
        });
        match out {
            Some(o) if read && at == o.length() => Some(o),
            Some(o) if read => Some(o.slice(0, at)),
            Some(_) => None,
            None => self.view.media(id).map(|b| byte_array(&b)),
        }
    }

    #[wasm_bindgen(js_name = mediaType)]
    pub fn media_type(&self, id: &str) -> Option<String> {
        self.view.media_type(id)
    }
}

/// A (paragraph path, UTF-16 offset) in frame `id`'s text, as `slideText` gives it, as a position.
fn text_pos(texts: &[(u32, Path, String)], id: u32, (path, units): (Vec<u32>, u32)) -> Pos {
    let text = texts.iter().find(|(f, p, _)| *f == id && p.0 == path).map(|(_, _, t)| t.as_str()).unwrap_or("");
    Pos::new(Path(path), byte_offset(text, units))
}

office_wasm::impl_wasm_doc_common!(SlidesDoc, presence);
office_wasm::impl_wasm_past!(SlidesDoc, SlidesPast, office_slides::view::reopened::Past);

#[cfg(test)]
mod tests {
    use super::*;

    struct Entry {
        name: &'static str,
        kind: u8,
        right: u32,
        child: u32,
        data: Vec<u8>,
    }

    const NO_ENTRY: u32 = 0xFFFF_FFFF;

    fn rec(rec_type: u16, ver: u16, data: &[u8]) -> Vec<u8> {
        let mut b = ver.to_le_bytes().to_vec();
        b.extend_from_slice(&rec_type.to_le_bytes());
        b.extend_from_slice(&(data.len() as u32).to_le_bytes());
        b.extend_from_slice(data);
        b
    }

    fn slide_stream(text: &str) -> Vec<u8> {
        let mut textbox = rec(0x0F9F, 0, &0u32.to_le_bytes());
        textbox.extend(rec(0x0FA8, 0, text.as_bytes()));
        let textbox = rec(0xF00D, 0x000F, &textbox);
        rec(0x03EE, 0x000F, &textbox)
    }

    fn build_cfb(entries: &[Entry]) -> Vec<u8> {
        const END_OF_CHAIN: u32 = 0xFFFF_FFFE;
        const FAT_SECT: u32 = 0xFFFF_FFFD;
        const FREE_SECT: u32 = 0xFFFF_FFFF;
        let streams: Vec<usize> = entries.iter().enumerate().filter(|(_, e)| e.kind == 2).map(|(i, _)| i).collect();
        let sectors = 2 + streams.len();
        let mut file = vec![0u8; 512 * (1 + sectors)];
        file[0..8].copy_from_slice(&[0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1]);
        file[0x18..0x1A].copy_from_slice(&0x003Eu16.to_le_bytes());
        file[0x1A..0x1C].copy_from_slice(&3u16.to_le_bytes());
        file[0x1C..0x1E].copy_from_slice(&0xFFFEu16.to_le_bytes());
        file[0x1E..0x20].copy_from_slice(&9u16.to_le_bytes());
        file[0x20..0x22].copy_from_slice(&6u16.to_le_bytes());
        file[0x2C..0x30].copy_from_slice(&1u32.to_le_bytes());
        file[0x38..0x3C].copy_from_slice(&4096u32.to_le_bytes());
        file[0x3C..0x40].copy_from_slice(&END_OF_CHAIN.to_le_bytes());
        file[0x44..0x48].copy_from_slice(&END_OF_CHAIN.to_le_bytes());
        file[0x4C..0x50].copy_from_slice(&1u32.to_le_bytes());
        for i in 1..109 {
            file[0x4C + i * 4..0x50 + i * 4].copy_from_slice(&FREE_SECT.to_le_bytes());
        }
        let fat = 1024;
        let mut fat_entries = vec![END_OF_CHAIN, FAT_SECT];
        for (n, e) in entries.iter().enumerate() {
            let buf = &mut file[512 + n * 128..512 + (n + 1) * 128];
            for (i, unit) in e.name.encode_utf16().enumerate() {
                buf[i * 2..i * 2 + 2].copy_from_slice(&unit.to_le_bytes());
            }
            let name_size = ((e.name.encode_utf16().count() + 1) * 2) as u16;
            buf[0x40..0x42].copy_from_slice(&name_size.to_le_bytes());
            buf[0x42] = if n == 0 { 5 } else { e.kind };
            buf[0x43] = 1;
            buf[0x44..0x48].copy_from_slice(&NO_ENTRY.to_le_bytes());
            buf[0x48..0x4C].copy_from_slice(&e.right.to_le_bytes());
            buf[0x4C..0x50].copy_from_slice(&e.child.to_le_bytes());
            let (start, size) = if e.kind == 2 {
                let sector = 2 + streams.iter().position(|&s| s == n).unwrap();
                let off = 512 + sector * 512;
                file[off..off + e.data.len()].copy_from_slice(&e.data);
                fat_entries.push(END_OF_CHAIN);
                (sector as u32, e.data.len() as u32)
            } else {
                (END_OF_CHAIN, 0)
            };
            let buf = &mut file[512 + n * 128..512 + (n + 1) * 128];
            buf[0x74..0x78].copy_from_slice(&start.to_le_bytes());
            buf[0x78..0x7C].copy_from_slice(&size.to_le_bytes());
        }
        for i in 0..128 {
            let v = fat_entries.get(i).copied().unwrap_or(FREE_SECT);
            file[fat + i * 4..fat + i * 4 + 4].copy_from_slice(&v.to_le_bytes());
        }
        file
    }

    fn minimal_ppt(text: &str) -> Vec<u8> {
        build_cfb(&[
            Entry { name: "Root Entry", kind: 5, right: NO_ENTRY, child: 1, data: vec![] },
            Entry { name: "PowerPoint Document", kind: 2, right: NO_ENTRY, child: NO_ENTRY, data: slide_stream(text) },
        ])
    }

    #[test]
    fn legacy_ppt_converts_to_a_readable_pptx() {
        let ppt = minimal_ppt("Legacy slide");
        let pptx = office_ppt_wasm::convert_ppt_bytes(ppt).unwrap();
        assert!(pptx.starts_with(b"PK"));
        let mut view = open_view(std::sync::Arc::from(pptx)).unwrap();
        assert_eq!(view.slide_infos().len(), 1);
        let saved = view.save().unwrap();
        assert!(saved.starts_with(b"PK"));
        assert_eq!(SlidesView::open(&saved).unwrap().slide_infos().len(), 1);

        // One with masters, shapes, a table and notes opens, takes an edit and opens again.
        let ppt = include_bytes!("../../../tests/stress/samples/legacy-design.ppt").to_vec();
        let mut view = open_view(std::sync::Arc::from(office_ppt_wasm::convert_ppt_bytes(ppt).unwrap())).unwrap();
        assert!(view.slides()[2].frames.iter().any(|f| matches!(f.content, office_core::model::FrameContent::Table { .. })));
        view.duplicate_slides(&[1]);
        assert_eq!(SlidesView::open(&view.save().unwrap()).unwrap().slide_infos().len(), 5);
    }
}

// ---- one slide's history (office_slides::view::history) ----

/// A hash of slide `part` in a saved version's bytes (hex), equal for slides that look the same,
/// or undefined if that version hasn't got the slide.
#[wasm_bindgen(js_name = slideState)]
pub fn slide_state(bytes: &[u8], part: &str) -> Result<Option<String>, JsError> {
    Ok(office_slides::view::history::slide_state(bytes, part).map_err(err)?.map(|h| format!("{h:016x}")))
}

#[wasm_bindgen]
impl SlidesDoc {
    /// Slide `index`'s id: its part in the file, or a name for this session if it's not saved yet.
    #[wasm_bindgen(js_name = slideId)]
    pub fn slide_id(&self, index: usize) -> Option<String> {
        self.view.slide_id(index)
    }

    /// Where the slide with id `part` is now.
    #[wasm_bindgen(js_name = slideIndex)]
    pub fn slide_index(&self, part: &str) -> Option<usize> {
        self.view.slide_index(part)
    }

    /// `slideState` for the presentation as it is now.
    #[wasm_bindgen(js_name = slideHash)]
    pub fn slide_hash(&self, part: &str) -> Option<String> {
        self.view.slide_hash(part).map(|h| format!("{h:016x}"))
    }

    /// Puts slide `part` back as it is in a saved version's bytes, as one change: `"done"`,
    /// `"same"`, or why it can't (`"notInVersion"`, `"notInDocument"`, `"hasParts"`).
    #[wasm_bindgen(js_name = restoreSlide)]
    pub fn restore_slide(&mut self, bytes: &[u8], part: &str) -> String {
        use office_slides::view::history::RestoreError;
        match self.view.restore_slide(bytes, part) {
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
impl Drop for SlidesDoc {
    fn drop(&mut self) {
        on_demand::clear_math_cache();
    }
}

/// Takes the math font's bytes (`office_math`), for drawing LaTeX equations. False if they aren't
/// one, or the code for equations isn't here yet (`hasOnDemand`).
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

/// Whether the module's second file is here (`office_slides::view::on_demand`).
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
    on_demand::clear_cached_fallbacks();
}

/// Resets the per-draw fallback tracker before capturing a slide or PDF snapshot.
#[wasm_bindgen(js_name = resetDrawFallback)]
pub fn reset_draw_fallback() {
    on_demand::reset_draw_fallback();
}
