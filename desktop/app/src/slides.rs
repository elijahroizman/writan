// Presentation editor commands. Buttons in slides_ui.rs send these typed
// commands directly. Shortcuts, menus and the command palette still name
// commands as strings, and `SlideCmd::from_name` maps those names here.
use super::*;
use anyhow::{Result, anyhow, bail, ensure};
use office_engine::measure::Measurer;
use office_slides::view::{SlidesView, TextPatch};

/// Starter slides offered by New slide before a design theme is applied, as on main.
pub const TEMPLATES: [(&str, &str); 9] = [
    ("titleAndContent", "Title and Content"),
    ("title", "Title Slide"),
    ("sectionHeader", "Section Header"),
    ("twoContent", "Two Content"),
    ("comparison", "Comparison"),
    ("titleOnly", "Title Only"),
    ("quote", "Quote"),
    ("closing", "Closing"),
    ("blank", "Blank"),
];
/// Shape presets: label, preset name.
pub const SHAPES: [(&str, &str); 10] = [
    ("Rectangle", "rect"),
    ("Rounded rectangle", "roundRect"),
    ("Ellipse", "ellipse"),
    ("Triangle", "triangle"),
    ("Diamond", "diamond"),
    ("Star", "star5"),
    ("Arrow", "rightArrow"),
    ("Heart", "heart"),
    ("Hexagon", "hexagon"),
    ("Line", "line"),
];
/// Transition kinds: label, OOXML name. An empty name removes the transition.
pub const TRANSITIONS: [(&str, &str); 21] = [
    ("None", ""),
    ("Fade", "fade"),
    ("Push", "push"),
    ("Wipe", "wipe"),
    ("Split", "split"),
    ("Cover", "cover"),
    ("Uncover", "uncover"),
    ("Zoom", "zoom"),
    ("Dissolve", "dissolve"),
    ("Circle", "circle"),
    ("Flip", "flip"),
    ("Cube", "cube"),
    ("Cut", "cut"),
    ("Blinds", "blinds"),
    ("Checker", "checker"),
    ("Comb", "comb"),
    ("Diamond", "diamond"),
    ("Plus", "plus"),
    ("Random", "random"),
    ("Wedge", "wedge"),
    ("Wheel", "wheel"),
];
/// Kinds that take a direction, as in main's transition section.
pub fn directional(kind: &str) -> bool {
    matches!(
        kind,
        "push" | "wipe" | "cover" | "uncover" | "flip" | "cube"
    )
}
pub const DIRECTIONS: [(&str, &str, &str); 4] = [
    ("From right", "l", "ArrowLeft"),
    ("From left", "r", "ArrowRight"),
    ("From bottom", "u", "ArrowUp"),
    ("From top", "d", "ArrowDown"),
];
pub const FONTS: [&str; 11] = [
    "Helvetica Neue",
    "Arial",
    "Avenir Next",
    "Calibri",
    "Futura",
    "Georgia",
    "Gill Sans",
    "Inter",
    "Menlo",
    "Times New Roman",
    "Verdana",
];
pub const SWATCHES: [&str; 9] = [
    "000000", "FFFFFF", "C0392B", "E67E22", "F1C40F", "27AE60", "2980B9", "8E44AD", "7F8C8D",
];
/// Table looks from main's table.ts: label and table style id.
pub const TABLE_STYLES: [(&str, &str); 7] = [
    ("Blue", "{5C22544A-7EE6-4342-B048-85BDC9FD1C3A}"),
    ("Slate", "{9D7B26C5-4107-4FEC-AEDC-1716B250A1EF}"),
    ("Minimal", "{2D5ABB26-0587-4C30-8999-92F81FD0307C}"),
    ("Green", "{93296810-A885-4BE3-A3E7-6D5BEEA58F35}"),
    ("Orange", "{21E4AEA4-8DFA-4A89-87EB-49C32662AFE0}"),
    ("Purple", "{7DF18680-E054-41AD-8BC1-D1AEF772440D}"),
    ("Dark", "{E8034E78-7F5D-4C2E-B375-FC64B27BC917}"),
];

/// Popover menus of the presentation editor.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlideMenu {
    NewSlide,
    Shape,
    Theme,
    Layout,
    Transition,
    Checks,
    Font,
    TableStyle,
}
impl SlideMenu {
    pub fn name(self) -> &'static str {
        match self {
            Self::NewSlide => "New slide menu",
            Self::Shape => "Shape",
            Self::Theme => "Theme",
            Self::Layout => "Layout",
            Self::Transition => "Transition",
            Self::Checks => "Slide checks",
            Self::Font => "Slide font",
            Self::TableStyle => "Table style",
        }
    }
    pub fn from_name(name: &str) -> Option<Self> {
        [
            Self::NewSlide,
            Self::Shape,
            Self::Theme,
            Self::Layout,
            Self::Transition,
            Self::Checks,
            Self::Font,
            Self::TableStyle,
        ]
        .into_iter()
        .find(|m| m.name() == name)
    }
}

/// Values the editor asks for in a dialog. The label is the dialog title.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SlideField {
    Duration,
    AdvanceAfter,
    Video,
    Link,
    Equation,
    Notes,
    FontSize,
    TextColor,
    FillColor,
    LineColor,
    LineWidth,
    X,
    Y,
    Width,
    Height,
    Rotation,
    Rows,
    Columns,
    ChartTitle,
}
const FIELDS: [(SlideField, &str); 19] = [
    (SlideField::Duration, "Duration (s)"),
    (SlideField::AdvanceAfter, "Advance after (s)"),
    (SlideField::Video, "Video"),
    (SlideField::Link, "Link"),
    (SlideField::Equation, "Equation"),
    (SlideField::Notes, "Notes"),
    (SlideField::FontSize, "Font size (pt)"),
    (SlideField::TextColor, "Text color"),
    (SlideField::FillColor, "Fill color"),
    (SlideField::LineColor, "Line color"),
    (SlideField::LineWidth, "Line width (pt)"),
    (SlideField::X, "X (px)"),
    (SlideField::Y, "Y (px)"),
    (SlideField::Width, "Width (px)"),
    (SlideField::Height, "Height (px)"),
    (SlideField::Rotation, "Rotation (°)"),
    (SlideField::Rows, "Rows"),
    (SlideField::Columns, "Columns"),
    (SlideField::ChartTitle, "Chart title"),
];
impl SlideField {
    pub fn label(self) -> &'static str {
        FIELDS
            .iter()
            .find(|(f, _)| *f == self)
            .map_or("", |(_, l)| l)
    }
    pub fn from_label(label: &str) -> Option<Self> {
        FIELDS.iter().find(|(_, l)| *l == label).map(|(f, _)| *f)
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum SlideCmd {
    Go(usize),
    Previous,
    Next,
    NewSlide,
    NewFromTemplate(&'static str),
    NewFromLayout(String),
    DuplicateSlides,
    DeleteSlides,
    ToggleHidden,
    MoveUp,
    MoveDown,
    MoveSlide { from: usize, to: usize },
    Transition(&'static str),
    Direction(&'static str),
    ToggleOnClick,
    TransitionEverywhere,
    Theme(String),
    Layout(String),
    Shape(&'static str),
    InsertTable,
    TextBox,
    Delete,
    Duplicate,
    Group,
    Ungroup,
    Restack(&'static str),
    Flip { horizontal: bool },
    Align(&'static str),
    Distribute { horizontal: bool },
    Fill(Option<String>),
    LineColor(Option<String>),
    Bold,
    Italic,
    Underline,
    Strikethrough,
    TextAlign(&'static str),
    Font(String),
    TextColor(String),
    Bullets,
    Numbering,
    Table(&'static str, Option<String>),
    EditText,
    OpenLink,
    Undo,
    Redo,
    Copy,
    Cut,
    Paste,
    SelectAll,
    Menu(SlideMenu),
    Dialog(SlideField),
    CheckLayout,
    ShowIssue(usize),
    Find { replace: bool },
    ToggleNotes,
    Play { from_start: bool },
}

impl SlideCmd {
    /// Maps the string names that shortcuts, menus and the palette send.
    pub fn from_name(name: &str) -> Option<Self> {
        use SlideCmd::*;
        if let Some(i) = name.strip_prefix("Slide ").and_then(|s| s.parse().ok()) {
            return Some(Go(i));
        }
        if let Some(t) = name.strip_prefix("Theme ") {
            return Some(Theme(t.into()));
        }
        if let Some(t) = name.strip_prefix("Layout ") {
            return Some(Layout(t.into()));
        }
        if let Some(i) = name
            .strip_prefix("Show issue ")
            .and_then(|s| s.parse().ok())
        {
            return Some(ShowIssue(i));
        }
        if let Some(&(_, preset)) = SHAPES.iter().find(|(l, _)| *l == name) {
            return Some(Shape(preset));
        }
        if let Some(f) = SlideField::from_label(name) {
            return Some(Dialog(f));
        }
        Some(match name {
            "Previous" => Previous,
            "Next" => Next,
            "New slide" => NewSlide,
            "Duplicate slide" => DuplicateSlides,
            "Delete slide" => DeleteSlides,
            "Hide slide" => ToggleHidden,
            "Move up" => MoveUp,
            "Move down" => MoveDown,
            "Use on every slide" => TransitionEverywhere,
            "On click" => ToggleOnClick,
            "Insert table" => InsertTable,
            "Text box" => TextBox,
            "Delete" => Delete,
            "Duplicate" => Duplicate,
            "Group" => Group,
            "Ungroup" => Ungroup,
            "Front" => Restack("front"),
            "Forward" => Restack("forward"),
            "Backward" => Restack("backward"),
            "Back" => Restack("back"),
            "Flip horizontal" => Flip { horizontal: true },
            "Flip vertical" => Flip { horizontal: false },
            "Bold" => Bold,
            "Italic" => Italic,
            "Underline" => Underline,
            "Strikethrough" => Strikethrough,
            "Bullets" => Bullets,
            "Numbering" => Numbering,
            "Edit text" => EditText,
            "Open link" => OpenLink,
            "Undo" => Undo,
            "Redo" => Redo,
            "Copy" => Copy,
            "Cut" => Cut,
            "Paste" => Paste,
            "Select All" => SelectAll,
            "Shape" => Menu(SlideMenu::Shape),
            "Theme" => Menu(SlideMenu::Theme),
            "Layout" => Menu(SlideMenu::Layout),
            "Transition" => Menu(SlideMenu::Transition),
            "Check layout" => CheckLayout,
            "Find" => Find { replace: false },
            "Replace" => Find { replace: true },
            "Toggle notes" | "Speaker notes" => ToggleNotes,
            "Play from start" => Play { from_start: true },
            "Play from this slide" => Play { from_start: false },
            _ => return None,
        })
    }
}

/// The clipboard and browser, so commands run in tests without a window.
pub trait Outside {
    fn read(&mut self) -> Option<String>;
    /// A copied picture's bytes.
    fn image(&mut self) -> Option<Vec<u8>> {
        None
    }
    fn write(&mut self, text: String);
    fn open(&mut self, url: &str);
}
pub struct AppOutside<'a>(pub &'a mut App);
impl Outside for AppOutside<'_> {
    fn read(&mut self) -> Option<String> {
        self.0.read_from_clipboard().and_then(|i| i.text())
    }
    fn image(&mut self) -> Option<Vec<u8>> {
        self.0
            .read_from_clipboard()?
            .entries()
            .iter()
            .find_map(|e| match e {
                ClipboardEntry::Image(i) => Some(i.bytes.clone()),
                _ => None,
            })
    }
    fn write(&mut self, text: String) {
        self.0.write_to_clipboard(ClipboardItem::new_string(text))
    }
    fn open(&mut self, url: &str) {
        self.0.open_url(url)
    }
}

/// Editor state that only the presentation editor keeps per tab.
#[derive(Default)]
pub struct SlideUi {
    /// Slides picked in the strip besides the active one.
    pub picked: Vec<usize>,
    /// Where Shift-click range selection in the strip starts.
    pub anchor: Option<usize>,
    pub gesture: Option<crate::slides_canvas::Gesture>,
    /// Open context menu: window position and what it acts on.
    pub context: Option<(Point<Pixels>, crate::ui::slides_ui::Popup)>,
    /// The caret in window coordinates, for input methods.
    pub caret: Option<Bounds<Pixels>>,
    /// The input method's uncommitted text, in UTF-16 units of the paragraph.
    pub marked: Option<std::ops::Range<usize>>,
    /// The slide being dragged in the strip and the drop index.
    pub strip_drag: Option<(usize, usize)>,
}
impl SlideUi {
    /// The slides a slide command acts on, in order.
    pub fn targets(&self, active: usize, len: usize) -> Vec<usize> {
        let mut v: Vec<usize> = self
            .picked
            .iter()
            .copied()
            .chain([active])
            .filter(|&i| i < len)
            .collect();
        v.sort_unstable();
        v.dedup();
        v
    }
}

fn blank_transition(duration: Option<u32>) -> office_slides::Transition {
    office_slides::Transition {
        kind: String::new(),
        direction: None,
        duration_ms: duration,
        on_click: true,
        after_ms: None,
    }
}
fn keep(t: office_slides::Transition) -> Option<office_slides::Transition> {
    (!t.kind.is_empty() || !t.on_click || t.after_ms.is_some()).then_some(t)
}

fn selected_text_style(v: &mut SlidesView, host: &mut dyn Measurer) -> Option<(bool, TextStyle)> {
    let ids = v.selection().frames.clone();
    let e = v
        .elements(host, v.selection().active)
        .into_iter()
        .find(|e| e.id.parse::<u32>().ok().is_some_and(|id| ids.contains(&id)))?;
    let table = e.table.is_some();
    let s = e
        .text_style
        .clone()
        .or_else(|| e.table.as_ref()?.text_style.clone())?;
    Some((
        table,
        TextStyle {
            bold: s.bold,
            italic: s.italic,
            underline: s.underline,
            strikethrough: s.strikethrough,
        },
    ))
}
struct TextStyle {
    bold: bool,
    italic: bool,
    underline: bool,
    strikethrough: bool,
}
fn style(v: &mut SlidesView, host: &mut dyn Measurer, patch: TextPatch) {
    let table = v.selection().editing.is_none()
        && selected_text_style(v, host).is_some_and(|(table, _)| table);
    if table {
        v.table_text_style(&patch)
    } else {
        v.text_style(&patch)
    }
}
pub fn hex(text: &str) -> Result<String> {
    let t = text.trim().trim_start_matches('#');
    ensure!(
        t.len() == 6 && t.chars().all(|c| c.is_ascii_hexdigit()),
        "Enter a color as six hex digits"
    );
    Ok(t.to_ascii_uppercase())
}

/// Runs a model command on the deck. `picked` lists the slides that slide
/// commands act on. Returns whether the command was recognised.
pub fn run(
    v: &mut SlidesView,
    cmd: &SlideCmd,
    picked: &[usize],
    host: &mut dyn Measurer,
    out: &mut dyn Outside,
) -> Result<()> {
    use SlideCmd::*;
    let i = v.selection().active;
    let len = v.slides().len();
    let ids = v.selection().frames.clone();
    let editing = v.selection().editing.is_some();
    let picked: Vec<usize> = if picked.is_empty() {
        vec![i]
    } else {
        picked.to_vec()
    };
    match cmd {
        Go(idx) => {
            if *idx < len {
                v.set_active(*idx)
            }
        }
        Previous => v.set_active(i.saturating_sub(1)),
        Next => v.set_active((i + 1).min(len.saturating_sub(1))),
        NewSlide => v.add_slide(i, None),
        NewFromTemplate(t) => v.add_template(i, t),
        NewFromLayout(l) => v.add_slide(i, Some(l)),
        MoveUp if i > 0 => v.move_slide(i, i - 1),
        MoveDown if i + 1 < len => v.move_slide(i, i + 1),
        MoveUp | MoveDown => {}
        MoveSlide { from, to } => {
            if *from < len && *to < len && from != to {
                v.move_slide(*from, *to)
            }
        }
        DuplicateSlides => v.duplicate_slides(&picked),
        DeleteSlides => v.delete_slides(&picked),
        ToggleHidden => v.toggle_hidden(&picked),
        Transition(kind) => {
            v.begin_group();
            for &s in &picked {
                let mut t = office_slides::transition(&v.slides()[s])
                    .unwrap_or_else(|| blank_transition(Some(700)));
                t.kind = kind.to_string();
                if directional(kind) {
                    t.direction.get_or_insert_with(|| "l".to_owned());
                } else {
                    t.direction = None
                }
                if !t.kind.is_empty() {
                    t.duration_ms.get_or_insert(700);
                }
                v.set_transition(&[s], keep(t));
            }
            v.end_group();
        }
        Direction(_) | ToggleOnClick => {
            v.begin_group();
            for &s in &picked {
                let mut t = office_slides::transition(&v.slides()[s])
                    .unwrap_or_else(|| blank_transition(None));
                match cmd {
                    Direction(d) => t.direction = Some(d.to_string()),
                    _ => t.on_click = !t.on_click,
                }
                v.set_transition(&[s], keep(t));
            }
            v.end_group();
        }
        TransitionEverywhere => {
            let t = office_slides::transition(&v.slides()[i]);
            v.set_transition(&(0..len).collect::<Vec<_>>(), t)
        }
        Theme(name) => {
            let bytes = theme_bytes(name)?;
            ensure!(v.apply_theme_bytes(name, &bytes)?, "Unable to apply theme");
        }
        Layout(l) => v.apply_layout(l),
        Shape(preset) => {
            v.insert_shape(preset);
        }
        InsertTable => {
            v.insert_table(3, 3);
        }
        TextBox => {
            let id = v.insert_text_box();
            v.begin_edit(host, id, None);
        }
        Delete if editing => v.delete_forward(false),
        Delete => v.delete_frames(),
        Duplicate if ids.is_empty() => v.duplicate_slides(&picked),
        Duplicate => v.duplicate_frames(),
        Group => v.group(host),
        Ungroup => v.ungroup(),
        Restack(how) => v.restack(how),
        Flip { horizontal } => v.flip(host, *horizontal),
        Align(how) => v.align_frames(host, how),
        Distribute { horizontal } => v.distribute(host, *horizontal),
        Fill(c) => v.set_fill(c.as_deref()),
        LineColor(c) => v.set_line(c.as_deref(), None),
        Bold | Italic | Underline | Strikethrough => {
            let s = selected_text_style(v, host).map(|(_, s)| s);
            let flip = |f: fn(&TextStyle) -> bool| Some(!s.as_ref().is_some_and(f));
            let mut patch = TextPatch::default();
            match cmd {
                Bold => patch.bold = flip(|s| s.bold),
                Italic => patch.italic = flip(|s| s.italic),
                Underline => patch.underline = flip(|s| s.underline),
                _ => patch.strikethrough = flip(|s| s.strikethrough),
            }
            style(v, host, patch)
        }
        TextAlign(a) => style(
            v,
            host,
            TextPatch {
                align: Some(a.to_string()),
                ..Default::default()
            },
        ),
        Font(f) => style(
            v,
            host,
            TextPatch {
                font_family: Some(f.clone()),
                ..Default::default()
            },
        ),
        TextColor(c) => style(
            v,
            host,
            TextPatch {
                color: Some(c.clone()),
                ..Default::default()
            },
        ),
        Bullets => v.toggle_bullets("bullet"),
        Numbering => v.toggle_bullets("numbered"),
        Table(op, value) => v.table_op(op, value.as_deref()),
        EditText => {
            let id = *ids
                .first()
                .ok_or_else(|| anyhow!("Select an object to edit"))?;
            v.begin_edit(host, id, None);
        }
        OpenLink => {
            let url = selected_link(v).ok_or_else(|| anyhow!("Select an object with a link"))?;
            ensure!(allowed_link(&url), "Only web links can be opened");
            out.open(&url);
        }
        Undo => {
            v.undo();
        }
        Redo => {
            v.redo();
        }
        SelectAll if editing => v.select_all_text(),
        SelectAll => {
            let all = v.slides()[i].frames.iter().map(|f| f.id).collect();
            v.select_frames(all)
        }
        Copy | Cut => {
            let text = if editing {
                v.copy_text()
            } else {
                v.copy_frames()
            };
            if !text.is_empty() {
                out.write(text);
                if *cmd == Cut {
                    if editing {
                        v.backspace(false)
                    } else {
                        v.delete_frames()
                    }
                }
            }
        }
        Paste => {
            let text = out.read();
            // Copied slide objects first, then a picture, then plain text.
            if !editing
                && !text.as_deref().is_some_and(|t| t.contains("\"frames\""))
                && let Some(bytes) = out.image()
            {
                let (mime, w, h) =
                    picture(&bytes).ok_or_else(|| anyhow!("Paste a PNG, GIF or JPEG"))?;
                v.insert_image(bytes, mime, w, h, "Pasted picture");
            } else if let Some(text) = text {
                if editing {
                    v.insert_text(&text)
                } else if !v.paste_frames(&text) {
                    let id = v.insert_text_box();
                    v.begin_edit(host, id, None);
                    v.insert_text(&text)
                }
            }
        }
        Menu(_)
        | Dialog(_)
        | CheckLayout
        | ShowIssue(_)
        | Find { .. }
        | ToggleNotes
        | Play { .. } => {
            bail!("Unavailable command")
        }
    }
    Ok(())
}

/// A picture's type and size in pixels.
pub fn picture(bytes: &[u8]) -> Option<(&'static str, f64, f64)> {
    let mime = if bytes.starts_with(b"\x89PNG") {
        "image/png"
    } else if bytes.starts_with(b"\xff\xd8") {
        "image/jpeg"
    } else if bytes.starts_with(b"GIF") {
        "image/gif"
    } else {
        return None;
    };
    let (w, h) = office_word::view::image_size(bytes)?;
    Some((mime, w.into(), h.into()))
}

/// The value a dialog starts with.
pub fn initial(v: &mut SlidesView, field: SlideField, host: &mut dyn Measurer) -> String {
    let i = v.selection().active;
    let t = office_slides::transition(&v.slides()[i]);
    let seconds = |ms: Option<u32>| ms.map(|ms| (ms as f64 / 1000.).to_string());
    let boxed = v.selected_boxes(host).first().map(|(_, b)| *b);
    let n = |x: f64| format!("{}", (x * 10.).round() / 10.);
    match field {
        SlideField::Duration => seconds(t.and_then(|t| t.duration_ms)),
        SlideField::AdvanceAfter => seconds(t.and_then(|t| t.after_ms)),
        SlideField::Link => selected_link(v),
        SlideField::Notes => Some(office_slides::notes_text(&v.doc, i)),
        SlideField::X => boxed.map(|b| n(b.x)),
        SlideField::Y => boxed.map(|b| n(b.y)),
        SlideField::Width => boxed.map(|b| n(b.w)),
        SlideField::Height => boxed.map(|b| n(b.h)),
        SlideField::Rotation => boxed.map(|b| n(b.rot)),
        _ => None,
    }
    .unwrap_or_default()
}

/// Applies a dialog's value.
pub fn apply(
    v: &mut SlidesView,
    field: SlideField,
    text: &str,
    host: &mut dyn Measurer,
) -> Result<()> {
    let i = v.selection().active;
    let number = |text: &str| -> Result<f64> {
        let n = text.trim().parse::<f64>()?;
        ensure!(n.is_finite(), "Enter a number");
        Ok(n)
    };
    let first = || {
        v.selection()
            .frames
            .first()
            .copied()
            .ok_or_else(|| anyhow!("Select a slide object"))
    };
    match field {
        SlideField::Duration | SlideField::AdvanceAfter => {
            let mut t =
                office_slides::transition(&v.slides()[i]).unwrap_or_else(|| blank_transition(None));
            let ms = if text.trim().is_empty() {
                None
            } else {
                let seconds = number(text)?;
                ensure!(
                    (0.0..=u32::MAX as f64 / 1000.).contains(&seconds),
                    "Enter a valid duration in seconds"
                );
                Some((seconds * 1000.).round() as u32)
            };
            if field == SlideField::AdvanceAfter {
                t.after_ms = ms
            } else {
                t.duration_ms = ms
            }
            v.set_transition(&[i], keep(t));
        }
        SlideField::Video => {
            let link = web_link(text)?;
            let poster = video_poster()?;
            let id = v.insert_image(poster, "image/png", 1280., 720., &format!("Video: {link}"));
            ensure!(id != 0, "Cannot insert a video poster");
            v.set_link(id, Some(&link));
        }
        SlideField::Link => {
            let link = if text.trim().is_empty() {
                None
            } else {
                Some(web_link(text)?)
            };
            let id = first()?;
            v.set_link(id, link.as_deref());
        }
        SlideField::Equation => equation(v, text)?,
        SlideField::Notes => v.set_notes(i, text),
        SlideField::FontSize => {
            let pt = number(text)?;
            ensure!((1.0..=400.).contains(&pt), "Enter a size from 1 to 400");
            style(
                v,
                host,
                TextPatch {
                    font_size: Some(pt),
                    ..Default::default()
                },
            )
        }
        SlideField::TextColor => style(
            v,
            host,
            TextPatch {
                color: Some(hex(text)?),
                ..Default::default()
            },
        ),
        SlideField::FillColor => v.set_fill(Some(&hex(text)?)),
        SlideField::LineColor => v.set_line(Some(&hex(text)?), None),
        SlideField::LineWidth => {
            let pt = number(text)?;
            ensure!((0.0..=50.).contains(&pt), "Enter a width from 0 to 50");
            v.set_line(None, Some(pt))
        }
        SlideField::X
        | SlideField::Y
        | SlideField::Width
        | SlideField::Height
        | SlideField::Rotation => {
            let id = first()?;
            let mut b = v
                .selected_boxes(host)
                .into_iter()
                .find(|(f, _)| *f == id)
                .map(|(_, b)| b)
                .ok_or_else(|| anyhow!("Select a slide object"))?;
            let n = number(text)?;
            match field {
                SlideField::X => b.x = n,
                SlideField::Y => b.y = n,
                SlideField::Width => {
                    ensure!(n >= 1., "Enter a width of at least 1");
                    b.w = n
                }
                SlideField::Height => {
                    ensure!(n >= 1., "Enter a height of at least 1");
                    b.h = n
                }
                _ => b.rot = n.rem_euclid(360.),
            }
            v.set_box(host, id, b)
        }
        SlideField::Rows | SlideField::Columns => {
            let n = number(text)? as i64;
            let max = if field == SlideField::Rows { 50 } else { 20 };
            ensure!((1..=max).contains(&n), "Enter a number from 1 to {max}");
            let op = if field == SlideField::Rows {
                "rows"
            } else {
                "cols"
            };
            v.table_op(op, Some(&n.to_string()))
        }
        SlideField::ChartTitle => {
            let id = first()?;
            ensure!(
                v.edit_chart(
                    id,
                    office_core::model::ChartEdit {
                        field: office_core::model::ChartField::Title,
                        series: 0,
                        point: 0,
                        value: text.into(),
                    }
                ),
                "Select a chart"
            );
        }
    }
    Ok(())
}

fn equation(v: &mut SlidesView, text: &str) -> Result<()> {
    if text.trim().is_empty() {
        bail!("Enter a LaTeX expression")
    }
    if !office_math::has_font() {
        office_math::set_font(crate::paint::math_font());
    }
    let math = office_math::tex::parse(text, true).map_err(anyhow::Error::msg)?;
    let eq = office_math::omml::write(&math, office_math::OmmlTarget::Slides, 28., 0);
    let layout = office_math::layout(&math, 28. * 96. / 72.)
        .ok_or_else(|| anyhow!("Unable to lay out equation"))?;
    let (w, h) = (layout.width + 12., layout.ascent + layout.descent + 12.);
    let spec = serde_json::json!({"v":1,"latex":text,"display":true,"fontSizePt":28,"color":"#000000","w":w,"h":h,"fingerprint":eq.fingerprint});
    let tag = format!("{}{spec}", office_slides::view::LATEX_MATH_PREFIX);
    // Editing an equation replaces it in place, as main's equation dialog does.
    if let Some(id) = selected_math(v).map(|(id, _)| id) {
        ensure!(
            v.update_math(id, &tag, &eq.xml, &eq.linear, w, h),
            "Cannot update equation"
        );
    } else if v.insert_math(&tag, &eq.xml, &eq.linear, w, h) == 0 {
        bail!("Cannot insert equation")
    }
    Ok(())
}

/// The selected equation's id and LaTeX source.
pub fn selected_math(v: &SlidesView) -> Option<(u32, String)> {
    let &[id] = v.selection().frames.as_slice() else {
        return None;
    };
    let tag = v.frame(id)?.description.as_deref()?;
    let spec = tag.strip_prefix(office_slides::view::LATEX_MATH_PREFIX)?;
    let spec: serde_json::Value = serde_json::from_str(spec).ok()?;
    Some((id, spec["latex"].as_str()?.to_owned()))
}

impl Workspace {
    /// Runs a presentation command from a button, menu, key or the palette.
    pub fn slide_cmd(&mut self, cmd: SlideCmd, w: &mut Window, cx: &mut Context<Self>) {
        use SlideCmd::*;
        if self.busy {
            return;
        }
        self.menu.clear();
        self.status.clear();
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        n.slides.context = None;
        let Model::Slides(v) = &mut n.model else {
            return;
        };
        let mut host = Host(w.text_system().clone());
        match cmd {
            Menu(m) => self.menu = m.name().into(),
            Find { replace } => return self.open_find(replace, w, cx),
            ToggleNotes => {
                n.notes.toggle(w);
                self.focus.focus(w, cx);
            }
            Play { from_start } => return self.play(from_start, w, cx),
            CheckLayout => {
                self.slide_checks =
                    crate::check::inspect_slides(v, &mut host, &w.text_system().all_font_names());
                self.menu = SlideMenu::Checks.name().into();
            }
            ShowIssue(index) => {
                if let Some(&(slide, id, _)) = self.slide_checks.get(index) {
                    v.set_active(slide);
                    v.select_frames(vec![id]);
                }
            }
            Dialog(field) => {
                let value = match field {
                    SlideField::Equation => selected_math(v).map(|(_, s)| s).unwrap_or_default(),
                    _ => initial(v, field, &mut host),
                };
                let input = cx.new(|cx| InputState::new(w, cx).default_value(value));
                input.focus_handle(cx).focus(w, cx);
                input.update(cx, |s, cx| s.select_all(w, cx));
                self.dialog = Some((field.label().into(), input, None));
            }
            cmd => {
                let targets = n.slides.targets(v.selection().active, v.slides().len());
                let slide_cmd = matches!(
                    cmd,
                    DuplicateSlides | DeleteSlides | ToggleHidden | Transition(_) | Direction(_)
                ) || (cmd == Duplicate && v.selection().frames.is_empty());
                let result = run(v, &cmd, &targets, &mut host, &mut AppOutside(cx));
                if slide_cmd || matches!(cmd, Go(_) | Previous | Next | NewSlide) {
                    n.slides.picked.clear();
                }
                match result {
                    Err(e) => self.status = e.to_string(),
                    Ok(()) => self.focus.focus(w, cx),
                }
            }
        }
        self.text_input_changed(w, cx)
    }

    pub fn slide_apply(&mut self, w: &mut Window, cx: &mut Context<Self>) -> bool {
        let Some((name, input, _)) = &self.dialog else {
            return false;
        };
        let Some(field) = SlideField::from_label(name) else {
            return false;
        };
        let text = input.read(cx).value();
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return false;
        };
        let Model::Slides(v) = &mut n.model else {
            return false;
        };
        match apply(v, field, &text, &mut Host(w.text_system().clone())) {
            Err(e) => self.status = e.to_string(),
            Ok(()) => {
                self.dialog = None;
                self.focus_editor(w, cx)
            }
        }
        cx.notify();
        true
    }
}

// The native engine's development lookup uses its source directory. Installed
// builds must carry the same theme files as the web editor.
pub fn theme_bytes(name: &str) -> Result<Vec<u8>> {
    use std::io::{self, Read};
    if name == "Default" {
        return Ok(Vec::new());
    }
    const INDEX: &[(&str, u64, usize)] = include!(concat!(env!("OUT_DIR"), "/themes.rs"));
    const DATA: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/themes.br"));
    let Some(&(_, offset, len)) = INDEX.iter().find(|&&(theme, _, _)| theme == name) else {
        bail!("Unknown theme");
    };
    // Only the selected deck needs to be materialized. Do not retain it after
    // the engine has copied the requested master and layouts into the document.
    let mut decoder = brotli_decompressor::Decompressor::new(DATA, 8192);
    io::copy(&mut decoder.by_ref().take(offset), &mut io::sink())?;
    let mut bytes = vec![0; len];
    decoder.read_exact(&mut bytes)?;
    Ok(bytes)
}
pub fn selected_link(v: &SlidesView) -> Option<String> {
    v.frame(*v.selection().frames.first()?)?
        .link
        .as_ref()?
        .url
        .clone()
}
pub fn allowed_link(url: &str) -> bool {
    (url.starts_with("https://") || url.starts_with("http://"))
        && !url.chars().any(char::is_control)
}
fn web_link(text: &str) -> Result<String> {
    let text = text.trim();
    let link = if text.contains("://") {
        text.to_owned()
    } else {
        format!("https://{text}")
    };
    ensure!(
        allowed_link(&link) && url::Url::parse(&link)?.host_str().is_some(),
        "Enter a valid HTTP or HTTPS link"
    );
    Ok(link)
}
fn video_poster() -> Result<Vec<u8>> {
    use image::ImageEncoder;
    // Offline poster. Do not contact a third-party thumbnail host on paste.
    let im = image::RgbImage::from_fn(640, 360, |x, y| {
        let (x, y) = (x as i32 - 320, y as i32 - 180);
        image::Rgb(if (-22..=31).contains(&x) && y.abs() * 2 <= 31 - x {
            [255, 255, 255]
        } else if x * x + y * y < 58 * 58 {
            [55, 100, 210]
        } else {
            [23, 28, 42]
        })
    });
    let mut bytes = vec![];
    image::codecs::png::PngEncoder::new(&mut bytes).write_image(
        &im,
        640,
        360,
        image::ExtendedColorType::Rgb8,
    )?;
    Ok(bytes)
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use office_engine::measure::FixedMeasurer;

    #[derive(Default)]
    pub struct Clip(pub Option<String>, pub Vec<String>, pub Option<Vec<u8>>);
    impl Outside for Clip {
        fn image(&mut self) -> Option<Vec<u8>> {
            self.2.clone()
        }
        fn read(&mut self) -> Option<String> {
            self.0.clone()
        }
        fn write(&mut self, text: String) {
            self.0 = Some(text)
        }
        fn open(&mut self, url: &str) {
            self.1.push(url.into())
        }
    }
    pub fn exec(v: &mut SlidesView, cmd: SlideCmd) -> Result<()> {
        run(
            v,
            &cmd,
            &[],
            &mut FixedMeasurer::default(),
            &mut Clip::default(),
        )
    }

    #[::core::prelude::v1::test]
    fn every_bundled_theme_opens_without_the_source_directory() -> Result<()> {
        for name in SlidesView::theme_names() {
            let mut v = SlidesView::blank();
            let data = theme_bytes(name)?;
            if name != "Default" {
                use office_core::opc::Package;
                let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
                    .join("../../crates/office-slides/assets/themes")
                    .join(format!("{name}.pptx"));
                let source = Package::read(&std::fs::read(path)?)?;
                let decoded = Package::read(&data)?;
                assert_eq!(source.part_names().count(), decoded.part_names().count());
                for part in source.part_names() {
                    assert!(source.part(part)? == decoded.part(part)?, "{name}: {part}");
                }
            }
            v.apply_theme_bytes(name, &data)?;
            let mut reopened = SlidesView::open(&v.save()?)?;
            assert!(reopened.size().0 > 0.);
            assert!(
                !reopened
                    .paint(&mut FixedMeasurer::default(), 0)
                    .width
                    .is_nan()
            );
        }
        Ok(())
    }
    #[::core::prelude::v1::test]
    fn video_poster_and_link_round_trip() -> Result<()> {
        let mut v = SlidesView::blank();
        let host = &mut FixedMeasurer::default();
        assert!(apply(&mut v, SlideField::Video, "file:///tmp/secret", host).is_err());
        apply(&mut v, SlideField::Video, "https://vimeo.com/1234", host)?;
        apply(&mut v, SlideField::AdvanceAfter, "2.5", host)?;
        let deck = SlidesView::open(&v.save()?)?;
        let link = deck.slides()[0]
            .frames
            .iter()
            .find_map(|f| f.link.as_ref()?.url.as_deref());
        assert_eq!(link, Some("https://vimeo.com/1234"));
        assert_eq!(
            office_slides::transition(&deck.slides()[0]).and_then(|t| t.after_ms),
            Some(2500)
        );
        Ok(())
    }

    #[::core::prelude::v1::test]
    fn slide_text_notes_and_history() -> Result<()> {
        let mut v = SlidesView::blank();
        let host = &mut FixedMeasurer::default();
        apply(&mut v, SlideField::Notes, "Presenter notes", host)?;
        apply(&mut v, SlideField::Equation, "x^2", host)?;
        let id = v.insert_text_box();
        assert!(v.begin_edit(host, id, None));
        v.insert_text("Title");
        v.end_edit();
        assert!(v.undo());
        assert!(v.redo());
        let bytes = v.save()?;
        let deck = SlidesView::open(&bytes)?;
        assert_eq!(office_slides::notes_text(&deck.doc, 0), "Presenter notes");
        assert!(!deck.find("Title").is_empty());
        assert!(deck.has_math());
        Ok(())
    }

    #[::core::prelude::v1::test]
    fn every_name_maps_to_a_command() {
        for name in [
            "New slide",
            "Duplicate",
            "Group",
            "Ungroup",
            "Front",
            "Forward",
            "Backward",
            "Back",
            "Bold",
            "Italic",
            "Underline",
            "Undo",
            "Redo",
            "Copy",
            "Cut",
            "Paste",
            "Select All",
            "Find",
            "Replace",
            "Previous",
            "Next",
            "Toggle notes",
            "Equation",
            "Video",
            "Link",
            "Play from start",
            "Play from this slide",
            "Slide 3",
            "Theme Grove",
            "Rectangle",
        ] {
            assert!(SlideCmd::from_name(name).is_some(), "{name}");
        }
        assert_eq!(SlideCmd::from_name("Slide 3"), Some(SlideCmd::Go(3)));
        for (field, label) in FIELDS {
            assert_eq!(SlideField::from_label(label), Some(field));
        }
    }

    #[::core::prelude::v1::test]
    fn transitions_apply_to_every_picked_slide_and_keep_their_timing() -> Result<()> {
        let mut v = SlidesView::blank();
        exec(&mut v, SlideCmd::NewSlide)?;
        exec(&mut v, SlideCmd::NewSlide)?;
        let host = &mut FixedMeasurer::default();
        let clip = &mut Clip::default();
        apply(&mut v, SlideField::AdvanceAfter, "3", host)?;
        run(&mut v, &SlideCmd::Transition("cube"), &[0, 2], host, clip)?;
        run(&mut v, &SlideCmd::Direction("u"), &[0, 2], host, clip)?;
        let t = |v: &SlidesView, i: usize| office_slides::transition(&v.slides()[i]);
        let saved = SlidesView::open(&v.save()?)?;
        for i in [0, 2] {
            let t = t(&saved, i).expect("transition");
            assert_eq!(
                (t.kind.as_str(), t.direction.as_deref()),
                ("cube", Some("u"))
            );
        }
        assert!(t(&saved, 1).is_none());
        // The slide that had a timing keeps it when its effect changes.
        assert_eq!(t(&saved, 2).and_then(|t| t.after_ms), Some(3000));
        // One undo step for the whole set.
        assert!(v.undo());
        assert_eq!(t(&v, 0).map(|t| t.direction), Some(Some("l".into())));
        Ok(())
    }

    #[::core::prelude::v1::test]
    fn slide_commands_duplicate_hide_move_and_delete_the_picked_slides() -> Result<()> {
        let mut v = SlidesView::blank();
        let host = &mut FixedMeasurer::default();
        let clip = &mut Clip::default();
        while v.slides().len() > 1 {
            v.delete_slides(&[1]);
        }
        exec(&mut v, SlideCmd::NewFromTemplate("quote"))?;
        exec(&mut v, SlideCmd::NewFromTemplate("closing"))?;
        assert_eq!(v.slides().len(), 3);
        run(&mut v, &SlideCmd::DuplicateSlides, &[1, 2], host, clip)?;
        assert_eq!(v.slides().len(), 5);
        run(&mut v, &SlideCmd::ToggleHidden, &[0, 4], host, clip)?;
        assert!(v.slides()[0].hidden && v.slides()[4].hidden && !v.slides()[2].hidden);
        exec(&mut v, SlideCmd::MoveSlide { from: 4, to: 0 })?;
        assert!(v.slides()[0].hidden && v.slides()[1].hidden);
        run(&mut v, &SlideCmd::DeleteSlides, &[0, 1], host, clip)?;
        assert_eq!(v.slides().len(), 3);
        // Ctrl+D with no object selected duplicates the slide, as on main.
        v.select_frames(vec![]);
        exec(&mut v, SlideCmd::Duplicate)?;
        assert_eq!(v.slides().len(), 4);
        Ok(())
    }

    #[::core::prelude::v1::test]
    fn object_formatting_arrangement_and_clipboard_round_trip() -> Result<()> {
        let mut v = SlidesView::blank();
        let host = &mut FixedMeasurer::default();
        let clip = &mut Clip::default();
        let a = v.insert_shape("rect");
        let b = v.insert_shape("ellipse");
        v.select_frames(vec![a, b]);
        exec(&mut v, SlideCmd::Align("left"))?;
        let boxes = v.selected_boxes(host);
        assert_eq!(boxes[0].1.x, boxes[1].1.x);
        v.select_frames(vec![a]);
        apply(&mut v, SlideField::Width, "321", host)?;
        apply(&mut v, SlideField::Rotation, "-30", host)?;
        apply(&mut v, SlideField::FillColor, "#12ab34", host)?;
        apply(&mut v, SlideField::LineWidth, "4", host)?;
        assert!(apply(&mut v, SlideField::FillColor, "blue", host).is_err());
        exec(&mut v, SlideCmd::Font("Georgia".into()))?;
        apply(&mut v, SlideField::FontSize, "40", host)?;
        exec(&mut v, SlideCmd::TextColor("C0392B".into()))?;
        exec(&mut v, SlideCmd::Strikethrough)?;
        exec(&mut v, SlideCmd::TextAlign("justify"))?;
        let e = v
            .elements(host, 0)
            .into_iter()
            .find(|e| e.id == a.to_string())
            .unwrap();
        assert!((e.width - 321.).abs() < 0.5 && (e.rotation - 330.).abs() < 0.5);
        let shape = e.shape_style.unwrap();
        assert_eq!(
            shape.fill_color.as_deref().map(str::to_ascii_uppercase),
            Some("#12AB34".into())
        );
        assert_eq!(shape.stroke_width, 4.);
        let text = e.text_style.unwrap();
        assert_eq!(text.font_family.as_deref(), Some("Georgia"));
        assert_eq!(text.font_size, Some(40.));
        assert!(text.strikethrough);
        assert_eq!(text.align, "justify");
        run(&mut v, &SlideCmd::Copy, &[], host, clip)?;
        run(&mut v, &SlideCmd::Paste, &[], host, clip)?;
        assert_eq!(v.slides()[0].frames.len(), 4 + 1);
        exec(&mut v, SlideCmd::SelectAll)?;
        assert_eq!(v.selection().frames.len(), v.slides()[0].frames.len());
        exec(&mut v, SlideCmd::Delete)?;
        assert!(v.slides()[0].frames.is_empty());
        Ok(())
    }

    #[::core::prelude::v1::test]
    fn tables_change_look_and_size() -> Result<()> {
        let mut v = SlidesView::blank();
        let host = &mut FixedMeasurer::default();
        exec(&mut v, SlideCmd::InsertTable)?;
        let banded = v
            .elements(host, 0)
            .into_iter()
            .find_map(|e| e.table)
            .unwrap()
            .banded;
        exec(
            &mut v,
            SlideCmd::Table("style", Some(TABLE_STYLES[6].1.into())),
        )?;
        exec(&mut v, SlideCmd::Table("banded", None))?;
        apply(&mut v, SlideField::Rows, "5", host)?;
        apply(&mut v, SlideField::Columns, "2", host)?;
        assert!(apply(&mut v, SlideField::Rows, "60", host).is_err());
        let mut deck = SlidesView::open(&v.save()?)?;
        let table = deck
            .elements(host, 0)
            .into_iter()
            .find_map(|e| e.table)
            .unwrap();
        assert_eq!((table.rows, table.columns), (5, 2));
        assert_eq!(table.style.as_deref(), Some(TABLE_STYLES[6].1));
        assert_eq!(table.banded, !banded);
        Ok(())
    }

    #[::core::prelude::v1::test]
    fn equations_edit_in_place_and_links_open_only_on_the_web() -> Result<()> {
        let mut v = SlidesView::blank();
        let host = &mut FixedMeasurer::default();
        apply(&mut v, SlideField::Equation, "x^2", host)?;
        let id = *v.slides()[0].frames.last().map(|f| &f.id).unwrap();
        v.select_frames(vec![id]);
        assert_eq!(selected_math(&v).map(|(_, s)| s), Some("x^2".into()));
        apply(&mut v, SlideField::Equation, "y^3", host)?;
        assert_eq!(selected_math(&v).map(|(_, s)| s), Some("y^3".into()));
        let count = v.slides()[0].frames.len();
        apply(&mut v, SlideField::Link, "example.com", host)?;
        let clip = &mut Clip::default();
        run(&mut v, &SlideCmd::OpenLink, &[], host, clip)?;
        assert_eq!(clip.1, ["https://example.com"]);
        assert!(apply(&mut v, SlideField::Link, "javascript:alert(1)", host).is_err());
        assert_eq!(v.slides()[0].frames.len(), count);
        assert!(apply(&mut v, SlideField::ChartTitle, "Sales", host).is_err());
        Ok(())
    }

    pub fn native(v: SlidesView) -> crate::File {
        crate::File::Other(Box::new(crate::Native {
            notes: Default::default(),
            links: Default::default(),
            draft: Default::default(),
            sharing: None,
            remote: None,
            model: Model::Slides(Box::new(v)),
            name: "deck.pptx".into(),
            path: None,
            original: None,
            zoom: 1.,
            fit: true,
            pages: None,
            styles: vec![],
            origin: Default::default(),
            offset: (0., 0.),
            slides: Default::default(),
            owner: None,
        }))
    }

    #[::core::prelude::v1::test]
    fn pdf_export_leaves_out_hidden_slides() -> Result<()> {
        let mut v = SlidesView::blank();
        while v.slides().len() < 3 {
            v.add_slide(0, None);
        }
        v.toggle_hidden(&[1]);
        let mut file = native(v);
        let pdf = file.export_pdf(&mut FixedMeasurer::default())?;
        assert_eq!(lopdf::Document::load_mem(&pdf)?.get_pages().len(), 2);
        Ok(())
    }

    #[::core::prelude::v1::test]
    fn pasting_a_copied_picture_inserts_it() -> Result<()> {
        let mut v = SlidesView::blank();
        let host = &mut FixedMeasurer::default();
        let before = v.slides()[0].frames.len();
        let mut clip = Clip(Some("caption".into()), vec![], Some(video_poster()?));
        run(&mut v, &SlideCmd::Paste, &[], host, &mut clip)?;
        let frames = &v.slides()[0].frames;
        assert_eq!(frames.len(), before + 1);
        assert!(matches!(
            frames.last().unwrap().content,
            office_core::model::FrameContent::Picture { .. }
        ));
        // Copied objects still paste as objects.
        v.select_frames(vec![frames.last().unwrap().id]);
        run(&mut v, &SlideCmd::Copy, &[], host, &mut clip)?;
        v.select_frames(vec![]);
        run(&mut v, &SlideCmd::Paste, &[], host, &mut clip)?;
        assert_eq!(v.slides()[0].frames.len(), before + 2);
        Ok(())
    }
}
