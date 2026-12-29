//! What drawing a Word document needs that the model doesn't read: where paragraphs may break
//! across pages, tab stops, list indents, and what table styles draw. All of it comes from the
//! styles, numbering and paragraphs' own markup, read once when the view opens.

use std::collections::HashMap;

use office_core::drawing::Color;
use office_core::formats::docx::{read_para_props, read_run_props, read_shading, toggle, val};
use office_core::model::{ParaProps, RunProps};
use office_core::sort::sort_by;
use office_core::units::{parse_bool, Emu};
use office_core::xml::{ns, Element, XmlDoc};
use office_engine::para::{Tab, TabKind};

/// Paragraph settings outside the model, as a style or a paragraph sets them (`None`: not set).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParaExtras {
    pub keep_next: Option<bool>,
    pub keep_lines: Option<bool>,
    pub page_break_before: Option<bool>,
    pub widow_control: Option<bool>,
    pub contextual_spacing: Option<bool>,
    /// Lines sit on the section's line grid, if it has one.
    pub snap_to_grid: Option<bool>,
    /// Its lines aren't counted or numbered when the section numbers lines.
    pub suppress_line_numbers: Option<bool>,
    /// Its level in the document's outline, from 0. 9 is body text.
    pub outline: Option<u8>,
    /// Tab stops set (positive) and cleared (`clear`).
    pub tabs: Vec<(Tab, bool)>,
    /// The color behind the paragraph; `Some(None)` takes a style's away.
    pub shading: Option<Option<Color>>,
    /// Top, right, bottom, left, and between paragraphs in the same box (`w:pBdr`).
    pub borders: [Option<ParaBorder>; 5],
    /// Where the frame it's in goes (`w:framePr`).
    pub frame: Option<Box<FrameProps>>,
}

/// What `w:framePr` says, by attribute ([`FrameProps::KEYS`]).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct FrameProps([Option<String>; 13]);

impl FrameProps {
    const KEYS: [&'static str; 13] =
        ["w", "h", "hRule", "x", "xAlign", "y", "yAlign", "hAnchor", "vAnchor", "hSpace", "vSpace", "wrap", "dropCap"];

    pub fn read(el: &Element) -> FrameProps {
        FrameProps(Self::KEYS.map(|k| el.attr_ns(ns::W, k).map(str::to_string)))
    }

    pub fn overlay(&mut self, over: &FrameProps) {
        for (own, over) in self.0.iter_mut().zip(&over.0).filter(|(_, over)| over.is_some()) {
            own.clone_from(over);
        }
    }

    pub fn get(&self, key: &str) -> Option<&str> {
        self.0[Self::KEYS.iter().position(|k| *k == key)?].as_deref()
    }

    /// A length of it in pixels, unless it's 0.
    pub fn px(&self, key: &str) -> Option<f64> {
        self.get(key).and_then(|v| v.parse::<i64>().ok()).filter(|v| *v != 0).map(twips_px)
    }

    /// Whether it takes the paragraph out of the text. Word writes one that says nothing for a style
    /// that isn't in a frame though the one it's based on is.
    pub fn places(&self) -> bool {
        let other = |key: &str, plain: &str| self.get(key).is_some_and(|v| v != plain);
        let said = ["w", "h", "x", "y"].iter().any(|k| self.px(k).is_some());
        (said || other("xAlign", "left") || other("yAlign", "inline") || other("hAnchor", "text") || other("vAnchor", "margin"))
            && !other("dropCap", "none")
    }
}

/// One of a paragraph's borders, and its distance from the text in pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct ParaBorder {
    pub line: Border,
    pub space: f64,
}

/// What text has that the model leaves out, as a style or a run sets it: shading (`w:shd`), a
/// border (`w:bdr`), how far it's raised (`w:position`, in pixels), how wide its letters are (`w:w`, a share) and outlined letters
/// (`w:outline`), and Word's shadow and glow (`w14`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RunExtras {
    pub shading: Option<Option<Color>>,
    pub border: Option<Border>,
    pub raise: Option<f64>,
    pub scale: Option<f64>,
    pub outline: Option<bool>,
    /// WordArt's letters in Word 2010 and later.
    pub art: Option<Letters>,
    pub shadow: Option<Effect>,
    pub glow: Option<Effect>,
}

/// How WordArt's letters are drawn (`w14:textFill`, `w14:textOutline`): their color, which is `None` for
/// hollow ones, and the line around them, in pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct Letters {
    pub fill: Option<Option<Color>>,
    pub line: Option<(Color, f64)>,
}

impl Letters {
    fn read(rpr: &Element) -> Option<Letters> {
        let (fill, line) = (rpr.child(ns::W14, "textFill"), rpr.child(ns::W14, "textOutline"));
        // One color for a gradient: the first of its colors.
        let color = |e: &Element| {
            let from =
                e.child(ns::W14, "solidFill").or_else(|| e.child(ns::W14, "gradFill")?.child(ns::W14, "gsLst")?.child(ns::W14, "gs"));
            Color::in_drawingml(&drawingml(from?))
        };
        let width = |e: &Element| e.attr_ns(ns::W14, "w").and_then(|w| w.parse::<f64>().ok()).unwrap_or(9525.0) / 9525.0;
        let letters = Letters {
            fill: fill.and_then(|f| if f.child(ns::W14, "noFill").is_some() { Some(None) } else { color(f).map(Some) }),
            line: line.and_then(|l| Some((color(l)?, width(l)))).filter(|l| l.1 > 0.0),
        };
        (letters.fill.is_some() || letters.line.is_some()).then_some(letters)
    }
}

/// Word 2010's copy of some of DrawingML's markup, in its own namespace, as that.
fn drawingml(el: &Element) -> Element {
    let mut out = Element::new(ns::A, &el.local);
    for a in &el.attrs {
        out.set_attr("", &a.local, a.value.clone());
    }
    for e in el.elements() {
        out.push(drawingml(e));
    }
    out
}

/// A shadow or glow: how far across and down it is, how blurred, and its color.
#[derive(Clone, Debug, PartialEq)]
pub struct Effect {
    pub x: f64,
    pub y: f64,
    pub blur: f64,
    pub color: Color,
}

impl Effect {
    /// `w14:shadow` or `w14:glow`.
    fn read(el: &Element) -> Option<Effect> {
        // Lengths are in EMU and angles in 60,000ths of a degree.
        let number = |k: &str| el.attr_ns(ns::W14, k).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.0);
        let (far, turn) = (number("dist") / 9525.0, (number("dir") / 60_000.0).to_radians());
        // Its color is written as in a drawing, except that Word's alpha says how much shows through.
        fn plain(el: &Element) -> Element {
            let mut out = Element::new(ns::A, el.local.as_str());
            for a in el.attrs.iter().filter(|a| !a.is_ns_decl()) {
                let through = || a.value.parse::<i64>().ok().map(|v| (100_000 - v).to_string());
                let value = if el.local.as_str() == "alpha" { through() } else { None };
                out = out.with_attr("", a.local.as_str(), value.unwrap_or_else(|| a.value.clone()));
            }
            el.elements().fold(out, |out, e| out.with_child(plain(e)))
        }
        let color = el.elements().find_map(|c| Color::from_drawingml(&plain(c)))?;
        let blur = if el.local.as_str() == "glow" { number("rad") } else { number("blurRad") } / 9525.0;
        Some(Effect { x: far * turn.cos(), y: far * turn.sin(), blur, color })
    }
}

impl RunExtras {
    pub fn read(rpr: &Element) -> RunExtras {
        let number = |local: &str| rpr.child(ns::W, local).and_then(|e| e.attr_ns(ns::W, "val")).and_then(|v| v.parse::<f64>().ok());
        RunExtras {
            shading: rpr.child(ns::W, "shd").map(read_shading),
            border: rpr.child(ns::W, "bdr").map(Border::read),
            // Half points.
            raise: number("position").map(|v| v * 2.0 / 3.0).filter(|v| v.is_finite()),
            // A percentage; Word allows 1 to 600.
            scale: number("w").map(|v| (v / 100.0).clamp(0.01, 6.0)).filter(|v| v.is_finite()),
            outline: toggle(rpr, "outline"),
            art: Letters::read(rpr),
            shadow: rpr.child(ns::W14, "shadow").and_then(Effect::read),
            glow: rpr.child(ns::W14, "glow").and_then(Effect::read),
        }
    }

    pub fn overlay(&mut self, over: &RunExtras) {
        if over.shading.is_some() {
            self.shading = over.shading.clone();
        }
        if over.border.is_some() {
            self.border = over.border.clone();
        }
        self.raise = over.raise.or(self.raise);
        self.scale = over.scale.or(self.scale);
        self.outline = over.outline.or(self.outline);
        if over.art.is_some() {
            self.art = over.art.clone();
        }
        for (own, over) in [(&mut self.shadow, &over.shadow), (&mut self.glow, &over.glow)] {
            if over.is_some() {
                own.clone_from(over);
            }
        }
    }
}

impl ParaExtras {
    pub fn read(ppr: &Element) -> ParaExtras {
        let flag = |local: &str| ppr.child(ns::W, local).map(|e| e.attr_ns(ns::W, "val").and_then(parse_bool).unwrap_or(true));
        let tabs = ppr
            .child(ns::W, "tabs")
            .map(|t| {
                t.children_named(ns::W, "tab")
                    .filter_map(|tab| {
                        let pos = tab.attr_ns(ns::W, "pos")?.parse::<i64>().ok()?;
                        let kind = match tab.attr_ns(ns::W, "val").unwrap_or("left") {
                            "center" => TabKind::Center,
                            "right" | "end" => TabKind::Right,
                            "decimal" => TabKind::Decimal('.'),
                            "clear" => return Some((Tab { pos: twips_px(pos), kind: TabKind::Left, leader: None }, true)),
                            _ => TabKind::Left,
                        };
                        let leader = match tab.attr_ns(ns::W, "leader") {
                            Some("dot") => Some('.'),
                            Some("hyphen") => Some('-'),
                            Some("underscore" | "heavy") => Some('_'),
                            Some("middleDot") => Some('·'),
                            _ => None,
                        };
                        Some((Tab { pos: twips_px(pos), kind, leader }, false))
                    })
                    .collect()
            })
            .unwrap_or_default();
        let borders = ppr.child(ns::W, "pBdr");
        let border = |local: &str| {
            let el = borders?.child(ns::W, local)?;
            let space = border_number(el, "space").unwrap_or(0.0).clamp(0.0, 31.0);
            Some(ParaBorder { line: Border::read(el), space: space * 96.0 / 72.0 })
        };
        ParaExtras {
            shading: ppr.child(ns::W, "shd").map(read_shading),
            borders: ["top", "right", "bottom", "left", "between"].map(border),
            keep_next: flag("keepNext"),
            keep_lines: flag("keepLines"),
            page_break_before: flag("pageBreakBefore"),
            widow_control: flag("widowControl"),
            contextual_spacing: flag("contextualSpacing"),
            snap_to_grid: flag("snapToGrid"),
            suppress_line_numbers: flag("suppressLineNumbers"),
            outline: ppr.child(ns::W, "outlineLvl").and_then(val).and_then(|l| l.parse().ok()),
            tabs,
            frame: ppr.child(ns::W, "framePr").map(|f| Box::new(FrameProps::read(f))),
        }
    }

    /// Lays `over` on these.
    pub fn overlay(&mut self, over: &ParaExtras) {
        macro_rules! take {
            ($($f:ident),*) => { $( if over.$f.is_some() { self.$f = over.$f; } )* };
        }
        take!(keep_next, keep_lines, page_break_before, widow_control, contextual_spacing, snap_to_grid, suppress_line_numbers, outline);
        if over.shading.is_some() {
            self.shading = over.shading.clone();
        }
        for (side, over) in self.borders.iter_mut().zip(&over.borders) {
            if over.is_some() {
                *side = over.clone();
            }
        }
        match (&mut self.frame, &over.frame) {
            (Some(own), Some(over)) => own.overlay(over),
            (own, Some(over)) => *own = Some(over.clone()),
            _ => {}
        }
        for (tab, clear) in &over.tabs {
            self.tabs.retain(|(t, _)| (t.pos - tab.pos).abs() > 0.5);
            if !clear {
                self.tabs.push((*tab, false));
            }
        }
        sort_by(&mut self.tabs, |(a, _), (b, _)| a.pos.total_cmp(&b.pos));
    }

    /// The stops, with decimal ones on `mark` when the document has its own.
    pub fn tab_stops(&self, mark: Option<char>) -> Vec<Tab> {
        let kind = |k| if let (TabKind::Decimal(_), Some(m)) = (k, mark) { TabKind::Decimal(m) } else { k };
        self.tabs.iter().filter(|(_, clear)| !clear).map(|(tab, _)| Tab { kind: kind(tab.kind), ..*tab }).collect()
    }
}

pub fn twips_px(t: i64) -> f64 {
    t as f64 / 15.0
}

/// A border as Word writes it (`w:top w:val="single" w:sz="4" w:color="auto"`).
#[derive(Clone, Debug, PartialEq)]
pub struct Border {
    /// `None` for `nil`/`none`: no line.
    pub style: Option<&'static str>,
    /// In pixels.
    pub width: f64,
    /// `RRGGBB`, or `None` for automatic (black).
    pub color: Option<String>,
}

/// The picture a page's border is made of, by name, when it isn't lines, and how wide that is.
pub fn art(el: &Element) -> Option<(&str, f64)> {
    let name = el.attr_ns(ns::W, "val")?;
    (!is_line(name)).then(|| (name, art_size(el)))
}

/// Whether a border by this name is made of lines.
pub fn is_line(name: &str) -> bool {
    ["dash", "dot", "thick", "thin", "threeD"].iter().any(|l| name.starts_with(l))
        || matches!(name, "nil" | "none" | "single" | "double" | "triple" | "wave" | "doubleWave" | "outset" | "inset")
}

/// A number a border has, such as its distance from the text in points. A malformed file can say `NaN`, which parses.
pub fn border_number(el: &Element, name: &str) -> Option<f64> {
    el.attr_ns(ns::W, name)?.parse::<f64>().ok().filter(|v| v.is_finite())
}

/// How wide the pictures of a page's border are, in pixels: the file has it in points, not in eighths of one.
pub fn art_size(el: &Element) -> f64 {
    border_number(el, "sz").unwrap_or(12.0).clamp(4.0, 31.0) * 96.0 / 72.0
}

/// The relationships of the document's own pictures along a side of the page's border: the side's, and those
/// of the corners it starts and ends with.
pub fn own_art(el: &Element) -> [Option<&str>; 3] {
    let id = |keys: [&str; 2]| keys.iter().find_map(|k| el.attr_ns(ns::R, k));
    [el.attr_ns(ns::R, "id"), id(["topLeft", "bottomLeft"]), id(["topRight", "bottomRight"])]
}

/// The lines that are more than one, or that aren't straight, which `office_engine::borders` draws.
const LINES: [&str; 18] = [
    "dashDotStroked",
    "double",
    "triple",
    "thinThickSmallGap",
    "thickThinSmallGap",
    "thinThickThinSmallGap",
    "thinThickMediumGap",
    "thickThinMediumGap",
    "thinThickThinMediumGap",
    "thinThickLargeGap",
    "thickThinLargeGap",
    "thinThickThinLargeGap",
    "wave",
    "doubleWave",
    "threeDEmboss",
    "threeDEngrave",
    "outset",
    "inset",
];

impl Border {
    pub fn read(el: &Element) -> Border {
        let style = match el.attr_ns(ns::W, "val").unwrap_or("single") {
            "nil" | "none" => None,
            "dotted" => Some("dotted"),
            "dashed" => Some("dashed"),
            "dashSmallGap" => Some("sysDash"),
            "dotDash" => Some("sysDashDot"),
            "dotDotDash" => Some("sysDashDotDot"),
            name => LINES.into_iter().find(|l| *l == name).or(Some("solid")),
        };
        // Eighths of a point.
        let size = border_number(el, "sz").unwrap_or(4.0);
        let color = el.attr_ns(ns::W, "color").filter(|c| *c != "auto").map(str::to_string);
        Border { style, width: (size / 8.0 * 96.0 / 72.0).max(0.75), color }
    }
}

/// Borders by side: top, left (start), bottom, right (end), and the lines between cells.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Borders {
    pub top: Option<Border>,
    pub left: Option<Border>,
    pub bottom: Option<Border>,
    pub right: Option<Border>,
    pub inside_h: Option<Border>,
    pub inside_v: Option<Border>,
    /// Across a cell, from its top left and its top right corner.
    pub down: Option<Border>,
    pub up: Option<Border>,
}

impl Borders {
    pub fn read(el: &Element) -> Borders {
        let side = |names: &[&str]| names.iter().find_map(|n| el.child(ns::W, n)).map(Border::read);
        Borders {
            top: side(&["top"]),
            left: side(&["start", "left"]),
            bottom: side(&["bottom"]),
            right: side(&["end", "right"]),
            inside_h: side(&["insideH"]),
            inside_v: side(&["insideV"]),
            down: side(&["tl2br"]),
            up: side(&["tr2bl"]),
        }
    }

    pub fn overlay(&mut self, over: &Borders) {
        for (a, b) in [
            (&mut self.top, &over.top),
            (&mut self.left, &over.left),
            (&mut self.bottom, &over.bottom),
            (&mut self.right, &over.right),
            (&mut self.inside_h, &over.inside_h),
            (&mut self.inside_v, &over.inside_v),
            (&mut self.down, &over.down),
            (&mut self.up, &over.up),
        ] {
            if b.is_some() {
                *a = b.clone();
            }
        }
    }
}

/// What a table style (or a table's own properties) says about drawing it.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TableLookStyle {
    pub borders: Borders,
    /// What's behind the cells: `Some(None)` where it says there's nothing.
    pub shading: Option<Option<Color>>,
    /// Cell margins: top, left, bottom, right (pixels).
    pub margins: [Option<f64>; 4],
    /// The paragraph settings the cells' text starts from, and how the text looks.
    pub para: ParaProps,
    pub run: RunProps,
    /// Where text is in a cell from top to bottom: 0, 1 or 2.
    pub valign: Option<u8>,
    /// How many rows and columns each band has, when it isn't one.
    pub bands: [Option<u32>; 2],
    /// Conditional parts: `firstRow`, `lastRow`, `firstCol`, `lastCol`, `band1Horz`, `band1Vert`…
    pub parts: HashMap<String, PartLook>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct PartLook {
    pub shading: Option<Option<Color>>,
    pub borders: Borders,
    pub para: ParaProps,
    pub run: RunProps,
    pub valign: Option<u8>,
}

/// Where a cell's properties put its text from top to bottom.
pub fn valign(tc: Option<&Element>) -> Option<u8> {
    Some(match tc?.child(ns::W, "vAlign").and_then(val)? {
        "center" => 1,
        "bottom" => 2,
        _ => 0,
    })
}

fn margins(el: &Element) -> [Option<f64>; 4] {
    let m = |names: &[&str]| {
        names.iter().find_map(|n| el.child(ns::W, n)).and_then(|e| e.attr_ns(ns::W, "w")).and_then(|v| v.parse::<i64>().ok()).map(twips_px)
    };
    [m(&["top"]), m(&["start", "left"]), m(&["bottom"]), m(&["end", "right"])]
}

impl TableLookStyle {
    /// Reads a style's or a table's `w:tblPr` (and the style's conditional parts).
    pub fn read(tbl_pr: Option<&Element>, style: Option<&Element>) -> TableLookStyle {
        let mut out = TableLookStyle::default();
        if let Some(p) = tbl_pr {
            out.read_pr(p);
        }
        if let Some(style) = style {
            if let Some(tc) = style.child(ns::W, "tcPr") {
                out.shading = tc.child(ns::W, "shd").map(read_shading).or(out.shading.take());
                out.valign = valign(Some(tc));
            }
            out.para = style.child(ns::W, "pPr").map(read_para_props).unwrap_or_default();
            out.run = style.child(ns::W, "rPr").map(read_run_props).unwrap_or_default();
            for part in style.children_named(ns::W, "tblStylePr") {
                let Some(kind) = part.attr_ns(ns::W, "type") else { continue };
                let tc = part.child(ns::W, "tcPr");
                out.parts.insert(
                    kind.to_string(),
                    PartLook {
                        shading: tc.and_then(|t| t.child(ns::W, "shd")).map(read_shading),
                        borders: tc.and_then(|t| t.child(ns::W, "tcBorders")).map(Borders::read).unwrap_or_default(),
                        para: part.child(ns::W, "pPr").map(read_para_props).unwrap_or_default(),
                        run: part.child(ns::W, "rPr").map(read_run_props).unwrap_or_default(),
                        valign: valign(tc),
                    },
                );
            }
        }
        out
    }

    fn read_pr(&mut self, p: &Element) {
        if let Some(b) = p.child(ns::W, "tblBorders") {
            self.borders.overlay(&Borders::read(b));
        }
        self.shading = p.child(ns::W, "shd").map(read_shading).or(self.shading.take());
        for (band, name) in self.bands.iter_mut().zip(["tblStyleRowBandSize", "tblStyleColBandSize"]) {
            *band = p.child(ns::W, name).and_then(val).and_then(|v| v.parse().ok()).or(*band);
        }
        if let Some(m) = p.child(ns::W, "tblCellMar") {
            for (a, b) in self.margins.iter_mut().zip(margins(m)) {
                if b.is_some() {
                    *a = b;
                }
            }
        }
    }

    pub fn overlay(&mut self, over: &TableLookStyle) {
        self.borders.overlay(&over.borders);
        if over.shading.is_some() {
            self.shading = over.shading.clone();
        }
        for (a, b) in self.margins.iter_mut().zip(over.margins) {
            if b.is_some() {
                *a = b;
            }
        }
        self.para.overlay(&over.para);
        self.run.overlay(&over.run);
        self.valign = over.valign.or(self.valign);
        for (a, b) in self.bands.iter_mut().zip(over.bands) {
            *a = b.or(*a);
        }
        // A part takes what it doesn't say from the same part of the style it's based on.
        for (k, v) in &over.parts {
            let part = self.parts.entry(k.clone()).or_default();
            part.shading = v.shading.clone().or(part.shading.take());
            part.borders.overlay(&v.borders);
            part.para.overlay(&v.para);
            part.run.overlay(&v.run);
            part.valign = v.valign.or(part.valign);
        }
    }
}

/// A list level's indent and label formatting (`w:lvl/w:pPr`, `w:lvl/w:rPr`).
#[derive(Clone, Debug, PartialEq)]
pub struct LevelLook {
    pub indent_start: Option<Emu>,
    pub first_line: Option<Emu>,
    pub tabs: Vec<(Tab, bool)>,
    pub run: office_core::model::RunProps,
    /// How much of the number is before where it's put, and what follows it, as a [`Label`](office_engine::para::Label)
    /// has them.
    pub before: f64,
    pub after: Option<char>,
    /// Whether it's a bullet, and the picture that is one, by its id among [`Extras::bullets`].
    pub bullet: bool,
    pub picture: Option<String>,
}

impl Default for LevelLook {
    fn default() -> Self {
        let run = office_core::model::RunProps::default();
        LevelLook {
            indent_start: None,
            first_line: None,
            tabs: Vec::new(),
            run,
            before: 0.0,
            after: Some('\t'),
            bullet: false,
            picture: None,
        }
    }
}

/// Everything above, for one document.
#[derive(Clone, Debug, Default)]
pub struct Extras {
    /// By paragraph style id, with the style's chain already applied.
    pub para_styles: HashMap<String, ParaExtras>,
    pub default_para: ParaExtras,
    /// Some of the styles put their paragraphs in a frame.
    pub framing_styles: bool,
    /// By paragraph and character style id, with the style's chain already applied: only the
    /// styles that shade or box text.
    pub run_styles: HashMap<String, RunExtras>,
    pub default_run: RunExtras,
    /// By table style id, chain applied.
    pub table_styles: HashMap<String, TableLookStyle>,
    pub default_table: Option<String>,
    /// By `numId`: each level's look.
    pub levels: HashMap<String, Vec<LevelLook>>,
    /// The default tab stop interval, in pixels.
    pub default_tab: f64,
    /// What decimal tabs line numbers up on (`w:decimalSymbol`), when it isn't a point.
    pub decimal_mark: Option<char>,
    /// Two paragraphs are apart by the space after the first and the space before the second
    /// together, not by the larger of them (`w:doNotUseHTMLParagraphAutoSpacing`).
    pub adds_spacing: bool,
    /// Even pages have headers and footers of their own (`w:evenAndOddHeaders`).
    pub even_headers: bool,
    /// Lines in tables sit on the line grid too (`w:adjustLineHeightInTable`).
    pub grid_in_tables: bool,
    /// The notes' numbers, in the order the text references them (notes.rs).
    /// The document's pictures for bullets, by id: the part each is in, and how many times as wide as high it is.
    pub bullets: HashMap<String, (String, f64)>,
    pub note_numbers: super::notes::NoteNumbers,
    /// The document's number formats for footnote and endnote marks (`w:numFmt`), when set.
    pub footnote_format: Option<String>,
    pub endnote_format: Option<String>,
}

impl Extras {
    /// A note's mark as it shows: its number in the document's format (Word numbers footnotes
    /// 1, 2, 3 and endnotes i, ii, iii unless told otherwise).
    pub fn note_label(&self, kind: crate::NoteKind, id: &str) -> String {
        let format = match kind {
            crate::NoteKind::Footnote => self.footnote_format.as_deref().unwrap_or("decimal"),
            crate::NoteKind::Endnote => self.endnote_format.as_deref().unwrap_or("lowerRoman"),
        };
        // A note nothing in the text references goes by its id.
        // Letter formats repeat a letter once per 26, so a huge id would make a huge mark.
        match self.note_numbers[kind as usize].get(id).copied().map_or_else(|| id.parse::<u32>(), Ok) {
            Ok(n) if n <= 32_767 => crate::numbering::format_number(n, format),
            _ => id.to_string(),
        }
    }

    pub fn read(styles: Option<&XmlDoc>, numbering: Option<&XmlDoc>, settings: Option<&XmlDoc>) -> Extras {
        let mut out = Extras { default_tab: 48.0, ..Default::default() };
        if let Some(s) = settings {
            if let Some(v) = s.root.child(ns::W, "defaultTabStop").and_then(val).and_then(|v| v.parse::<i64>().ok()) {
                if v > 0 {
                    out.default_tab = twips_px(v);
                }
            }
            out.decimal_mark = s.root.child(ns::W, "decimalSymbol").and_then(val).and_then(|v| v.chars().next());
            out.adds_spacing = s.root.child(ns::W, "compat").and_then(|c| toggle(c, "doNotUseHTMLParagraphAutoSpacing")).unwrap_or(false);
            out.even_headers = toggle(&s.root, "evenAndOddHeaders").unwrap_or(false);
            out.grid_in_tables = s.root.child(ns::W, "compat").and_then(|c| toggle(c, "adjustLineHeightInTable")).unwrap_or(false);
            let format = |pr: &str| s.root.path(ns::W, &[pr, "numFmt"]).and_then(val).map(str::to_string);
            out.footnote_format = format("footnotePr");
            out.endnote_format = format("endnotePr");
        }
        if let Some(doc) = styles {
            let root = &doc.root;
            if let Some(ppr) = root.path(ns::W, &["docDefaults", "pPrDefault", "pPr"]) {
                out.default_para = ParaExtras::read(ppr);
            }
            if let Some(rpr) = root.path(ns::W, &["docDefaults", "rPrDefault", "rPr"]) {
                out.default_run = RunExtras::read(rpr);
            }
            let by_id: HashMap<&str, &Element> =
                root.children_named(ns::W, "style").filter_map(|s| Some((s.attr_ns(ns::W, "styleId")?, s))).collect();
            let chain = |id: &str| {
                let mut out: Vec<&Element> = Vec::new();
                let mut next = by_id.get(id).copied();
                while let Some(s) = next {
                    if out.iter().any(|o| std::ptr::eq(*o, s)) || out.len() > 32 {
                        break;
                    }
                    out.push(s);
                    next = s.child(ns::W, "basedOn").and_then(val).and_then(|b| by_id.get(b).copied());
                }
                out.reverse();
                out
            };
            for (id, s) in &by_id {
                let kind = s.attr_ns(ns::W, "type").unwrap_or("paragraph");
                if matches!(kind, "paragraph" | "character") {
                    let mut e = RunExtras::default();
                    for rpr in chain(id).iter().filter_map(|st| st.child(ns::W, "rPr")) {
                        e.overlay(&RunExtras::read(rpr));
                    }
                    if e != RunExtras::default() {
                        out.run_styles.insert(id.to_string(), e);
                    }
                }
                match kind {
                    "paragraph" => {
                        let mut e = ParaExtras::default();
                        for st in chain(id) {
                            if let Some(ppr) = st.child(ns::W, "pPr") {
                                e.overlay(&ParaExtras::read(ppr));
                            }
                        }
                        out.framing_styles |= e.frame.is_some();
                        out.para_styles.insert(id.to_string(), e);
                    }
                    "table" => {
                        let mut look = TableLookStyle::default();
                        for st in chain(id) {
                            look.overlay(&TableLookStyle::read(st.child(ns::W, "tblPr"), Some(st)));
                        }
                        if s.attr_ns(ns::W, "default").and_then(parse_bool).unwrap_or(false) {
                            out.default_table = Some(id.to_string());
                        }
                        out.table_styles.insert(id.to_string(), look);
                    }
                    _ => {}
                }
            }
        }
        if let Some(doc) = numbering {
            let root = &doc.root;
            let read_level = |l: &Element| {
                let ppr = l.child(ns::W, "pPr");
                let ind = ppr.and_then(|p| p.child(ns::W, "ind"));
                let tw = |k: &str| ind.and_then(|i| i.attr_ns(ns::W, k)).and_then(|v| Emu::parse(v, Emu::PER_TWIP));
                LevelLook {
                    indent_start: tw("start").or_else(|| tw("left")),
                    first_line: tw("firstLine").or_else(|| tw("hanging").map(|h| Emu(-h.0))),
                    tabs: ppr.map(|p| ParaExtras::read(p).tabs).unwrap_or_default(),
                    run: l.child(ns::W, "rPr").map(office_core::formats::docx::read_run_props).unwrap_or_default(),
                    before: match l.child(ns::W, "lvlJc").and_then(val) {
                        Some("right" | "end") => 1.0,
                        Some("center") => 0.5,
                        _ => 0.0,
                    },
                    after: crate::numbering::follows(l),
                    bullet: l.child(ns::W, "numFmt").and_then(val) == Some("bullet"),
                    picture: l.child(ns::W, "lvlPicBulletId").and_then(val).map(str::to_string),
                }
            };
            let mut abstracts: HashMap<&str, Vec<LevelLook>> = HashMap::new();
            for a in root.children_named(ns::W, "abstractNum") {
                let Some(id) = a.attr_ns(ns::W, "abstractNumId") else { continue };
                let mut levels = vec![LevelLook::default(); 9];
                for l in crate::numbering::definition(root, a).children_named(ns::W, "lvl") {
                    if let Some(i) = l.attr_ns(ns::W, "ilvl").and_then(|v| v.parse::<usize>().ok()).filter(|i| *i < 9) {
                        levels[i] = read_level(l);
                    }
                }
                abstracts.insert(id, levels);
            }
            for num in root.children_named(ns::W, "num") {
                let (Some(id), Some(abs)) = (num.attr_ns(ns::W, "numId"), num.child(ns::W, "abstractNumId").and_then(val)) else {
                    continue;
                };
                let mut levels = abstracts.get(abs).cloned().unwrap_or_else(|| vec![LevelLook::default(); 9]);
                for o in num.children_named(ns::W, "lvlOverride") {
                    let (Some(i), Some(l)) =
                        (o.attr_ns(ns::W, "ilvl").and_then(|v| v.parse::<usize>().ok()).filter(|i| *i < 9), o.child(ns::W, "lvl"))
                    else {
                        continue;
                    };
                    levels[i] = read_level(l);
                }
                out.levels.insert(id.to_string(), levels);
            }
        }
        out
    }

    /// The shading and border on text in a paragraph of style `para`: the document's defaults, the
    /// paragraph's style's, the text's own style's, then the ones in its `w:rPr`.
    pub fn run(&self, para: Option<&str>, style: Option<&str>, own: Option<&Element>) -> RunExtras {
        let mut e = self.default_run.clone();
        for s in [para, style].into_iter().flatten().filter_map(|s| self.run_styles.get(s)) {
            e.overlay(s);
        }
        if let Some(rpr) = own {
            e.overlay(&RunExtras::read(rpr));
        }
        e
    }

    /// A paragraph's extras: the document's defaults, its style's, then its own.
    pub fn para(&self, style: Option<&str>, own: Option<&Element>) -> ParaExtras {
        let mut e = self.default_para.clone();
        if let Some(s) = style.and_then(|s| self.para_styles.get(s)) {
            e.overlay(s);
        }
        if let Some(ppr) = own {
            e.overlay(&ParaExtras::read(ppr));
        }
        e
    }
}
