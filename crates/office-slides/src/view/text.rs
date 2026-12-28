//! Text in shapes and table cells: paragraphs with what they inherit (placeholder, layout and
//! master list styles), bullets and automatic numbers, the body's insets and anchoring, and
//! PowerPoint's shrink-on-overflow scaling, turned into what the engine lays out.

use std::sync::Arc;

use office_core::drawing::{Color, Rgba};
use office_core::formats::dml;
use office_core::model::{Align, Document, Frame, FrameContent, LineSpacing, ParaProps, Paragraph, Run, RunProps, Slide};
use office_core::symbols;
use office_core::units::Emu;
use office_core::xml::{ns, Element};
use office_engine::flow::{BlockBox, FlowLayout, Keep, ParaBox};
use office_engine::para::{self, Ctx, Item, ItemKind, Label, ParaSpec, Spacing, StyleId, Tab, TabKind};
use office_engine::pos::Path;
use office_engine::style::TextStyle;
use office_engine::text;

use super::art::{Art, ArtSet};
use super::letters::Looks;
use super::math::{self, Equations};

pub(crate) const LVL_NAMES: [&str; 9] = ["lvl1pPr", "lvl2pPr", "lvl3pPr", "lvl4pPr", "lvl5pPr", "lvl6pPr", "lvl7pPr", "lvl8pPr", "lvl9pPr"];

pub fn emu_px(e: Emu) -> f64 {
    e.0 as f64 / 9525.0
}

/// A text body's own settings (`a:bodyPr`), with what it inherits.
#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    /// Left, top, right, bottom, in pixels.
    pub insets: [f64; 4],
    /// 0 top, 1 middle, 2 bottom.
    pub anchor: u8,
    pub wrap: bool,
    /// `normAutofit`'s font scale and line spacing reduction, as fractions.
    pub font_scale: f64,
    pub spacing_cut: f64,
    /// Turned text: 90 (`vert`), 270 (`vert270`), or 0.
    pub vertical: i32,
    /// East Asian characters stand upright in turned text (`eaVert`).
    pub upright: bool,
    /// How many columns the text runs in, the space between them, and whether they go from the right.
    pub columns: usize,
    pub column_gap: f64,
    pub columns_rtl: bool,
    /// The box takes its text's size (`spAutoFit`; see `autofit`).
    pub fits: bool,
}

impl Default for Body {
    fn default() -> Body {
        Body {
            insets: [9.6, 4.8, 9.6, 4.8],
            anchor: 0,
            wrap: true,
            font_scale: 1.0,
            spacing_cut: 0.0,
            vertical: 0,
            upright: false,
            columns: 1,
            column_gap: 0.0,
            columns_rtl: false,
            fits: false,
        }
    }
}

impl Body {
    /// The settings in one body-properties element (`a:bodyPr`, or Word's `wps:bodyPr`).
    pub fn of(pr: &Element) -> Body {
        let mut b = Body::default();
        b.apply(pr);
        b
    }

    fn apply(&mut self, pr: &Element) {
        let ins = |k: &str| pr.attr(k).and_then(|v| v.parse::<f64>().ok()).map(|v| v / 9525.0);
        for (i, k) in ["lIns", "tIns", "rIns", "bIns"].iter().enumerate() {
            if let Some(v) = ins(k) {
                self.insets[i] = v;
            }
        }
        match pr.attr("anchor") {
            Some("ctr") => self.anchor = 1,
            Some("b") => self.anchor = 2,
            Some("t") => self.anchor = 0,
            _ => {}
        }
        match pr.attr("wrap") {
            Some("none") => self.wrap = false,
            Some("square") => self.wrap = true,
            _ => {}
        }
        if let Some(fit) = pr.child(ns::A, "normAutofit") {
            self.font_scale = fit.attr("fontScale").and_then(|v| v.parse::<f64>().ok()).map(|v| v / 100_000.0).unwrap_or(1.0);
            self.spacing_cut = fit.attr("lnSpcReduction").and_then(|v| v.parse::<f64>().ok()).map(|v| v / 100_000.0).unwrap_or(0.0);
        } else if pr.child(ns::A, "noAutofit").is_some() || pr.child(ns::A, "spAutoFit").is_some() {
            self.font_scale = 1.0;
            self.spacing_cut = 0.0;
        }
        if let Some(fit) = pr.elements().find(|e| ["normAutofit", "noAutofit", "spAutoFit"].iter().any(|n| e.is(ns::A, n))) {
            self.fits = fit.is(ns::A, "spAutoFit");
        }
        if let Some(vert) = pr.attr("vert") {
            self.upright = vert == "eaVert";
        }
        match pr.attr("vert") {
            Some("vert") | Some("eaVert") => self.vertical = 90,
            Some("vert270") => self.vertical = 270,
            Some("horz") => self.vertical = 0,
            _ => {}
        }
        if let Some(n) = pr.attr("numCol").and_then(|v| v.parse::<usize>().ok()) {
            self.columns = n.clamp(1, 16);
        }
        if let Some(gap) = ins("spcCol") {
            self.column_gap = gap.max(0.0);
        }
        if let Some(rtl) = pr.attr("rtlCol").and_then(office_core::units::parse_bool) {
            self.columns_rtl = rtl;
        }
    }

    /// A box's sides (left, top, right, bottom) as the text's own, when it's turned: the top of text
    /// that runs down is on the right.
    fn turned<T: Copy>(&self, [l, t, r, b]: [T; 4]) -> [T; 4] {
        match self.vertical {
            90 => [t, r, b, l],
            270 => [b, l, t, r],
            _ => [l, t, r, b],
        }
    }

    /// The insets by the text's own sides. The file has them by the box's.
    pub fn text_insets(&self) -> [f64; 4] {
        self.turned(self.insets)
    }

    /// Where the text goes in its own space (see [`super::draw::Boxed::for_text`]), from the text
    /// rectangle of the shape in `b`.
    pub fn text_room(&self, (l, t, r, bottom): (f64, f64, f64, f64), b: &super::draw::Boxed) -> (f64, f64, f64, f64) {
        // A mirrored shape has its rectangle on the other side, while the text stays readable.
        let (l, r) = if b.mirrored() { (b.w - r, b.w - l) } else { (l, r) };
        let [left, top, right, below] = self.turned([l, t, b.w - r, b.h - bottom]);
        let (w, h) = if self.vertical != 0 { (b.h, b.w) } else { (b.w, b.h) };
        (left, top, w - right, h - below)
    }

    /// How many columns the text is laid out in, and how wide each is, in a box `width` wide.
    fn column_size(&self, width: f64) -> (usize, f64) {
        let n = if self.wrap { self.columns } else { 1 };
        (n, ((width - self.column_gap * (n - 1) as f64) / n as f64).max(1.0))
    }
}

/// Where a shape's text goes: laid out as one tall flow, then cut into columns.
pub struct TextFlow {
    pub flow: FlowLayout,
    /// Each column's stretch of the flow (from and to), and its left edge. Never empty.
    pub columns: Vec<(f64, f64, f64)>,
    pub equations: Equations,
}

/// Where in `flow` the columns after the first start, of `n` that are `room` high: at the first line
/// that doesn't fit in the one before, without the space before it.
fn column_tops(flow: &FlowLayout, n: usize, room: f64) -> Vec<f64> {
    let (mut tops, mut top) = (Vec::new(), 0.0);
    for p in flow.blocks.iter().filter_map(|b| if let BlockBox::Para(p) = b { Some(p) } else { None }) {
        for l in &p.layout.lines {
            if tops.len() + 1 >= n {
                return tops;
            }
            let y = p.y + l.top;
            if y > top && y + l.height > top + room + 0.5 {
                tops.push(y);
                top = y;
            }
        }
    }
    tops
}

/// How high `n` columns have to be at least for `flow`, which is `height` high, to fit in them.
pub fn least_room(flow: &FlowLayout, n: usize, height: f64) -> f64 {
    if n < 2 {
        return height;
    }
    let last = |room: f64| height - column_tops(flow, n, room).last().copied().unwrap_or(0.0);
    let (mut low, mut high) = (0.0, height);
    while high - low > 0.01 {
        let room = (low + high) / 2.0;
        if last(room) > room + 0.5 {
            low = room;
        } else {
            high = room;
        }
    }
    // A line can be a hair higher than its column, so the tallest one says.
    let tops = column_tops(flow, n, high);
    let bottom = |end: Option<&f64>| {
        let lines = flow.blocks.iter().filter_map(|b| if let BlockBox::Para(p) = b { Some(p) } else { None });
        let ends = lines.flat_map(|p| p.layout.lines.iter().map(|l| (p.y + l.top, p.y + l.top + l.height)));
        end.map_or(height, |end| ends.filter(|l| l.0 < *end).fold(0.0, |a, l| l.1.max(a)))
    };
    (0..=tops.len()).map(|i| bottom(tops.get(i)) - if i > 0 { tops[i - 1] } else { 0.0 }).fold(0.0, f64::max)
}

impl TextFlow {
    /// Cuts `flow` into `body`'s columns, each `room` high; the last one takes what's left.
    pub fn new(flow: FlowLayout, body: &Body, width: f64, room: f64) -> TextFlow {
        let (n, column) = body.column_size(width);
        let left = |i: usize| (column + body.column_gap) * if body.columns_rtl { n - 1 - i } else { i } as f64;
        let mut columns = vec![(f64::MIN, f64::MAX, left(0))];
        for y in column_tops(&flow, n, room) {
            columns.last_mut().unwrap().1 = y;
            columns.push((y, f64::MAX, left(columns.len())));
        }
        TextFlow { flow, columns, equations: Equations::default() }
    }

    /// The tallest column's height.
    pub fn height(&self) -> f64 {
        self.columns.iter().map(|c| c.1.min(self.flow.height) - c.0.max(0.0)).fold(0.0, f64::max)
    }

    /// How far what's at `y` in the flow moves to be in its column.
    pub fn shift(&self, y: f64) -> (f64, f64) {
        let c = self.columns.iter().rfind(|c| c.0 <= y + 0.01).unwrap_or(&self.columns[0]);
        (c.2, -c.0.max(0.0))
    }

    /// The column nearest to `x` from the text's left.
    fn column_at(&self, x: f64) -> (f64, f64, f64) {
        let mut near = &self.columns[0];
        for c in &self.columns[1..] {
            let (inside, near_inside) = (c.2 <= x + 0.01, near.2 <= x + 0.01);
            if (inside && !near_inside) || (inside == near_inside && (c.2 > near.2) == inside) {
                near = c;
            }
        }
        *near
    }

    /// The point in the flow at (`x`, `y`) from the text's top left: in the column nearest to it, and
    /// not past its last line, into the next one.
    pub fn at(&self, x: f64, y: f64) -> (f64, f64) {
        let (from, to, left) = self.column_at(x);
        (x - left, (y + from.max(0.0)).min(to - 0.02))
    }

    /// [`TextFlow::at`], or nothing above or below the column's text.
    pub fn inside(&self, x: f64, y: f64) -> Option<(f64, f64)> {
        let (from, to, left) = self.column_at(x);
        let at = y + from.max(0.0);
        (at >= from && at < to).then_some((x - left, at))
    }
}

/// The list-style elements a frame's paragraphs inherit, least specific first: the master's
/// text style (or the presentation's default for text outside placeholders), the master's
/// placeholder, the layout's placeholder, and the frame's own `a:lstStyle`.
pub struct Cascade<'a> {
    pub lists: Vec<&'a Element>,
    pub bodies: Vec<&'a Element>,
    /// Shape properties to fall back on for fill and line: master's, then layout's placeholder.
    pub sp_prs: Vec<&'a Element>,
    /// The part each of those is in.
    pub sp_parts: Vec<&'a str>,
    pub styles: Vec<&'a Element>,
}

pub fn cascade<'a>(doc: &'a Document, art: &'a ArtSet, slide: &Slide, frame: &'a Frame) -> Cascade<'a> {
    let (layout, master) = art.chain(slide.layout.as_deref());
    cascade_with(doc, layout, master, frame)
}

pub fn cascade_with<'a>(doc: &'a Document, layout: Option<&'a Art>, master: Option<&'a Art>, frame: &'a Frame) -> Cascade<'a> {
    let mut c = Cascade { lists: Vec::new(), bodies: Vec::new(), sp_prs: Vec::new(), sp_parts: Vec::new(), styles: Vec::new() };
    let ph = frame.placeholder.as_ref().map(|p| (p.kind.as_deref().unwrap_or("obj"), p.index));
    match ph {
        Some((kind, index)) => {
            let from_layout = layout.and_then(|l| l.matching(kind, index));
            let master_kind = from_layout.map(|p| p.kind.as_str()).unwrap_or(kind);
            let from_master = master.and_then(|m| m.matching(master_kind, None));
            let fam = super::art::family(master_kind);
            let style_name = match fam {
                "title" => "titleStyle",
                "other" => "otherStyle",
                _ => "bodyStyle",
            };
            if let Some(s) = master.and_then(|m| m.tx_styles.as_ref()).and_then(|t| t.child(ns::P, style_name)) {
                c.lists.push(s);
            }
            for (p, art) in [(from_master, master), (from_layout, layout)].into_iter().filter_map(|(p, art)| p.zip(art)) {
                c.lists.extend(p.lst_style.as_ref());
                c.bodies.extend(p.body_pr.as_ref());
                c.sp_prs.extend(p.sp_pr.as_ref());
                c.sp_parts.extend(p.sp_pr.as_ref().map(|_| art.part.as_str()));
                c.styles.extend(p.style.as_ref());
            }
        }
        None => {
            if let Some(d) = doc.origin.get().and_then(|o| o.child(ns::P, "defaultTextStyle")) {
                c.lists.push(d);
            }
        }
    }
    if let FrameContent::Shape { text: Some(body), .. } = &frame.content {
        if let Some(o) = body.origin.get() {
            c.lists.extend(o.child(ns::A, "lstStyle"));
            c.bodies.extend(o.child(ns::A, "bodyPr"));
        }
    }
    c
}

impl Cascade<'_> {
    pub fn body(&self) -> Body {
        let mut b = Body::default();
        for pr in &self.bodies {
            b.apply(pr);
        }
        b
    }

    /// The paragraph-property elements a paragraph at `level` inherits, then its own.
    fn levels<'b>(&'b self, level: usize, own: Option<&'b Element>) -> Vec<&'b Element> {
        let name = LVL_NAMES[level.min(8)];
        let mut out: Vec<&Element> = self.lists.iter().filter_map(|l| l.child(ns::A, name)).collect();
        out.extend(own);
        out
    }
}

/// A paragraph's bullet, from its properties and what they inherit.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Bullet {
    /// A character bullet, or an automatic number scheme (`arabicPeriod`…) with its start.
    pub char: Option<String>,
    pub auto: Option<(String, u32)>,
    pub font: Option<String>,
    pub color: Option<Color>,
    /// Size relative to the text, as a fraction.
    pub size: Option<f64>,
}

fn bullet_of(levels: &[&Element]) -> Bullet {
    let mut b = Bullet::default();
    for el in levels {
        if el.child(ns::A, "buNone").is_some() {
            b.char = None;
            b.auto = None;
        }
        if let Some(c) = el.child(ns::A, "buChar") {
            b.char = c.attr("char").map(str::to_string);
            b.auto = None;
        }
        if let Some(a) = el.child(ns::A, "buAutoNum") {
            b.auto = Some((
                a.attr("type").unwrap_or("arabicPeriod").to_string(),
                a.attr("startAt").and_then(|v| v.parse::<u32>().ok()).filter(|&n| n > 0).unwrap_or(1),
            ));
            b.char = None;
        }
        if let Some(f) = el.child(ns::A, "buFont") {
            b.font = f.attr("typeface").map(str::to_string);
        }
        if el.child(ns::A, "buFontTx").is_some() {
            b.font = None;
        }
        if let Some(c) = el.child(ns::A, "buClr").and_then(Color::in_drawingml) {
            b.color = Some(c);
        }
        if el.child(ns::A, "buClrTx").is_some() {
            b.color = None;
        }
        if let Some(s) = el.child(ns::A, "buSzPct").and_then(|s| s.attr("val")).and_then(|v| v.parse::<f64>().ok()) {
            b.size = Some(s / 100_000.0);
        }
        if el.child(ns::A, "buSzTx").is_some() {
            b.size = None;
        }
    }
    b
}

/// Percent spacing before or after (`spcPct`), as a fraction of the line, from the cascade.
fn spacing_pct(levels: &[&Element], local: &str) -> Option<f64> {
    levels.iter().rev().find_map(|el| {
        let s = el.child(ns::A, local)?;
        if s.child(ns::A, "spcPts").is_some() {
            return Some(None);
        }
        Some(s.child(ns::A, "spcPct").and_then(|p| p.attr("val")).and_then(|v| v.parse::<f64>().ok()).map(|v| v / 100_000.0))
    })?
}

/// An automatic number in one of PowerPoint's schemes.
pub fn auto_number(n: u32, scheme: &str) -> String {
    let roman = |mut n: u32| {
        if n == 0 || n > 3999 {
            return n.to_string();
        }
        let table = [
            (1000, "m"),
            (900, "cm"),
            (500, "d"),
            (400, "cd"),
            (100, "c"),
            (90, "xc"),
            (50, "l"),
            (40, "xl"),
            (10, "x"),
            (9, "ix"),
            (5, "v"),
            (4, "iv"),
            (1, "i"),
        ];
        let mut s = String::new();
        for (v, r) in table {
            while n >= v {
                s.push_str(r);
                n -= v;
            }
        }
        s
    };
    let alpha = |n: u32| {
        if n == 0 || n > 18_278 {
            return n.to_string();
        }
        let n = n - 1;
        let c = (b'a' + (n % 26) as u8) as char;
        c.to_string().repeat(n as usize / 26 + 1)
    };
    let (body, wrap) = if let Some(rest) = scheme.strip_prefix("arabic") {
        (n.to_string(), rest)
    } else if let Some(rest) = scheme.strip_prefix("alphaLc") {
        (alpha(n), rest)
    } else if let Some(rest) = scheme.strip_prefix("alphaUc") {
        (alpha(n).to_uppercase(), rest)
    } else if let Some(rest) = scheme.strip_prefix("romanLc") {
        (roman(n), rest)
    } else if let Some(rest) = scheme.strip_prefix("romanUc") {
        (roman(n).to_uppercase(), rest)
    } else {
        (n.to_string(), "Period")
    };
    match wrap {
        "ParenBoth" => format!("({body})"),
        "ParenR" => format!("{body})"),
        "Plain" => body,
        "Minus" => format!("- {body} -"),
        _ => format!("{body}."),
    }
}

/// Everything needed to turn colors in a slide into paint.
pub struct Paint<'a> {
    pub doc: &'a Document,
    slide: &'a Slide,
    colors: crate::SlideColorMap<'a>,
    fonts: Option<&'a office_core::drawing::Theme>,
}

impl<'a> Paint<'a> {
    pub fn new(doc: &'a Document, slide: &'a Slide) -> Self {
        Self { doc, slide, colors: crate::SlideColorMap::new(doc, slide), fonts: doc.theme.as_ref() }
    }

    pub(crate) fn with_templates(
        doc: &'a Document,
        slide: &'a Slide,
        layout: Option<&'a crate::Template>,
        master: Option<&'a crate::Template>,
    ) -> Self {
        Self { doc, slide, colors: crate::SlideColorMap::with_templates(doc, slide, layout, master), fonts: doc.theme.as_ref() }
    }

    /// The same slide with another theme's colors and fonts.
    pub(crate) fn on_theme<'b>(&self, theme: &'b office_core::drawing::Theme) -> Paint<'b>
    where
        'a: 'b,
    {
        Paint { doc: self.doc, slide: self.slide, colors: self.colors.on_theme(theme), fonts: Some(theme) }
    }

    pub(super) fn color_maps(&self) -> impl std::hash::Hash + '_ {
        (&self.colors.slide_map, self.colors.layout_map, self.colors.master_map)
    }

    /// The slide's number, counting from the presentation's first (`firstSlideNum`).
    fn slide_number(&self) -> Option<i64> {
        let index = super::slides_of(self.doc).iter().position(|s| std::ptr::eq(s, self.slide))?;
        let first = self.doc.origin.get().and_then(|o| o.attr("firstSlideNum")).and_then(|n| n.parse().ok()).unwrap_or(1);
        Some(first + index as i64)
    }

    pub fn color(&self, c: &Color) -> Rgba {
        self.colors.resolve(c)
    }

    pub(super) fn slide(&self) -> &'a Slide {
        self.slide
    }

    pub(crate) fn color_with_override(&self, c: &Color, override_map: Option<&Element>) -> Rgba {
        self.colors.resolve_with_override(c, override_map)
    }

    pub(crate) fn theme(&self) -> Option<&'a office_core::drawing::Theme> {
        self.colors.theme()
    }

    /// The theme's minor (body) font: what text without a font is in.
    pub fn body_font(&self) -> String {
        self.fonts.map(|t| t.fonts.minor.latin.clone()).filter(|f| !f.is_empty()).unwrap_or_else(|| "Calibri".into())
    }
}

/// The default text size in PowerPoint when nothing sets one: 18 pt.
const DEFAULT_PX: f64 = 18.0 * 96.0 / 72.0;

/// How far apart PowerPoint sets single-spaced lines, times the text's size, whatever its font.
pub const LINE_EM: f64 = 1.2;

/// How tall a line of text of the default size is, in pixels.
pub const DEFAULT_LINE: f64 = DEFAULT_PX * LINE_EM;

/// Text body specs, laid out down `width` pixels, ready to draw and edit. `paragraphs` and
/// `resolved` pair up (see [`crate::resolve`]); `text_color` is the shape style's font color, the
/// default for text that doesn't set one.
#[allow(clippy::too_many_arguments)]
pub fn layout_body(
    ctx: &mut Ctx,
    cache: &mut office_engine::flow::Cache,
    paint: &Paint,
    cascade: &Cascade,
    body: &Body,
    paragraphs: &[Paragraph],
    resolved: &[(ParaProps, Vec<RunProps>)],
    text_color: Option<&Color>,
    width: f64,
    caret: Option<usize>,
    mut looks: Option<&mut Looks>,
    mut equations: Option<&mut Equations>,
) -> FlowLayout {
    let (_, width) = body.column_size(width);
    let mut blocks = Vec::with_capacity(paragraphs.len());
    let mut counters = [0u32; 9];
    let mut prev_level: Option<usize> = None;
    for (i, p) in paragraphs.iter().enumerate() {
        let empty = (ParaProps::default(), Vec::new());
        let (pp, runs) = resolved.get(i).unwrap_or(&empty);
        let level = p.props.level.or(pp.level).unwrap_or(0).min(8) as usize;
        let own = p.origin.get().and_then(|o| o.child(ns::A, "pPr"));
        let levels = cascade.levels(level, own);
        let bullet = bullet_of(&levels);
        let spec = para_spec(
            ctx,
            paint,
            body,
            p,
            pp,
            runs,
            &levels,
            &bullet,
            &mut counters,
            &mut prev_level,
            level,
            text_color,
            i == 0,
            caret == Some(i),
            looks.as_deref_mut(),
            (&Path::top(i as u32), width),
            equations.as_deref_mut(),
        );
        let layout = cache.layout_by_key(ctx, &spec, width);
        blocks.push(BlockBox::Para(ParaBox {
            path: Path::top(i as u32),
            spec: Arc::new(spec),
            layout,
            keep: Keep::default(),
            y: 0.0,
            around: None,
        }));
    }
    let height = office_engine::flow::restack(&mut blocks, false);
    FlowLayout { blocks, height, ..Default::default() }
}

/// One paragraph's spec with nothing inherited but `runs` (text in a table cell). `at` is where it is,
/// and how wide.
#[allow(clippy::too_many_arguments)]
pub fn cell_spec(
    ctx: &mut Ctx,
    paint: &Paint,
    p: &Paragraph,
    runs: &[RunProps],
    text_color: Option<&Color>,
    looks: Option<&mut Looks>,
    at: (&Path, f64),
    equations: &mut Equations,
    above: &[office_core::model::Block],
) -> ParaSpec {
    let body = Body { insets: [0.0; 4], ..Body::default() };
    let mut pp = p.props.clone();
    pp.level = Some(0);
    let own = p.origin.get().and_then(|o| o.child(ns::A, "pPr"));
    let levels: Vec<&Element> = own.into_iter().collect();
    let bullet = bullet_of(&levels);
    let numbered = |b: &&office_core::model::Block| {
        let office_core::model::Block::Paragraph(p) = b else { return false };
        let own = p.origin.get().and_then(|o| o.child(ns::A, "pPr"));
        !text::flat(p).text.trim().is_empty() && own.is_some_and(|own| bullet_of(&[own]).auto.is_some())
    };
    let mut counters = [0; 9];
    counters[0] = if bullet.auto.is_some() { above.iter().filter(numbered).count() as u32 } else { 0 };
    para_spec(
        ctx,
        paint,
        &body,
        p,
        &pp,
        runs,
        &levels,
        &bullet,
        &mut counters,
        &mut Some(0),
        0,
        text_color,
        above.is_empty(),
        false,
        looks,
        at,
        Some(equations),
    )
}

#[allow(clippy::too_many_arguments)]
fn para_spec(
    ctx: &mut Ctx,
    paint: &Paint,
    body: &Body,
    p: &Paragraph,
    pp: &ParaProps,
    runs: &[RunProps],
    levels: &[&Element],
    bullet: &Bullet,
    counters: &mut [u32; 9],
    prev_level: &mut Option<usize>,
    level: usize,
    text_color: Option<&Color>,
    first: bool,
    caret: bool,
    mut looks: Option<&mut Looks>,
    (at, width): (&Path, f64),
    mut equations: Option<&mut Equations>,
) -> ParaSpec {
    let scale = body.font_scale;
    let px = |e: Option<Emu>| e.map(emu_px).unwrap_or(0.0);
    let room = if body.wrap { (width - px(pp.indent_start) - px(pp.indent_end)).max(1.0) } else { f64::MAX };
    let inherited_spacing = levels.iter().rev().find_map(|l| letter_spacing(l.child(ns::A, "defRPr")?));
    let casts = |p: &Element| p.child(ns::A, "effectLst").map(|_| super::effects::of_text(paint, p));
    let inherited_shadow = levels.iter().rev().find_map(|l| casts(l.child(ns::A, "defRPr")?)).flatten();
    // What a run's letters are drawn with, from its `a:rPr` and whether a color was picked for it here.
    let mut look_of = |own: Option<&Element>, picked: bool| looks.as_mut().map_or((0, None), |l| l.number(paint, own, picked, levels));
    // `own` is a run's or field's `a:rPr`, for what the model doesn't hold.
    let style_of = |ctx: &mut Ctx, props: &RunProps, link: Link, own: Option<&Element>, (look, near): (u32, Option<Rgba>)| -> StyleId {
        let mut props = props.clone();
        if props.font.is_none() {
            props.font = Some(paint.body_font());
        }
        if let Some(size) = props.size {
            props.size = Some(office_core::units::FontSize(((size.0 as f64) * scale).round() as u32));
        }
        if link == Link::Themed {
            props.color = Some(Color::scheme("hlink"));
        } else if props.color.is_none() {
            props.color = Some(text_color.cloned().unwrap_or_else(|| Color::scheme("tx1")));
        }
        if link != Link::No && props.underline.is_none() {
            props.underline = Some("single".into());
        }
        let mut s = TextStyle::from_props(&props, DEFAULT_PX * scale, &|c| paint.color(c));
        s.link = link != Link::No;
        s.letter_spacing = own.and_then(letter_spacing).or(inherited_spacing).unwrap_or(0.0);
        s.shadow = own.and_then(casts).unwrap_or(inherited_shadow);
        if link != Link::Themed {
            s.look = look;
            s.color = near.unwrap_or(s.color);
        }
        ctx.styles.add(ctx.measure, s)
    };
    let first_props = runs.first().cloned().unwrap_or_default();
    let mark_props = {
        let mut m = first_props.clone();
        if let Some(own) = &p.mark {
            m.overlay(own);
        }
        m
    };
    let mark = style_of(ctx, &mark_props, Link::No, None, (0, None));
    let flat = text::flat(p);
    let mut items: Vec<Item> = Vec::with_capacity(p.content.len() + 2);
    let mut run_i = 0;
    let mut field_i = p.runs().count();
    let mut first_look = None;
    let mut display_math = None;
    for (i, inline) in p.content.iter().enumerate() {
        let (start, end) = flat.spans[i];
        match inline {
            office_core::model::Inline::Text(r) => {
                let props = runs.get(run_i).cloned().unwrap_or_else(|| first_props.clone());
                run_i += 1;
                let own = r.origin.get().and_then(|o| o.child(ns::A, "rPr"));
                let link = Link::of(r);
                let look = look_of(own, r.props.color.is_some());
                first_look.get_or_insert(look);
                let style = style_of(ctx, &props, link, own, look);
                // Characters of a symbol font (an arrow in Wingdings) have a font of their own.
                let symbol = own
                    .and_then(|o| o.child(ns::A, "sym")?.attr("typeface"))
                    .filter(|f| symbols::text_font(f).is_some() && r.text.contains(is_symbol))
                    .map(|f| style_of(ctx, &RunProps { font: Some(f.to_string()), ..props.clone() }, link, own, look))
                    .unwrap_or(style);
                let first = items.len();
                for (k, c) in r.text.char_indices() {
                    let kind = match c {
                        '\t' => ItemKind::Tab(style),
                        '\n' | '\u{b}' => ItemKind::Break(style),
                        _ => ItemKind::Text(if is_symbol(c) { symbol } else { style }),
                    };
                    let (from, to) = (start + k as u32, start + (k + c.len_utf8()) as u32);
                    match items[first..].last_mut() {
                        Some(last) if matches!(kind, ItemKind::Text(_)) && last.kind == kind => last.end = to,
                        _ => items.push(Item { start: from, end: to, kind }),
                    }
                }
            }
            office_core::model::Inline::Break { .. } => items.push(Item { start, end, kind: ItemKind::Break(mark) }),
            office_core::model::Inline::Image(_) => items.push(Item { start, end, kind: ItemKind::Hidden }),
            office_core::model::Inline::Raw { xml } => {
                if let Some((equation, all)) = math::equation(xml).zip(equations.as_deref_mut()) {
                    let props = runs.get(field_i).cloned().unwrap_or_else(|| {
                        let mut props = first_props.clone();
                        props.overlay(&math::run_props(equation));
                        props
                    });
                    field_i += 1;
                    let style = style_of(ctx, &props, Link::No, None, (0, None));
                    let (px, color) = (ctx.styles.get(style).full_px, ctx.styles.get(style).color);
                    if let Some((width, height, depth)) = all.place(paint, (at, i as u32), equation, px, room, color) {
                        display_math = math::display_align(equation);
                        items.push(Item { start, end, kind: ItemKind::Object { width, height, depth, inline: i as u32 } });
                        continue;
                    }
                }
                // Fields (slide number, date) show their text.
                let mut shown: String = xml.descendant(ns::A, "t").map(|t| t.text()).unwrap_or_default();
                let mut style = mark;
                if xml.is(ns::A, "fld") {
                    if let Some(props) = runs.get(field_i) {
                        let own = xml.child(ns::A, "rPr");
                        style = style_of(ctx, props, Link::No, own, look_of(own, false));
                    }
                    field_i += 1;
                    if let Some(n) = paint.slide_number().filter(|_| xml.attr("type") == Some("slidenum")) {
                        shown = n.to_string();
                    }
                    // A date that keeps up with the calendar.
                    if let Some(kind) = xml.attr("type").filter(|t| t.starts_with("datetime")) {
                        let lang = xml.child(ns::A, "rPr").and_then(|r| r.attr("lang")).unwrap_or_default();
                        shown = ctx.host.date(kind, lang).unwrap_or(shown);
                    }
                }
                if shown.is_empty() {
                    items.push(Item { start, end, kind: ItemKind::Hidden });
                } else {
                    items.push(Item { start, end, kind: ItemKind::Atomic { text: shown, style, inline: i as u32 } });
                }
            }
        }
    }

    // Bullets and numbers: an empty paragraph shows none, as in PowerPoint, unless the caret is in it.
    let has_text = !flat.text.trim().is_empty() || caret;
    if prev_level.is_none_or(|l| l < level) {
        for c in counters.iter_mut().skip(level) {
            *c = 0;
        }
    }
    // A bullet without a color of its own is drawn as the first run is.
    let bullet_look = first_look.filter(|_| bullet.color.is_none()).unwrap_or_default();
    let label = if !has_text {
        None
    } else if let Some(ch) = &bullet.char {
        let mut props = first_props.clone();
        if let Some(f) = &bullet.font {
            if symbols::text_font(f).is_none() {
                props.font = Some(f.clone());
            }
        }
        if let Some(c) = &bullet.color {
            props.color = Some(c.clone());
        }
        if let Some(k) = bullet.size {
            props.size = Some(office_core::units::FontSize(((props.size.map(|s| s.0 as f64).unwrap_or(1800.0)) * k).round() as u32));
        }
        props.underline = None;
        props.bold = None;
        Some(Label {
            text: symbol_bullet(bullet.font.as_deref(), ch),
            style: style_of(ctx, &props, Link::No, None, bullet_look),
            before: 0.0,
            after: None,
            picture: None,
        })
    } else if let Some((scheme, start)) = &bullet.auto {
        counters[level] = counters[level].saturating_add(1);
        let n = start.saturating_add(counters[level] - 1);
        let mut props = first_props.clone();
        if let Some(c) = &bullet.color {
            props.color = Some(c.clone());
        }
        props.underline = None;
        Some(Label {
            text: auto_number(n, scheme),
            style: style_of(ctx, &props, Link::No, None, bullet_look),
            before: 0.0,
            after: None,
            picture: None,
        })
    } else {
        None
    };
    if has_text {
        *prev_level = Some(level);
    }

    // An equation set apart keeps to its own place, unless there's text beside it.
    let display_math = display_math.filter(|_| !items.iter().any(|i| matches!(i.kind, ItemKind::Text(_) | ItemKind::Atomic { .. })));
    let size_px = first_props.size.map(|s| s.points() * 96.0 / 72.0).unwrap_or(DEFAULT_PX) * scale;
    // Spacing in points, which shrinking the text to fit leaves alone, or as a share of a line.
    let line = size_px * LINE_EM;
    let space_before = if first { 0.0 } else { spacing_pct(levels, "spcBef").map(|f| f * line).unwrap_or_else(|| px(pp.space_before)) };
    let space_after = spacing_pct(levels, "spcAft").map(|f| f * line).unwrap_or_else(|| px(pp.space_after));
    let spacing = match pp.line_spacing {
        Some(LineSpacing::Multiple(m)) => Spacing::Multiple((m.fraction() - body.spacing_cut).max(0.1)),
        Some(LineSpacing::Exactly(e)) => Spacing::Exactly(emu_px(e) * scale),
        Some(LineSpacing::AtLeast(e)) => Spacing::AtLeast(emu_px(e) * scale),
        None => Spacing::Multiple((1.0 - body.spacing_cut).max(0.1)),
    };
    ParaSpec {
        text: flat.text,
        items,
        align: display_math.unwrap_or(match pp.align {
            Some(Align::Center) => para::Align::Center,
            Some(Align::Right) => para::Align::Right,
            Some(Align::Justify | Align::Distribute) => para::Align::Justify,
            _ => para::Align::Left,
        }),
        // DrawingML's `algn` names sides, and `marL` is the start margin.
        rtl: pp.rtl == Some(true),
        indent_start: px(pp.indent_start),
        indent_end: px(pp.indent_end),
        first_line: px(pp.indent_first_line),
        space_before,
        space_after,
        spacing,
        // Word spaces a diagram's text by its fonts, as it does the document's.
        line_em: matches!(paint.doc.body, office_core::model::Body::Slides { .. }).then_some(LINE_EM),
        tabs: levels
            .iter()
            .rev()
            .find_map(|l| l.child(ns::A, "tabLst"))
            .map(|l| tab_stops(l, decimal_mark(first_props.lang.as_deref())))
            .unwrap_or_default(),
        default_tab: levels.iter().rev().find_map(|l| emu_attr(l, "defTabSz")).unwrap_or(96.0),
        label,
        mark,
        nowrap: !body.wrap,
        ..ParaSpec::plain("", mark)
    }
}

/// What a linked run looks like.
#[derive(Copy, Clone, Debug, PartialEq)]
enum Link {
    No,
    /// In the theme's link color, whatever the run's own is.
    Themed,
    /// In its own color, as the file or a color picked here says.
    Own,
}

impl Link {
    fn of(r: &Run) -> Link {
        let origin = r.origin.get();
        let clicked = origin.and_then(|o| o.child(ns::A, "rPr")).is_some_and(dml::has_click);
        if !clicked && r.link.is_none() {
            Link::No
        } else if origin.is_some_and(dml::link_keeps_color) {
            Link::Own
        } else {
            Link::Themed
        }
    }
}

/// A character in a symbol font's own range.
fn is_symbol(c: char) -> bool {
    ('\u{F020}'..='\u{F0FF}').contains(&c)
}

/// `a:rPr`'s spacing between letters (`spc`, hundredths of a point), in pixels.
fn letter_spacing(rpr: &Element) -> Option<f64> {
    rpr.attr("spc")?.parse::<f64>().ok().map(|v| v / 75.0)
}

/// A length attribute in pixels.
fn emu_attr(el: &Element, name: &str) -> Option<f64> {
    el.attr(name)?.parse::<f64>().ok().map(|v| v / 9525.0)
}

/// What separates a number's decimals in `lang` (`de-DE`). PowerPoint goes by the computer's own
/// settings, which a file doesn't say, so the text's language is the closest there is.
fn decimal_mark(lang: Option<&str>) -> char {
    const COMMA: [&str; 25] = [
        "bg", "ca", "cs", "da", "de", "el", "es", "et", "fi", "fr", "hr", "hu", "id", "it", "lt", "lv", "nb", "nl", "pl", "pt", "ro", "ru",
        "sl", "sv", "tr",
    ];
    let (lang, region) = lang.and_then(|l| l.split_once('-')).unwrap_or_default();
    if COMMA.contains(&lang) && !matches!(region, "CH" | "LI" | "MX" | "US") {
        ','
    } else {
        '.'
    }
}

/// A paragraph's own tab stops (`a:tabLst`), nearest first. Decimal ones line numbers up on `mark`.
fn tab_stops(list: &Element, mark: char) -> Vec<Tab> {
    let stop = |t: &Element| {
        let kind = match t.attr("algn") {
            Some("ctr") => TabKind::Center,
            Some("r") => TabKind::Right,
            Some("dec") => TabKind::Decimal(mark),
            _ => TabKind::Left,
        };
        Some(Tab { pos: emu_attr(t, "pos")?, kind, leader: None })
    };
    // Put in order one by one: they're few, and a sort is 4 KB of code in Word's engine too.
    let mut out: Vec<Tab> = Vec::new();
    for tab in list.children_named(ns::A, "tab").take(256).filter_map(stop) {
        let at = out.iter().rposition(|t| t.pos <= tab.pos).map_or(0, |i| i + 1);
        out.insert(at, tab);
    }
    out
}

/// A bullet as text: a symbol font's as what it draws, one from a font not known here as the
/// likeliest bullet.
fn symbol_bullet(font: Option<&str>, ch: &str) -> String {
    match ch.chars().next() {
        Some(c) => match font.and_then(|f| symbols::unicode(f, c)) {
            Some(drawn) => drawn.to_string(),
            None if is_symbol(c) => "•".into(),
            None => ch.to_string(),
        },
        None => "•".into(),
    }
}
