// Presentation editor commands. Buttons in slides_ui.rs send these typed
// commands directly. Shortcuts, menus and the command palette still name
// commands as strings, and `SlideCmd::from_name` maps those names here.
use super::*;
use anyhow::{Result, anyhow, bail, ensure};
use gpui_component::input::InputEvent;
use office_engine::measure::Measurer;
use office_slides::view::{SlidesView, TextPatch};

/// A number that changes whenever anything on any slide changes.
pub fn deck_revision(v: &SlidesView) -> u64 {
    let [theme, layouts, meta, elements, slides] = v.versions();
    let newest = v.revisions().iter().copied().max().unwrap_or(0);
    [
        theme,
        layouts,
        meta,
        elements,
        slides,
        newest,
        v.slides().len() as u64,
    ]
    .iter()
    .fold(0xcbf2_9ce4_8422_2325u64, |h, n| {
        (h ^ n).wrapping_mul(0x100_0000_01b3)
    })
}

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
    ("Oval", "ellipse"),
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
/// Main's color dots for text and fill.
pub const SWATCHES: [&str; 9] = [
    "FFFFFF", "000000", "6B6B70", "4F8CFF", "FF8A3D", "F2555A", "3ECF8E", "A98BFF", "F5A524",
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
    ChartSeries,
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
            Self::ChartSeries => "Chart series",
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
            Self::ChartSeries,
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
    MoveSlide {
        from: usize,
        to: usize,
    },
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
    Flip {
        horizontal: bool,
    },
    Align(&'static str),
    Distribute {
        horizontal: bool,
    },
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
    Find {
        replace: bool,
    },
    ToggleNotes,
    Play {
        from_start: bool,
    },
    /// The strip's "New slide after": go to the slide, then pick what to add.
    NewSlideAfter(usize),
    /// Show or hide the table size picker under Insert.
    TablePicker,
    InsertTableOf {
        rows: usize,
        cols: usize,
    },
    /// Pick pictures to put on the slide.
    InsertImages,
    /// One slide's saved versions, in place of the inspector.
    History(usize),
    HistoryPick(usize),
    HistoryRestore,
    HistoryClose,
    /// Crop the one selected picture on the slide.
    Crop,
    CropDone,
    CropCancel,
    CropReset,
    /// More or fewer table rows or columns.
    TableStep {
        rows: bool,
        by: i64,
    },
    RemoveLink,
    /// Play the selected object's video link.
    PlayVideo,
    ChartSeries(usize),
    ChartPage(usize),
    /// Edit one chart value in place, in the inspector.
    EditChart(ChartCell),
    /// Play the transition preview again.
    PreviewTransition,
    /// Apply the fix of a layout problem.
    CheckFix(usize),
    /// A choice in the menu on a misspelled word.
    Spell(crate::word_spelling::MenuChoice),
}

/// A value of the selected chart the inspector edits in place.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ChartCell {
    Title,
    Name,
    Color,
    Category(usize),
    Value(usize),
    Size(usize),
    PointColor(usize),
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
            "Crop" => Crop,
            "Remove link" => RemoveLink,
            "Play video" => PlayVideo,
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
    /// Keys go to the strip after a click there, as main's focused slide list:
    /// Delete removes the picked slides and the arrows move through them.
    pub strip_keys: bool,
    pub strip_scroll: UniformListScrollHandle,
    /// The active slide the strip last scrolled to.
    pub strip_seen: Option<usize>,
    /// Where the open popover menu hangs, in window pixels.
    pub menu_at: Option<Point<Pixels>>,
    pub crop: Option<crate::slides_crop::Crop>,
    pub spelling: crate::slides_spelling::Spelling,
    pub history: Option<crate::slides_history::SlideHistory>,
    /// Each saved version's hash of a slide, by version and slide id, at most
    /// `slides_history::MAX_STATES` of them, while the tab is open.
    pub history_states: crate::slides_history::States,
    /// Layout problems once checked, and the deck revision they are for.
    pub checks: Option<(u64, Vec<crate::slides_check::Problem>)>,
    /// The deck revision a recheck waits to see settle.
    pub check_due: Option<u64>,
    /// The table size the Insert picker points at, while it is open.
    pub table_pick: Option<(usize, usize)>,
    /// The chart series and page of points the inspector shows, by chart.
    pub chart: (u32, usize, usize),
    /// The selected chart's series names, for its Series menu.
    pub chart_names: Vec<String>,
    /// The chart value being edited in place.
    pub editing: Option<(ChartCell, Entity<InputState>, Subscription)>,
    /// The zoom that fits the slide in the view, and the view's size, from the last paint.
    pub fit_zoom: f64,
    pub view: (f64, f64),
    /// When the transition preview started, and for which slide.
    pub preview: Option<(usize, std::time::Instant)>,
}
impl Drop for SlideUi {
    /// Turned pictures drawn for this deck go with it.
    fn drop(&mut self) {
        crate::paint_transform::forget_rasters()
    }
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
                let (sw, sh) = v.size();
                let (bytes, mime, w, h) = shrink_picture(bytes, sw * 2., sh * 2.)?;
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
        TableStep { rows, by } => {
            let table = v
                .elements(host, i)
                .into_iter()
                .find(|e| e.id.parse::<u32>().ok().is_some_and(|id| ids.contains(&id)))
                .and_then(|e| e.table)
                .ok_or_else(|| anyhow!("Select a table"))?;
            let (now, max, op) = if *rows {
                (table.rows, 50, "rows")
            } else {
                (table.columns, 20, "cols")
            };
            let n = (now as i64 + by).clamp(1, max);
            if n != now as i64 {
                v.table_op(op, Some(&n.to_string()))
            }
        }
        InsertTableOf { rows, cols } => {
            v.insert_table((*rows).clamp(1, 50) as u32, (*cols).clamp(1, 20) as u32);
        }
        RemoveLink => {
            let id = *ids
                .first()
                .ok_or_else(|| anyhow!("Select an object with a link"))?;
            v.set_link(id, None)
        }
        Menu(_)
        | Dialog(_)
        | CheckLayout
        | ShowIssue(_)
        | Find { .. }
        | ToggleNotes
        | Play { .. }
        | NewSlideAfter(_)
        | TablePicker
        | InsertImages
        | History(_)
        | HistoryPick(_)
        | HistoryRestore
        | HistoryClose
        | Crop
        | CropDone
        | CropCancel
        | CropReset
        | PlayVideo
        | ChartSeries(_)
        | ChartPage(_)
        | EditChart(_)
        | PreviewTransition
        | CheckFix(_)
        | Spell(_) => {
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
        SlideField::Video => insert_video(v, text, None)?,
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
        let keep_menu = matches!(cmd, ChartSeries(_) | ChartPage(_));
        if !keep_menu {
            self.menu.clear();
        }
        self.status.clear();
        let installed = w.text_system().all_font_names();
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        n.slides.context = None;
        let path = n.path.clone();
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
            NewSlideAfter(j) => {
                if j < v.slides().len() {
                    v.set_active(j);
                }
                n.slides.picked.clear();
                self.menu = SlideMenu::NewSlide.name().into();
            }
            History(j) => return self.open_slide_history(j, path, w, cx),
            TablePicker => {
                n.slides.table_pick = match n.slides.table_pick {
                    Some(_) => None,
                    None => Some((3, 3)),
                }
            }
            InsertImages => return self.insert_slide_images(w, cx),
            HistoryPick(k) => return self.pick_slide_change(k, w, cx),
            HistoryRestore => return self.restore_slide_change(w, cx),
            HistoryClose => {
                n.slides.history = None;
                self.focus.focus(w, cx);
            }
            Crop => match crate::slides_crop::Crop::start(v, &mut host) {
                Ok(c) => n.slides.crop = Some(c),
                Err(e) => self.status = e.to_string(),
            },
            CropDone | CropCancel => {
                if let Some(c) = n.slides.crop.take()
                    && cmd == CropDone
                {
                    c.finish(v);
                }
                self.focus.focus(w, cx);
            }
            CropReset => {
                if let Some(c) = &mut n.slides.crop {
                    c.reset()
                }
            }
            PlayVideo => {
                // Without a web view, a video link plays in the browser.
                match selected_link(v) {
                    Some(url) if allowed_link(&url) => cx.open_url(&url),
                    _ => self.status = "Select a video".into(),
                }
            }
            ChartSeries(series) => {
                let id = v.selection().frames.first().copied().unwrap_or(0);
                n.slides.chart = (id, series, 0);
                n.slides.editing = None;
                self.menu.clear();
            }
            ChartPage(page) => {
                n.slides.chart.2 = page;
                n.slides.editing = None;
            }
            EditChart(cell) => return self.edit_chart_cell(cell, w, cx),
            PreviewTransition => {
                n.slides.preview = Some((v.selection().active, std::time::Instant::now()));
            }
            CheckLayout => {
                let problems = crate::slides_check::check(v, &mut host, &mut n.styles, &installed);
                n.slides.checks = Some((deck_revision(v), problems));
            }
            ShowIssue(index) => {
                if let Some(p) = n.slides.checks.as_ref().and_then(|(_, c)| c.get(index)) {
                    p.select(v);
                }
            }
            CheckFix(index) => {
                // Checked again first: the deck may have changed since the list was made.
                let now = crate::slides_check::check(v, &mut host, &mut n.styles, &installed);
                let same = n
                    .slides
                    .checks
                    .as_ref()
                    .is_some_and(|(_, old)| crate::slides_check::same(old, &now));
                if same && let Some(p) = now.get(index) {
                    p.fix(v, &mut host, &mut n.styles);
                    let again = crate::slides_check::check(v, &mut host, &mut n.styles, &installed);
                    n.slides.checks = Some((deck_revision(v), again));
                } else {
                    n.slides.checks = Some((deck_revision(v), now));
                }
            }
            Spell(choice) => return self.slide_spell_choice(choice, w, cx),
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
                if matches!(cmd, InsertTableOf { .. }) {
                    n.slides.table_pick = None;
                }
                if matches!(cmd, Transition(_) | Direction(_)) {
                    n.slides.preview = Some((v.selection().active, std::time::Instant::now()));
                }
                match result {
                    Err(e) => self.status = e.to_string(),
                    Ok(()) => self.focus.focus(w, cx),
                }
            }
        }
        self.text_input_changed(w, cx)
    }

    /// Edits one chart value in place: a field in the inspector that commits
    /// on Enter or when it loses focus, as main's ChartField does.
    fn edit_chart_cell(&mut self, cell: ChartCell, w: &mut Window, cx: &mut Context<Self>) {
        let mut host = Host(w.text_system().clone());
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        let Model::Slides(v) = &mut n.model else {
            return;
        };
        let (_, series, _) = n.slides.chart;
        let Some(value) = chart_value(v, &mut host, series, cell) else {
            return;
        };
        let input = cx.new(|cx| InputState::new(w, cx).default_value(value.clone()));
        let sub = cx.subscribe_in(&input, w, move |a, input, e: &InputEvent, w, cx| {
            if matches!(e, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                let text = input.read(cx).value().to_string();
                a.commit_chart_cell(cell, &value, text, w, cx)
            }
        });
        input.focus_handle(cx).focus(w, cx);
        input.update(cx, |s, cx| s.select_all(w, cx));
        n.slides.editing = Some((cell, input, sub));
        cx.notify()
    }

    fn commit_chart_cell(
        &mut self,
        cell: ChartCell,
        before: &str,
        text: String,
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(n) = self.tabs.get_mut(self.active).and_then(File::native) else {
            return;
        };
        if n.slides.editing.as_ref().is_none_or(|e| e.0 != cell) {
            return;
        }
        n.slides.editing = None;
        let Model::Slides(v) = &mut n.model else {
            return;
        };
        let (id, series, _) = n.slides.chart;
        if let Err(e) = edit_chart(v, id, series, cell, before, &text) {
            self.status = e.to_string()
        }
        self.focus.focus(w, cx);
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
        if field == SlideField::Video
            && let Some(url) = video_link(&text).and_then(|l| l.thumbnail)
        {
            // Fetch the video's thumbnail for its poster, as main does, then insert.
            self.dialog = None;
            self.busy = true;
            let index = self.active;
            let text = text.to_string();
            cx.spawn_in(w, async move |this, cx| {
                let thumb = cx
                    .background_executor()
                    .spawn(async move { fetch_thumbnail(&url) })
                    .await;
                let _ = this.update_in(cx, |a, w, cx| {
                    a.busy = false;
                    if let Some(n) = a.tabs.get_mut(index).and_then(File::native)
                        && let Model::Slides(v) = &mut n.model
                        && let Err(e) = insert_video(v, &text, thumb.as_deref())
                    {
                        a.status = e.to_string()
                    }
                    a.focus_editor(w, cx);
                    a.text_input_changed(w, cx)
                });
            })
            .detach();
            return true;
        }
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

/// A video link as main's video.ts reads it: YouTube and Vimeo in any of their
/// usual shapes, or another web address.
#[derive(Clone, Debug, PartialEq)]
pub struct VideoLink {
    pub url: String,
    pub provider: &'static str,
    pub thumbnail: Option<String>,
}

pub fn video_link(raw: &str) -> Option<VideoLink> {
    let raw = raw.trim();
    // Another scheme, such as file://, is no video link.
    if raw.contains("://") && !raw.starts_with("http://") && !raw.starts_with("https://") {
        return None;
    }
    let text = if raw.starts_with("http") {
        raw.to_owned()
    } else {
        format!("https://{raw}")
    };
    let url = url::Url::parse(&text).ok()?;
    let host = url.host_str()?.to_ascii_lowercase();
    let host = host
        .strip_prefix("www.")
        .or_else(|| host.strip_prefix("m."))
        .unwrap_or(&host)
        .to_owned();
    let query = |k: &str| {
        url.query_pairs()
            .find(|(n, _)| n == k)
            .map(|(_, v)| v.into_owned())
    };
    let mut segments = url
        .path_segments()
        .into_iter()
        .flatten()
        .filter(|s| !s.is_empty());
    let id = match host.as_str() {
        "youtu.be" => segments.next().map(str::to_owned),
        "youtube.com" | "youtube-nocookie.com" => query("v").or_else(|| {
            let first = segments.next()?;
            matches!(first, "embed" | "shorts" | "live")
                .then(|| segments.next().map(str::to_owned))
                .flatten()
        }),
        _ => None,
    };
    if let Some(id) = id.filter(|id| {
        !id.is_empty()
            && id
                .chars()
                .all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
    }) {
        let start = query("t").map(|t| t.trim_end_matches('s').to_owned());
        return Some(VideoLink {
            url: format!(
                "https://www.youtube.com/watch?v={id}{}",
                start.map(|t| format!("&t={t}")).unwrap_or_default()
            ),
            provider: "youtube",
            thumbnail: Some(format!("https://i.ytimg.com/vi/{id}/hqdefault.jpg")),
        });
    }
    if host == "vimeo.com" || host == "player.vimeo.com" {
        let digits: Vec<&str> = url
            .path()
            .split(|c: char| !c.is_ascii_digit())
            .filter(|d| d.len() >= 5)
            .collect();
        if let Some(id) = digits.first() {
            return Some(VideoLink {
                url: format!("https://vimeo.com/{id}"),
                provider: "vimeo",
                thumbnail: None,
            });
        }
    }
    matches!(url.scheme(), "http" | "https").then(|| VideoLink {
        url: url.to_string(),
        provider: "other",
        thumbnail: None,
    })
}

/// A picture for the slide, as main's shrinkPicture: one far bigger than the
/// slide could show is scaled to fit `max_w` × `max_h`, kept as JPEG if it was
/// one and PNG otherwise; smaller ones and GIFs stay byte for byte. WebP, TIFF,
/// BMP and icons become PNG, which PowerPoint shows. Answers the bytes, type
/// and size in pixels.
pub fn shrink_picture(
    bytes: Vec<u8>,
    max_w: f64,
    max_h: f64,
) -> Result<(Vec<u8>, &'static str, f64, f64)> {
    use image::ImageFormat as F;
    let format = image::guess_format(&bytes).map_err(|_| anyhow!("Choose a picture"))?;
    if format == F::Gif {
        let (w, h) = office_word::view::image_size(&bytes)
            .ok_or_else(|| anyhow!("Can\u{2019}t read this picture"))?;
        return Ok((bytes, "image/gif", w.into(), h.into()));
    }
    let im = image::load_from_memory_with_format(&bytes, format)
        .map_err(|_| anyhow!("Can\u{2019}t read this picture"))?;
    let (w, h) = (f64::from(im.width()), f64::from(im.height()));
    let scale = (max_w / w).min(max_h / h).min(1.);
    let kept = matches!(format, F::Png | F::Jpeg);
    if scale > 0.75 && kept {
        let mime = if format == F::Png {
            "image/png"
        } else {
            "image/jpeg"
        };
        return Ok((bytes, mime, w, h));
    }
    let im = if scale > 0.75 {
        im
    } else {
        im.resize_exact(
            ((w * scale).round() as u32).max(1),
            ((h * scale).round() as u32).max(1),
            image::imageops::FilterType::Triangle,
        )
    };
    let mut out = std::io::Cursor::new(Vec::new());
    let mime = if format == F::Jpeg {
        let rgb = im.to_rgb8();
        image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 90).encode_image(&rgb)?;
        "image/jpeg"
    } else {
        im.write_to(&mut out, F::Png)?;
        "image/png"
    };
    let out = out.into_inner();
    // A picture made smaller that comes out bigger goes in as it was.
    if kept && out.len() >= bytes.len() {
        let mime = if format == F::Png {
            "image/png"
        } else {
            "image/jpeg"
        };
        return Ok((bytes, mime, w, h));
    }
    Ok((out, mime, f64::from(im.width()), f64::from(im.height())))
}

impl Workspace {
    /// Insert > Image: several pictures, each scaled down when far bigger than
    /// twice the slide, as main does.
    fn insert_slide_images(&mut self, w: &mut Window, cx: &mut Context<Self>) {
        let pick = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        let index = self.active;
        cx.spawn_in(w, async move |this, cx| {
            let Ok(Ok(Some(paths))) = pick.await else {
                return;
            };
            let _ = this.update_in(cx, |a, w, cx| {
                let Some(n) = a.tabs.get_mut(index).and_then(File::native) else {
                    return;
                };
                let Model::Slides(v) = &mut n.model else {
                    return;
                };
                let (sw, sh) = v.size();
                v.begin_group();
                for path in &paths {
                    let name = path
                        .file_name()
                        .unwrap_or_default()
                        .to_string_lossy()
                        .into_owned();
                    match std::fs::read(path)
                        .map_err(anyhow::Error::from)
                        .and_then(|b| shrink_picture(b, sw * 2., sh * 2.))
                    {
                        Ok((bytes, mime, pw, ph)) => {
                            v.insert_image(bytes, mime, pw, ph, &name);
                        }
                        Err(e) => a.status = format!("{name}: {e}"),
                    }
                }
                v.end_group();
                a.text_input_changed(w, cx)
            });
        })
        .detach()
    }
}

/// The value a chart cell shows, as text.
pub fn chart_value(
    v: &mut SlidesView,
    host: &mut dyn Measurer,
    series: usize,
    cell: ChartCell,
) -> Option<String> {
    let id = *v.selection().frames.first()?;
    let chart = v
        .elements(host, v.selection().active)
        .into_iter()
        .find(|e| e.id == id.to_string())?
        .chart?;
    let s = chart
        .series
        .get(series.min(chart.series.len().saturating_sub(1)));
    Some(match cell {
        ChartCell::Title => chart.title,
        ChartCell::Name => s?.name.clone(),
        ChartCell::Color => s?.color.clone(),
        ChartCell::Category(i) => s?.categories.get(i)?.clone(),
        ChartCell::Value(i) => s?
            .values
            .get(i)?
            .map_or_else(String::new, |n| n.to_string()),
        ChartCell::Size(i) => s?.sizes.get(i).cloned().unwrap_or_default(),
        ChartCell::PointColor(i) => s?.colors.get(i)?.clone(),
    })
}

/// Writes a chart cell, as main's ChartSection: numbers must be numbers or
/// empty, and nothing is written when the text didn't change.
pub fn edit_chart(
    v: &mut SlidesView,
    id: u32,
    series: usize,
    cell: ChartCell,
    before: &str,
    text: &str,
) -> Result<()> {
    use office_core::model::ChartField as F;
    let numeric = matches!(cell, ChartCell::Value(_) | ChartCell::Size(_));
    let text = if numeric { text.trim() } else { text };
    if text == before {
        return Ok(());
    }
    ensure!(
        !numeric || text.is_empty() || text.parse::<f64>().is_ok_and(f64::is_finite),
        "Enter a number"
    );
    let (field, point, value) = match cell {
        ChartCell::Title => (F::Title, 0, text.to_owned()),
        ChartCell::Name => (F::Name, 0, text.to_owned()),
        ChartCell::Color => (F::Color, 0, hex(text)?),
        ChartCell::Category(i) => (F::Category, i, text.to_owned()),
        ChartCell::Value(i) => (F::Value, i, text.to_owned()),
        ChartCell::Size(i) => (F::Size, i, text.to_owned()),
        ChartCell::PointColor(i) => (F::PointColor, i, hex(text)?),
    };
    ensure!(
        v.edit_chart(
            id,
            office_core::model::ChartEdit {
                field,
                series,
                point,
                value,
            }
        ),
        "Select a chart"
    );
    Ok(())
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
/// A thumbnail's bytes, or `None` offline or after 5 seconds.
fn fetch_thumbnail(url: &str) -> Option<Vec<u8>> {
    use std::io::Read;
    let agent: ureq::Agent = ureq::Agent::config_builder()
        .timeout_global(Some(std::time::Duration::from_secs(5)))
        .build()
        .into();
    let mut body = agent.get(url).call().ok()?.into_body();
    let mut bytes = Vec::new();
    body.as_reader()
        .take(4 << 20)
        .read_to_end(&mut bytes)
        .ok()?;
    Some(bytes)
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
/// Puts a video link on the slide as its poster, as main's insertVideo: the
/// video's own thumbnail when it could be fetched, with a play button.
pub fn insert_video(v: &mut SlidesView, text: &str, thumbnail: Option<&[u8]>) -> Result<()> {
    let link = video_link(text)
        .filter(|l| allowed_link(&l.url))
        .ok_or_else(|| {
            anyhow!("That doesn\u{2019}t look like a video link. Paste a YouTube or Vimeo address.")
        })?;
    web_link(&link.url)?;
    let (poster, mime) = match thumbnail.and_then(|t| thumbnail_poster(t).ok()) {
        Some(p) => (p, "image/jpeg"),
        None => (video_poster()?, "image/png"),
    };
    let id = v.insert_image(poster, mime, 1280., 720., &format!("Video: {}", link.url));
    ensure!(id != 0, "Cannot insert a video poster");
    v.set_link(id, Some(&link.url));
    Ok(())
}

/// A 16:9 poster from a YouTube thumbnail (4:3 with letterbox bars), with
/// main's play button: a dark disc with a light ring and a white triangle.
fn thumbnail_poster(bytes: &[u8]) -> Result<Vec<u8>> {
    let im = image::load_from_memory(bytes)?.to_rgb8();
    let (w, h) = im.dimensions();
    let src_h = (f64::from(w) * 9. / 16.).round() as u32;
    let top = h.saturating_sub(src_h) / 2;
    let cropped = image::imageops::crop_imm(&im, 0, top, w, src_h.min(h)).to_image();
    let mut out =
        image::imageops::resize(&cropped, 1280, 720, image::imageops::FilterType::Triangle);
    let (cx, cy, r) = (640., 360., 60.);
    for (x, y, p) in out.enumerate_pixels_mut() {
        let (dx, dy) = (f64::from(x) - cx, f64::from(y) - cy);
        let d = (dx * dx + dy * dy).sqrt();
        let mix = |p: &mut image::Rgb<u8>, c: [f64; 3], a: f64| {
            for k in 0..3 {
                p.0[k] = (f64::from(p.0[k]) * (1. - a) + c[k] * a).round() as u8
            }
        };
        if d < r {
            mix(p, [20., 20., 20.], 0.55)
        }
        if (d - (r - 1.5)).abs() < 1.5 {
            mix(p, [255., 255., 255.], 0.85)
        }
        // The triangle's centroid sits on the disc's centre.
        let (h, tw) = (42., 42. * 0.9);
        let x0 = cx - tw / 3.;
        let inside = dx + cx >= x0 && (dy).abs() <= (h / 2.) * (1. - (dx + cx - x0) / tw);
        if inside {
            mix(p, [255., 255., 255.], 1.)
        }
    }
    let mut bytes = std::io::Cursor::new(Vec::new());
    image::codecs::jpeg::JpegEncoder::new_with_quality(&mut bytes, 86).encode_image(&out)?;
    Ok(bytes.into_inner())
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
