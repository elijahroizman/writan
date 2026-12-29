//! How a Word paragraph or table looks: styles, lists, fields and pictures turned into what the
//! engine lays out.

use std::collections::{BTreeMap, HashMap};
use std::hash::Hash;
use std::sync::Arc;

use office_core::drawing::{said, say, Color, Rgb, Rgba, Theme};
use office_core::formats::docx::{cell_mark, name_theme_color, read_shading, theme_color, val};
use office_core::model::{Align, Block, Cell, Document, Inline, LineSpacing, ParaProps, Paragraph, RunProps, Table};
use office_core::symbols;
use office_core::units::Emu;
use office_core::xml::{ns, Element};
use office_engine::flow::{self, BlockBox, BorderLine, Cache, CellLook, FlowLayout, Keep, Resolver, TableLook};
use office_engine::para::{self, Ctx, FrameSide, Item, ItemKind, Label, ParaFrame, ParaSpec, Spacing, StyleId};
use office_engine::pos::{blocks_at, Path};
use office_engine::style::{Shadow, TextStyle};
use office_engine::{text, FxHashMap};

use super::extras::{Border, Borders, Extras, ParaExtras, RunExtras, TableLookStyle};
use super::style_ref;
use crate::{list_of, word, StyleKind};

/// What [`RunExtras`] reads from a run's own `w:rPr`.
const RUN_EXTRAS: [&str; 5] = ["shd", "bdr", "position", "w", "outline"];

pub fn emu_px(e: Emu) -> f64 {
    e.0 as f64 / 9525.0
}

/// Word's colors on screen: theme colors through the document's theme.
pub fn paint_color(theme: Option<&Theme>, c: &Color) -> Rgba {
    // A document without one has Office's.
    static OFFICE: std::sync::OnceLock<Theme> = std::sync::OnceLock::new();
    let scheme = |name: &str| -> Option<Rgb> {
        let theme = theme.unwrap_or_else(|| OFFICE.get_or_init(Theme::office));
        // Word's text and background names are the theme's dark and light slots.
        let slot = match name {
            "tx1" | "text1" => "dk1",
            "bg1" | "background1" => "lt1",
            "tx2" | "text2" => "dk2",
            "bg2" | "background2" => "lt2",
            "hyperlink" => "hlink",
            "followedHyperlink" => "folHlink",
            other => other,
        };
        theme.scheme_color(slot)
    };
    c.resolve(&scheme)
}

/// A color as the page says it: `RRGGBB`, with the theme's name for one of its (`8FAADC@accent1+40`).
pub(super) fn say_color(theme: Option<&Theme>, c: &Color) -> String {
    let shown = Rgba { alpha: 1.0, ..paint_color(theme, c) };
    // Word has how much lighter or darker in 255ths, rounded or cut off.
    let mut c = c.clone();
    for t in &mut c.transforms {
        let whole = (t.value + 500) / 1000 * 1000;
        if (t.value - whole).abs() <= 400 {
            t.value = whole;
        }
    }
    say(&c, shown).split_off(1)
}

/// The attributes a color's name in the theme is in, for `w:color` or a border, and for `w:shd`.
pub(super) const INK: [&str; 3] = ["themeColor", "themeTint", "themeShade"];
pub(super) const FILL: [&str; 3] = ["themeFill", "themeFillTint", "themeFillShade"];

/// What the page says a color that's `hex` in `el` is, with the theme's name if it has one there.
pub(super) fn named_color(el: &Element, keys: [&str; 3], hex: String) -> String {
    let name = theme_color(el, keys).map(|c| say_color(None, &c)).and_then(|c| c.split_once('@').map(|(_, name)| name.to_string()));
    name.map_or_else(|| hex.clone(), |name| format!("{hex}@{name}"))
}

/// Puts a color the page said in `el`: `at` says it, and `keys` the theme's name for it.
pub(super) fn put_color(el: &mut Element, at: &str, keys: [&str; 3], color: &str) {
    el.set_attr(ns::W, at, color.split('@').next().unwrap_or_default());
    match said(color) {
        Some(c) => name_theme_color(el, keys, &c),
        None => keys.iter().for_each(|k| drop(el.remove_attr(ns::W, k))),
    }
}

/// A color the page said, written one way.
pub(super) fn tidy_color(c: &str) -> String {
    c.split_once('@').map_or_else(|| c.to_ascii_uppercase(), |(hex, name)| format!("{}@{name}", hex.to_ascii_uppercase()))
}

/// What a field shows while the view lays out a page: its page number and the page count.
#[derive(Copy, Clone, Debug, Default)]
pub struct PageFields<'a> {
    pub page: u32,
    pub pages: u32,
    /// How many of them are the section's.
    pub section_pages: u32,
    /// Word's name for how the section writes its page numbers.
    pub format: &'static str,
    /// What goes before the page's number (see `WordView::chapter`).
    pub chapter: &'a str,
    /// What each `STYLEREF` comes to, by its instruction.
    pub styles: &'a [(String, String)],
}

pub struct WordResolver<'a> {
    pub doc: &'a Document,
    pub extras: &'a Extras,
    /// The story being laid out (body, a header, a note), for looking at neighbors.
    pub story: &'a [Block],
    /// List labels by paragraph path, for this story.
    pub labels: &'a HashMap<Path, String>,
    /// A preview's layout paths are local; its list labels are still keyed within the story.
    pub label_prefix: &'a [u32],
    pub fields: Option<PageFields<'a>>,
    /// The note being laid out, by id: its own reference mark (`w:footnoteRef`) shows its number.
    pub note: Option<(&'a str, crate::NoteKind)>,
    /// The section's line grid, in pixels.
    pub grid: Option<f64>,
    /// The page the body is on, for the tables the file places on it. Elsewhere they sit in the text.
    pub page: Option<super::floats::PageRoom>,
    /// Specs worked out before, by what they were worked out from (see [`spec_key`]).
    pub specs: &'a mut SpecCache,
}

pub(super) fn list_label<'a>(labels: &'a HashMap<Path, String>, prefix: &[u32], path: &Path) -> Option<&'a String> {
    if prefix.is_empty() {
        labels.get(path)
    } else {
        labels.get(&Path([prefix, &path.0].concat()))
    }
}

/// Paragraph specs by [`WordResolver::spec_key`], and table looks by what decides them, each
/// with the pass that last used it.
#[derive(Default)]
pub struct SpecCache {
    map: FxHashMap<u64, (Arc<ParaSpec>, Keep, u32)>,
    tables: FxHashMap<u64, (TableLook, u32)>,
    table_styles: HashMap<(usize, Option<String>), TableLookStyle>,
    /// Per-pass cache of the default run style (no direct props, outside table cells) for each
    /// paragraph style id, avoiding repeated style-chain resolution and CSS family formatting.
    base_styles: BaseStyles,
    pass: u32,
    /// Tracked changes show as the text would be with them all accepted, without their marks
    /// (Word's "No Markup"), instead of inserted text underlined and deleted text struck through.
    pub hide_markup: bool,
    /// The paragraph being built sits on a dark color, so its automatic text is white.
    on_dark: bool,
    /// In a shape: the color its style gives text without one of its own.
    text_color: Option<Rgba>,
    /// In a shape whose text isn't wrapped to fit it.
    nowrap: bool,
    /// Authors of tracked changes in the order they were first drawn: each one's color.
    pub authors: Vec<String>,
}

impl SpecCache {
    /// Starts a layout pass; specs no pass has used for a while are dropped.
    pub fn next_pass(&mut self) {
        self.pass += 1;
        self.base_styles.clear();
        if self.pass.is_multiple_of(16) {
            let keep = self.pass.saturating_sub(16);
            self.map.retain(|_, (_, _, p)| *p >= keep);
            self.tables.retain(|_, (_, p)| *p >= keep);
            self.table_styles.clear();
        }
    }

    /// The color of an author's tracked changes, the same one for as long as the document is open.
    pub fn author_color(&mut self, author: &str) -> &'static str {
        let i = match self.authors.iter().position(|a| a == author) {
            Some(i) => i,
            None => {
                self.authors.push(author.to_string());
                self.authors.len() - 1
            }
        };
        AUTHOR_COLORS[i % AUTHOR_COLORS.len()]
    }

    /// Starts laying out a shape's text in the color the shape gives it. Answers what
    /// [`Self::leave_box`] needs to go back to the text around it.
    pub fn enter_box(&mut self, color: Option<Rgba>, nowrap: bool) -> OutsideBox {
        self.nowrap = nowrap;
        OutsideBox { text_color: std::mem::replace(&mut self.text_color, color), base_styles: std::mem::take(&mut self.base_styles) }
    }

    pub fn leave_box(&mut self, outside: OutsideBox) {
        self.nowrap = false;
        self.text_color = outside.text_color;
        self.base_styles = outside.base_styles;
    }

    pub fn clear(&mut self) {
        self.map.clear();
        self.tables.clear();
        self.table_styles.clear();
        self.base_styles.clear();
    }
}

type BaseStyles = HashMap<(Option<String>, bool), (StyleId, Option<StyleId>, bool)>;

/// What a [`SpecCache`] keeps aside while it lays out a shape's text.
pub struct OutsideBox {
    text_color: Option<Rgba>,
    base_styles: BaseStyles,
}

/// Tracked changes' colors, one per author, dark enough to read on white paper.
pub const AUTHOR_COLORS: [&str; 8] = ["B4232A", "1F63B0", "2E7D32", "7B3FA6", "B35400", "00796B", "AD1457", "6D4C41"];

/// Word's font for equations whose runs name none.
const MATH_FONT: &str = "Cambria Math";

/// Word's font when nothing names one.
pub const DEFAULT_FONT: &str = "Times New Roman";

/// The default Word font size when nothing says (10 pt: Word's own default).
const DEFAULT_PX: f64 = 10.0 * 96.0 / 72.0;

impl<'a> WordResolver<'a> {
    fn theme(&self) -> Option<&'a Theme> {
        self.doc.theme.as_ref()
    }

    fn style(&self, ctx: &mut Ctx, props: &RunProps, link: bool) -> StyleId {
        let theme = self.theme();
        // With no font named anywhere (styles, defaults, theme), Word uses Times New Roman.
        let mut s = if props.font.is_none() {
            let mut p = props.clone();
            p.font = Some(DEFAULT_FONT.into());
            TextStyle::from_props(&p, DEFAULT_PX, &|c| paint_color(theme, c))
        } else {
            TextStyle::from_props(props, DEFAULT_PX, &|c| paint_color(theme, c))
        };
        s.link = link;
        if props.color.is_none() && self.specs.on_dark {
            s.color.rgb = Rgb::WHITE;
        } else if let Some(color) = self.specs.text_color.filter(|_| props.color.is_none()) {
            s.color = color;
        }
        ctx.styles.add(ctx.measure, s)
    }

    /// The phonetic guide over text (`w:ruby`'s `w:rt`), at its own size, as high above the text
    /// as the file says (`w:hpsRaise`).
    fn ruby(
        &self,
        ctx: &mut Ctx,
        p: &Paragraph,
        ruby: &Element,
        base: &RunProps,
        cell: Option<&RunProps>,
        inline: u32,
    ) -> Option<para::Ruby> {
        let rt = ruby.child(ns::W, "rt")?;
        let mut text = String::new();
        collect_text(rt, &mut text);
        if text.trim().is_empty() {
            return None;
        }
        let half_points =
            |local: &str| ruby.path(ns::W, &["rubyPr", local]).and_then(|e| e.attr_ns(ns::W, "val")).and_then(|v| v.parse::<f64>().ok());
        let rpr = rt.descendant(ns::W, "rPr").map(office_core::formats::docx::read_run_props).unwrap_or_default();
        let mut props = self.run_props_with(p, &rpr, cell);
        if rpr.size.is_none() {
            props.size = half_points("hps").map(|v| office_core::units::FontSize::from_half_points(v as u32)).or(props.size);
        }
        props.color = props.color.or_else(|| base.color.clone());
        let style = self.style(ctx, &props, false);
        // Word's default puts it just over the text.
        let base_px = base.size.map_or(14.67, |s| s.points() * 96.0 / 72.0);
        let raise = half_points("hpsRaise").map_or(base_px, |v| v * 2.0 / 3.0);
        let align = ruby.path(ns::W, &["rubyPr", "rubyAlign"]).and_then(|e| e.attr_ns(ns::W, "val"));
        let align = match align {
            Some("left") => para::RubyAlign::Left,
            Some("right") => para::RubyAlign::Right,
            Some("distributeLetter") => para::RubyAlign::Letters,
            Some("distributeSpace") => para::RubyAlign::Space,
            _ => para::RubyAlign::Center,
        };
        Some(para::Ruby { inline, text, style, raise, align })
    }

    /// [`Self::style`] with the shading, border and the rest of [`RunExtras`] the text has.
    fn shaded_style(&self, ctx: &mut Ctx, props: &RunProps, link: bool, run: &RunExtras) -> StyleId {
        let id = self.style(ctx, props, link);
        let shading = run.shading.as_ref().and_then(Option::as_ref).filter(|_| props.highlight.is_none());
        let frame = run.border.as_ref().and_then(border_line);
        let RunExtras { raise, scale, outline, .. } = *run;
        // A glow is as strong at the letters as it can be, and a shadow without size or color is none.
        let effects = [run.glow.as_ref(), run.glow.as_ref(), run.shadow.as_ref()].into_iter().flatten();
        let shadows: Vec<Shadow> = effects
            .map(|e| Shadow { dx: e.x, dy: e.y, blur: e.blur, color: paint_color(self.theme(), &e.color) })
            .filter(|s| s.dx != 0.0 || s.dy != 0.0 || s.blur > 0.0)
            .collect();
        let plain = shadows.is_empty() && raise.is_none_or(|v| v == 0.0) && scale.is_none_or(|v| v == 1.0);
        if shading.is_none() && frame.is_none() && plain && outline != Some(true) && run.art.is_none() {
            return id;
        }
        let mut s = ctx.styles.get(id).clone();
        s.raise = raise.unwrap_or(0.0);
        s.scale = scale.unwrap_or(1.0);
        s.outline = outline == Some(true);
        if let Some(art) = &run.art {
            let line = art.line.as_ref().map(|(c, w)| (paint_color(self.theme(), c), *w));
            match (&art.fill, line) {
                (Some(Some(c)), line) => (s.color, s.stroke) = (paint_color(self.theme(), c), line),
                (Some(None), Some((c, w))) => (s.color, s.outline, s.line) = (c, true, Some(w)),
                (_, line) => s.stroke = line,
            }
        }
        s.shadows = shadows;
        if let Some(c) = shading {
            let behind = paint_color(self.theme(), c);
            s.highlight = Some(behind);
            if props.color.is_none() {
                s.color.rgb = if is_dark(behind.rgb) { Rgb::WHITE } else { Rgb::BLACK };
            }
        }
        s.frame = frame.map(Box::new);
        ctx.styles.add(ctx.measure, s)
    }

    /// The shading and borders of the paragraph at `path`, if it has any. Paragraphs next to each
    /// other with the same borders and indents are in one box, as in Word.
    fn para_frame(&self, path: &Path, p: &Paragraph, extras: &ParaExtras) -> Option<Box<ParaFrame>> {
        let line = |i: usize| extras.borders[i].as_ref().and_then(|b| Some(FrameSide { line: border_line(&b.line)?, space: b.space }));
        let fill = extras.shading.as_ref().and_then(Option::as_ref).map(|c| paint_color(self.theme(), c).css());
        let mut sides = [line(0), line(1), line(2), line(3)];
        let between = line(4);
        let bare = between.is_none() && sides.iter().all(Option::is_none);
        if fill.is_none() && bare {
            return None;
        }
        let indents = |p: &Paragraph| {
            let r = word(self.doc).map_or_else(|| p.props.clone(), |w| w.styles.resolve_para(&p.props));
            let px = |e: Option<Emu>| e.map_or(0, |e| e.0);
            // Where the box starts: a hanging first line is inside it.
            (px(r.indent_start) + px(r.indent_first_line).min(0), px(r.indent_end))
        };
        // Whether the neighbor is in this paragraph's box, and shaded the same.
        let joins = |delta: i64| -> Option<bool> {
            let q = self.sibling(path, delta)?;
            let other = self.extras.para(self.para_style_id(q).as_deref(), q.origin.get().and_then(|o| o.child(ns::W, "pPr")));
            let shaded = fill.is_some() && other.shading == extras.shading;
            (other.borders == extras.borders && other.frame == extras.frame && indents(q) == indents(p) && (shaded || !bare))
                .then_some(shaded)
        };
        let next = joins(1);
        let joins_previous = joins(-1).is_some();
        let closing = sides[2].as_ref().filter(|_| sides[0].is_some()).map(|s| s.line.clone());
        if joins_previous {
            sides[0] = between;
        }
        if next.is_some() {
            sides[2] = None;
        }
        Some(Box::new(ParaFrame { fill, sides, joins_next: next.is_some(), joins_previous, fills_gap: next == Some(true), closing }))
    }

    /// The run formatting text has in this paragraph, styles and table style included.
    fn run_props_with(&self, p: &Paragraph, direct: &RunProps, cell_override: Option<&RunProps>) -> RunProps {
        match word(self.doc) {
            // Word marks contents entries as links and shows them as the contents' style has them.
            Some(w) if direct.style.as_deref().is_some_and(|s| w.styles.is_named(s, "hyperlink")) && w.styles.is_contents(&p.props) => {
                w.styles.resolve_run_in(cell_override, &p.props, &RunProps { style: None, ..direct.clone() }, self.theme())
            }
            Some(w) => w.styles.resolve_run_in(cell_override, &p.props, direct, self.theme()),
            None => direct.clone(),
        }
    }

    /// The color of the innermost shaded table cell around the paragraph at `path`.
    fn cell_fill(&mut self, path: &Path) -> Option<Rgb> {
        let mut path = path.clone();
        while let Some((table_path, row, col)) = path.cell() {
            let Block::Table(t) = blocks_at(self.story, table_path.container())?.get(table_path.block() as usize)? else { return None };
            let cell = t.rows.get(row as usize)?.cells.get(col as usize)?;
            let key = (t.origin.id(), t.style.clone());
            if !self.specs.table_styles.contains_key(&key) {
                let look = self.table_style(t);
                self.specs.table_styles.insert(key.clone(), look);
            }
            let look = &self.specs.table_styles[&key];
            let parts = cell_parts(t, look.bands, row as usize, col as usize);
            let part = parts.iter().find_map(|p| look.parts.get(p.name)?.shading.as_ref());
            let fill = cell_shading(cell, part.or(look.shading.as_ref())).map(|c| paint_color(self.theme(), c).rgb);
            if fill.is_some() {
                return fill;
            }
            path = table_path;
        }
        None
    }

    fn table_style(&self, t: &Table) -> TableLookStyle {
        let id = t.style.as_deref().or(self.extras.default_table.as_deref());
        let mut look = id.and_then(|id| self.extras.table_styles.get(id)).cloned().unwrap_or_default();
        let own = TableLookStyle::read(t.origin.get().and_then(|o| o.child(ns::W, "tblPr")), None);
        look.overlay(&own);
        look
    }

    /// The paragraph next to `path` among its siblings, if it's a paragraph.
    fn sibling(&self, path: &Path, delta: i64) -> Option<&'a Paragraph> {
        let i = path.block() as i64 + delta;
        if i < 0 {
            return None;
        }
        match blocks_at(self.story, path.container())?.get(i as usize)? {
            Block::Paragraph(p) => Some(p),
            _ => None,
        }
    }

    fn para_style_id(&self, p: &Paragraph) -> Option<String> {
        style_of(self.doc, p)
    }
}

/// The id of a paragraph's style.
pub(super) fn style_of(doc: &Document, p: &Paragraph) -> Option<String> {
    p.props.style.clone().or_else(|| word(doc)?.styles.default_of(StyleKind::Paragraph).map(|s| s.id.clone()))
}

/// The style of the numbers beside lines: Word's Line Number style, over the document's defaults.
pub(super) fn line_number_style(doc: &Document, ctx: &mut Ctx) -> StyleId {
    let theme = doc.theme.as_ref();
    let direct = RunProps { style: Some("LineNumber".into()), ..Default::default() };
    let mut props = word(doc).map_or_else(RunProps::default, |w| w.styles.resolve_run(&ParaProps::default(), &direct, theme));
    if props.font.is_none() {
        props.font = Some(DEFAULT_FONT.into());
    }
    let s = TextStyle::from_props(&props, DEFAULT_PX, &|c| paint_color(theme, c));
    ctx.styles.add(ctx.measure, s)
}

/// A paragraph that's a drop cap (`w:framePr w:dropCap`): the big first letter that the next
/// paragraph's first lines go beside.
#[derive(Copy, Clone, Debug)]
pub(super) struct DropCap {
    /// In the margin, rather than in the text.
    pub margin: bool,
    /// How many of the next paragraph's lines go beside it.
    pub lines: u32,
    /// From it to the text, in pixels.
    pub gap: f64,
}

/// The widest a drop cap in the text can be: three inches.
const MOST_CAP: f64 = 288.0;

pub(super) fn drop_cap(p: &Paragraph) -> Option<DropCap> {
    let frame = p.origin.get()?.path(ns::W, &["pPr", "framePr"])?;
    let margin = match frame.attr_ns(ns::W, "dropCap")? {
        "drop" => false,
        "margin" => true,
        _ => return None,
    };
    let lines = frame.attr_ns(ns::W, "lines").and_then(|v| v.parse::<u32>().ok()).unwrap_or(3).clamp(1, 10);
    let gap = frame.attr_ns(ns::W, "hSpace").and_then(|v| v.parse::<i64>().ok()).map_or(0.0, super::extras::twips_px).max(0.0);
    Some(DropCap { margin, lines, gap })
}

/// What's behind a cell: its own color, or its style's, unless it says it has none.
fn cell_shading<'a>(cell: &'a Cell, style: Option<&'a Option<Color>>) -> Option<&'a Color> {
    let own = || cell.origin.get().and_then(|o| o.path(ns::W, &["tcPr", "shd"]));
    cell.fill.as_ref().or_else(|| style?.as_ref().filter(|_| own().is_none_or(|s| read_shading(s).is_some())))
}

/// Which of two cells' lines shows where they meet, as Word picks: one a cell has of its own over the table's,
/// then the wider, then the darker.
fn heavier<'a>(a: (&'a Option<BorderLine>, bool), b: (&'a Option<BorderLine>, bool)) -> Option<&'a BorderLine> {
    let (Some(x), Some(y)) = (a.0, b.0) else { return a.0.as_ref().or(b.0.as_ref()) };
    let light = |l: &BorderLine| l.color.get(1..7).and_then(Rgb::parse).map_or(0, |c| u32::from(c.0) + u32::from(c.1) + u32::from(c.2));
    let second = b.1.cmp(&a.1).then(y.width.total_cmp(&x.width)).then(light(x).cmp(&light(y))).is_gt();
    Some(if second { y } else { x })
}

/// Gives cells that meet the same line there. `own` says for each cell in turn which sides it has a line of its own for.
fn settle_borders(t: &Table, cells: &mut [Vec<CellLook>], own: &[[bool; 4]]) {
    // The table's own lines are the same on both sides.
    if !own.iter().flatten().any(|o| *o) {
        return;
    }
    let mut starts = vec![0];
    for row in cells.iter() {
        starts.push(starts[starts.len() - 1] + row.len());
    }
    let at = |r: usize, c: usize| {
        let cell = t.rows.get(r)?.cells.get(c)?;
        if cell.covered {
            t.owner(r, c)
        } else {
            Some((r, c))
        }
    };
    // For each side of a cell, its line beside each row or column the cell is over.
    let mut along: BTreeMap<(usize, usize, usize), Vec<Option<BorderLine>>> = BTreeMap::new();
    for (r, row) in t.rows.iter().enumerate() {
        for (c, cell) in row.cells.iter().enumerate().filter(|(_, cell)| !cell.covered) {
            let (down, across) = (cell.row_span.max(1) as usize, cell.col_span.max(1) as usize);
            let right = (0..down).filter_map(|k| at(r + k, c + across).map(|o| (k, 1, o, 3, r + k - o.0)));
            let below = (0..across).filter_map(|k| at(r + down, c + k).map(|o| (k, 2, o, 0, c + k - o.1)));
            for (k, side, other, theirs, their_k) in right.chain(below) {
                let line = |(r, c): (usize, usize), side: usize| (&cells[r][c].borders[side], own[starts[r] + c][side]);
                let won = heavier(line((r, c), side), line(other, theirs)).cloned();
                for ((r, c), side, k) in [((r, c), side, k), (other, theirs, their_k)] {
                    let cell = &t.rows[r].cells[c];
                    let long = if side % 2 == 0 { cell.col_span } else { cell.row_span }.max(1) as usize;
                    let all = along.entry((r, c, side)).or_insert_with(|| vec![cells[r][c].borders[side].clone(); long]);
                    if let Some(at) = all.get_mut(k) {
                        at.clone_from(&won);
                    }
                }
            }
        }
    }
    for ((r, c, side), lines) in along {
        if lines.windows(2).all(|w| w[0] == w[1]) {
            cells[r][c].borders[side] = lines.into_iter().next().flatten();
        } else {
            cells[r][c].splits.push((side, lines));
        }
    }
}

/// Puts a row's text below its top line, and gives how much height the line takes. As in Word, that's
/// the thickest line above any of its cells, and it's added to a row's least height. The line below
/// a row is the next one's.
fn make_room_for_top_line(row: &office_core::model::Row, looks: &mut [CellLook]) -> f64 {
    let above = |look: &CellLook| {
        let split = look.splits.iter().filter(|(side, _)| *side == 0).flat_map(|(_, along)| along);
        look.borders[0].iter().chain(split.flatten()).map(|b| b.width).fold(0.0, f64::max)
    };
    let shown = |(cell, _): &(&office_core::model::Cell, &mut CellLook)| !cell.covered;
    let line = row.cells.iter().zip(&mut *looks).filter(shown).map(|(_, look)| above(look)).fold(0.0, f64::max);
    for look in looks {
        look.margins[0] += line;
    }
    line
}

/// How wide a paragraph's longest line is, without wrapping.
fn content_width(ctx: &mut Ctx, spec: &ParaSpec) -> f64 {
    let layout = para::layout(ctx, &ParaSpec { beside: None, ..spec.copy() }, 1e5);
    let frags = || layout.lines.iter().flat_map(|l| &l.frags);
    let (left, right) = (frags().map(|f| f.x).fold(f64::MAX, f64::min), frags().map(|f| f.x + f.width).fold(f64::MIN, f64::max));
    (right - left).max(0.0)
}

/// A border as it's drawn, unless it's set to none.
pub(super) fn border_line(b: &Border) -> Option<BorderLine> {
    let style = b.style?;
    let width = office_engine::borders::width(style, b.width);
    let color = b.color.as_ref().map_or_else(|| "#000000".into(), |c| format!("#{}", c.to_ascii_lowercase()));
    Some(BorderLine { width, color, style })
}

/// Whether Word turns automatic text white on this color: from 80% black (#333333) on.
fn is_dark(c: Rgb) -> bool {
    (c.0 as u32 * 299 + c.1 as u32 * 587 + c.2 as u32 * 114) / 1000 < 62
}

/// A paragraph's formatting with its style and the document defaults filled in. In a table, the
/// spacing the table's style sets counts over the document defaults, and the paragraph's own style
/// over that.
pub(super) fn resolve_para(doc: &Document, extras: &Extras, story: &[Block], path: &Path, props: &ParaProps) -> ParaProps {
    let Some(w) = word(doc) else { return props.clone() };
    let mut out = w.styles.resolve_para(props);
    let Some(table) = table_para(extras, story, path) else { return out };
    let mut own = ParaProps::default();
    for style in out.style.as_deref().map(|id| w.styles.chain(id)).unwrap_or_default() {
        own.overlay(&style.para);
    }
    own.overlay(props);
    out.space_before = own.space_before.or(table.space_before).or(out.space_before);
    out.space_after = own.space_after.or(table.space_after).or(out.space_after);
    out.line_spacing = own.line_spacing.or(table.line_spacing).or(out.line_spacing);
    out.align = own.align.or(table.align).or(out.align);
    out
}

/// How the style of the table around `path` has text look in its cell, or `None` when it says nothing.
pub(super) fn table_run(extras: &Extras, story: &[Block], path: &Path) -> Option<RunProps> {
    let (table_path, row, col) = path.cell()?;
    let Block::Table(t) = blocks_at(story, table_path.container())?.get(table_path.block() as usize)? else { return None };
    let look = extras.table_styles.get(t.style.as_deref().or(extras.default_table.as_deref())?)?;
    let none = RunProps::default();
    let mut run = look.run.clone();
    if look.parts.values().any(|p| p.run != none) {
        for part in cell_parts(t, look.bands, row as usize, col as usize).iter().rev().filter_map(|p| look.parts.get(p.name)) {
            run.overlay(&part.run);
        }
    }
    (run != none).then_some(run)
}

/// What the style of the table around `path` sets for its paragraphs, if anything.
pub(super) fn table_para(extras: &Extras, story: &[Block], path: &Path) -> Option<ParaProps> {
    let (table_path, row, col) = path.cell()?;
    let Block::Table(t) = blocks_at(story, table_path.container())?.get(table_path.block() as usize)? else { return None };
    let look = extras.table_styles.get(t.style.as_deref().or(extras.default_table.as_deref())?)?;
    let mut para = look.para.clone();
    if look.parts.values().any(|p| !p.para.is_empty()) {
        for part in cell_parts(t, look.bands, row as usize, col as usize).iter().rev().filter_map(|p| look.parts.get(p.name)) {
            para.overlay(&part.para);
        }
    }
    (!para.is_empty()).then_some(para)
}

/// Which parts of a table have the look its style gives them, as its `w:tblLook` turns them on.
pub(super) fn table_flags(t: &Table) -> [(&'static str, bool); 6] {
    let look = t.origin.get().and_then(|o| o.path(ns::W, &["tblPr", "tblLook"]));
    let flag = |name: &str, bit: u32, default: bool| -> bool {
        let Some(l) = look else { return default };
        if let Some(v) = l.attr_ns(ns::W, name) {
            return office_core::units::parse_bool(v).unwrap_or(default);
        }
        l.attr_ns(ns::W, "val").and_then(|v| u32::from_str_radix(v, 16).ok()).map(|v| v & bit != 0).unwrap_or(default)
    };
    [
        ("firstRow", flag("firstRow", 0x0020, true)),
        ("lastRow", flag("lastRow", 0x0040, false)),
        ("firstColumn", flag("firstColumn", 0x0080, true)),
        ("lastColumn", flag("lastColumn", 0x0100, false)),
        ("bandedRows", !flag("noHBand", 0x0200, false)),
        ("bandedColumns", !flag("noVBand", 0x0400, true)),
    ]
}

/// A part of a table that its style has a look for, and which of a cell's sides are the part's own: its top,
/// right, bottom and left. The others are inside the part.
pub(super) struct Part {
    pub name: &'static str,
    pub edges: [bool; 4],
}

/// Which conditional parts of a table style apply to a cell, from most to least specific, as
/// the table's `w:tblLook` turns them on.
pub(super) fn cell_parts(t: &Table, bands: [Option<u32>; 2], row: usize, col: usize) -> Vec<Part> {
    let [first_row, last_row, first_col, last_col, h_band, v_band] = table_flags(t).map(|f| f.1);
    let rows = t.rows.len();
    let cols = t.columns.len().max(1);
    let cell = t.rows.get(row).and_then(|r| r.cells.get(col));
    let (down, across) = cell.map_or((1, 1), |c| (c.row_span.max(1) as usize, c.col_span.max(1) as usize));
    let (last_r, last_c) = (row + down, col + across);
    let top_row = first_row && row == 0;
    let bottom_row = !top_row && last_row && last_r >= rows;
    let left_col = first_col && col == 0;
    let right_col = !left_col && last_col && last_c >= cols;
    let mut out = Vec::new();
    let mut part = |name, edges| out.push(Part { name, edges });
    if (top_row || bottom_row) && (left_col || right_col) {
        let name = match (top_row, left_col) {
            (true, true) => "nwCell",
            (true, false) => "neCell",
            (false, true) => "swCell",
            (false, false) => "seCell",
        };
        part(name, [true; 4]);
    }
    let whole = [row == 0, last_c >= cols, last_r >= rows, col == 0];
    if top_row || bottom_row {
        part(if top_row { "firstRow" } else { "lastRow" }, [true, whole[1], true, whole[3]]);
    }
    if left_col || right_col {
        part(if left_col { "firstCol" } else { "lastCol" }, [whole[0], true, whole[2], true]);
    }
    // Which band a row or column is in, and whether it's the band's first and last.
    let band = |at: usize, end: usize, all: usize, skip: usize, size: Option<u32>| {
        let size = size.unwrap_or(1).max(1) as usize;
        let from = at.checked_sub(skip)?;
        Some(((from / size).is_multiple_of(2), from.is_multiple_of(size), (end - skip).is_multiple_of(size) || end >= all))
    };
    // A total isn't one of the bands, and neither is the last column.
    let (body, wide) = (rows - usize::from(last_row), cols - usize::from(last_col));
    if let Some((odd, first, last)) = band(row, last_r, body, first_row.into(), bands[0]).filter(|_| h_band && !bottom_row) {
        part(if odd { "band1Horz" } else { "band2Horz" }, [first, whole[1], last, whole[3]]);
    }
    if let Some((odd, first, last)) = band(col, last_c, wide, first_col.into(), bands[1]).filter(|_| v_band && !right_col) {
        part(if odd { "band1Vert" } else { "band2Vert" }, [whole[0], last, whole[2], first]);
    }
    part("wholeTable", whole);
    out
}

/// Parses a `w:sdt` Writan LaTeX tag once (verifying its OMML text fingerprint) and returns
/// `(latex, display, color)`.
pub(crate) fn resolved_latex_spec(el: &Element) -> Option<(String, bool, String)> {
    if !el.is(ns::W, "sdt") {
        return None;
    }
    let tag = el.child(ns::W, "sdtPr")?.child(ns::W, "tag")?.attr_ns(ns::W, "val")?.strip_prefix(super::LATEX_MATH_PREFIX)?.trim();
    let val: serde_json::Value = serde_json::from_str(tag).ok()?;
    if let Some(expected_fp) = val.get("f").and_then(|v| v.as_str()) {
        if office_core::xml::omml_text_fingerprint(el) != expected_fp {
            return None;
        }
    }
    let latex = val.get("latex")?.as_str()?.to_string();
    let display = val.get("display").and_then(|v| v.as_bool()).unwrap_or(false);
    let color = val
        .get("color")
        .and_then(|v| v.as_str())
        .map(|c| c.trim_start_matches('#'))
        .filter(|c| c.len() == 6 && c.chars().all(|c| c.is_ascii_hexdigit()))
        .map(|c| format!("#{}", c.to_ascii_uppercase()))
        .unwrap_or_else(|| "#000000".into());
    Some((latex, display, color))
}

/// Extracts the `writan:latex:...` tag from a `<w:sdt><w:sdtPr><w:tag w:val="..."/>` wrapper.
/// Returns `None` if the tag carries an OMML text fingerprint (`"f"`) that no longer matches the
/// live `<m:oMath>` text (meaning Word edited the equation natively after Writan saved it).
pub(crate) fn inline_latex_math_tag(el: &Element) -> Option<&str> {
    if !el.is(ns::W, "sdt") {
        return None;
    }
    let tag = el.child(ns::W, "sdtPr")?.child(ns::W, "tag")?.attr_ns(ns::W, "val").filter(|v| v.starts_with(super::LATEX_MATH_PREFIX))?;
    if let Some(raw) = tag.strip_prefix(super::LATEX_MATH_PREFIX) {
        if let Ok(val) = serde_json::from_str::<serde_json::Value>(raw.trim()) {
            if let Some(expected_fp) = val.get("f").and_then(|v| v.as_str()) {
                if office_core::xml::omml_text_fingerprint(el) != expected_fp {
                    return None;
                }
            }
        }
    }
    Some(tag)
}

/// A run holding a SmartArt diagram in the text (`wp:inline`): its `a:graphicData` and size.
pub(crate) fn inline_diagram(run: &Element) -> Option<(&Element, Emu, Emu)> {
    if !run.is(ns::W, "r") {
        return None;
    }
    let inline = run.child(ns::W, "drawing")?.child(ns::WP, "inline")?;
    let data = inline.child(ns::A, "graphic")?.child(ns::A, "graphicData").filter(|d| office_core::formats::diagram::is_diagram(d))?;
    let extent = inline.child(ns::WP, "extent")?;
    let n = |k: &str| extent.attr(k).and_then(|v| v.parse().ok()).map(Emu);
    Some((data, n("cx")?, n("cy")?))
}

/// The character a `w:sym` draws: a letter of a symbol font, as Unicode.
pub(super) fn symbol(sym: &Element) -> Option<char> {
    let ch = sym.attr_ns(ns::W, "char").and_then(|h| u32::from_str_radix(h, 16).ok()).and_then(char::from_u32)?;
    Some(symbols::unicode(sym.attr_ns(ns::W, "font").unwrap_or(""), ch).unwrap_or(match ch {
        '\u{F0B7}' => '•',
        c if ('\u{F000}'..='\u{F0FF}').contains(&c) => char::from_u32(c as u32 - 0xF000).unwrap_or(c),
        c => c,
    }))
}

/// What a raw inline shows, if anything.
pub(super) enum RawShow {
    Hidden,
    Text(String),
    FieldBegin,
    FieldInstr(String),
    FieldSeparate,
    FieldEnd,
    Simple(String, String),
    /// A footnote or endnote reference mark, by note id.
    NoteRef(String, crate::NoteKind),
    /// One in a tracked change, and whether that deleted it.
    TrackedNoteRef(String, crate::NoteKind, bool),
    /// An equation, as text.
    Math(String),
    /// A note's own mark, at the start of its text.
    OwnNoteRef,
    /// Text a tracked change deleted or moved away.
    Deleted(String),
}

pub(super) fn raw_show(el: &Element) -> RawShow {
    if el.is(ns::W, "r") {
        if let Some(f) = el.child(ns::W, "fldChar") {
            return match f.attr_ns(ns::W, "fldCharType") {
                Some("begin") => RawShow::FieldBegin,
                Some("separate") => RawShow::FieldSeparate,
                _ => RawShow::FieldEnd,
            };
        }
        if let Some(i) = el.child(ns::W, "instrText") {
            return RawShow::FieldInstr(i.text());
        }
        if let Some((kind, n)) = super::notes::note_ref(el) {
            // A mark of the author's own is text after it.
            if super::notes::custom_mark(n) {
                return RawShow::Hidden;
            }
            return RawShow::NoteRef(n.attr_ns(ns::W, "id").unwrap_or("").to_string(), kind);
        }
        if el.child(ns::W, "footnoteRef").is_some() || el.child(ns::W, "endnoteRef").is_some() {
            return RawShow::OwnNoteRef;
        }
        if el.child(ns::W, "vanish").is_some() || el.path(ns::W, &["rPr", "vanish"]).is_some() {
            return RawShow::Hidden;
        }
        let mut s = String::new();
        for c in el.elements() {
            match c.local.as_str() {
                // Text with a phonetic guide over it, which is drawn apart (`WordResolver::ruby`).
                "ruby" => c.children_named(ns::W, "rubyBase").for_each(|base| collect_text(base, &mut s)),
                "t" => s.push_str(&c.text()),
                "tab" | "ptab" => s.push('\t'),
                "br" | "cr" => s.push('\n'),
                "noBreakHyphen" => s.push('\u{2011}'),
                "softHyphen" => {}
                "sym" => s.extend(symbol(c)),
                _ => {}
            }
        }
        return if s.is_empty() { RawShow::Hidden } else { RawShow::Text(s) };
    }
    if el.is(ns::W, "fldSimple") {
        let instr = el.attr_ns(ns::W, "instr").unwrap_or("").to_string();
        return RawShow::Simple(instr, el.text());
    }
    let deleted = el.is(ns::W, "del") || el.is(ns::W, "moveFrom");
    if deleted || el.is(ns::W, "ins") || el.is(ns::W, "moveTo") {
        if let Some((kind, n)) = super::notes::note_ref(el).filter(|(_, n)| !super::notes::custom_mark(n)) {
            let deleted = deleted || el.child(ns::W, "del").is_some();
            return RawShow::TrackedNoteRef(n.attr_ns(ns::W, "id").unwrap_or("").to_string(), kind, deleted);
        }
    }
    // Deleted and moved-away text, shown struck through while markup shows.
    if el.is(ns::W, "del") || el.is(ns::W, "moveFrom") {
        let s = crate::revisions::deleted_text(el);
        return if s.is_empty() { RawShow::Hidden } else { RawShow::Deleted(s) };
    }
    // Content controls, smart tags, inserted text in revisions: their text shows.
    let inserted = el.is(ns::W, "ins") || el.is(ns::W, "moveTo");
    if el.is(ns::W, "sdt") || el.is(ns::W, "smartTag") || inserted || el.is(ns::W, "customXml") || el.is(ns::W, "hyperlink") {
        let mut s = String::new();
        collect_text(el, &mut s);
        return if s.is_empty() { RawShow::Hidden } else { RawShow::Text(s) };
    }
    if super::math::is_math(el) {
        let s = super::math::linear(el);
        return if s.is_empty() { RawShow::Hidden } else { RawShow::Math(s) };
    }
    RawShow::Hidden
}

/// A raw `w:ins` or `w:del`'s change, as a run's would be.
fn raw_change(el: &Element, deleted: bool) -> office_core::model::Tracked {
    let change = office_core::model::Change {
        id: el.attr_ns(ns::W, "id").unwrap_or("").to_string(),
        author: el.attr_ns(ns::W, "author").unwrap_or("").to_string(),
        date: el.attr_ns(ns::W, "date").map(str::to_string),
    };
    if deleted {
        office_core::model::Tracked { deleted: Some(Box::new(change)), ..Default::default() }
    } else {
        office_core::model::Tracked { inserted: Some(Box::new(change)), ..Default::default() }
    }
}

/// What a link holding fields shows, in words, tabs and their formatting. Field codes stay out.
pub(super) fn link_parts(link: &Element) -> Vec<(String, RunProps)> {
    let mut out: Vec<(String, RunProps)> = Vec::new();
    // For each field open, whether its result has started.
    let mut fields: Vec<bool> = Vec::new();
    for run in link.children_named(ns::W, "r") {
        let props = run.child(ns::W, "rPr").map(office_core::formats::docx::read_run_props).unwrap_or_default();
        for e in run.elements() {
            match e.local.as_str() {
                "fldChar" => match e.attr_ns(ns::W, "fldCharType") {
                    Some("begin") => fields.push(false),
                    Some("separate") => {
                        if let Some(started) = fields.last_mut() {
                            *started = true;
                        }
                    }
                    _ => drop(fields.pop()),
                },
                _ if fields.contains(&false) => {}
                "tab" => out.push(("\t".into(), props.clone())),
                "t" => out.extend(e.text().split_inclusive(' ').map(|word| (word.to_string(), props.clone()))),
                "noBreakHyphen" => out.push(("\u{2011}".into(), props.clone())),
                _ => {}
            }
        }
    }
    out
}

fn collect_text(el: &Element, out: &mut String) {
    for c in el.elements() {
        if super::math::is_math(c) {
            out.push_str(&super::math::linear(c));
            continue;
        }
        if !c.in_ns(ns::W) {
            collect_text(c, out);
            continue;
        }
        match c.local.as_str() {
            "t" => out.push_str(&c.text()),
            "tab" => out.push('\t'),
            "br" => out.push('\n'),
            "sym" => out.extend(symbol(c)),
            "delText" | "instrText" | "sdtPr" | "rPr" | "del" => {}
            _ => collect_text(c, out),
        }
    }
}

/// A paragraph's text as it shows, with `{page}` and `{pages}` for the fields that number pages
/// (see [`page_field`]) instead of what they came to.
pub(crate) fn text_with_page_fields(p: &Paragraph) -> String {
    let placeholder = |instr: &str| match instr.split_whitespace().next()?.to_ascii_uppercase().as_str() {
        "PAGE" => Some("{page}"),
        "NUMPAGES" | "SECTIONPAGES" => Some("{pages}"),
        _ => None,
    };
    let mut out = String::new();
    // Each open field: its instruction, and whether what it came to shows (once past that).
    let mut fields: Vec<(String, bool)> = Vec::new();
    for inline in &p.content {
        let show = match inline {
            Inline::Text(r) => RawShow::Text(r.text.clone()),
            Inline::Break { .. } => RawShow::Text(" ".into()),
            Inline::Image(_) => RawShow::Text(text::OBJECT.to_string()),
            Inline::Raw { xml } => raw_show(xml),
        };
        match show {
            RawShow::FieldBegin => fields.push((String::new(), false)),
            RawShow::FieldInstr(s) => {
                if let Some((instr, _)) = fields.last_mut() {
                    instr.push_str(&s);
                }
            }
            RawShow::FieldSeparate => {
                if let Some((instr, shows)) = fields.last_mut() {
                    *shows = placeholder(instr).is_none();
                }
            }
            RawShow::FieldEnd => {
                let field = fields.pop().and_then(|(instr, _)| placeholder(&instr));
                if fields.iter().all(|(_, shows)| *shows) {
                    out.push_str(field.unwrap_or_default());
                }
            }
            _ if fields.iter().any(|(_, shows)| !shows) => {}
            RawShow::Simple(instr, s) => out.push_str(placeholder(&instr).unwrap_or(&s)),
            RawShow::Text(s) | RawShow::Math(s) => out.push_str(&s),
            _ => {}
        }
    }
    out
}

/// What an old form field with no result of its own shows, from its first run: a box, crossed when
/// it's checked, or the entry chosen from its list.
fn form_value(begin: &Element) -> Option<String> {
    let data = begin.path(ns::W, &["fldChar", "ffData"])?;
    if let Some(b) = data.child(ns::W, "checkBox") {
        let checked = b.child(ns::W, "checked").or_else(|| b.child(ns::W, "default")).is_some_and(crate::on_off);
        return Some(if checked { "☒" } else { "☐" }.into());
    }
    let list = data.child(ns::W, "ddList")?;
    let chosen = list.child(ns::W, "result").or_else(|| list.child(ns::W, "default")).and_then(val).and_then(|v| v.parse().ok());
    list.children_named(ns::W, "listEntry").nth(chosen.unwrap_or(0)).and_then(val).map(str::to_string)
}

/// An old form field that shows its value because nothing in its result is drawn.
pub(super) struct FormField {
    /// Its first and last inline, the marks that begin and end it.
    first: usize,
    last: usize,
    /// Where it is in the paragraph's flat text.
    pub start: u32,
    pub end: u32,
    value: String,
    props: RunProps,
}

/// A paragraph's form fields that are drawn whole, in order. The caret can't go inside one.
pub(super) fn form_fields(p: &Paragraph) -> Vec<FormField> {
    let mut out = Vec::new();
    let mut open: Option<FormField> = None;
    let mut at = 0;
    for (i, inline) in p.content.iter().enumerate() {
        let start = at;
        at += text::inline_len(inline);
        let show = match inline {
            Inline::Raw { xml } if open.is_some() || xml.child(ns::W, "fldChar").is_some() => raw_show(xml),
            Inline::Raw { .. } => continue,
            Inline::Text(r) if r.text.is_empty() => continue,
            _ => RawShow::OwnNoteRef,
        };
        match (show, inline) {
            (RawShow::FieldBegin, Inline::Raw { xml }) => {
                let props = xml.child(ns::W, "rPr").map(office_core::formats::docx::read_run_props).unwrap_or_default();
                open = form_value(xml).map(|value| FormField { first: i, last: i, start, end: at, value, props });
            }
            (RawShow::FieldEnd, _) => out.extend(open.take().map(|f| FormField { last: i, end: at, ..f })),
            // A floating picture anchored between the markers isn't the field's to take along.
            (RawShow::Hidden, Inline::Raw { xml }) if ["drawing", "pict", "object"].iter().any(|n| xml.descendant(ns::W, n).is_some()) => {
                open = None
            }
            (RawShow::FieldInstr(_) | RawShow::FieldSeparate | RawShow::Hidden, _) => {}
            // A result of its own.
            _ => open = None,
        }
    }
    out
}

/// What a field instruction computes on a page, if it's one the view keeps current.
fn page_field(instr: &str, fields: Option<PageFields>) -> Option<String> {
    let f = fields?;
    let name = instr.split_whitespace().next()?.to_ascii_uppercase();
    match name.as_str() {
        "PAGE" => Some(f.chapter.to_string() + &style_ref::number(instr, f.page, f.format)),
        "NUMPAGES" => Some(style_ref::number(instr, f.pages, "decimal")),
        "SECTIONPAGES" => Some(style_ref::number(instr, f.section_pages, "decimal")),
        "STYLEREF" => f.styles.iter().find(|(i, _)| i == instr).map(|(_, shown)| shown.clone()),
        _ => None,
    }
}

/// Adds what a field shows, a piece for each word so that a long heading wraps. It's one object in
/// the text, which only the last piece takes up.
fn push_words(items: &mut Vec<Item>, (start, end): (u32, u32), shown: &str, style: StyleId, inline: u32) {
    if shown.is_empty() {
        items.push(Item { start, end, kind: ItemKind::Hidden });
    }
    let mut words = shown.split_inclusive(' ').peekable();
    while let Some(word) = words.next() {
        let end = if words.peek().is_none() { end } else { start };
        items.push(Item { start, end, kind: ItemKind::Atomic { text: word.to_string(), style, inline } });
    }
}

impl WordResolver<'_> {
    /// Everything a paragraph's spec depends on: its content and properties, where it is (list
    /// labels, table-style parts and neighbors' styles depend on that), and the page numbers its
    /// fields show.
    fn spec_key(&self, path: &Path, p: &Paragraph, width: f64) -> u64 {
        let mut h = super::fingerprint::Fnv::default();
        super::fingerprint::paragraph(&mut h, p);
        path.0.hash(&mut h);
        width.to_bits().hash(&mut h);
        self.page.map(|p| p.key()).hash(&mut h);
        list_label(self.labels, self.label_prefix, path).hash(&mut h);
        let indents = |q: &Paragraph| [q.props.indent_start, q.props.indent_end, q.props.indent_first_line].map(|e| e.map(|e| e.0));
        for delta in [-1, 1] {
            self.sibling(path, delta).map(|q| (&q.props.style, q.origin.id(), indents(q))).hash(&mut h);
        }
        if drop_cap(p).is_some() {
            self.page.map(|p| p.key()).hash(&mut h);
        }
        // The drop cap before it, whose width its first lines leave room for.
        if let Some(q) = self.sibling(path, -1).filter(|q| drop_cap(q).is_some()) {
            super::fingerprint::paragraph(&mut h, q);
        }
        self.fields.map(|f| (f.page, f.pages, f.section_pages, f.format, f.chapter, f.styles)).hash(&mut h);
        self.note.map(|(id, kind)| (id, kind, self.extras.note_label(kind, id))).hash(&mut h);
        for inline in &p.content {
            if let Inline::Raw { xml } = inline {
                if let Some((kind, el)) = super::notes::note_ref(xml) {
                    self.extras.note_label(kind, el.attr_ns(ns::W, "id").unwrap_or("")).hash(&mut h);
                }
            }
        }
        (self.specs.hide_markup, self.grid.map(f64::to_bits)).hash(&mut h);
        self.specs.nowrap.hash(&mut h);
        self.specs.text_color.map(|c| (c.rgb, c.alpha.to_bits())).hash(&mut h);
        if let Some((table_path, _, _)) = path.cell() {
            if let Some(Block::Table(t)) = blocks_at(self.story, table_path.container()).and_then(|b| b.get(table_path.block() as usize)) {
                (t.rows.len(), t.columns.len(), &t.style, t.origin.id()).hash(&mut h);
            }
            // The colors behind it, which decide the color of its automatic text.
            let mut around = path.clone();
            while let Some((table_path, row, col)) = around.cell() {
                if let Some(Block::Table(t)) =
                    blocks_at(self.story, table_path.container()).and_then(|b| b.get(table_path.block() as usize))
                {
                    t.rows.get(row as usize).and_then(|r| r.cells.get(col as usize)).map(|c| &c.fill).hash(&mut h);
                }
                around = table_path;
            }
        }
        std::hash::Hasher::finish(&h)
    }
}

impl Resolver for WordResolver<'_> {
    fn frame(&mut self, ctx: &mut Ctx, cache: &mut Cache, path: &Path, block: &Block, width: f64) -> Option<BlockBox> {
        self.frame_box(ctx, cache, path, block, width)
    }

    fn preview(&mut self, ctx: &mut Ctx, cache: &mut Cache, path: &Path, blocks: &[Block], width: f64) -> FlowLayout {
        let prefix = [self.label_prefix, &path.0].concat();
        let mut resolver = WordResolver {
            doc: self.doc,
            extras: self.extras,
            story: blocks,
            labels: self.labels,
            label_prefix: &prefix,
            fields: self.fields,
            note: self.note,
            grid: self.grid,
            page: self.page.map(|p| super::floats::PageRoom { floats: false, ..p }),
            specs: self.specs,
        };
        flow::layout(ctx, cache, &mut resolver, blocks, &[], width)
    }

    fn para(&mut self, ctx: &mut Ctx, path: &Path, p: &Paragraph, width: f64) -> (Arc<ParaSpec>, Keep) {
        let key = self.spec_key(path, p, width);
        let pass = self.specs.pass;
        if let Some((spec, keep, used)) = self.specs.map.get_mut(&key) {
            *used = pass;
            return (spec.clone(), *keep);
        }
        let (spec, keep) = self.build_spec(ctx, path, p, width);
        let spec = Arc::new(spec);
        self.specs.map.insert(key, (spec.clone(), keep, pass));
        (spec, keep)
    }

    fn larger_spacing(&self) -> bool {
        !self.extras.adds_spacing
    }

    fn paper(&self) -> Option<(f64, f64)> {
        self.page.and_then(|p| Some((p.left, p.story?)))
    }

    fn hide_row(&self, row: &office_core::model::Row) -> bool {
        self.specs.hide_markup && row.origin.get().and_then(|o| o.path(ns::W, &["trPr", "del"])).is_some()
    }

    fn hide_cell(&self, cell: &office_core::model::Cell) -> bool {
        self.specs.hide_markup && cell_mark(cell, "cellDel", false).is_some()
    }

    fn table(&mut self, path: &Path, t: &Table, width: f64) -> TableLook {
        // A table looks the same while its shape, style, markup and cells' markup and fills do.
        let mut h = super::fingerprint::Fnv::default();
        (t.origin.id(), &t.style, t.columns.iter().map(|c| c.0).collect::<Vec<_>>(), width.to_bits()).hash(&mut h);
        self.page.map(|p| p.key()).hash(&mut h);
        for row in &t.rows {
            (row.origin.id(), row.height.map(|e| e.0), row.cells.len()).hash(&mut h);
            for c in &row.cells {
                (c.origin.id(), c.col_span, c.row_span, c.covered, &c.fill).hash(&mut h);
            }
        }
        let key = std::hash::Hasher::finish(&h);
        let pass = self.specs.pass;
        if let Some((look, used)) = self.specs.tables.get_mut(&key) {
            *used = pass;
            return look.clone();
        }
        let look = self.table_look(path, t, width);
        self.specs.tables.insert(key, (look.clone(), pass));
        look
    }
}

impl WordResolver<'_> {
    /// Inserted text underlined and deleted text struck through, in the color of whoever made
    /// the change, as Word's "All Markup" shows them.
    fn mark_tracked(&mut self, props: &mut RunProps, tracked: &office_core::model::Tracked) {
        let Some(change) = tracked.deleted.as_ref().or(tracked.inserted.as_ref()) else { return };
        let color = self.specs.author_color(&change.author);
        props.color = office_core::drawing::Rgb::parse(color).map(office_core::drawing::Color::rgb);
        if tracked.deleted.is_some() {
            props.strike = Some(office_core::model::Strike::Single);
        }
        if tracked.inserted.is_some() {
            props.underline = Some("single".into());
        }
    }

    /// Adds what `xml` shows as `items`, in parts that wrap and keep their own formatting, all but
    /// the last, which it returns. The parts share the one character `xml` is in the text (at
    /// `at`, inline `inline`): the last takes it up. `None` when it goes in one piece: it's a
    /// page number worked out here, or has text running against the paragraph's direction.
    #[allow(clippy::too_many_arguments)]
    fn in_parts(
        &mut self,
        ctx: &mut Ctx,
        p: &Paragraph,
        xml: &Element,
        cell: Option<&RunProps>,
        (at, inline): (u32, u32),
        items: &mut Vec<Item>,
    ) -> Option<ItemKind> {
        if xml.is(ns::W, "r") {
            return None;
        }
        let hide = self.specs.hide_markup;
        let parts = super::parts::parts(xml, hide);
        let page = xml.descendant(ns::W, "instrText").and_then(|i| page_field(&i.text(), self.fields));
        if parts.is_empty() || page.is_some() {
            return None;
        }
        let rtl = word(self.doc).map_or(p.props.rtl, |w| w.styles.resolve_para(&p.props).rtl) == Some(true);
        if parts.iter().any(|p| p.text.split(char::is_whitespace).any(|w| para::first_strong_rtl(w) == Some(!rtl))) {
            return None;
        }
        let mut kinds = parts.into_iter().map(|part| {
            let mut props = self.run_props_with(p, &part.props, cell);
            if props.rtl == Some(true) || part.text.chars().any(is_complex_script) {
                props = complex_props(&props);
            }
            if !hide {
                self.mark_tracked(&mut props, &part.tracked);
            }
            let style = self.style(ctx, &props, false);
            match part.text.as_str() {
                "\t" => ItemKind::Tab(style),
                "\n" => ItemKind::Break(style),
                _ => ItemKind::Atomic { text: part.text, style, inline },
            }
        });
        let mut last = kinds.next()?;
        for kind in kinds {
            items.push(Item { start: at, end: at, kind: std::mem::replace(&mut last, kind) });
        }
        Some(last)
    }

    fn build_spec(&mut self, ctx: &mut Ctx, path: &Path, p: &Paragraph, width: f64) -> (ParaSpec, Keep) {
        let resolved = resolve_para(self.doc, self.extras, self.story, path, &p.props);
        let own_ppr = p.origin.get().and_then(|o| o.child(ns::W, "pPr"));
        let style_id = self.para_style_id(p);
        let mut extras = self.extras.para(style_id.as_deref(), own_ppr);
        let list = list_of(self.doc, p).filter(|(n, _)| n != "0");
        let level = list.as_ref().and_then(|(num, lvl)| self.extras.levels.get(num).and_then(|l| l.get(*lvl as usize)));
        if let Some(l) = level {
            extras.overlay(&super::extras::ParaExtras { tabs: l.tabs.clone(), ..Default::default() });
        }

        let cell_override = table_run(self.extras, self.story, path);
        let behind = match extras.shading.as_ref().and_then(Option::as_ref) {
            Some(c) => Some(paint_color(self.theme(), c).rgb),
            None => self.cell_fill(path),
        };
        self.specs.on_dark = behind.is_some_and(is_dark);
        // Fast path for the default run style of a paragraph without conditional table-style run
        // overrides (body paragraphs and most table cells): cached once per style id per pass.
        let base_default = if cell_override.is_none() {
            let key = (p.props.style.clone(), self.specs.on_dark);
            if let Some(&cached) = self.specs.base_styles.get(&key) {
                Some(cached)
            } else {
                let empty = RunProps::default();
                let props = self.run_props_with(p, &empty, None);
                let shade = self.extras.run(style_id.as_deref(), None, None);
                let style = self.shaded_style(ctx, &props, false, &shade);
                let cs = has_complex_override(&props)
                    .then(|| {
                        let complex = complex_props(&props);
                        if complex == props {
                            None
                        } else {
                            Some(self.shaded_style(ctx, &complex, false, &shade))
                        }
                    })
                    .flatten();
                let entry = (style, cs, props.rtl == Some(true));
                self.specs.base_styles.insert(key, entry);
                Some(entry)
            }
        } else {
            None
        };

        let mark = if let Some(m) = p.mark.as_deref() {
            let mut m = m.clone();
            m.style = None;
            let mark_props = self.run_props_with(p, &m, cell_override.as_ref());
            self.style(ctx, &mark_props, false)
        } else if let Some((style, _, _)) = base_default {
            style
        } else {
            let mark_props = self.run_props_with(p, &RunProps::default(), cell_override.as_ref());
            self.style(ctx, &mark_props, false)
        };

        // Items: each inline's stretch of the flat text.
        let flat = text::flat(p);
        let mut items: Vec<Item> = Vec::with_capacity(p.content.len() + 4);
        let mut rubies: Vec<para::Ruby> = Vec::new();
        let mut field: Option<(String, bool, bool)> = None; // (instruction, in result, result shown)
        let forms = form_fields(p);

        // A display equation (`m:oMathPara`) on a line of its own is aligned as its `m:jc` says:
        // centred unless it's left or right, as in Word.
        let mut display_math: Option<para::Align> = None;
        for (i, inline) in p.content.iter().enumerate() {
            let (start, end) = flat.spans[i];
            if let Some(f) = forms.iter().find(|f| f.first <= i && i <= f.last) {
                if i == f.last {
                    let props = self.run_props_with(p, &f.props, cell_override.as_ref());
                    let kind = ItemKind::Atomic { text: f.value.clone(), style: self.style(ctx, &props, false), inline: i as u32 };
                    items.push(Item { start: f.start, end: f.end, kind });
                }
                continue;
            }
            if self.specs.hide_markup && crate::revisions::object_deletion(inline).is_some() {
                items.push(Item { start, end, kind: ItemKind::Hidden });
                continue;
            }
            // An equation laid out as built-up math, once the math font is here.
            let equation = match inline {
                Inline::Raw { xml } if !matches!(&field, Some((_, false, _))) => super::math::layout(xml).map(|l| (xml, l)),
                _ => None,
            };
            if let Some((xml, l)) = equation {
                let rpr = super::math::equation(xml)
                    .and_then(|e| e.descendant(ns::W, "rPr"))
                    .map(office_core::formats::docx::read_run_props)
                    .unwrap_or_default();
                let props = self.run_props_with(p, &rpr, cell_override.as_ref());
                let px = props.size.map(|s| s.points() * 96.0 / 72.0).unwrap_or(DEFAULT_PX);
                let (width, height, depth) = super::math::size(&l, px);
                if let Some(e) = super::math::equation(xml).filter(|e| e.is(ns::M, "oMathPara")) {
                    display_math = Some(match e.path(ns::M, &["oMathParaPr", "jc"]).and_then(|j| j.attr_ns(ns::M, "val")) {
                        Some("left") => para::Align::Left,
                        Some("right") => para::Align::Right,
                        _ => para::Align::Center,
                    });
                }
                items.push(Item { start, end, kind: ItemKind::Object { width, height, depth, inline: i as u32 } });
                continue;
            }
            match inline {
                Inline::Text(r) => {
                    if let Some((instr, in_result, shown)) = &mut field {
                        if *in_result {
                            if let Some(v) = page_field(instr, self.fields) {
                                if std::mem::replace(shown, true) {
                                    items.push(Item { start, end, kind: ItemKind::Hidden });
                                } else {
                                    let props = self.run_props_with(p, &r.props, cell_override.as_ref());
                                    push_words(&mut items, (start, end), &v, self.style(ctx, &props, false), i as u32);
                                }
                                continue;
                            }
                        } else {
                            items.push(Item { start, end, kind: ItemKind::Hidden });
                            continue;
                        }
                    }
                    let hidden = r.origin.get().and_then(|o| o.path(ns::W, &["rPr", "vanish"])).is_some();
                    if hidden || (r.tracked.deleted.is_some() && self.specs.hide_markup) {
                        items.push(Item { start, end, kind: ItemKind::Hidden });
                        continue;
                    }
                    let rpr = r.origin.get().and_then(|o| o.child(ns::W, "rPr"));
                    let effect = |e: &Element| {
                        let known = |x: &str| matches!(x, "shadow" | "glow" | "textFill" | "textOutline");
                        e.elements().any(|x| x.in_ns(ns::W14) && known(x.local.as_str()))
                    };
                    let plain = !rpr.is_some_and(|e| RUN_EXTRAS.iter().any(|x| e.child(ns::W, x).is_some()) || effect(e));
                    if let (Some((style, cs, is_rtl)), true) =
                        (base_default, plain && r.props.is_empty() && r.link.is_none() && (self.specs.hide_markup || r.tracked.is_empty()))
                    {
                        match cs {
                            None => split_text(&r.text, start, style, &mut items),
                            Some(cs) => {
                                for (a, b, is_cs) in script_runs(&r.text, is_rtl) {
                                    split_text(&r.text[a..b], start + a as u32, if is_cs { cs } else { style }, &mut items);
                                }
                            }
                        }
                        continue;
                    }
                    let mut props = self.run_props_with(p, &r.props, cell_override.as_ref());
                    if !self.specs.hide_markup {
                        self.mark_tracked(&mut props, &r.tracked);
                    }
                    let shade = self.extras.run(style_id.as_deref(), r.props.style.as_deref(), rpr);
                    let style = self.shaded_style(ctx, &props, r.link.is_some(), &shade);
                    if !has_complex_override(&props) {
                        split_text(&r.text, start, style, &mut items);
                    } else {
                        let complex = complex_props(&props);
                        if complex == props {
                            split_text(&r.text, start, style, &mut items);
                        } else {
                            // Word shows complex-script text (and all of a right-to-left run) in
                            // its own font, size, bold and italic.
                            let cs = self.shaded_style(ctx, &complex, r.link.is_some(), &shade);
                            for (a, b, is_cs) in script_runs(&r.text, props.rtl == Some(true)) {
                                split_text(&r.text[a..b], start + a as u32, if is_cs { cs } else { style }, &mut items);
                            }
                        }
                    }
                }
                Inline::Break { kind, .. } => items.push(Item {
                    start,
                    end,
                    kind: if *kind == office_core::model::BreakKind::Page { ItemKind::PageBreak } else { ItemKind::ColumnBreak },
                }),
                Inline::Image(img) => items.push(Item {
                    start,
                    end,
                    kind: ItemKind::Object { width: emu_px(img.width), height: emu_px(img.height), depth: 0.0, inline: i as u32 },
                }),
                Inline::Raw { xml } if inline_diagram(xml).is_some() => {
                    let (_, w, h) = inline_diagram(xml).unwrap();
                    items.push(Item {
                        start,
                        end,
                        kind: ItemKind::Object { width: emu_px(w), height: emu_px(h), depth: 0.0, inline: i as u32 },
                    });
                }
                // A link with a tab in it, such as a contents entry: laid out in its parts.
                Inline::Raw { xml }
                    if !matches!(&field, Some((_, false, _))) && xml.is(ns::W, "hyperlink") && xml.descendant(ns::W, "tab").is_some() =>
                {
                    let parts = link_parts(xml);
                    let last = parts.len().saturating_sub(1);
                    for (k, (text, rpr)) in parts.into_iter().enumerate() {
                        let props = self.run_props_with(p, &rpr, cell_override.as_ref());
                        let style = self.style(ctx, &props, true);
                        // One object in the text, which only the last part takes up.
                        let end = if k == last { end } else { start };
                        let kind = if text == "\t" { ItemKind::Tab(style) } else { ItemKind::Atomic { text, style, inline: i as u32 } };
                        items.push(Item { start, end, kind });
                    }
                }
                Inline::Raw { xml } if !matches!(&field, Some((_, false, _))) && super::drawings::inline_size(xml).is_some() => {
                    let (width, height, depth) = super::drawings::inline_size(xml).unwrap();
                    items.push(Item { start, end, kind: ItemKind::Object { width, height, depth, inline: i as u32 } });
                }
                Inline::Raw { xml } => {
                    let shown = match raw_show(xml) {
                        RawShow::OwnNoteRef => self.note.map_or(RawShow::Hidden, |(id, kind)| RawShow::NoteRef(id.to_string(), kind)),
                        shown => shown,
                    };
                    let kind = match shown {
                        RawShow::FieldBegin => {
                            field = Some((String::new(), false, false));
                            ItemKind::Hidden
                        }
                        RawShow::FieldInstr(s) => {
                            if let Some((instr, _, _)) = &mut field {
                                instr.push_str(&s);
                            }
                            ItemKind::Hidden
                        }
                        RawShow::FieldSeparate => {
                            if let Some((_, in_result, _)) = &mut field {
                                *in_result = true;
                            }
                            ItemKind::Hidden
                        }
                        RawShow::FieldEnd => {
                            let pending = field.take();
                            // A page field with no result yet still shows its number.
                            match pending.and_then(|(instr, _, shown)| (!shown).then(|| page_field(&instr, self.fields)).flatten()) {
                                Some(v) => ItemKind::Atomic { text: v, style: mark, inline: i as u32 },
                                None => ItemKind::Hidden,
                            }
                        }
                        RawShow::Simple(instr, shown) => {
                            let text = page_field(&instr, self.fields).unwrap_or(shown);
                            if text.is_empty() {
                                ItemKind::Hidden
                            } else {
                                let rpr = xml.descendant(ns::W, "rPr").map(office_core::formats::docx::read_run_props).unwrap_or_default();
                                let props = self.run_props_with(p, &rpr, cell_override.as_ref());
                                push_words(&mut items, (start, end), &text, self.style(ctx, &props, false), i as u32);
                                continue;
                            }
                        }
                        RawShow::OwnNoteRef => ItemKind::Hidden,
                        RawShow::TrackedNoteRef(_, _, true) if self.specs.hide_markup => ItemKind::Hidden,
                        RawShow::NoteRef(id, kind) | RawShow::TrackedNoteRef(id, kind, _) => {
                            let rpr = xml.descendant(ns::W, "rPr").map(office_core::formats::docx::read_run_props).unwrap_or_default();
                            let mut props = self.run_props_with(p, &rpr, cell_override.as_ref());
                            props.baseline = Some(office_core::model::Baseline::Superscript);
                            if !self.specs.hide_markup && !xml.is(ns::W, "r") {
                                let deleted = xml.is(ns::W, "del") || xml.is(ns::W, "moveFrom") || xml.child(ns::W, "del").is_some();
                                self.mark_tracked(&mut props, &raw_change(xml, deleted));
                            }
                            ItemKind::Atomic {
                                text: self.extras.note_label(kind, &id),
                                style: self.style(ctx, &props, false),
                                inline: i as u32,
                            }
                        }
                        RawShow::Text(s) => {
                            let s = if xml.is(ns::W, "ins") {
                                xml.descendant(ns::W, "instrText").and_then(|i| page_field(&i.text(), self.fields)).unwrap_or(s)
                            } else {
                                s
                            };
                            if matches!(&field, Some((_, false, _))) {
                                ItemKind::Hidden
                            } else if let Some(last) = self.in_parts(ctx, p, xml, cell_override.as_ref(), (start, i as u32), &mut items) {
                                last
                            } else {
                                // Not the formatting of a phonetic guide over the text, which is small.
                                let shown_in = xml.path(ns::W, &["ruby", "rubyBase"]).unwrap_or(xml);
                                let rpr = shown_in
                                    .child(ns::W, "rPr")
                                    .or_else(|| shown_in.descendant(ns::W, "rPr"))
                                    .or_else(|| xml.child(ns::W, "rPr"))
                                    .map(office_core::formats::docx::read_run_props)
                                    .unwrap_or_default();
                                let mut props = self.run_props_with(p, &rpr, cell_override.as_ref());
                                // `w:sym` letters are Unicode by now, whatever font the run names.
                                if xml.descendant(ns::W, "sym").is_some() {
                                    let drawn = props.font.as_deref().and_then(symbols::text_font);
                                    props.font = drawn.map(str::to_string).or(props.font);
                                }
                                if (xml.is(ns::W, "ins") || xml.is(ns::W, "moveTo")) && !self.specs.hide_markup {
                                    self.mark_tracked(&mut props, &raw_change(xml, false));
                                }
                                if let Some(ruby) = xml.child(ns::W, "ruby") {
                                    rubies.extend(self.ruby(ctx, p, ruby, &props, cell_override.as_ref(), i as u32));
                                }
                                ItemKind::Atomic { text: s, style: self.style(ctx, &props, false), inline: i as u32 }
                            }
                        }
                        RawShow::Deleted(s) => {
                            if matches!(&field, Some((_, false, _))) || self.specs.hide_markup {
                                ItemKind::Hidden
                            } else if let Some(last) = self.in_parts(ctx, p, xml, cell_override.as_ref(), (start, i as u32), &mut items) {
                                last
                            } else {
                                let rpr = xml.descendant(ns::W, "rPr").map(office_core::formats::docx::read_run_props).unwrap_or_default();
                                let mut props = self.run_props_with(p, &rpr, cell_override.as_ref());
                                self.mark_tracked(&mut props, &raw_change(xml, true));
                                ItemKind::Atomic { text: s, style: self.style(ctx, &props, false), inline: i as u32 }
                            }
                        }
                        RawShow::Math(s) => {
                            if matches!(&field, Some((_, false, _))) {
                                ItemKind::Hidden
                            } else {
                                let rpr = xml.descendant(ns::W, "rPr").map(office_core::formats::docx::read_run_props).unwrap_or_default();
                                let mut props = self.run_props_with(p, &rpr, cell_override.as_ref());
                                if rpr.font.is_none() {
                                    props.font = Some(MATH_FONT.into());
                                }
                                ItemKind::Atomic { text: s, style: self.style(ctx, &props, false), inline: i as u32 }
                            }
                        }
                        RawShow::Hidden => ItemKind::Hidden,
                    };
                    items.push(Item { start, end, kind });
                }
            }
        }

        let px = |e: Option<Emu>| e.map(emu_px).unwrap_or(0.0);
        // Indents: the style's, then the list level's, then the paragraph's own.
        let indent_start = p.props.indent_start.or(level.and_then(|l| l.indent_start)).or(resolved.indent_start);
        let first_line = p.props.indent_first_line.or(level.and_then(|l| l.first_line)).or(resolved.indent_first_line);
        let mut space_before = px(resolved.space_before);
        let mut space_after = px(resolved.space_after);
        if extras.contextual_spacing == Some(true) {
            let same = |q: Option<&Paragraph>| q.is_some_and(|q| self.para_style_id(q) == style_id);
            if same(self.sibling(path, -1)) {
                space_before = 0.0;
            }
            if same(self.sibling(path, 1)) {
                space_after = 0.0;
            }
        }
        let spacing = match resolved.line_spacing {
            Some(LineSpacing::Multiple(m)) => Spacing::Multiple(m.fraction().max(0.06)),
            Some(LineSpacing::Exactly(e)) => Spacing::Exactly(emu_px(e).max(1.0)),
            Some(LineSpacing::AtLeast(e)) => Spacing::AtLeast(emu_px(e)),
            None => Spacing::Multiple(1.0),
        };
        let label = list.as_ref().and_then(|_| list_label(self.labels, self.label_prefix, path)).filter(|l| !l.is_empty()).map(|text| {
            let mut m = p.mark.as_deref().cloned().unwrap_or_default();
            m.style = None;
            let base_props = self.run_props_with(p, &m, cell_override.as_ref());
            let mut props = base_props.clone();
            if let Some(l) = level {
                props.overlay(&l.run);
                // Bullets drawn from symbol fonts were turned into plain characters.
                if l.bullet && props.font.as_deref().is_some_and(|f| symbols::text_font(f).is_some() || f == "Courier New") {
                    props.font = base_props.font;
                }
            }
            props.underline = None;
            let (before, after) = level.map_or((0.0, Some('\t')), |l| (l.before, l.after));
            let picture = level.and_then(|l| l.picture.as_ref()).and_then(|id| self.extras.bullets.get(id)).cloned();
            Label { text: text.clone(), style: self.style(ctx, &props, false), before, after, picture }
        });
        let rtl = resolved.rtl == Some(true);
        let display_math = display_math.filter(|_| !items.iter().any(|it| matches!(it.kind, ItemKind::Text(_) | ItemKind::Atomic { .. })));
        let (drawings, on_paper) = super::drawings::floats(p, path.cell().is_some(), width, self.page);
        let mut spec = ParaSpec {
            text: flat.text,
            items,
            // Word's left and right are the start and end: in a right-to-left paragraph,
            // "left" is the right.
            align: display_math.unwrap_or(match (resolved.align, rtl) {
                (Some(Align::Center), _) => para::Align::Center,
                (Some(Align::Justify | Align::Distribute), _) => para::Align::Justify,
                (Some(Align::Right), false) | (Some(Align::Left) | None, true) => para::Align::Right,
                _ => para::Align::Left,
            }),
            rtl,
            indent_start: px(indent_start),
            indent_end: px(resolved.indent_end),
            first_line: px(first_line),
            space_before,
            space_after,
            spacing,
            line_em: None,
            tabs: extras.tab_stops(self.extras.decimal_mark),
            default_tab: self.extras.default_tab,
            label,
            mark,
            line_gap: true,
            drawings,
            on_paper,
            nowrap: self.specs.nowrap,
            frame: self.para_frame(path, p, &extras),
            grid: self.grid.filter(|_| extras.snap_to_grid != Some(false) && (self.extras.grid_in_tables || path.cell().is_none())),
            beside: None,
            floats: false,
            around: Vec::new(),
            columns: Vec::new(),
            stays: Vec::new(),
            rubies,
        };
        let mut keep = Keep {
            with_next: extras.keep_next.unwrap_or(false),
            together: extras.keep_lines.unwrap_or(false),
            page_break_before: extras.page_break_before.unwrap_or(false),
            widows: extras.widow_control.unwrap_or(true),
            uncounted: extras.suppress_line_numbers.unwrap_or(false),
        };
        if let Some(cap) = drop_cap(p) {
            // A drop cap sits at the start of the next paragraph's first lines, or in the margin
            // beside them, and stays on the page with them. One with more text than there's room
            // for is a paragraph like any other.
            let alone = ParaSpec { first_line: 0.0, indent_start: 0.0, indent_end: 0.0, label: None, ..spec.copy() };
            let own = content_width(ctx, &alone) + cap.gap;
            // (Nor is one that leaves less than an inch of its column beside it.)
            let most = if cap.margin { self.page.map_or(MOST_CAP, |p| p.left) } else { MOST_CAP.min(width - 96.0) };
            if own <= most {
                let indent_start = if cap.margin { -own } else { 0.0 };
                spec = ParaSpec { floats: true, space_before: 0.0, space_after: 0.0, indent_start, ..alone };
                keep = Keep { with_next: true, together: true, ..keep };
            }
        } else if let Some((cap, q)) = self.sibling(path, -1).and_then(|q| Some((drop_cap(q)?, q))) {
            let (letter, _) = self.para(ctx, &path.sibling(path.block() - 1), q, width);
            if letter.floats && !cap.margin && !keep.page_break_before && !self.framed(path, p) {
                spec.beside = Some((cap.lines, content_width(ctx, &letter) + cap.gap));
            }
        }
        (spec, keep)
    }

    fn table_look(&mut self, path: &Path, t: &Table, width: f64) -> TableLook {
        let style = self.table_style(t);
        let ncols = t.columns.len().max(t.rows.iter().map(|r| r.cells.len()).max().unwrap_or(0)).max(1);
        let tbl_pr = t.origin.get().and_then(|o| o.child(ns::W, "tblPr"));
        let indent = tbl_pr
            .and_then(|p| p.child(ns::W, "tblInd"))
            .and_then(|i| i.attr_ns(ns::W, "w"))
            .and_then(|v| v.parse::<i64>().ok())
            .map(super::extras::twips_px)
            .unwrap_or(0.0);
        let mut columns: Vec<f64> = (0..ncols).map(|c| t.columns.get(c).map(|e| emu_px(*e)).unwrap_or(0.0)).collect();
        if self.specs.hide_markup {
            // A column that's deleted is as wide as nothing in it: only cells across others too are in it.
            let deleted = |c: usize| {
                let mut any = false;
                let all = t.rows.iter().filter_map(|r| r.cells.get(c)).all(|cell| {
                    let gone = self.hide_cell(cell);
                    any |= gone && !cell.covered;
                    gone || cell.covered || cell.col_span > 1
                });
                any && all
            };
            (0..ncols).filter(|&c| deleted(c)).for_each(|c| columns[c] = 0.0);
        }
        let total: f64 = columns.iter().sum();
        let room = (width - indent).max(24.0);
        // A share of the text's width (`w:tblW w:type="pct"`, in fiftieths of a percent or as "80%").
        let share = tbl_pr.and_then(|p| p.child(ns::W, "tblW")).filter(|w| w.attr_ns(ns::W, "type") == Some("pct")).and_then(|w| {
            let v = w.attr_ns(ns::W, "w")?;
            let pct = match v.strip_suffix('%') {
                Some(p) => p.trim().parse::<f64>().ok()?,
                None => v.parse::<f64>().ok()? / 50.0,
            };
            (pct > 0.0).then_some(pct / 100.0)
        });
        let in_cell = path.cell().is_some();
        let page = self.page.filter(|p| !in_cell || !p.floats);
        // One that floats goes over the next column.
        let floats = || super::floats::of_table(t, total, width, page).is_some_and(|p| p.1.is_some());
        if total <= 1.0 {
            columns = vec![room / ncols as f64; ncols];
        } else if let Some(share) = share {
            let k = width * share / total;
            columns.iter_mut().for_each(|c| *c *= k);
        } else if (in_cell || self.page.is_some_and(|p| p.columns) && !floats()) && total > room + 0.5 {
            // Wider than the cell or the column of text it's in: shrink every column alike, as Word's
            // autofit does, so it doesn't cover what's beside it. Elsewhere a table keeps its widths
            // and sticks out past the margin, as in Word.
            let k = room / total;
            columns.iter_mut().for_each(|c| *c *= k);
        }
        let default_margins = [
            style.margins[0].unwrap_or(0.0),
            style.margins[3].unwrap_or(7.2),
            style.margins[2].unwrap_or(0.0),
            style.margins[1].unwrap_or(7.2),
        ];
        let line = |b: &Option<Border>| b.as_ref().and_then(border_line);
        let over = |under: &mut Borders, own: &mut [bool; 4], b: &Borders| {
            under.overlay(b);
            for (own, side) in own.iter_mut().zip([&b.top, &b.right, &b.bottom, &b.left]) {
                *own |= side.is_some();
            }
        };
        let theme = self.theme();
        let rows = t.rows.len();
        let mut own = Vec::new();
        let mut cells: Vec<Vec<CellLook>> = t
            .rows
            .iter()
            .enumerate()
            .map(|(r, row)| {
                row.cells
                    .iter()
                    .enumerate()
                    .map(|(c, cell)| {
                        let tc_pr = cell.origin.get().and_then(|o| o.child(ns::W, "tcPr"));
                        let last_row = r + cell.row_span.max(1) as usize >= rows;
                        let last_col = c + cell.col_span.max(1) as usize >= ncols;
                        let b = &style.borders;
                        let mut borders = Borders {
                            top: if r == 0 { b.top.clone() } else { b.inside_h.clone() },
                            bottom: if last_row { b.bottom.clone() } else { b.inside_h.clone() },
                            left: if c == 0 { b.left.clone() } else { b.inside_v.clone() },
                            right: if last_col { b.right.clone() } else { b.inside_v.clone() },
                            ..Default::default()
                        };
                        let mut fill = style.shading.clone();
                        // Which sides the cell has a line of its own for, over the table's: top, right, bottom and left.
                        let mut own_lines = [false; 4];
                        let mut placed = style.valign;
                        for p in cell_parts(t, style.bands, r, c).iter().rev() {
                            if let Some(part) = style.parts.get(p.name) {
                                let (b, [top, right, bottom, left]) = (&part.borders, p.edges);
                                over(
                                    &mut borders,
                                    &mut own_lines,
                                    &Borders {
                                        top: if top { b.top.clone() } else { b.inside_h.clone() },
                                        right: if right { b.right.clone() } else { b.inside_v.clone() },
                                        bottom: if bottom { b.bottom.clone() } else { b.inside_h.clone() },
                                        left: if left { b.left.clone() } else { b.inside_v.clone() },
                                        down: b.down.clone(),
                                        up: b.up.clone(),
                                        ..Default::default()
                                    },
                                );
                                placed = part.valign.or(placed);
                                if part.shading.is_some() {
                                    fill = part.shading.clone();
                                }
                            }
                        }
                        if let Some(own) = tc_pr.and_then(|p| p.child(ns::W, "tcBorders")) {
                            over(&mut borders, &mut own_lines, &Borders::read(own));
                        }
                        let changed = if self.specs.hide_markup { None } else { change_tint(row, c) };
                        let fill = changed.or_else(|| cell_shading(cell, fill.as_ref()).map(|f| paint_color(theme, f).css()));
                        let mut margins = default_margins;
                        if let Some(m) = tc_pr.and_then(|p| p.child(ns::W, "tcMar")) {
                            let get = |names: &[&str]| {
                                names
                                    .iter()
                                    .find_map(|n| m.child(ns::W, n))
                                    .and_then(|e| e.attr_ns(ns::W, "w"))
                                    .and_then(|v| v.parse::<i64>().ok())
                                    .map(super::extras::twips_px)
                            };
                            if let Some(v) = get(&["top"]) {
                                margins[0] = v;
                            }
                            if let Some(v) = get(&["end", "right"]) {
                                margins[1] = v;
                            }
                            if let Some(v) = get(&["bottom"]) {
                                margins[2] = v;
                            }
                            if let Some(v) = get(&["start", "left"]) {
                                margins[3] = v;
                            }
                        }
                        let valign = super::extras::valign(tc_pr).or(placed).unwrap_or(0);
                        own.push(own_lines);
                        CellLook {
                            fill,
                            splits: Vec::new(),
                            borders: [line(&borders.top), line(&borders.right), line(&borders.bottom), line(&borders.left)],
                            diagonals: [line(&borders.down), line(&borders.up)],
                            margins,
                            valign,
                            // (The second names are Office's strict ones.)
                            turn: match tc_pr.and_then(|p| p.child(ns::W, "textDirection")).and_then(val) {
                                Some("btLr" | "lr") => -1,
                                Some("tbRl" | "rl" | "tbRlV" | "rlV" | "tbLrV" | "lrV") => 1,
                                _ => 0,
                            },
                        }
                    })
                    .collect()
            })
            .collect();
        settle_borders(t, &mut cells, &own);
        let heights = t
            .rows
            .iter()
            .zip(&mut cells)
            .map(|(row, looks)| {
                let exact = row.origin.get().and_then(|o| o.path(ns::W, &["trPr", "trHeight"])).and_then(|e| e.attr_ns(ns::W, "hRule"))
                    == Some("exact");
                let line = if exact { 0.0 } else { make_room_for_top_line(row, looks) };
                row.height.map(|h| (emu_px(h) + line, exact))
            })
            .collect();
        let cant_split = |row: &office_core::model::Row| {
            row.origin.get().and_then(|o| o.child(ns::W, "trPr")).and_then(|p| office_core::formats::docx::toggle(p, "cantSplit"))
        };
        let whole = t.rows.iter().map(|row| cant_split(row) == Some(true)).collect();
        // A right-to-left table starts at the right, its indent from the right edge.
        let rtl = tbl_pr.and_then(|p| office_core::formats::docx::toggle(p, "bidiVisual")).unwrap_or(false);
        let indent = if rtl {
            let from_right = width - indent - columns.iter().sum::<f64>();
            if in_cell {
                from_right.max(0.0)
            } else {
                from_right
            }
        } else {
            indent
        };
        let placed = super::floats::of_table(t, columns.iter().sum(), width, page);
        let (indent, float) = placed.unwrap_or((indent, None));
        TableLook { columns, indent, cells, heights, whole, rtl, float }
    }
}

/// What a cell with a tracked change is shaded in, as Word does by default.
fn change_tint(row: &office_core::model::Row, c: usize) -> Option<String> {
    let cell = &row.cells[c];
    let marked = |name: &str| cell_mark(cell, name, false);
    let of_row = |name: &str| row.origin.get().and_then(|o| o.path(ns::W, &["trPr", name])).is_some();
    let joined = || row.cells[c + 1..].iter().take(cell.col_span.max(1) as usize - 1).any(|x| cell_mark(x, "cellDel", false).is_some());
    let color = if of_row("del") || marked("cellDel").is_some() {
        "#fbe4e6"
    } else if of_row("ins") || marked("cellIns").is_some() {
        "#deebf7"
    } else if let Some(merge) = marked("cellMerge") {
        if merge.attr_ns(ns::W, "vMerge").is_some() {
            "#fff6d6"
        } else {
            "#fde9d9"
        }
    } else if joined() {
        "#fff6d6"
    } else {
        return None;
    };
    Some(color.into())
}

/// Whether `r` carries any complex-script override that could differ from its Latin properties.
#[inline]
fn has_complex_override(r: &RunProps) -> bool {
    r.font_complex.as_ref().is_some_and(|f| !f.is_empty() && !f.starts_with('+'))
        || r.size_complex.is_some()
        || r.bold_complex.is_some()
        || r.italic_complex.is_some()
}

/// How complex-script text in a run formatted `r` looks: Word's `w:cs` font, `w:szCs`,
/// `w:bCs` and `w:iCs`, each falling back to the run's other formatting where nothing sets it.
pub fn complex_props(r: &RunProps) -> RunProps {
    let mut c = r.clone();
    if let Some(f) = r.font_complex.as_ref().filter(|f| !f.is_empty() && !f.starts_with('+')) {
        c.font = Some(f.clone());
    }
    if r.size_complex.is_some() {
        c.size = r.size_complex;
    }
    if r.bold_complex.is_some() {
        c.bold = r.bold_complex;
    }
    if r.italic_complex.is_some() {
        c.italic = r.italic_complex;
    }
    c
}

/// Scripts Word formats with the complex-script properties: Hebrew, Arabic, Syriac, Thaana,
/// N'Ko, the Indic scripts, Thai, Lao, Tibetan, Myanmar and Khmer.
pub fn is_complex_script(c: char) -> bool {
    matches!(c as u32,
        0x0590..=0x08FF | 0x0900..=0x0DFF | 0x0E00..=0x0FFF | 0x1000..=0x109F | 0x1780..=0x17FF
        | 0xFB1D..=0xFDFF | 0xFE70..=0xFEFF)
}

/// A run's text cut where it changes between complex-script text and the rest: (start, end,
/// complex) by byte. Spaces, digits and punctuation go with the text before them. All of a
/// right-to-left run is complex script.
pub fn script_runs(text: &str, rtl: bool) -> Vec<(usize, usize, bool)> {
    if rtl {
        return vec![(0, text.len(), true)];
    }
    let mut out: Vec<(usize, usize, bool)> = Vec::new();
    for (i, c) in text.char_indices() {
        let end = i + c.len_utf8();
        let kind = if is_complex_script(c) {
            Some(true)
        } else if c.is_alphabetic() {
            Some(false)
        } else {
            None
        };
        match (out.last_mut(), kind) {
            (Some(last), None) => last.1 = end,
            (Some(last), Some(k)) if last.2 == k => last.1 = end,
            (_, k) => out.push((i, end, k.unwrap_or(false))),
        }
    }
    // Leading neutrals take the kind of the text after them.
    if out.len() > 1 && !out[0].2 && !text[out[0].0..out[0].1].chars().any(char::is_alphabetic) {
        out[1].0 = out[0].0;
        out.remove(0);
    }
    out
}

/// Adds items for a run's text, splitting out tabs and line breaks.
pub fn split_text(s: &str, base: u32, style: StyleId, items: &mut Vec<Item>) {
    let mut start = 0usize;
    for (i, c) in s.char_indices() {
        let kind = match c {
            '\t' => ItemKind::Tab(style),
            '\n' => ItemKind::Break(style),
            _ => continue,
        };
        if i > start {
            items.push(Item { start: base + start as u32, end: base + i as u32, kind: ItemKind::Text(style) });
        }
        items.push(Item { start: base + i as u32, end: base + i as u32 + 1, kind });
        start = i + 1;
    }
    if s.len() > start {
        items.push(Item { start: base + start as u32, end: base + s.len() as u32, kind: ItemKind::Text(style) });
    }
}
