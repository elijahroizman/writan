// Typed Word editing commands, for the inspector, menus and the palette.
// The old string names still parse, so menus and remapped shortcuts keep
// working while the inspector sends typed values.
use anyhow::{Result, ensure};
use office_core::units::Emu;
use office_word::{
    ListKind,
    view::{BorderScope, TableOp, Toggle, WordView},
};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
}

impl Align {
    pub fn name(self) -> &'static str {
        match self {
            Align::Left => "left",
            Align::Center => "center",
            Align::Right => "right",
            Align::Justify => "justify",
        }
    }
}

/// Main's highlight colors, by Word's names.
pub const HIGHLIGHTS: [(&str, &str, u32); 5] = [
    ("yellow", "Yellow", 0xffff00),
    ("green", "Green", 0x00ff00),
    ("cyan", "Turquoise", 0x00ffff),
    ("magenta", "Pink", 0xff00ff),
    ("red", "Red", 0xff4d4d),
];

/// Main's text colors (TEXT_COLORS in src/editors/blocks.tsx).
pub const TEXT_COLORS: [(&str, &str); 6] = [
    ("000000", "Black"),
    ("1F3864", "Dark blue"),
    ("2F5496", "Blue"),
    ("548235", "Green"),
    ("C00000", "Red"),
    ("7F7F7F", "Gray"),
];

/// Main's table cell fills. White clears the fill.
pub const CELL_FILLS: [&str; 8] = [
    "FFFFFF", "F2F2F2", "D9D9D9", "DCE6F2", "DFF0D8", "FCF3CF", "F8D7DA", "1F2937",
];

pub const LINE_SPACINGS: [f64; 4] = [1., 1.15, 1.5, 2.];

/// Fonts every Mac and Windows computer has, or the app brings an equivalent of.
pub const COMMON_FONTS: [&str; 11] = [
    "Calibri",
    "Cambria",
    "Arial",
    "Times New Roman",
    "Courier New",
    "Georgia",
    "Helvetica",
    "Verdana",
    "Trebuchet MS",
    "Garamond",
    "Aptos",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Paper {
    Letter,
    A4,
    Legal,
    A5,
}

impl Paper {
    pub const ALL: [Paper; 4] = [Paper::Letter, Paper::A4, Paper::Legal, Paper::A5];
    /// Short and long sides in twips.
    pub fn twips(self) -> (i64, i64) {
        match self {
            Paper::Letter => (12240, 15840),
            Paper::A4 => (11906, 16838),
            Paper::Legal => (12240, 20160),
            Paper::A5 => (8391, 11906),
        }
    }
    pub fn label(self) -> &'static str {
        match self {
            Paper::Letter => "US Letter",
            Paper::A4 => "A4",
            Paper::Legal => "US Legal",
            Paper::A5 => "A5",
        }
    }
    /// The paper a page size matches within 40 twips, either way round.
    pub fn of(width: i64, height: i64) -> Option<Paper> {
        let (short, long) = (width.min(height), width.max(height));
        Paper::ALL.into_iter().find(|p| {
            let (a, b) = p.twips();
            (a - short).abs() < 40 && (b - long).abs() < 40
        })
    }
}

#[derive(Clone, Debug, PartialEq)]
pub enum WordCommand {
    Undo,
    Redo,
    Toggle(Toggle),
    ClearFormatting,
    Align(Align),
    Direction {
        rtl: bool,
    },
    List(ListKind),
    Indent(i32),
    PageBreak,
    Color(String),
    /// A highlight by Word's name, or "none".
    Highlight(String),
    Style(String),
    Font(String),
    LineSpacing(f64),
    InsertTable {
        rows: u32,
        cols: u32,
    },
    Table(TableOp),
    PageNumber,
    PageOfPages,
    RemoveHeaderFooter,
    ExitHeaderFooter,
    ResetImageSize,
    /// Deletes the selection, such as a selected picture.
    Delete,
    Paper(Paper),
    Landscape(bool),
    Tracking(bool),
    ShowMarkup(bool),
    ResolveAll {
        accept: bool,
    },
    Resolve {
        index: usize,
        accept: bool,
    },
    GoToRevision(usize),
}

impl WordCommand {
    /// The command for a menu, palette or shortcut name.
    pub fn parse(cmd: &str, v: &WordView) -> Option<WordCommand> {
        use WordCommand as C;
        Some(match cmd {
            "Undo" => C::Undo,
            "Redo" => C::Redo,
            "Bold" => C::Toggle(Toggle::Bold),
            "Italic" => C::Toggle(Toggle::Italic),
            "Underline" => C::Toggle(Toggle::Underline),
            "Strikethrough" => C::Toggle(Toggle::Strike),
            "Superscript" => C::Toggle(Toggle::Superscript),
            "Subscript" => C::Toggle(Toggle::Subscript),
            "RemoveFormatting" => C::ClearFormatting,
            "AlignLeft" => C::Align(Align::Left),
            "AlignCenter" => C::Align(Align::Center),
            "AlignRight" => C::Align(Align::Right),
            "AlignJustify" => C::Align(Align::Justify),
            "PilcrowLeft" => C::Direction { rtl: true },
            "PilcrowRight" => C::Direction { rtl: false },
            "List" => C::List(ListKind::Bullets),
            "ListOrdered" => C::List(ListKind::Numbers),
            "IndentDecrease" => C::Indent(-1),
            "IndentIncrease" => C::Indent(1),
            "Page break" => C::PageBreak,
            "Show markup" => C::ShowMarkup(!v.markup_shown()),
            "Accept all" => C::ResolveAll { accept: true },
            "Reject all" => C::ResolveAll { accept: false },
            "Track" => C::Tracking(!v.tracking()),
            "Page number" => C::PageNumber,
            "Done" => C::ExitHeaderFooter,
            "Remove" => C::RemoveHeaderFooter,
            "Row above" => C::Table(TableOp::InsertRow { below: false }),
            "Row below" => C::Table(TableOp::InsertRow { below: true }),
            "Column left" => C::Table(TableOp::InsertColumn { right: false }),
            "Column right" => C::Table(TableOp::InsertColumn { right: true }),
            "Delete row" => C::Table(TableOp::DeleteRow),
            "Delete column" => C::Table(TableOp::DeleteColumn),
            "Delete table" => C::Table(TableOp::Delete),
            "All" => C::Table(TableOp::Borders(BorderScope::All)),
            "Outside" => C::Table(TableOp::Borders(BorderScope::Outside)),
            "None" => C::Table(TableOp::Borders(BorderScope::None)),
            "Reset size" => C::ResetImageSize,
            "Portrait" => C::Landscape(false),
            "Landscape" => C::Landscape(true),
            _ => {
                let (tag, value) = cmd.split_once([' ', ':'])?;
                match tag {
                    "Color" => C::Color(value.into()),
                    "Style" => C::Style(value.into()),
                    "Font" => C::Font(value.into()),
                    "Spacing" => C::LineSpacing(value.parse().ok()?),
                    "Highlight" => C::Highlight(value.into()),
                    "Paper" => C::Paper(match value {
                        "A4" => Paper::A4,
                        "A5" => Paper::A5,
                        "Legal" | "US Legal" => Paper::Legal,
                        "Letter" | "US Letter" => Paper::Letter,
                        _ => return None,
                    }),
                    "Revision" => C::GoToRevision(value.parse().ok()?),
                    "Accept" => C::Resolve {
                        index: value.parse().ok()?,
                        accept: true,
                    },
                    "Reject" => C::Resolve {
                        index: value.parse().ok()?,
                        accept: false,
                    },
                    _ => return None,
                }
            }
        })
    }

    /// Answers true when the caret moved somewhere the view should scroll to.
    pub fn run(self, v: &mut WordView) -> Result<bool> {
        use WordCommand as C;
        match self {
            C::Undo | C::Redo => crate::commands::history(v, self == C::Undo),
            C::Toggle(t) => v.toggle(t),
            C::ClearFormatting => v.clear_formatting(),
            C::Align(a) => v.align(a.name()),
            C::Direction { rtl } => v.set_direction(rtl),
            C::List(kind) => v.list(Some(kind)),
            C::Indent(d) => v.indent(d),
            C::PageBreak => v.page_break(),
            C::Color(hex) => v.set_color(&hex),
            C::Highlight(name) => v.set_highlight(&name),
            C::Style(id) => v.set_style(&id),
            C::Font(family) => v.set_font(&family),
            C::LineSpacing(n) => v.line_spacing(n),
            C::InsertTable { rows, cols } => {
                ensure!(
                    (1..=100).contains(&rows) && (1..=100).contains(&cols),
                    "Enter 1–100 rows and columns"
                );
                v.insert_table(rows, cols)
            }
            C::Table(op) => v.table_op(op),
            C::PageNumber => v.insert_page_field("PAGE"),
            C::PageOfPages => v.insert_page_field("PAGE_X_OF_Y"),
            C::RemoveHeaderFooter => v.remove_header_footer(),
            C::ExitHeaderFooter => v.exit_header_footer(),
            C::ResetImageSize => v.reset_image_size(),
            C::Delete => v.delete_forward(false),
            C::Paper(paper) => {
                let (a, b) = paper.twips();
                v.set_page_setup(&|s| {
                    let (w, h) = if s.landscape { (b, a) } else { (a, b) };
                    s.page_width = Emu::from_twips(w);
                    s.page_height = Emu::from_twips(h);
                })
            }
            C::Landscape(landscape) => v.set_page_setup(&|s| {
                if s.landscape != landscape {
                    std::mem::swap(&mut s.page_width, &mut s.page_height);
                    s.landscape = landscape
                }
            }),
            C::Tracking(on) => v.set_tracking(on),
            C::ShowMarkup(show) => v.show_markup(show),
            C::ResolveAll { accept } => {
                v.resolve_revisions(accept);
            }
            C::Resolve { index, accept } => ensure!(
                v.resolve_revision(index, accept) > 0,
                "Writan couldn't match both ends of this move. It remains unchanged."
            ),
            C::GoToRevision(index) => return Ok(v.select_revision(index)),
        }
        Ok(false)
    }
}

/// An equation as main's LaTeX tag stores it (src/math/latexTag.ts).
#[derive(Clone, Debug, PartialEq)]
pub struct Spec {
    pub latex: String,
    pub display: bool,
    pub font_size_pt: f64,
    /// `#RRGGBB`.
    pub color: String,
}

impl Spec {
    /// The spec in a Word equation's `writan:latex:` tag, as main's parseLatexTag reads it.
    pub fn parse(tag: &str) -> Option<Spec> {
        Spec::parse_with(tag, false, 12.)
    }

    /// The spec in a `writan:latex:` tag, with the style and size a tag without them gets.
    pub fn parse_with(tag: &str, display: bool, size: f64) -> Option<Spec> {
        let raw = tag
            .strip_prefix(office_word::view::LATEX_MATH_PREFIX)?
            .trim();
        let v: serde_json::Value = serde_json::from_str(raw).ok()?;
        Some(Spec {
            latex: v["latex"].as_str()?.to_owned(),
            display: v["display"].as_bool().unwrap_or(display),
            font_size_pt: v["fontSizePt"]
                .as_f64()
                .filter(|n| n.is_finite() && *n > 0.)
                .unwrap_or(size),
            color: Spec::color_of(v["color"].as_str().unwrap_or("#000000")),
        })
    }

    /// Main's normalizeHexColor: `#RRGGBB` in capitals, from six or three
    /// digits with or without `#`, or black.
    pub fn color_of(s: &str) -> String {
        let hex = s.trim().trim_start_matches('#');
        let hex = match hex.len() {
            3 => hex.chars().flat_map(|c| [c, c]).collect(),
            _ => hex.to_owned(),
        };
        if hex.len() == 6 && hex.chars().all(|c| c.is_ascii_hexdigit()) {
            format!("#{}", hex.to_ascii_uppercase())
        } else {
            "#000000".into()
        }
    }

    /// The size main draws and writes: 6 to 144 points.
    pub fn size(&self) -> f64 {
        if self.font_size_pt.is_finite() {
            self.font_size_pt.clamp(6., 144.)
        } else {
            12.
        }
    }

    fn rgb(&self) -> u32 {
        u32::from_str_radix(&self.color[1..], 16).unwrap_or(0)
    }

    /// Main's encodeLatexTag, with the preview's size in pixels and the
    /// fingerprint of the equation's text, which tells when Word changed it.
    pub fn tag(&self, size: Option<(f64, f64)>, fingerprint: &str) -> String {
        let round = |n: f64| (n * 10.).round() / 10.;
        let mut v = serde_json::json!({
            "v": 1,
            "latex": self.latex,
            "display": self.display,
            "fontSizePt": round(self.size()),
            "color": self.color,
        });
        if let Some((w, h)) = size.filter(|(w, h)| *w > 0. && *h > 0.) {
            v["w"] = round(w).into();
            v["h"] = round(h).into();
        }
        v["f"] = fingerprint.into();
        format!("{}{v}", office_word::view::LATEX_MATH_PREFIX)
    }
}

/// What the equation dialog starts with: the selected equation's LaTeX, or
/// selected text on one short line, as main does.
pub fn equation_source(v: &mut WordView) -> String {
    if let Some(spec) = v.state().math_tag.as_deref().and_then(Spec::parse) {
        return spec.latex;
    }
    if !v.state().has_selection {
        return String::new();
    }
    let (text, _) = v.copy();
    let text = text.trim();
    if text.contains('\n') || text.chars().count() > 500 {
        String::new()
    } else {
        text.to_owned()
    }
}

/// Inserts an equation, or with `edit` replaces the selected one.
pub fn equation(v: &mut WordView, spec: &Spec, edit: bool) -> Result<()> {
    let latex = spec.latex.trim();
    ensure!(!latex.is_empty(), "Enter a LaTeX expression.");
    let eq = office_math::tex_to_omml(
        latex,
        spec.display,
        spec.size(),
        spec.rgb(),
        office_math::OmmlTarget::Word,
    )
    .map_err(anyhow::Error::msg)?;
    let size = match crate::ui::equation::preview(spec) {
        crate::ui::equation::Preview::Drawn { width, height, .. } => {
            Some((width.ceil(), height.ceil()))
        }
        _ => None,
    };
    let spec = Spec {
        latex: latex.to_owned(),
        ..spec.clone()
    };
    let tag = spec.tag(size, &eq.fingerprint);
    if edit && v.state().math_tag.is_some() {
        ensure!(
            v.update_selected_math(&tag, &eq.xml),
            "Cannot update equation"
        );
    } else {
        ensure!(v.insert_math(&tag, &eq.xml), "Cannot insert equation");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(v: &mut WordView, c: WordCommand) {
        c.run(v).expect("command");
        v.layout(&mut office_engine::measure::FixedMeasurer::default());
    }

    fn blank() -> WordView {
        let mut v = WordView::blank();
        v.layout(&mut office_engine::measure::FixedMeasurer::default());
        v
    }

    #[test]
    fn old_names_parse_to_the_same_commands() {
        let v = WordView::blank();
        for (name, cmd) in [
            ("Bold", WordCommand::Toggle(Toggle::Bold)),
            ("AlignJustify", WordCommand::Align(Align::Justify)),
            ("PilcrowLeft", WordCommand::Direction { rtl: true }),
            ("Spacing 1.15", WordCommand::LineSpacing(1.15)),
            ("Highlight yellow", WordCommand::Highlight("yellow".into())),
            (
                "Accept 3",
                WordCommand::Resolve {
                    index: 3,
                    accept: true,
                },
            ),
            ("Track", WordCommand::Tracking(true)),
        ] {
            assert_eq!(WordCommand::parse(name, &v), Some(cmd), "{name}");
        }
        assert_eq!(WordCommand::parse("Accept x", &v), None);
        assert_eq!(WordCommand::parse("Nonsense", &v), None);
    }

    #[test]
    fn paper_and_orientation_follow_main() {
        let mut v = blank();
        assert_eq!(
            WordCommand::parse("Paper:US Legal", &v),
            Some(WordCommand::Paper(Paper::Legal))
        );
        run(&mut v, WordCommand::Paper(Paper::A5));
        let s = v.page_setup_state();
        assert_eq!(
            Paper::of(s.page_width_twips, s.page_height_twips),
            Some(Paper::A5)
        );
        run(&mut v, WordCommand::Landscape(true));
        let s = v.page_setup_state();
        assert!(s.page_width_twips > s.page_height_twips);
        run(&mut v, WordCommand::Paper(Paper::Legal));
        let s = v.page_setup_state();
        assert_eq!((s.page_width_twips, s.page_height_twips), (20160, 12240));
        assert_eq!(Paper::of(12000, 12000), None);
    }

    #[test]
    fn editing_an_equation_replaces_it_in_place() {
        let mut v = blank();
        v.insert_text("x = ");
        let spec = |latex: &str| Spec {
            latex: latex.into(),
            display: false,
            font_size_pt: 11.,
            color: "#C00000".into(),
        };
        equation(&mut v, &spec("a^2"), false).unwrap();
        // Select the equation, as a click on it does.
        let end = v.selection().focus.clone();
        let start = office_engine::pos::Pos::new(end.path.clone(), 4);
        v.set_selection(office_engine::pos::Selection {
            anchor: start,
            focus: end,
        });
        assert_eq!(equation_source(&mut v), "a^2");
        let tag = v.state().math_tag.unwrap();
        let read = Spec::parse(&tag).unwrap();
        assert_eq!(read, spec("a^2"));
        // Main's tag: version, size in pixels and the text fingerprint.
        assert!(tag.contains("\"v\":1") && tag.contains("\"f\":") && tag.contains("\"w\":"));
        equation(
            &mut v,
            &Spec {
                display: true,
                ..spec("b^3")
            },
            true,
        )
        .unwrap();
        let text = format!("{:?}", v.body());
        assert!(text.contains("b^3") && !text.contains("a^2"), "{text}");
        // The color reaches the equation itself, not only the tag.
        assert!(text.contains("C00000"), "{text}");
        assert!(equation(&mut v, &spec(" "), false).is_err());
    }

    #[test]
    fn colors_normalize_as_main_does() {
        assert_eq!(Spec::color_of("abc"), "#AABBCC");
        assert_eq!(Spec::color_of("#1e40af"), "#1E40AF");
        assert_eq!(Spec::color_of("red"), "#000000");
        let s = Spec::parse(r#"writan:latex:{"latex":"x","fontSizePt":400}"#).unwrap();
        assert_eq!(
            (s.display, s.size(), s.color.as_str()),
            (false, 144., "#000000")
        );
        assert_eq!(Spec::parse("writan:latex:{}"), None);
    }

    #[test]
    fn header_page_of_pages_and_table_fill() {
        let mut v = blank();
        assert!(v.edit_header_footer(0, office_word::StoryKind::Footer));
        run(&mut v, WordCommand::PageOfPages);
        let bytes = v.save().unwrap();
        let back = office_word::view::WordView::open(&bytes).unwrap();
        let footer = office_word::word(&back.doc).unwrap();
        let xml = format!("{:?}", footer.headers);
        assert!(xml.contains("NUMPAGES") && xml.contains("PAGE"), "{xml}");
        let mut v = blank();
        run(&mut v, WordCommand::InsertTable { rows: 2, cols: 3 });
        let t = v.state().table.expect("in a table");
        assert_eq!((t.rows, t.columns), (2, 3));
        run(
            &mut v,
            WordCommand::Table(TableOp::Fill(Some("DCE6F2".into()))),
        );
        let filled = |v: &WordView| {
            v.body().iter().any(|b| {
                matches!(b, office_core::model::Block::Table(t)
                    if t.rows.iter().flat_map(|r| &r.cells).any(|c| c.fill.is_some()))
            })
        };
        assert!(filled(&v));
        run(&mut v, WordCommand::Table(TableOp::Fill(None)));
        assert!(!filled(&v));
        assert!(
            WordCommand::InsertTable { rows: 0, cols: 2 }
                .run(&mut v)
                .is_err()
        );
    }
}
