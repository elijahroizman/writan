// The PDF and picture editors' tools, gestures and typed commands. The
// document model is in picture.rs. Buttons, menus and shortcuts send a
// `PdfCmd`; mouse input on a page arrives in display points of that page.
use super::*;
use crate::annotation::{self, Existing, Grip, Kind, SignChoice, Tool};
use crate::file::PictureImage;
use crate::forms::{Field, FieldKind, Value};
use crate::image_edit::ImageEdit;
use crate::picture::{Action, Picture};
use anyhow::Result;
use gpui_component::input::{InputEvent, TextareaState};
use std::time::Duration;

/// Drawing pauses longer than this finish the drawing, as on main.
const INK_IDLE: Duration = Duration::from_millis(1200);

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub enum ImageTool {
    #[default]
    Pan,
    Highlight,
    Pen,
    Line,
    Arrow,
    Box,
    Crop,
}
impl ImageTool {
    pub const ALL: [(Self, &'static str, &'static str); 7] = [
        (
            Self::Pan,
            "Hand",
            "Move around (drag), double-click to zoom",
        ),
        (
            Self::Highlight,
            "Highlighter",
            "Highlight (hold Shift for a straight line)",
        ),
        (
            Self::Pen,
            "PenLine",
            "Draw (hold Shift for a straight line)",
        ),
        (
            Self::Line,
            "Minus",
            "Line (hold Shift to keep it level or at 45°)",
        ),
        (
            Self::Arrow,
            "MoveUpRight",
            "Arrow (hold Shift to keep it level or at 45°)",
        ),
        (Self::Box, "Square", "Box"),
        (
            Self::Crop,
            "Crop",
            "Select, to crop or copy part of the picture",
        ),
    ];
    fn marker(self) -> Option<usize> {
        match self {
            Self::Highlight => Some(0),
            Self::Pen => Some(1),
            Self::Line => Some(2),
            Self::Arrow => Some(3),
            Self::Box => Some(4),
            _ => None,
        }
    }
}

/// What a mouse drag on a page is doing.
#[derive(Clone, Debug)]
pub enum Gesture {
    Select,
    Highlight,
    Draw {
        page: usize,
        points: Vec<[f32; 2]>,
    },
    Move {
        page: usize,
        annot: Existing,
        from: [f32; 2],
        to: [f32; 2],
        resize: bool,
    },
    /// Picture tools, in the picture's pixels.
    Mark {
        tool: ImageTool,
        points: Vec<[f32; 2]>,
    },
    Pan {
        start: Point<Pixels>,
        scroll: Point<Pixels>,
    },
}

pub struct Draft {
    pub page: usize,
    pub at: [f32; 2],
    pub input: Entity<TextareaState>,
    _events: Subscription,
}
pub struct FieldEditor {
    pub page: usize,
    pub field: Field,
    pub input: Entity<InputState>,
    _events: Subscription,
}

/// Strokes that become one ink annotation once drawing pauses.
pub struct InkSession {
    pub page: usize,
    pub strokes: Vec<Vec<[f32; 2]>>,
    pub token: u64,
}

pub struct View {
    pub tool: Tool,
    pub highlight: u32,
    pub ink: u32,
    pub thickness: f32,
    pub font_size: f32,
    pub sign: Option<SignChoice>,
    pub selected: Option<(usize, Existing)>,
    pub gesture: Option<Gesture>,
    pub session: Option<InkSession>,
    pub draft: Option<Draft>,
    pub editing: Option<FieldEditor>,
    /// An open list of choices for a field.
    pub choosing: Option<(usize, Field)>,
    pub show_fields: bool,
    /// Each drawn page's place in the window this frame.
    pub bounds: Vec<(usize, Bounds<Pixels>)>,
    pub pad: Option<crate::signatures::Pad>,
    /// A signature field waiting for the signature being made.
    pub pending_field: Option<(usize, [f32; 4])>,
    // Pictures
    pub image_tool: ImageTool,
    pub colors: [u32; 5],
    /// The crop selection, in the picture's pixels.
    pub crop: Option<[f32; 4]>,
    /// None fits the picture to the window.
    pub image_zoom: Option<f32>,
    pub image_bounds: Bounds<Pixels>,
    pub image_scroll: ScrollHandle,
    /// Text read from the picture, for Find and the Recognized text panel.
    pub reading: Reading,
    /// Where an edited picture goes back to, when another document opened it.
    pub return_to: Option<ReturnTo>,
    /// Filled and total fields, for the document generation they were counted in.
    pub form_stats: Option<(u64, (usize, usize))>,
}

/// Text recognized in a picture, and what is waiting for it.
#[derive(Default)]
pub struct Reading {
    /// The picture's turns and crops when it was read, and what was read.
    pub result: Option<(String, std::sync::Arc<crate::picture_ocr::Recognized>)>,
    pub task: Option<Task<()>>,
    pub panel: bool,
    pub status: String,
    pub query: String,
    /// Find's matches: one box per line of each, in the picture's pixels.
    pub matches: Vec<Vec<[f32; 4]>>,
    pub current: usize,
    /// Counts readings, so Find knows to look again.
    pub rev: u64,
    /// Find asked for the text before it was read.
    pub wanted: bool,
}
impl Reading {
    /// The text read from the picture as it is now.
    pub fn current(&self, geometry: &str) -> Option<&crate::picture_ocr::Recognized> {
        self.result
            .as_ref()
            .filter(|(g, _)| g == geometry)
            .map(|(_, r)| &**r)
    }
}

/// Called with the edited picture's bytes and their extension.
pub type Done =
    Box<dyn FnOnce(&mut Workspace, Vec<u8>, String, &mut Window, &mut Context<Workspace>)>;
pub struct ReturnTo {
    /// The document the picture came from, for the button.
    pub label: String,
    pub done: Done,
}
impl Default for View {
    fn default() -> Self {
        Self {
            tool: Tool::Select,
            highlight: annotation::HIGHLIGHT_COLORS[0],
            ink: annotation::INK_COLORS[0],
            thickness: 2.,
            font_size: 12.,
            sign: None,
            selected: None,
            gesture: None,
            session: None,
            draft: None,
            editing: None,
            choosing: None,
            show_fields: true,
            bounds: vec![],
            pad: None,
            pending_field: None,
            image_tool: ImageTool::Pan,
            colors: [0xffd60a, 0xff3b30, 0xff3b30, 0xff3b30, 0xff3b30],
            crop: None,
            image_zoom: None,
            image_bounds: Bounds::default(),
            image_scroll: ScrollHandle::new(),
            reading: Reading::default(),
            return_to: None,
            form_stats: None,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum Zoom {
    In,
    Out,
    Actual,
    Width,
    Page,
}

/// What the annotation, form, signing and picture tools' buttons and keys
/// do. Viewing and page commands are `PageCmd` in ui/pdf_nav.rs.
#[derive(Clone, Debug, PartialEq)]
pub enum PdfCmd {
    Act(Action),
    Tool(Tool),
    HighlightColor(u32),
    InkColor(u32),
    Thickness(f32),
    FontSize(f32),
    Sign(SignChoice),
    NewSignature {
        initials: bool,
    },
    ForgetSignature(String),
    Flatten,
    NextEmpty,
    ShowFields(bool),
    Choose(usize),
    Delete,
    Escape,
    // Pictures
    ImageZoom(Zoom),
    ImageTool(ImageTool),
    MarkColor(u32),
    Crop,
    CancelCrop,
    CopyPicture,
    SaveCopy(&'static str),
    EditCopy,
    /// The Recognized text panel and what it offers.
    ShowText,
    CloseText,
    CopyText,
    CopyMarkdown,
    SaveDocx,
    SearchablePdf,
    /// Sends an edited picture back to the document it came from.
    ReturnPicture,
    /// Closes a picture from another document without changing it there.
    CancelPicture,
    /// Opens the find bar. PDF text and pictures can't be replaced.
    Find,
}
impl PdfCmd {
    /// Commands the shared menus, palette and shortcuts send by name.
    pub fn from_name(name: &str, pdf: bool) -> Option<Self> {
        if pdf && let Some(tool) = Tool::from_name(name) {
            return Some(Self::Tool(tool));
        }
        Some(match name {
            "Plus" | "Zoom in" if !pdf => Self::ImageZoom(Zoom::In),
            "Minus" | "Zoom out" if !pdf => Self::ImageZoom(Zoom::Out),
            "Fit" if !pdf => Self::ImageZoom(Zoom::Page),
            "Find" | "Replace" => Self::Find,
            "Copy" if !pdf => Self::CopyPicture,
            "Recognize text" if !pdf => Self::ShowText,
            "Save flattened copy" if pdf => Self::Flatten,
            "Delete" | "Delete annotation" if pdf => Self::Delete,
            _ => return Self::Act(Action::parse(name)?).into(),
        })
    }
}

// A LaTeX tab's preview selects text like a PDF tab.
fn picture(tabs: &mut [File], active: usize) -> Option<&mut Picture<PictureImage>> {
    crate::typeset::viewed(&mut tabs.get_mut(active)?.native()?.model)
}

/// Where a window position falls on a drawn page, in display points.
pub fn on_page(p: &Picture<PictureImage>, page: usize, pos: Point<Pixels>) -> Option<[f32; 2]> {
    let (_, b) = p.view.bounds.iter().find(|(i, _)| *i == page)?;
    let (w, h) = p.page_size(page)?;
    let at = pos - b.origin;
    Some([
        f32::from(at.x) / f32::from(b.size.width) * w,
        f32::from(at.y) / f32::from(b.size.height) * h,
    ])
}
/// The drawn page under a window position, or the nearest one above or below.
pub fn page_at(p: &Picture<PictureImage>, pos: Point<Pixels>) -> Option<usize> {
    p.view
        .bounds
        .iter()
        .min_by(|a, b| {
            let d = |r: &Bounds<Pixels>| {
                let y = f32::from(pos.y);
                let (t, bot) = (f32::from(r.top()), f32::from(r.bottom()));
                if y < t {
                    t - y
                } else if y > bot {
                    y - bot
                } else {
                    0.
                }
            };
            d(&a.1).total_cmp(&d(&b.1))
        })
        .map(|(i, _)| *i)
}

/// Puts a picture in the middle of the current page, half its size at most,
/// and selects it, as main's Image tool does.
pub fn place_image(p: &mut Picture<PictureImage>, bytes: &[u8]) -> Result<()> {
    let picture = std::sync::Arc::new(annotation::Picture::decode(bytes)?);
    let page = p.page;
    let (pw, ph) = p
        .page_size(page)
        .ok_or_else(|| anyhow::anyhow!("Missing PDF page"))?;
    let (iw, ih) = (picture.width as f32 * 0.75, picture.height as f32 * 0.75);
    let scale = (pw * 0.5 / iw).min(ph * 0.5 / ih).min(1.);
    let (w, h) = (iw * scale, ih * scale);
    let rect = [(pw - w) / 2., (ph - h) / 2., (pw + w) / 2., (ph + h) / 2.];
    p.annotate(page, Kind::Picture { rect, picture })?;
    p.view.tool = Tool::Select;
    select_last(p, page);
    Ok(())
}
// Select the annotation just added to a page, so it can be moved.
fn select_last(p: &mut Picture<PictureImage>, page: usize) {
    p.view.selected = p.annotations(page).last().cloned().map(|a| (page, a));
}

impl Picture<PictureImage> {
    /// Turns the strokes drawn so far into one ink annotation.
    pub fn flush_ink(&mut self) -> Result<()> {
        let Some(session) = self.view.session.take() else {
            return Ok(());
        };
        if session.strokes.is_empty() {
            return Ok(());
        }
        let kind = Kind::Ink {
            strokes: session.strokes,
            color: self.view.ink,
            width: self.view.thickness,
        };
        self.annotate(session.page, kind)
    }
    /// Finishes the text box being typed, if any.
    pub fn flush_draft(&mut self, cx: &App) -> Result<()> {
        let Some(draft) = self.view.draft.take() else {
            return Ok(());
        };
        let text = draft.input.read(cx).value().trim_end().to_string();
        if text.trim().is_empty() {
            return Ok(());
        }
        let size = self.view.font_size;
        let lines = text.lines().count().max(1) as f32;
        let width = text
            .lines()
            .map(|l| crate::forms::helvetica_width(l, size))
            .fold(0., f32::max)
            + 6.;
        let height = size * 1.2 * lines + 4.;
        let (pw, ph) = self.page_size(draft.page).unwrap_or((612., 792.));
        let left = draft.at[0].clamp(0., (pw - width).max(0.));
        let top = (draft.at[1] - size * 0.6).clamp(0., (ph - height).max(0.));
        self.annotate(
            draft.page,
            Kind::Text {
                text,
                rect: [left, top, left + width, top + height],
                size,
                color: self.view.ink,
            },
        )
    }
    /// Commits the field being typed in, if its value changed.
    pub fn flush_field(&mut self, cx: &App) -> Result<()> {
        let Some(editor) = self.view.editing.take() else {
            return Ok(());
        };
        let mut value = editor.input.read(cx).value().to_string();
        // Like a browser's maxlength: what doesn't fit is left out.
        if let Some(max) = editor.field.max_len {
            value = value.chars().take(max).collect();
        }
        if value == editor.field.value {
            return Ok(());
        }
        self.fill(
            editor.page,
            crate::forms::Edit {
                widget: editor.field.id,
                value: Value::Text(value),
            },
        )
    }
    /// Whether a form field or text box is being typed in. Autosave and
    /// recovery copies wait, or save `bytes` without it, since `flush` would
    /// close it. Ink strokes can still be committed with `flush_ink`.
    // Autosave and recovery (package C's autosave.rs and recovery.rs) call this.
    #[allow(dead_code)]
    pub fn typing(&self) -> bool {
        self.view.editing.is_some() || self.view.draft.is_some()
    }
    /// Everything in progress, before a save or a tool change.
    pub fn flush(&mut self, cx: &App) -> Result<()> {
        self.flush_ink()?;
        self.flush_draft(cx)?;
        self.flush_field(cx)
    }
    /// How many fields are filled, out of how many. Radio buttons in a
    /// group count once, and signature fields don't count, as on main.
    pub fn form_stats(&mut self) -> (usize, usize) {
        // Counted once per edit: a long form would read every page's fields
        // on every frame otherwise.
        if let Some((generation, stats)) = self.view.form_stats
            && generation == self.generation
        {
            return stats;
        }
        let stats = self.count_fields();
        self.view.form_stats = Some((self.generation, stats));
        stats
    }
    fn count_fields(&mut self) -> (usize, usize) {
        let mut groups = std::collections::HashMap::new();
        for (_, field) in self.all_fields() {
            if field.kind == FieldKind::Signature {
                continue;
            }
            *groups.entry(field.group()).or_insert(false) |= field.filled();
        }
        (groups.values().filter(|f| **f).count(), groups.len())
    }
    /// Places what the Sign tool has picked at a point or into a field.
    pub fn sign_at(
        &mut self,
        page: usize,
        at: [f32; 2],
        field: Option<[f32; 4]>,
        choice: &SignChoice,
    ) -> Result<()> {
        let (pw, ph) = self
            .page_size(page)
            .ok_or_else(|| anyhow::anyhow!("Missing PDF page"))?;
        // w × h with its left edge and middle at the point, or centred in a field.
        let place = |w: f32, h: f32| -> [f32; 4] {
            if let Some([l, t, r, b]) = field {
                let scale = ((r - l) * 0.94 / w).min((b - t) * 0.86 / h);
                let (w, h) = (w * scale, h * scale);
                let (x, y) = (l + (r - l - w) / 2., t + (b - t - h) / 2.);
                return [x, y, x + w, y + h];
            }
            let x = at[0].clamp(0., (pw - w).max(0.));
            let y = (at[1] - h / 2.).clamp(0., (ph - h).max(0.));
            [x, y, x + w, y + h]
        };
        match choice {
            SignChoice::Date => {
                let text = crate::signatures::today();
                let size = match field {
                    Some([_, t, _, b]) => (self.view.font_size).min((b - t) * 0.6).max(6.),
                    None => self.view.font_size,
                };
                let (w, h) = (
                    crate::forms::helvetica_width(&text, size) + 6.,
                    size * 1.2 + 4.,
                );
                let rect = match field {
                    Some([l, t, _, b]) => [
                        l + 2.,
                        t + (b - t - h) / 2.,
                        l + 2. + w,
                        t + (b - t + h) / 2.,
                    ],
                    None => place(w, h),
                };
                self.annotate(
                    page,
                    Kind::Text {
                        text,
                        rect,
                        size,
                        color: self.view.ink,
                    },
                )?;
            }
            SignChoice::Check | SignChoice::Cross => {
                let rect = place(annotation::MARK_SIZE, annotation::MARK_SIZE);
                self.annotate(
                    page,
                    Kind::Mark {
                        rect,
                        check: *choice == SignChoice::Check,
                        color: self.view.ink,
                    },
                )?;
            }
            SignChoice::Saved(id) => {
                let saved = crate::signatures::load(id)?;
                let width = if saved.initials {
                    annotation::INITIALS_WIDTH
                } else {
                    annotation::SIGNATURE_WIDTH
                };
                let height = width * saved.height as f32 / saved.width.max(1) as f32;
                let picture = std::sync::Arc::new(annotation::Picture::decode(&saved.png)?);
                self.annotate(
                    page,
                    Kind::Picture {
                        rect: place(width, height),
                        picture,
                    },
                )?;
            }
        }
        self.view.tool = Tool::Select;
        select_last(self, page);
        Ok(())
    }
}

impl Workspace {
    /// Runs a named command on a picture or PDF tab. Returns false when the
    /// name means nothing here, so the shared handlers can try it.
    pub fn picture_named(&mut self, name: &str, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(p) = picture(&mut self.tabs, self.active) else {
            return false;
        };
        let pdf = p.pdf();
        match PdfCmd::from_name(name, pdf) {
            Some(cmd) => {
                self.pdf_cmd(cmd, w, cx);
                true
            }
            None => false,
        }
    }

    pub fn pdf_cmd(&mut self, cmd: PdfCmd, w: &mut Window, cx: &mut Context<Self>) {
        if self.busy {
            return;
        }
        self.menu.clear();
        if let Err(e) = self.run_pdf_cmd(cmd, w, cx) {
            self.status = e.to_string();
        }
        self.redraw(w, cx)
    }

    fn run_pdf_cmd(&mut self, cmd: PdfCmd, w: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        let index = self.active;
        let Some(n) = self.tabs.get_mut(index).and_then(File::native) else {
            return Ok(());
        };
        let Model::Picture(p) = &mut n.model else {
            return Ok(());
        };
        let pdf = p.pdf();
        if !matches!(cmd, PdfCmd::Choose(_)) {
            p.view.choosing = None;
        }
        match cmd {
            PdfCmd::Act(action) => {
                p.flush(cx)?;
                p.view.selected = None;
                if !pdf {
                    p.view.crop = None;
                }
                p.act(action)?;
            }
            PdfCmd::Tool(tool) => {
                p.flush(cx)?;
                p.view.selected = None;
                p.view.gesture = None;
                // Picking Highlight with text already selected highlights it.
                if tool == Tool::Highlight && p.selection.is_some_and(|s| !s.is_empty()) {
                    highlight_selection(p)?;
                } else if tool != Tool::Select {
                    p.selection = None;
                }
                if tool == Tool::Image {
                    p.view.tool = Tool::Select;
                    return self.pick_image(w, cx);
                }
                if tool == Tool::Sign && p.view.sign.is_none() {
                    // Nothing picked yet: the newest signature, or make one.
                    match crate::signatures::list().into_iter().find(|s| !s.initials) {
                        Some(s) => p.view.sign = Some(SignChoice::Saved(s.id)),
                        None => {
                            p.view.pad = Some(crate::signatures::Pad::new(false, w, cx));
                            return Ok(());
                        }
                    }
                }
                p.view.tool = if p.view.tool == tool && tool == Tool::Sign {
                    Tool::Select
                } else {
                    tool
                };
            }
            PdfCmd::HighlightColor(c) => p.view.highlight = c,
            PdfCmd::InkColor(c) => p.view.ink = c,
            PdfCmd::Thickness(t) => p.view.thickness = t.clamp(1., 20.),
            PdfCmd::FontSize(s) => p.view.font_size = s.clamp(6., 72.),
            PdfCmd::Sign(choice) => {
                p.flush(cx)?;
                p.view.sign = Some(choice);
                p.view.tool = Tool::Sign;
                p.selection = None;
            }
            PdfCmd::NewSignature { initials } => {
                p.view.pad = Some(crate::signatures::Pad::new(initials, w, cx));
            }
            PdfCmd::ForgetSignature(id) => {
                crate::signatures::forget(&id)?;
                if p.view.sign == Some(SignChoice::Saved(id)) {
                    p.view.sign = None;
                    if p.view.tool == Tool::Sign {
                        p.view.tool = Tool::Select;
                    }
                }
            }
            PdfCmd::Flatten => {
                p.flush(cx)?;
                let title = n.name.trim_end_matches(".pdf").to_string();
                let data = match &n.model {
                    Model::Picture(p) => p.flattened()?,
                    _ => return Ok(()),
                };
                return self.save_copy_as(format!("{title} (flattened).pdf"), data, w, cx);
            }
            PdfCmd::NextEmpty => {
                p.flush(cx)?;
                p.view.tool = Tool::Select;
                let current = p.view.editing.as_ref().map(|e| e.field.id);
                let fields = p.all_fields();
                let start = p.page;
                let target = fields
                    .iter()
                    .filter(|(_, f)| !f.filled() && f.kind != FieldKind::Signature)
                    .filter(|(_, f)| Some(f.id) != current)
                    .min_by_key(|(page, _)| (*page + p.count - start) % p.count)
                    .cloned();
                let Some((page, field)) = target else {
                    self.status = "Every field is filled".into();
                    return Ok(());
                };
                p.go(page)?;
                if let Some(pages) = &mut n.pages {
                    pages.reveal(page, field.rect[1]);
                }
                return self.open_field(page, field, w, cx);
            }
            PdfCmd::ShowFields(on) => p.view.show_fields = on,
            PdfCmd::Choose(i) => {
                if let Some((page, field)) = p.view.choosing.take() {
                    p.fill(
                        page,
                        crate::forms::Edit {
                            widget: field.id,
                            value: Value::Choice(i),
                        },
                    )?;
                }
            }
            PdfCmd::ImageZoom(z) => {
                let fit = p.view.image_zoom.is_none();
                let scale = p.view.image_zoom.unwrap_or_else(|| Self::image_scale(p));
                p.view.image_zoom = match z {
                    Zoom::In => Some((scale * 1.25).min(16.)),
                    Zoom::Out => Some((scale * 0.8).max(0.02)),
                    Zoom::Actual if fit => Some(1.),
                    Zoom::Actual | Zoom::Width | Zoom::Page => None,
                };
            }
            PdfCmd::Delete => {
                if let Some((page, annot)) = p.view.selected.take() {
                    p.unannotate(page, annot.target)?;
                }
            }
            PdfCmd::Escape => {
                self.focus.focus(w, cx);
                if p.view.pad.is_some() {
                    p.view.pad = None;
                } else if p.view.draft.is_some() {
                    p.flush_draft(cx)?;
                } else if p.view.editing.is_some() {
                    p.view.editing = None;
                } else if p.view.selected.is_some() {
                    p.view.selected = None;
                } else if p.view.crop.is_some() {
                    p.view.crop = None;
                } else if pdf && p.view.tool != Tool::Select {
                    p.flush_ink()?;
                    p.view.tool = Tool::Select;
                } else if !pdf && p.view.image_tool != ImageTool::Pan {
                    p.view.image_tool = ImageTool::Pan;
                } else {
                    p.selection = None;
                }
            }
            PdfCmd::ImageTool(tool) => {
                p.view.image_tool = tool;
                if tool != ImageTool::Crop {
                    p.view.crop = None;
                }
            }
            PdfCmd::MarkColor(c) => {
                if let Some(i) = p.view.image_tool.marker() {
                    p.view.colors[i] = c;
                }
            }
            PdfCmd::Crop => {
                if let Some(rect) = p.view.crop.take() {
                    let (w, h) = p.dimensions;
                    let x = rect[0].round().clamp(0., w as f32) as u32;
                    let y = rect[1].round().clamp(0., h as f32) as u32;
                    let r = rect[2].round().clamp(0., w as f32) as u32;
                    let b = rect[3].round().clamp(0., h as f32) as u32;
                    if r > x + 1 && b > y + 1 {
                        p.edit_picture(ImageEdit::Crop([x, y, r - x, b - y]))?;
                        p.view.image_tool = ImageTool::Pan;
                    }
                }
            }
            PdfCmd::CancelCrop => p.view.crop = None,
            PdfCmd::CopyPicture => return self.copy_picture(cx),
            PdfCmd::SaveCopy(ext) => {
                let image = p.raster()?.into_rgba8();
                let format = if ext == "jpg" {
                    image::ImageFormat::Jpeg
                } else {
                    image::ImageFormat::Png
                };
                let data = crate::image_edit::encode(&image, format)?;
                let stem = std::path::Path::new(&n.name)
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                return self.save_copy_as(format!("{stem}.{ext}"), data, w, cx);
            }
            PdfCmd::ShowText => {
                p.view.reading.panel = true;
                return self.read_picture(w, cx);
            }
            PdfCmd::CloseText => {
                p.view.reading.panel = false;
                p.view.reading.task = None;
            }
            PdfCmd::CopyText | PdfCmd::CopyMarkdown => {
                let geometry = p.geometry();
                let read = p
                    .view
                    .reading
                    .current(&geometry)
                    .ok_or_else(|| anyhow::anyhow!("Recognize the text first"))?;
                let text = if cmd == PdfCmd::CopyText {
                    read.text()
                } else {
                    read.markdown()
                };
                cx.write_to_clipboard(ClipboardItem::new_string(text));
                p.view.reading.status = "Done.".into();
            }
            PdfCmd::SaveDocx | PdfCmd::SearchablePdf => {
                let geometry = p.geometry();
                let read = p
                    .view
                    .reading
                    .current(&geometry)
                    .cloned()
                    .ok_or_else(|| anyhow::anyhow!("Recognize the text first"))?;
                let stem = std::path::Path::new(&n.name)
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let (name, data) = if cmd == PdfCmd::SaveDocx {
                    (format!("{stem}.docx"), read.docx()?)
                } else {
                    let image = p.raster()?.into_rgba8();
                    (format!("{stem} (OCR).pdf"), read.searchable_pdf(&image)?)
                };
                return self.save_copy_as(name, data, w, cx);
            }
            PdfCmd::Find => {
                p.flush(cx)?;
                self.open_find(false, w, cx);
            }
            PdfCmd::ReturnPicture => return self.return_picture(true, w, cx),
            PdfCmd::CancelPicture => return self.return_picture(false, w, cx),
            PdfCmd::EditCopy => {
                let image = p.raster()?.into_rgba8();
                // A photo's copy is a JPEG, unless it has see-through parts.
                let photo = matches!(p.format(), "heic" | "heif" | "webp" | "avif");
                let ext = if photo && crate::image_edit::opaque(&image) {
                    "jpg"
                } else {
                    "png"
                };
                let format =
                    image::ImageFormat::from_extension(ext).unwrap_or(image::ImageFormat::Png);
                let data = crate::image_edit::encode(&image, format)?;
                let stem = std::path::Path::new(&n.name)
                    .file_stem()
                    .unwrap_or_default()
                    .to_string_lossy()
                    .into_owned();
                let mut file =
                    File::from_bytes(None, &format!("{stem}.{ext}"), Some(data.into()), w, cx)?;
                file.require_save_as();
                self.show(file, w, cx);
            }
        }
        Ok(())
    }

    pub(crate) fn save_copy_as(
        &mut self,
        name: String,
        data: Vec<u8>,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let dir = self
            .tabs
            .get(self.active)
            .and_then(File::path)
            .and_then(|p| p.parent().map(|d| d.to_path_buf()))
            .or_else(std::env::home_dir)
            .unwrap_or_default();
        let prompt = cx.prompt_for_new_path(&dir, Some(&name));
        self.busy = true;
        cx.spawn_in(w, async move |this, cx| {
            let answer = prompt.await;
            let _ = this.update(cx, |a, cx| {
                a.busy = false;
                if let Ok(Ok(Some(path))) = answer {
                    a.status = match document::write_new(&path, &data) {
                        Ok(()) => format!("Saved {}", path.display()),
                        Err(e) => e.to_string(),
                    };
                }
                cx.notify()
            });
        })
        .detach();
        Ok(())
    }

    pub(crate) fn pick_files(
        &mut self,
        w: &mut Window,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, Vec<std::path::PathBuf>, &mut Window, &mut Context<Self>) + 'static,
    ) -> Result<()> {
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        self.busy = true;
        cx.spawn_in(w, async move |this, cx| {
            let result = pick.await;
            let _ = this.update_in(cx, |a, w, cx| {
                a.busy = false;
                if let Ok(Ok(Some(paths))) = result {
                    then(a, paths, w, cx);
                }
                a.redraw(w, cx)
            });
        })
        .detach();
        Ok(())
    }
    fn pick_image(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        self.pick_files(w, cx, |a, paths, _, _| {
            let Some(path) = paths.first() else { return };
            let result = std::fs::read(path)
                .map_err(anyhow::Error::from)
                .and_then(|bytes| {
                    let p = picture(&mut a.tabs, a.active)
                        .ok_or_else(|| anyhow::anyhow!("Open a PDF"))?;
                    place_image(p, &bytes)
                });
            if let Err(e) = result {
                a.status = format!("Couldn't add that image. {e}");
            }
        })
    }
    /// Opens picture bytes from another document, such as a Word picture,
    /// in an image tab. When the user clicks Done, `done` gets the picture
    /// with its edits, in the same format when Writan can write it and as a
    /// PNG otherwise, with the extension it is in. The tab then closes.
    /// Cancel closes the tab without calling `done`. Word and Slides
    /// pictures open through `word_picture.rs` instead, where Save puts the
    /// picture back, as on main.
    pub fn edit_picture_bytes(
        &mut self,
        name: &str,
        bytes: Vec<u8>,
        from: &str,
        done: Done,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let mut file = File::from_bytes(None, name, Some(bytes.into()), w, cx)?;
        match &mut file {
            File::Other(n) if matches!(&n.model, Model::Picture(p) if !p.pdf()) => {
                if let Model::Picture(p) = &mut n.model {
                    p.view.return_to = Some(ReturnTo {
                        label: from.to_string(),
                        done,
                    });
                }
            }
            _ => anyhow::bail!("Choose a picture"),
        }
        file.require_save_as();
        self.show(file, w, cx);
        Ok(())
    }
    fn return_picture(&mut self, send: bool, w: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        let index = self.active;
        let Some(n) = self.tabs.get_mut(index).and_then(File::native) else {
            return Ok(());
        };
        let ext = file::extension(&n.name);
        let Model::Picture(p) = &mut n.model else {
            return Ok(());
        };
        let Some(back) = p.view.return_to.take() else {
            return Ok(());
        };
        let picture = if !send {
            None
        } else if !p.can_undo() || crate::picture::writable(&ext) {
            Some((p.bytes(&ext)?, ext))
        } else {
            let image = p.raster()?.into_rgba8();
            Some((
                crate::image_edit::encode(&image, image::ImageFormat::Png)?,
                "png".into(),
            ))
        };
        let _ = self.tabs[index].clear_snapshot();
        self.tabs.remove(index);
        self.activate(index.saturating_sub(1).min(self.tabs.len()), w, cx);
        if let Some((bytes, ext)) = picture {
            (back.done)(self, bytes, ext, w, cx);
        }
        Ok(())
    }
    /// Reads the text in the picture in the background, once for its turns
    /// and crops, as main does for Find and Recognize text.
    pub fn read_picture(&mut self, w: &mut Window, cx: &mut Context<Self>) -> Result<()> {
        let p = picture(&mut self.tabs, self.active)
            .ok_or_else(|| anyhow::anyhow!("Open a picture"))?;
        let geometry = p.geometry();
        if p.view.reading.current(&geometry).is_some() {
            p.view.reading.status = String::new();
            return Ok(());
        }
        if p.view.reading.task.is_some() {
            return Ok(());
        }
        let image = p.plain_picture()?;
        p.view.reading.status = "Reading the text…".into();
        let work = cx
            .background_executor()
            .spawn(async move { crate::picture_ocr::recognize(&image) });
        let id = p.generation;
        let task = cx.spawn_in(w, async move |this, cx| {
            let result = work.await;
            let _ = this.update_in(cx, |a, w, cx| {
                for tab in &mut a.tabs {
                    let Some(n) = tab.native() else { continue };
                    let Model::Picture(p) = &mut n.model else {
                        continue;
                    };
                    if p.view.reading.task.is_none() || p.geometry() != geometry {
                        continue;
                    }
                    let _ = id;
                    p.view.reading.task = None;
                    p.view.reading.wanted = false;
                    match &result {
                        Ok(read) => {
                            p.view.reading.status = if read.words.is_empty() {
                                "No text was found in this picture.".into()
                            } else {
                                String::new()
                            };
                            p.view.reading.result =
                                Some((geometry.clone(), std::sync::Arc::new(read.clone())));
                            p.view.reading.rev += 1;
                            let query = p.view.reading.query.clone();
                            p.view.reading.matches = read.find(&query);
                        }
                        Err(e) => p.view.reading.status = e.to_string(),
                    }
                }
                a.refresh_native_find(cx);
                a.redraw(w, cx)
            });
        });
        if let Some(p) = picture(&mut self.tabs, self.active) {
            p.view.reading.task = Some(task);
        }
        Ok(())
    }
    fn copy_picture(&mut self, cx: &mut Context<Self>) -> Result<()> {
        let p = picture(&mut self.tabs, self.active)
            .ok_or_else(|| anyhow::anyhow!("Open a picture"))?;
        let mut image = p.raster()?.into_rgba8();
        let selection = p.view.crop;
        if let Some([l, t, r, b]) = selection {
            let (x, y) = (l.max(0.) as u32, t.max(0.) as u32);
            let (w, h) = (
                (r.min(image.width() as f32) as u32).saturating_sub(x),
                (b.min(image.height() as f32) as u32).saturating_sub(y),
            );
            if w > 0 && h > 0 {
                image = image::imageops::crop_imm(&image, x, y, w, h).to_image();
            }
        }
        let png = crate::image_edit::encode(&image, image::ImageFormat::Png)?;
        cx.write_to_clipboard(ClipboardItem::new_image(&Image::from_bytes(
            ImageFormat::Png,
            png,
        )));
        self.status = if selection.is_some() {
            "Copied the selection".into()
        } else {
            "Copied the picture".into()
        };
        Ok(())
    }

    // Mouse input on PDF pages.

    pub fn pdf_press(
        &mut self,
        page: usize,
        pos: Point<Pixels>,
        clicks: usize,
        shift: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Err(e) = self.pdf_press_inner(page, pos, clicks, shift, w, cx) {
            self.status = e.to_string();
        }
        self.redraw(w, cx);
    }
    fn pdf_press_inner(
        &mut self,
        page: usize,
        pos: Point<Pixels>,
        clicks: usize,
        shift: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        self.menu.clear();
        // Keys go to the page again, not to a field or pad that has closed.
        self.focus.focus(w, cx);
        let Some(p) = picture(&mut self.tabs, self.active) else {
            return Ok(());
        };
        let Some(at) = on_page(p, page, pos) else {
            return Ok(());
        };
        p.view.choosing = None;
        // Typing elsewhere finishes what was being typed.
        p.flush_field(cx)?;
        if p.view.draft.is_some() {
            p.flush_draft(cx)?;
            if p.view.tool == Tool::Text {
                return Ok(());
            }
        }
        if page != p.page {
            p.go(page)?;
        }
        match p.view.tool {
            Tool::Select | Tool::Highlight => {
                if p.view.tool == Tool::Select {
                    // The selected annotation: its corner resizes, its body moves.
                    if let Some((sel_page, annot)) = p.view.selected.clone()
                        && sel_page == page
                    {
                        let [_, _, r, b] = annot.rect;
                        let handle = 8. / unit(p, page);
                        if let Grip::Movable { resizable, .. } = annot.grip {
                            if resizable
                                && (at[0] - r).abs() <= handle
                                && (at[1] - b).abs() <= handle
                            {
                                p.view.gesture = Some(Gesture::Move {
                                    page,
                                    annot,
                                    from: at,
                                    to: at,
                                    resize: true,
                                });
                                return Ok(());
                            }
                            if annot.hit(at) {
                                p.view.gesture = Some(Gesture::Move {
                                    page,
                                    annot,
                                    from: at,
                                    to: at,
                                    resize: false,
                                });
                                return Ok(());
                            }
                        }
                    }
                }
                // Form fields and links respond to both tools.
                let fields = p.fields(page);
                let annots = p.annotations(page);
                if let Some(field) = fields.iter().rev().find(|f| {
                    let [l, t, r, b] = f.rect;
                    // A signed signature field lets clicks through to the
                    // signature, as on main.
                    let signed = f.kind == FieldKind::Signature
                        && annots.iter().any(|a| {
                            matches!(a.grip, Grip::Movable { .. }) && covers(a.rect, f.rect)
                        });
                    !signed && at[0] >= l && at[0] <= r && at[1] >= t && at[1] <= b
                }) {
                    let field = field.clone();
                    return self.press_field(page, field, w, cx);
                }
                let Some(p) = picture(&mut self.tabs, self.active) else {
                    return Ok(());
                };
                if p.view.tool == Tool::Select && clicks == 1 && !shift {
                    let annots = p.annotations(page);
                    if let Some(hit) = annots.iter().rev().find(|a| a.hit(at)) {
                        p.selection = None;
                        p.view.selected = Some((page, hit.clone()));
                        if matches!(hit.grip, Grip::Movable { .. }) {
                            p.view.gesture = Some(Gesture::Move {
                                page,
                                annot: hit.clone(),
                                from: at,
                                to: at,
                                resize: false,
                            });
                        }
                        return Ok(());
                    }
                }
                p.view.selected = None;
                p.select_at(page, at, clicks, shift);
                p.view.gesture = Some(if p.view.tool == Tool::Highlight {
                    Gesture::Highlight
                } else {
                    Gesture::Select
                });
            }
            Tool::Draw => {
                if p.view.session.as_ref().is_some_and(|s| s.page != page) {
                    p.flush_ink()?;
                }
                p.view.gesture = Some(Gesture::Draw {
                    page,
                    points: vec![at],
                });
            }
            Tool::Text => {
                let input = cx.new(|cx| TextareaState::new(w, cx));
                input.focus_handle(cx).focus(w, cx);
                let events = cx.subscribe_in(&input, w, |a, _, e: &InputEvent, w, cx| {
                    if matches!(
                        e,
                        InputEvent::Blur
                            | InputEvent::PressEnter {
                                secondary: true,
                                ..
                            }
                    ) {
                        a.finish_draft(w, cx);
                    }
                });
                let Some(p) = picture(&mut self.tabs, self.active) else {
                    return Ok(());
                };
                p.view.draft = Some(Draft {
                    page,
                    at,
                    input,
                    _events: events,
                });
            }
            Tool::Sign => {
                let Some(choice) = p.view.sign.clone() else {
                    p.view.pad = Some(crate::signatures::Pad::new(false, w, cx));
                    return Ok(());
                };
                p.sign_at(page, at, None, &choice)?;
            }
            Tool::Image => {}
        }
        Ok(())
    }

    fn finish_draft(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        if let Some(p) = picture(&mut self.tabs, self.active)
            && let Err(e) = p.flush_draft(cx)
        {
            self.status = e.to_string();
        }
        self.focus_editor(w, cx);
        self.redraw(w, cx);
    }

    fn press_field(
        &mut self,
        page: usize,
        field: Field,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        let Some(p) = picture(&mut self.tabs, self.active) else {
            return Ok(());
        };
        p.selection = None;
        p.view.selected = None;
        match field.kind {
            FieldKind::Check | FieldKind::Radio => {
                let on = field.kind == FieldKind::Radio || !field.checked;
                p.fill(
                    page,
                    crate::forms::Edit {
                        widget: field.id,
                        value: Value::Checked(on),
                    },
                )?;
            }
            FieldKind::Combo { editable: false } | FieldKind::List => {
                p.view.choosing = Some((page, field));
            }
            FieldKind::Signature => {
                // Sign with the picked signature, or the newest one, or make one.
                let pick = match &p.view.sign {
                    Some(SignChoice::Saved(id)) => Some(id.clone()),
                    _ => crate::signatures::list()
                        .into_iter()
                        .find(|s| !s.initials)
                        .map(|s| s.id),
                };
                match pick {
                    Some(id) => {
                        let rect = field.rect;
                        p.sign_at(page, [rect[0], rect[1]], Some(rect), &SignChoice::Saved(id))?;
                    }
                    None => {
                        p.view.pending_field = Some((page, field.rect));
                        p.view.pad = Some(crate::signatures::Pad::new(false, w, cx));
                    }
                }
            }
            FieldKind::Text { .. } | FieldKind::Combo { editable: true } => {
                return self.open_field(page, field, w, cx);
            }
        }
        Ok(())
    }

    fn open_field(
        &mut self,
        page: usize,
        field: Field,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) -> Result<()> {
        if !matches!(
            field.kind,
            FieldKind::Text { .. } | FieldKind::Combo { editable: true }
        ) {
            if let Some(p) = picture(&mut self.tabs, self.active) {
                p.view.choosing = matches!(field.kind, FieldKind::Combo { .. } | FieldKind::List)
                    .then_some((page, field));
            }
            return Ok(());
        }
        let password = matches!(field.kind, FieldKind::Text { password: true, .. });
        let label = field.label.clone();
        let value = field.value.clone();
        let input = cx.new(|cx| {
            InputState::new(w, cx)
                .masked(password)
                .placeholder(label)
                .default_value(value)
        });
        input.focus_handle(cx).focus(w, cx);
        input.update(cx, |s, cx| s.select_all(w, cx));
        let events = cx.subscribe_in(&input, w, |a, _, e: &InputEvent, w, cx| match e {
            InputEvent::PressEnter { .. } => {
                if let Some(p) = picture(&mut a.tabs, a.active)
                    && let Err(e) = p.flush_field(cx)
                {
                    a.status = e.to_string();
                }
                a.focus_editor(w, cx);
                a.redraw(w, cx)
            }
            InputEvent::Blur => {
                if let Some(p) = picture(&mut a.tabs, a.active)
                    && let Err(e) = p.flush_field(cx)
                {
                    a.status = e.to_string();
                }
                a.redraw(w, cx)
            }
            _ => {}
        });
        if let Some(p) = picture(&mut self.tabs, self.active) {
            p.view.editing = Some(FieldEditor {
                page,
                field,
                input,
                _events: events,
            });
        }
        Ok(())
    }

    pub fn pdf_drag(
        &mut self,
        pos: Point<Pixels>,
        shift: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = picture(&mut self.tabs, self.active) else {
            return;
        };
        let Some(gesture) = p.view.gesture.take() else {
            return;
        };
        let gesture = match gesture {
            Gesture::Select | Gesture::Highlight => {
                if let Some(page) = page_at(p, pos)
                    && let Some(at) = on_page(p, page, pos)
                {
                    p.select_at(page, at, 1, true);
                }
                gesture
            }
            Gesture::Draw { page, mut points } => {
                if let Some(at) = on_page(p, page, pos) {
                    let (pw, ph) = p.page_size(page).unwrap_or((1e4, 1e4));
                    let at = [at[0].clamp(0., pw), at[1].clamp(0., ph)];
                    if shift && !points.is_empty() {
                        points.truncate(1);
                    }
                    if points.last() != Some(&at) {
                        points.push(at)
                    }
                }
                Gesture::Draw { page, points }
            }
            Gesture::Move {
                page,
                annot,
                from,
                resize,
                ..
            } => {
                let to = on_page(p, page, pos).unwrap_or(from);
                Gesture::Move {
                    page,
                    annot,
                    from,
                    to,
                    resize,
                }
            }
            other => other,
        };
        p.view.gesture = Some(gesture);
        self.redraw(w, cx)
    }

    /// The live box of an annotation being moved or resized.
    pub fn dragged_rect(p: &Picture<PictureImage>) -> Option<(usize, [f32; 4])> {
        let Some(Gesture::Move {
            page,
            annot,
            from,
            to,
            resize,
        }) = &p.view.gesture
        else {
            return None;
        };
        let size = p.page_size(*page)?;
        let (dx, dy) = (to[0] - from[0], to[1] - from[1]);
        let rect = if *resize {
            let keep = matches!(
                annot.grip,
                Grip::Movable {
                    keep_ratio: true,
                    ..
                }
            );
            annotation::resize(annot.rect, size, dx, dy, keep)?
        } else {
            annotation::moved(annot.rect, size, dx, dy)
        };
        Some((*page, rect))
    }

    pub fn pdf_release(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(p) = picture(&mut self.tabs, self.active) else {
            return false;
        };
        let dragged = Self::dragged_rect(p);
        let Some(gesture) = p.view.gesture.take() else {
            return false;
        };
        let result: Result<()> = (|| {
            match gesture {
                Gesture::Select => {
                    if p.selection.is_some_and(|s| s.is_empty()) {
                        p.selection = None;
                    }
                }
                Gesture::Highlight => highlight_selection(p)?,
                Gesture::Draw { page, points } => {
                    let session = p.view.session.get_or_insert(crate::pdf_view::InkSession {
                        page,
                        strokes: vec![],
                        token: 0,
                    });
                    let mut points = points;
                    if points.len() == 1 {
                        points.push([points[0][0] + 0.01, points[0][1]]);
                    }
                    session.strokes.push(points);
                    session.token += 1;
                    let token = session.token;
                    let timer = cx.background_executor().timer(INK_IDLE);
                    cx.spawn_in(w, async move |this, cx| {
                        timer.await;
                        let _ = this.update_in(cx, |a, w, cx| {
                            for tab in &mut a.tabs {
                                if let Some(n) = tab.native()
                                    && let Model::Picture(p) = &mut n.model
                                    && p.view.session.as_ref().is_some_and(|s| s.token == token)
                                    && p.view.gesture.is_none()
                                    && let Err(e) = p.flush_ink()
                                {
                                    a.status = e.to_string();
                                }
                            }
                            a.redraw(w, cx)
                        });
                    })
                    .detach();
                }
                Gesture::Move { page, annot, .. } => {
                    if let Some((_, to)) = dragged
                        && to != annot.rect
                    {
                        p.transform(page, annot.target, annot.rect, to)?;
                        // Keep it selected where it went.
                        let moved = p
                            .annotations(page)
                            .iter()
                            .find(|a| a.target.id == annot.target.id && a.target.id.is_some())
                            .cloned();
                        p.view.selected = moved.map(|a| (page, a));
                    }
                }
                Gesture::Mark { tool, points } => finish_mark(p, tool, points)?,
                Gesture::Pan { .. } => {}
            }
            Ok(())
        })();
        if let Err(e) = result {
            self.status = e.to_string();
        }
        self.redraw(w, cx);
        true
    }

    /// Keys for a picture or PDF tab, before the shared handling.
    pub fn picture_key(&mut self, k: &Keystroke, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return false;
        };
        let Model::Picture(p) = &mut n.model else {
            return false;
        };
        let primary = k.modifiers.platform || k.modifiers.control;
        let pdf = p.pdf();
        // A field, text box or the pad being typed in keeps its keys.
        let typing = p.view.editing.is_some() || p.view.draft.is_some() || p.view.pad.is_some();
        if typing && k.key != "escape" {
            return false;
        }
        let cmd = match k.key.as_str() {
            "escape" => PdfCmd::Escape,
            "delete" | "backspace" if pdf && p.view.selected.is_some() => PdfCmd::Delete,
            "enter" if !pdf && p.view.crop.is_some() => PdfCmd::Crop,
            "c" if primary && !pdf => PdfCmd::CopyPicture,
            "z" if primary && k.modifiers.shift => PdfCmd::Act(Action::Redo),
            "z" if primary => PdfCmd::Act(Action::Undo),
            "y" if primary => PdfCmd::Act(Action::Redo),
            _ if pdf => return self.page_key(k, w, cx),
            _ => return false,
        };
        self.pdf_cmd(cmd, w, cx);
        true
    }

    // Mouse input on a picture, in its pixels.
    pub fn image_press(
        &mut self,
        pos: Point<Pixels>,
        clicks: usize,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = picture(&mut self.tabs, self.active) else {
            return;
        };
        let at = image_point(p, pos);
        match p.view.image_tool {
            ImageTool::Pan => {
                if clicks == 2 {
                    // Fit, or 100% when fitted and smaller than the picture.
                    p.view.image_zoom = match p.view.image_zoom {
                        None => Some(1.),
                        Some(_) => None,
                    };
                } else {
                    p.view.gesture = Some(Gesture::Pan {
                        start: pos,
                        scroll: p.view.image_scroll.offset(),
                    });
                }
            }
            ImageTool::Crop => {
                p.view.crop = None;
                p.view.gesture = Some(Gesture::Mark {
                    tool: ImageTool::Crop,
                    points: vec![at, at],
                })
            }
            tool => {
                p.view.gesture = Some(Gesture::Mark {
                    tool,
                    points: vec![at],
                })
            }
        }
        self.redraw(w, cx)
    }
    pub fn image_drag(
        &mut self,
        pos: Point<Pixels>,
        shift: bool,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(p) = picture(&mut self.tabs, self.active) else {
            return;
        };
        let at = image_point(p, pos);
        match &mut p.view.gesture {
            Some(Gesture::Pan { start, scroll }) => {
                let delta = pos - *start;
                p.view.image_scroll.set_offset(*scroll + delta);
            }
            Some(Gesture::Mark { tool, points }) => match tool {
                ImageTool::Highlight | ImageTool::Pen => {
                    // Shift draws a straight line from where the stroke began.
                    if shift {
                        points.truncate(1);
                    }
                    points.push(at);
                }
                ImageTool::Line | ImageTool::Arrow => {
                    let to = if shift {
                        crate::image_edit::snap(points[0], at)
                    } else {
                        at
                    };
                    points.truncate(1);
                    points.push(to);
                }
                _ => {
                    points.truncate(1);
                    points.push(at);
                    if *tool == ImageTool::Crop {
                        let (a, b) = (points[0], at);
                        p.view.crop = Some([
                            a[0].min(b[0]),
                            a[1].min(b[1]),
                            a[0].max(b[0]),
                            a[1].max(b[1]),
                        ]);
                    }
                }
            },
            _ => return,
        }
        self.redraw(w, cx)
    }
    /// How many window pixels one picture pixel takes.
    pub fn image_scale(p: &Picture<PictureImage>) -> f32 {
        let b = p.view.image_bounds;
        if p.dimensions.0 == 0 {
            return 1.;
        }
        f32::from(b.size.width) / p.dimensions.0 as f32
    }
}

/// Whether picture `a` signs field `b`: mostly inside it, and not a small
/// mark such as a check.
pub fn covers(a: [f32; 4], b: [f32; 4]) -> bool {
    let w = a[2].min(b[2]) - a[0].max(b[0]);
    let h = a[3].min(b[3]) - a[1].max(b[1]);
    let area = |r: [f32; 4]| (r[2] - r[0]) * (r[3] - r[1]);
    w > 0. && h > 0. && w * h > 0.5 * area(a) && area(a) > 0.2 * area(b)
}

fn unit(p: &Picture<PictureImage>, page: usize) -> f32 {
    let Some((_, b)) = p.view.bounds.iter().find(|(i, _)| *i == page) else {
        return 1.;
    };
    let w = p.page_size(page).map_or(1., |s| s.0);
    f32::from(b.size.width) / w
}

fn image_point(p: &Picture<PictureImage>, pos: Point<Pixels>) -> [f32; 2] {
    let b = p.view.image_bounds;
    let at = pos - b.origin;
    let (w, h) = p.dimensions;
    [
        (f32::from(at.x) / f32::from(b.size.width).max(1.) * w as f32).clamp(0., w as f32),
        (f32::from(at.y) / f32::from(b.size.height).max(1.) * h as f32).clamp(0., h as f32),
    ]
}

/// The mark a picture tool's drag makes, as on main.
pub fn mark_edit(
    p: &Picture<PictureImage>,
    tool: ImageTool,
    points: &[[f32; 2]],
) -> Option<ImageEdit> {
    let scale = Workspace::image_scale(p).max(1e-3);
    let color = p.view.colors[tool.marker()?];
    let first = *points.first()?;
    let last = *points.last()?;
    Some(match tool {
        ImageTool::Highlight | ImageTool::Pen => ImageEdit::Stroke {
            highlight: tool == ImageTool::Highlight,
            color,
            width: if tool == ImageTool::Highlight {
                crate::image_edit::HIGHLIGHT_WIDTH
            } else {
                crate::image_edit::PEN_WIDTH
            } / scale,
            points: points.to_vec(),
        },
        ImageTool::Line | ImageTool::Arrow => ImageEdit::Line {
            arrow: tool == ImageTool::Arrow,
            color,
            width: crate::image_edit::PEN_WIDTH / scale,
            from: first,
            to: last,
        },
        ImageTool::Box => ImageEdit::Box {
            color,
            width: crate::image_edit::PEN_WIDTH / scale,
            rect: [
                first[0].min(last[0]),
                first[1].min(last[1]),
                first[0].max(last[0]),
                first[1].max(last[1]),
            ],
        },
        _ => return None,
    })
}

fn finish_mark(
    p: &mut Picture<PictureImage>,
    tool: ImageTool,
    points: Vec<[f32; 2]>,
) -> Result<()> {
    let scale = Workspace::image_scale(p).max(1e-3);
    let (Some(first), Some(last)) = (points.first(), points.last()) else {
        return Ok(());
    };
    let length = (last[0] - first[0]).hypot(last[1] - first[1]) * scale;
    match tool {
        ImageTool::Crop => {
            if let Some(c) = p.view.crop
                && ((c[2] - c[0]) < 2. || (c[3] - c[1]) < 2.)
            {
                p.view.crop = None;
            }
            return Ok(());
        }
        ImageTool::Line | ImageTool::Arrow if length <= 3. => return Ok(()),
        ImageTool::Box
            if (last[0] - first[0]).abs() * scale <= 3.
                || (last[1] - first[1]).abs() * scale <= 3. =>
        {
            return Ok(());
        }
        _ => {}
    }
    if let Some(edit) = mark_edit(p, tool, &points) {
        p.edit_picture(edit)?;
    }
    Ok(())
}

// Highlights cover exactly the selected glyphs: one box per line, saved as
// standard Highlight annotations that other readers show too.
fn highlight_selection(p: &mut Picture<PictureImage>) -> Result<()> {
    let pages = p.selected_boxes();
    p.selection = None;
    let color = p.view.highlight;
    let marks = pages
        .into_iter()
        .map(|(page, boxes)| (page, Kind::Highlight { boxes, color }))
        .collect();
    p.annotate_all(marks)
}

/// Saves a signature from the pad, then signs the field that was waiting
/// for it or picks it for the Sign tool.
pub fn pad_saved(p: &mut Picture<PictureImage>, saved: crate::signatures::Saved) -> Result<()> {
    p.view.pad = None;
    let choice = SignChoice::Saved(saved.id);
    p.view.sign = Some(choice.clone());
    if let Some((page, rect)) = p.view.pending_field.take() {
        return p.sign_at(page, [rect[0], rect[1]], Some(rect), &choice);
    }
    p.view.tool = Tool::Sign;
    Ok(())
}

#[cfg(test)]
mod tests {
    // The gpui glob import brings its own test attribute.
    use crate::annotation::{self, Grip, Kind};
    use crate::forms::{Edit, FieldKind, Value};
    use crate::picture::Picture;
    use anyhow::Result;
    type Doc = Picture<Vec<u8>>;

    #[test]
    fn a_signature_covers_its_field_but_a_check_does_not() {
        let field = [0., 0., 200., 40.];
        assert!(super::covers([10., 5., 190., 35.], field));
        assert!(!super::covers([10., 5., 24., 19.], field));
        assert!(!super::covers([300., 5., 400., 35.], field));
    }

    // Every annotation and form edit on every page of the PDFs in
    // WRITAN_PDF_CORPUS, saved and opened again. Writes each result to
    // WRITAN_PDF_OUT so other readers can check it.
    #[test]
    #[ignore = "needs WRITAN_PDF_CORPUS"]
    fn corpus_annotations_and_forms_round_trip() {
        let Some(dir) = std::env::var_os("WRITAN_PDF_CORPUS") else {
            return;
        };
        let out = std::env::var_os("WRITAN_PDF_OUT").map(std::path::PathBuf::from);
        let mut failures = vec![];
        let mut entries = std::fs::read_dir(&dir)
            .unwrap()
            .flatten()
            .map(|e| e.path())
            .filter(|p| p.extension().is_some_and(|e| e == "pdf"))
            .collect::<Vec<_>>();
        entries.sort();
        for path in entries {
            let name = path.file_name().unwrap().to_string_lossy().into_owned();
            let bytes = std::fs::read(&path).unwrap();
            let result = (|| -> Result<String> {
                let mut p = match Doc::tab("pdf", bytes.clone().into()) {
                    Ok(p) => p,
                    Err(e) => return Ok(format!("does not open: {e}")),
                };
                let pages = p.count.min(3);
                let mut notes = vec![];
                for page in 0..pages {
                    let (w, h) = p.page_size(page).unwrap();
                    p.annotate(
                        page,
                        Kind::Ink {
                            strokes: vec![vec![[w * 0.1, h * 0.1], [w * 0.3, h * 0.15]]],
                            color: 0xE5484D,
                            width: 3.,
                        },
                    )?;
                    p.annotate(
                        page,
                        Kind::Text {
                            text: "Writan note".into(),
                            rect: [w * 0.1, h * 0.2, w * 0.1 + 80., h * 0.2 + 18.],
                            size: 12.,
                            color: 0x2F6FED,
                        },
                    )?;
                    p.annotate(
                        page,
                        Kind::Mark {
                            rect: [w * 0.5, h * 0.5, w * 0.5 + 14., h * 0.5 + 14.],
                            check: true,
                            color: 0,
                        },
                    )?;
                    if let Some(text) = p.page_text(page)
                        && !text.glyphs.is_empty()
                    {
                        let end = text.glyphs[text.glyphs.len().min(20) - 1].bytes.end;
                        let boxes = text.boxes(0..end);
                        p.annotate(
                            page,
                            Kind::Highlight {
                                boxes,
                                color: annotation::HIGHLIGHT_COLORS[1],
                            },
                        )?;
                    }
                    let found = p.annotations(page);
                    let mark = found
                        .iter()
                        .rev()
                        .find(|a| matches!(a.grip, Grip::Movable { .. }))
                        .cloned()
                        .ok_or_else(|| anyhow::anyhow!("no movable annotation on page {page}"))?;
                    let to = annotation::moved(mark.rect, (w, h), 20., 20.);
                    p.transform(page, mark.target, mark.rect, to)?;
                    // Fill one field of each kind on the page.
                    let mut kinds = std::collections::HashSet::new();
                    for field in p.fields(page).iter() {
                        let kind = std::mem::discriminant(&field.kind);
                        if !kinds.insert(kind) {
                            continue;
                        }
                        let value = match field.kind {
                            FieldKind::Text { .. } | FieldKind::Combo { editable: true } => {
                                let max = field.max_len.unwrap_or(64);
                                Value::Text("Ada 42".chars().take(max).collect())
                            }
                            FieldKind::Check | FieldKind::Radio => Value::Checked(true),
                            FieldKind::Combo { .. } | FieldKind::List
                                if !field.options.is_empty() =>
                            {
                                Value::Choice(field.options.len() - 1)
                            }
                            _ => continue,
                        };
                        if let Err(e) = p.fill(
                            page,
                            Edit {
                                widget: field.id,
                                value,
                            },
                        ) {
                            notes.push(format!("field {}: {e}", field.label));
                        }
                    }
                }
                let saved = p.bytes("pdf")?;
                let mut again = Doc::tab("pdf", saved.clone().into())
                    .or_else(|_| Doc::unlock("pdf", saved.clone().into(), ""))?;
                for page in 0..pages {
                    anyhow::ensure!(
                        again.annotations(page).len() >= 3,
                        "page {page} lost annotations"
                    );
                }
                let flat = crate::flatten::copy(&saved);
                if let Some(out) = &out {
                    std::fs::create_dir_all(out)?;
                    std::fs::write(out.join(&name), &saved)?;
                    if let Ok(flat) = &flat {
                        std::fs::write(out.join(format!("flat-{name}")), flat)?;
                    }
                }
                if let Err(e) = flat {
                    notes.push(format!("flatten: {e}"));
                }
                let kinds = (0..p.count.min(6))
                    .flat_map(|page| p.fields(page).to_vec())
                    .map(|f| {
                        format!("{:?}", f.kind)
                            .split([' ', '{'])
                            .next()
                            .unwrap_or("")
                            .to_string()
                    })
                    .fold(
                        std::collections::BTreeMap::<String, usize>::new(),
                        |mut m, k| {
                            *m.entry(k).or_default() += 1;
                            m
                        },
                    );
                notes.push(format!("{kinds:?}"));
                Ok(notes.join("; "))
            })();
            match result {
                Ok(note) => eprintln!("ok   {name} {note}"),
                Err(e) => {
                    eprintln!("FAIL {name}: {e:#}");
                    failures.push(name);
                }
            }
        }
        assert!(failures.is_empty(), "{failures:?}");
    }
}

#[cfg(test)]
mod timing {
    use crate::annotation::Kind;
    use crate::picture::Picture;
    // How long one annotation takes on the benchmark PDFs, from the click
    // to the new document. Run with WRITAN_PDF_TIMING=dir.
    #[test]
    #[ignore = "needs WRITAN_PDF_TIMING"]
    fn annotation_latency() {
        let Some(dir) = std::env::var_os("WRITAN_PDF_TIMING") else {
            return;
        };
        for name in ["text-300.pdf", "scanned-40.pdf"] {
            let bytes = std::fs::read(std::path::Path::new(&dir).join(name)).unwrap();
            let t = std::time::Instant::now();
            let mut p = Picture::<Vec<u8>>::tab("pdf", bytes.into()).unwrap();
            let open = t.elapsed();
            let mut times = vec![];
            for i in 0..5 {
                let t = std::time::Instant::now();
                p.annotate(
                    i,
                    Kind::Ink {
                        strokes: vec![vec![[50., 50.], [150., 90.]]],
                        color: 0,
                        width: 2.,
                    },
                )
                .unwrap();
                times.push(t.elapsed().as_secs_f64() * 1000.);
            }
            let t = std::time::Instant::now();
            let saved = p.bytes("pdf").unwrap();
            eprintln!(
                "{name}: open {:.0} ms, annotate {:?} ms, save {:.0} ms, {} -> {} bytes",
                open.as_secs_f64() * 1000.,
                times.iter().map(|t| t.round()).collect::<Vec<_>>(),
                t.elapsed().as_secs_f64() * 1000.,
                std::fs::metadata(std::path::Path::new(&dir).join(name))
                    .unwrap()
                    .len(),
                saved.len()
            );
        }
    }
}
