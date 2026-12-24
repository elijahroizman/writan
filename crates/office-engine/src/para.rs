//! Laying out a paragraph: breaking its text into lines across a width, aligning them, placing
//! tabs, pictures and list labels, and working out each line's height. The same code lays out
//! a Word paragraph, the text in a PowerPoint shape and a wrapped spreadsheet cell.
//!
//! A layer describes the paragraph as a [`ParaSpec`]: its text with one character standing for
//! each object (a picture, a break, a field), and items saying what each stretch of that text
//! is. Offsets are byte offsets into that text, and they're also how positions and selections
//! address the paragraph.

use std::hash::{Hash, Hasher};
use std::sync::Arc;

use office_core::sort::sort_by;
use unicode_bidi::{bidi_class, BidiClass, BidiInfo, Level};
use unicode_linebreak::{linebreaks, BreakOpportunity};

use crate::flow::BorderLine;
use crate::measure::{Fnv, FontId, Measure, Measurer, Metrics};
use crate::style::TextStyle;
use crate::FxHashMap;

/// A style's number in a [`Styles`] table.
#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct StyleId(pub u32);

/// The text styles a view has used, numbered so layouts and display lists can refer to them.
#[derive(Default)]
pub struct Styles {
    list: Vec<(TextStyle, FontId)>,
    index: FxHashMap<u64, Vec<u32>>,
}

impl Styles {
    pub fn new() -> Styles {
        Styles::default()
    }

    pub fn add(&mut self, measure: &mut Measure, style: TextStyle) -> StyleId {
        let key = style_hash(&style);
        if let Some(ids) = self.index.get(&key) {
            if let Some(id) = ids.iter().find(|&&i| self.list[i as usize].0 == style) {
                return StyleId(*id);
            }
        }
        let id = self.list.len() as u32;
        let font = measure.font_id(&style.font);
        self.list.push((style, font));
        self.index.entry(key).or_default().push(id);
        StyleId(id)
    }

    pub fn get(&self, id: StyleId) -> &TextStyle {
        &self.list[id.0 as usize].0
    }

    pub fn font(&self, id: StyleId) -> FontId {
        self.list[id.0 as usize].1
    }

    pub fn len(&self) -> usize {
        self.list.len()
    }

    pub fn is_empty(&self) -> bool {
        self.list.is_empty()
    }

    pub fn iter(&self) -> impl Iterator<Item = &TextStyle> {
        self.list.iter().map(|(s, _)| s)
    }
}

fn style_hash(s: &TextStyle) -> u64 {
    let mut h = Fnv(0xcbf2_9ce4_8422_2325);
    s.font.hash(&mut h);
    (s.color.rgb, s.color.alpha.to_bits(), s.highlight.map(|c| (c.rgb, c.alpha.to_bits()))).hash(&mut h);
    s.look.hash(&mut h);
    (&s.underline, s.strike.map(|x| x as u8), s.baseline.map(|x| x as u8), s.caps, s.small_caps, s.link, s.letter_spacing.to_bits())
        .hash(&mut h);
    (s.raise.to_bits(), s.scale.to_bits(), s.outline, s.line.map(f64::to_bits)).hash(&mut h);
    s.stroke.map(|(c, w)| (c.rgb, c.alpha.to_bits(), w.to_bits())).hash(&mut h);
    s.shadow.map(|x| (x.dx.to_bits(), x.dy.to_bits(), x.blur.to_bits(), x.color.rgb, x.color.alpha.to_bits())).hash(&mut h);
    s.frame.as_ref().map(|f| (f.width.to_bits(), &f.color, f.style)).hash(&mut h);
    h.finish()
}

/// What a stretch of a paragraph's text is.
#[derive(Clone, Debug, PartialEq)]
pub enum ItemKind {
    Text(StyleId),
    /// A tab character.
    Tab(StyleId),
    /// A line break (`\n`).
    Break(StyleId),
    /// A page break: ends the line, and the layer starts a new page after it.
    PageBreak,
    ColumnBreak,
    /// A picture or other box sitting on the baseline: `height` above it and `depth` below
    /// (an equation's descent; zero for a picture). `inline` is its index in the model
    /// paragraph's content, for drawing it.
    Object {
        width: f64,
        height: f64,
        depth: f64,
        inline: u32,
    },
    /// Something drawn as text but edited as one character: a field's result. One that wraps is
    /// several of these, all but the last taking up no text (`start` is `end`).
    Atomic {
        text: String,
        style: StyleId,
        inline: u32,
    },
    /// Kept in the text but not drawn (markup with nothing to show: a bookmark).
    Hidden,
}

impl ItemKind {
    /// The style it's drawn in, for what's drawn as text.
    pub fn style(&self) -> Option<StyleId> {
        match self {
            ItemKind::Text(s) | ItemKind::Tab(s) | ItemKind::Atomic { style: s, .. } => Some(*s),
            _ => None,
        }
    }
}

/// Where the narrower of a phonetic guide and the text under it goes in the width of the other.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum RubyAlign {
    #[default]
    Center,
    Left,
    Right,
    /// Spread out, from edge to edge.
    Letters,
    /// Spread out, with half as much space at the ends as between letters.
    Space,
}

impl RubyAlign {
    /// The pieces `text`, `w` wide, is drawn in across `width`, each with its left edge.
    pub fn place(self, text: &str, w: f64, width: f64) -> Vec<(f64, &str)> {
        let (n, room) = (text.chars().count(), (width - w).max(0.0));
        let (first, between) = match self {
            RubyAlign::Left => return vec![(0.0, text)],
            _ if room < 0.05 => return vec![(0.0, text)],
            RubyAlign::Right => return vec![(room, text)],
            RubyAlign::Letters if n > 1 => (0.0, room / (n - 1) as f64),
            RubyAlign::Space if n > 1 => (room / (2 * n) as f64, room / n as f64),
            _ => return vec![(room / 2.0, text)],
        };
        // (Letters in such text are all about as wide.)
        let step = w / n as f64 + between;
        text.char_indices().enumerate().map(|(k, (i, c))| (first + step * k as f64, &text[i..i + c.len_utf8()])).collect()
    }
}

/// Small text over other text (Word's phonetic guides, `w:ruby`).
#[derive(Clone, Debug, PartialEq)]
pub struct Ruby {
    /// The [`ItemKind::Atomic`] it's over, by its `inline`.
    pub inline: u32,
    pub text: String,
    pub style: StyleId,
    /// From the baseline of the text under it up to its own.
    pub raise: f64,
    pub align: RubyAlign,
}

#[derive(Clone, Debug, PartialEq)]
pub struct Item {
    pub start: u32,
    pub end: u32,
    pub kind: ItemKind,
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub enum Spacing {
    /// A multiple of the line's natural height.
    Multiple(f64),
    Exactly(f64),
    AtLeast(f64),
}

#[derive(Copy, Clone, Debug, PartialEq, Eq, Hash)]
pub enum TabKind {
    Left,
    Center,
    Right,
    /// The text's first mark like this one goes at the stop, or its end when it has none.
    Decimal(char),
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Tab {
    pub pos: f64,
    pub kind: TabKind,
    /// What fills the tab: the dots before a page number.
    pub leader: Option<char>,
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
    Justify,
}

/// A list label (a number or a bullet) drawn in front of the first line.
#[derive(Clone, Debug, PartialEq)]
pub struct Label {
    pub text: String,
    pub style: StyleId,
}

/// One side of a [`ParaFrame`]: its line, and the gap between the line and the text.
#[derive(Clone, Debug, PartialEq)]
pub struct FrameSide {
    pub line: BorderLine,
    pub space: f64,
}

impl FrameSide {
    fn room(side: &Option<FrameSide>) -> f64 {
        side.as_ref().map_or(0.0, |s| s.space + s.line.width)
    }
}

/// The color behind a paragraph and the lines around it. The lines above and below take room of
/// their own; the ones at the sides are drawn outside the indents.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ParaFrame {
    pub fill: Option<String>,
    /// Top, right, bottom, left.
    pub sides: [Option<FrameSide>; 4],
    /// The next paragraph is in the same box: the sides run on down to it, and so does the fill
    /// when that paragraph's is the same.
    pub joins_next: bool,
    pub joins_previous: bool,
    pub fills_gap: bool,
    /// The line that closes a box where a page ends inside it.
    pub closing: Option<BorderLine>,
}
/// A box text keeps out of (a floating picture or text box), measured from the top of the
/// paragraph's first line, or of the line it's anchored on, and the left of its column. Text goes
/// beside it where there's room, and below it where there isn't.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Float {
    /// Where in the text it's anchored.
    pub at: u32,
    pub top: f64,
    pub bottom: f64,
    pub left: f64,
    pub right: f64,
    /// Its own left and right. Text doesn't go beside it everywhere it could, so those above can be
    /// further out, as far as there's text.
    pub across: (f64, f64),
    /// Placed from the top of the line it's anchored on, not the paragraph's.
    pub from_line: bool,
    /// Its shape, when text goes around that and not the box.
    pub outline: Option<Arc<[Band]>>,
}

/// A stretch of a float's outline: its top and bottom, from the float's top, and its left and right.
/// There can be more than one beside each other.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Band {
    pub y: (f64, f64),
    pub x: (f64, f64),
}

impl Float {
    /// Moved down by `dy`.
    pub fn down(&self, dy: f64) -> Float {
        Float { top: self.top + dy, bottom: self.bottom + dy, ..self.clone() }
    }

    /// What it puts in the way of text.
    pub fn gaps(&self) -> impl Iterator<Item = Gap> + '_ {
        let gap = |x, y| Gap { x, y, table: false, at: None, after: 0 };
        let whole = self.outline.is_none().then(|| gap((self.left, self.right), (self.top, self.bottom)));
        let bands = self.outline.iter().flat_map(|o| o.iter());
        whole.into_iter().chain(bands.map(move |b| gap(b.x, (self.top + b.y.0, self.top + b.y.1))))
    }
}

/// Something in the way of text, a float or a table that floats: left and right, top and bottom.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct Gap {
    pub x: (f64, f64),
    pub y: (f64, f64),
    /// A table: it's on the page with the text it's anchored to, wherever that goes. A float has
    /// its place on a page already, and text it moves down can go on to the next.
    pub table: bool,
    /// Where in this paragraph a float is anchored, for one that's anchored here.
    pub at: Option<u32>,
    /// Where the text it can be in the way of starts: after the last page or column break before it.
    pub after: u32,
}

impl Gap {
    pub fn down(self, dy: f64) -> Gap {
        Gap { y: (self.y.0 + dy, self.y.1 + dy), ..self }
    }
}

/// The least room Word puts text in beside something: an inch.
const LEAST_BESIDE: f64 = 96.0;

/// A paragraph to lay out. Lengths in pixels.
#[derive(Clone, Debug, PartialEq)]
pub struct ParaSpec {
    pub text: String,
    pub items: Vec<Item>,
    /// Left, center, right or justified, as seen on the page (a layer whose format says "start"
    /// and "end" turns them into sides).
    pub align: Align,
    /// A right-to-left paragraph: lines start at the right, indents and tab stops count from
    /// the right edge, and text runs in the Unicode bidirectional algorithm's right-to-left
    /// order. Left-to-right paragraphs reorder right-to-left text inside them too.
    pub rtl: bool,
    /// From the start edge: the left in a left-to-right paragraph, the right in a right-to-left one.
    pub indent_start: f64,
    pub indent_end: f64,
    /// Extra indent of the first line; negative hangs it.
    pub first_line: f64,
    pub space_before: f64,
    pub space_after: f64,
    pub spacing: Spacing,
    /// Single spacing as a multiple of the size of the line's biggest text, whatever the fonts
    /// (PowerPoint's 1.2), instead of the fonts' own height.
    pub line_em: Option<f64>,
    pub tabs: Vec<Tab>,
    pub default_tab: f64,
    pub label: Option<Label>,
    /// The paragraph mark's style: how tall an empty paragraph is.
    pub mark: StyleId,
    /// Single spacing includes the font's line gap (Word's does; PowerPoint's doesn't).
    pub line_gap: bool,
    /// The drawings anchored here that text goes around, this paragraph's and the ones after.
    pub drawings: Vec<Float>,
    /// More of them, placed on the page their anchor is on: measured from the paper's top left. The
    /// layer that knows the page puts them in the way of the text there.
    pub on_paper: Vec<Float>,
    /// Lines end only at breaks. One wider than the paragraph hangs over the side its alignment
    /// leaves free: both when centered, the left when right-aligned (PowerPoint's "wrap text" off).
    pub nowrap: bool,
    /// Shading and borders, for the paragraphs that have any.
    pub frame: Option<Box<ParaFrame>>,
    /// The page's line grid: each line takes a whole number of these heights, with its text in
    /// the middle, unless its height is set exactly.
    pub grid: Option<f64>,
    /// The first this many lines leave this much room at their start, for a drop cap beside them.
    pub beside: Option<(u32, f64)>,
    /// Takes no room in the flow: it's drawn beside the start of the block after it (a drop cap).
    pub floats: bool,
    /// What else its lines go around, from the paragraphs before it and the tables that float: from
    /// its box's left and its first line's top (see [`crate::floats`]).
    pub around: Vec<Gap>,
    /// Where it goes on in another column, from its first line's top, how wide that one is, from where in the
    /// text what's anchored goes there, and how far across it's moved there. What it goes around before isn't in
    /// the way there.
    pub columns: Vec<(f64, f64, u32, f64)>,
    /// The drawings that stay in the columns before when their line goes on in the next, by index: what their
    /// place counts from, and where the page they're on is.
    pub stays: Vec<(usize, f64, f64)>,
    /// Small text over some of the [`ItemKind::Atomic`] items.
    pub rubies: Vec<Ruby>,
}

impl ParaSpec {
    /// A copy of it, always made in one place: it's a lot of code to have wherever one is needed.
    #[inline(never)]
    pub fn copy(&self) -> ParaSpec {
        self.clone()
    }

    /// A paragraph of plain text in one style, left aligned and single spaced.
    pub fn plain(text: &str, style: StyleId) -> ParaSpec {
        let mut items = Vec::new();
        let mut start = 0;
        for (i, c) in text.char_indices() {
            let kind = match c {
                '\t' => ItemKind::Tab(style),
                '\n' => ItemKind::Break(style),
                _ => continue,
            };
            if i > start {
                items.push(Item { start: start as u32, end: i as u32, kind: ItemKind::Text(style) });
            }
            items.push(Item { start: i as u32, end: i as u32 + 1, kind });
            start = i + 1;
        }
        if text.len() > start {
            items.push(Item { start: start as u32, end: text.len() as u32, kind: ItemKind::Text(style) });
        }
        ParaSpec {
            text: text.to_string(),
            items,
            align: Align::Left,
            rtl: false,
            indent_start: 0.0,
            indent_end: 0.0,
            first_line: 0.0,
            space_before: 0.0,
            space_after: 0.0,
            spacing: Spacing::Multiple(1.0),
            line_em: None,
            tabs: Vec::new(),
            default_tab: 48.0,
            label: None,
            mark: style,
            line_gap: true,
            drawings: Vec::new(),
            on_paper: Vec::new(),
            nowrap: false,
            frame: None,
            grid: None,
            beside: None,
            floats: false,
            around: Vec::new(),
            columns: Vec::new(),
            stays: Vec::new(),
            rubies: Vec::new(),
        }
    }

    /// The room the frame's top and bottom lines take inside the paragraph's height.
    fn frame_room(&self) -> (f64, f64) {
        self.frame.as_ref().map_or((0.0, 0.0), |f| (FrameSide::room(&f.sides[0]), FrameSide::room(&f.sides[2])))
    }

    /// A hash of everything that decides the layout, for caching layouts across edits.
    pub fn key(&self, width: f64) -> u64 {
        let mut h = Fnv(0xcbf2_9ce4_8422_2325);
        self.text.hash(&mut h);
        for it in &self.items {
            (it.start, it.end).hash(&mut h);
            match &it.kind {
                ItemKind::Text(s) => (0u8, s).hash(&mut h),
                ItemKind::Tab(s) => (1u8, s).hash(&mut h),
                ItemKind::Break(s) => (2u8, s).hash(&mut h),
                ItemKind::PageBreak => 3u8.hash(&mut h),
                ItemKind::ColumnBreak => 4u8.hash(&mut h),
                ItemKind::Object { width, height, depth, inline } => {
                    (5u8, width.to_bits(), height.to_bits(), depth.to_bits(), inline).hash(&mut h)
                }
                ItemKind::Atomic { text, style, inline } => (6u8, text, style, inline).hash(&mut h),
                ItemKind::Hidden => 7u8.hash(&mut h),
            }
        }
        (self.align as u8, self.indent_start.to_bits(), self.indent_end.to_bits(), self.first_line.to_bits()).hash(&mut h);
        (self.space_before.to_bits(), self.space_after.to_bits(), self.default_tab.to_bits(), width.to_bits()).hash(&mut h);
        self.line_em.map(f64::to_bits).hash(&mut h);
        match self.spacing {
            Spacing::Multiple(v) => (0u8, v.to_bits()).hash(&mut h),
            Spacing::Exactly(v) => (1u8, v.to_bits()).hash(&mut h),
            Spacing::AtLeast(v) => (2u8, v.to_bits()).hash(&mut h),
        }
        for t in &self.tabs {
            (t.pos.to_bits(), t.kind, t.leader).hash(&mut h);
        }
        self.label.as_ref().map(|l| (&l.text, l.style)).hash(&mut h);
        for f in self.drawings.iter().chain(&self.on_paper) {
            (f.at, f.top.to_bits(), f.bottom.to_bits(), f.left.to_bits(), f.right.to_bits(), f.from_line).hash(&mut h);
            for b in f.outline.iter().flat_map(|o| o.iter()) {
                [b.x.0, b.x.1, b.y.0, b.y.1].map(f64::to_bits).hash(&mut h);
            }
        }
        (self.on_paper.len(), self.mark, self.line_gap, self.rtl, self.nowrap, self.grid.map(f64::to_bits)).hash(&mut h);
        (self.beside.map(|(n, w)| (n, w.to_bits())), self.floats).hash(&mut h);
        for g in &self.around {
            ([g.x.0, g.x.1, g.y.0, g.y.1].map(f64::to_bits), g.table, g.at, g.after).hash(&mut h);
        }
        for (i, at, page) in &self.stays {
            (i, at.to_bits(), page.to_bits()).hash(&mut h);
        }
        for (y, w, at, x) in &self.columns {
            (y.to_bits(), w.to_bits(), at, x.to_bits()).hash(&mut h);
        }
        let (above, below) = self.frame_room();
        (above.to_bits(), below.to_bits()).hash(&mut h);
        for r in &self.rubies {
            (r.inline, &r.text, r.style, r.raise.to_bits(), r.align).hash(&mut h);
        }
        h.finish()
    }
}

/// How a line ends.
#[derive(Copy, Clone, Debug, PartialEq, Eq)]
pub enum LineEnd {
    /// The text ran on past the width.
    Wrap,
    /// A line break.
    Break,
    PageBreak,
    ColumnBreak,
    /// The end of the paragraph.
    Para,
}

#[derive(Clone, Debug, PartialEq)]
pub enum FragKind {
    Text(StyleId),
    /// With the character that fills it, if one does.
    Tab(StyleId, Option<char>),
    Object {
        inline: u32,
        height: f64,
        depth: f64,
    },
    Atomic {
        text: String,
        style: StyleId,
        inline: u32,
    },
    Label {
        text: String,
        style: StyleId,
    },
}

/// A piece of a line: a stretch of text in one style, a tab, a picture, a label.
#[derive(Clone, Debug, PartialEq)]
pub struct Frag {
    pub x: f64,
    pub width: f64,
    pub start: u32,
    pub end: u32,
    pub kind: FragKind,
    /// Extra space after each space character, from justifying the line.
    pub space: f64,
    /// Runs right to left: its text starts at `x + width`. Set for text at an odd bidi
    /// level, and for tabs and labels in a right-to-left paragraph.
    pub rtl: bool,
}

impl Frag {
    /// The x where the frag's first character starts.
    pub fn start_x(&self) -> f64 {
        if self.rtl {
            self.x + self.width
        } else {
            self.x
        }
    }

    /// The x where the frag's last character ends.
    pub fn end_x(&self) -> f64 {
        if self.rtl {
            self.x
        } else {
            self.x + self.width
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Line {
    /// From the top of the paragraph (space before isn't counted). Below the line before, or
    /// further down when it moved past what was in its way.
    pub top: f64,
    /// Its top, or above it where it moved down past a table: the two go on the same page.
    pub page_from: f64,
    /// Where it could start if its own page or column had nothing in its way.
    pub from: f64,
    pub height: f64,
    /// From the line's top.
    pub baseline: f64,
    pub start: u32,
    pub end: u32,
    /// Where the line's text stops: before the break that ends it, if one does. A break inside an
    /// object drawn over several lines takes up no text, so this can be `end`.
    pub text_end: u32,
    pub frags: Vec<Frag>,
    pub ends: LineEnd,
    /// Caret x when the line has no text, after indents, a list label and alignment.
    pub origin: f64,
    /// Frags are in text order. With mixed directions their x order differs; this says so.
    pub bidi: bool,
    /// Where the line goes on past something in its way: the first frag on each further side.
    pub splits: Vec<usize>,
    /// The part of the line its content fills, as (top, bottom) from the line's top, where that
    /// isn't all of it: with a picture as the tallest thing on it, line spacing scales the
    /// picture's height too, which leaves a gap above it, and a paragraph's borders take room in
    /// its first and last lines. The caret and selection leave the rest out.
    pub filled: Option<(f64, f64)>,
}

impl Line {
    /// What comes after it goes on another page or in another column.
    fn breaks(&self) -> bool {
        matches!(self.ends, LineEnd::PageBreak | LineEnd::ColumnBreak)
    }

    /// The caret's and selection's extent on this line: (top from the line's top, height).
    pub fn bar(&self) -> (f64, f64) {
        match self.filled {
            Some((top, bottom)) => (top, bottom - top),
            None => (0.0, self.height),
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct ParaLayout {
    pub width: f64,
    pub lines: Vec<Line>,
    pub space_before: f64,
    pub space_after: f64,
    /// The lines' height, without the space before and after.
    pub height: f64,
    /// The tops of the lines floats are placed from, by the float's index, for those that aren't
    /// placed from the paragraph's top: the lines as they were before text moved out of their way.
    pub anchor_lines: Vec<(usize, f64)>,
    /// And where each of those counts from for the page it goes on.
    pub(crate) page_tops: Vec<f64>,
}

/// What laying out needs: the host's measurer, the engine's cache in front of it, and the styles.
pub struct Ctx<'a> {
    pub host: &'a mut dyn Measurer,
    pub measure: &'a mut Measure,
    pub styles: &'a mut Styles,
}

impl Ctx<'_> {
    pub fn width(&mut self, style: StyleId, text: &str) -> f64 {
        let s = self.styles.get(style);
        let font = self.styles.font(style);
        let spacing = if s.letter_spacing != 0.0 { s.letter_spacing * text.chars().count() as f64 } else { 0.0 };
        let scale = s.scale;
        spacing
            + scale
                * if s.caps || s.small_caps || s.symbols.is_some() {
                    let upper = s.transform(text).into_owned();
                    self.measure.width(self.host, font, &upper)
                } else {
                    self.measure.width(self.host, font, text)
                }
    }

    pub fn metrics(&mut self, style: StyleId) -> (Metrics, f64) {
        let s = self.styles.get(style);
        let shift = s.baseline_shift();
        let font = self.styles.font(style);
        let m = self.measure.metrics(self.host, font);
        if s.baseline.is_some() {
            // Raised or lowered text sits inside the line its full size would make.
            let scale = 1.0 / crate::style::SCRIPT_SCALE;
            let full = Metrics { ascent: m.ascent * scale, descent: m.descent * scale, gap: m.gap * scale };
            let lifted = Metrics { ascent: m.ascent + shift, descent: m.descent - shift, gap: m.gap };
            (Metrics { ascent: full.ascent.max(lifted.ascent), descent: full.descent.max(lifted.descent), gap: m.gap * scale }, shift)
        } else if shift != 0.0 {
            // Raised or lowered text makes room for itself, as in Word.
            (Metrics { ascent: m.ascent.max(m.ascent + shift), descent: m.descent.max(m.descent - shift), gap: m.gap }, shift)
        } else {
            (m, 0.0)
        }
    }

    /// Width of `text` from `start` within an item of this kind; for tabs and objects their laid
    /// out width counts as a whole.
    pub fn text_width(&mut self, style: StyleId, text: &str) -> f64 {
        self.width(style, text)
    }
}

/// A piece of text that can't be broken inside, with what follows it.
#[derive(Clone, Debug)]
struct Piece {
    start: u32,
    end: u32,
    /// Without trailing spaces.
    width: f64,
    /// Of trailing spaces, which may hang past the line's end.
    trailing: f64,
    kind: PieceKind,
    /// A line may break after this piece.
    break_after: bool,
}

#[derive(Clone, Debug)]
enum PieceKind {
    Text(StyleId),
    Tab(StyleId),
    Object { inline: u32, height: f64, depth: f64 },
    Atomic { text: String, style: StyleId, inline: u32 },
    End(LineEnd, Option<StyleId>),
    Hidden,
}

/// Lays `spec` out across `width` pixels.
pub fn layout(ctx: &mut Ctx, spec: &ParaSpec, width: f64) -> ParaLayout {
    let mut out = layout_in_place(ctx, spec, width);
    if spec.columns.iter().any(|c| c.3 != 0.0) {
        for l in &mut out.lines {
            let by = spec.columns.iter().rev().find(|c| c.0 <= l.top + 0.01).map_or(0.0, |c| c.3);
            l.origin += by;
            l.frags.iter_mut().for_each(|f| f.x += by);
        }
    }
    out
}

fn layout_in_place(ctx: &mut Ctx, spec: &ParaSpec, width: f64) -> ParaLayout {
    // Where it's placed from is known once there are lines: one after a page or column break in its
    // paragraph is placed from the top of what comes after the break.
    let bytes = spec.text.as_bytes();
    let broken =
        |f: &Float| bytes.iter().take(f.at as usize).any(|b| [crate::text::PAGE_BREAK, crate::text::COLUMN_BREAK].contains(&(*b as char)));
    // (Or from the top of a column, when none of the paragraph is before that.)
    let whole = spec.columns.iter().any(|c| c.2 == 0);
    let waits: Vec<bool> = spec.drawings.iter().map(|f| f.from_line || whole || broken(f)).collect();
    let mut gaps = spec.around.clone();
    // (One that reaches past the end of its column isn't in the way in the next, nor one that reaches up
    // over its start in the one before.)
    let clipped = |g: Gap, from: f64| {
        let next = spec.columns.partition_point(|c| c.0 <= from + 0.01);
        let start = next.checked_sub(1).map_or(f64::MIN, |k| spec.columns[k].0);
        let end = spec.columns.get(next).map_or(f64::MAX, |c| c.0);
        Gap { y: (g.y.0.max(start), g.y.1.clamp(start, end)), ..g }
    };
    let own = |f: &Float, after: u32, from: f64| f.gaps().map(|g| clipped(Gap { at: Some(f.at), after, ..g }, from)).collect::<Vec<_>>();
    for (f, _) in spec.drawings.iter().zip(&waits).filter(|(_, waits)| !**waits) {
        gaps.extend(own(f, 0, 0.0));
    }
    if !waits.contains(&true) {
        return lay_out(ctx, spec, width, &gaps);
    }
    // Where the lines the floats are anchored on are, before text moves out of their way. Text
    // above them doesn't, unless one reaches up over it, which then moves them down.
    let before = lay_out(ctx, spec, width, &gaps);
    let (mut anchor_lines, mut page_tops) = (Vec::new(), Vec::new());
    for (i, f) in spec.drawings.iter().enumerate().filter(|(i, _)| waits[*i]) {
        let on = before.float_line(i, f);
        let line = &before.lines[on];
        // (One placed from the paragraph, from where that starts on the page.)
        let top = if f.from_line { line.top + line.bar().0 } else { before.start_of(on) };
        // (Without what floats there, its line can end up above the column it goes on in.)
        let starts = if f.from_line { f.at } else { line.start };
        let start = spec.columns.iter().rev().find(|c| c.2 <= starts).map_or(f64::MIN, |c| c.0);
        let (mut top, mut page_top) = (top.max(start), if f.from_line { line.page_from.max(start) } else { top.max(start) });
        if let Some(&(_, at, page)) = spec.stays.iter().find(|s| s.0 == i) {
            (top, page_top) = (at, page);
        }
        anchor_lines.push((i, top));
        page_tops.push(page_top);
        let after = before.part_start(on).checked_sub(1).map_or(0, |k| before.lines[k].end);
        gaps.extend(own(&f.down(top), after, top));
    }
    ParaLayout { anchor_lines, page_tops, ..lay_out(ctx, spec, width, &gaps) }
}

impl ParaLayout {
    /// The line float `i` of the paragraph goes on a page with: the one it's placed from, or the first
    /// that moved down below where that one was, for a float that reaches up over the lines before.
    pub fn float_line(&self, i: usize, f: &Float) -> usize {
        let line = self.line_of(f.at, false);
        if f.from_line {
            let from = self.part_start(line);
            let placed = self.anchor_lines.iter().find(|l| l.0 == i);
            let moved = placed.and_then(|&(_, top)| self.lines[from..line].iter().position(|l| l.top > top - 0.01));
            return moved.map_or(line, |k| from + k);
        }
        // (Not one on another page or in another column.)
        self.part_start(line)
    }

    /// Moves line `i` and those after it down, with the drawings that go with them.
    pub(crate) fn move_lines(&mut self, spec: &ParaSpec, i: usize, by: f64) {
        for n in 0..self.anchor_lines.len() {
            let k = self.anchor_lines[n].0;
            if self.float_line(k, &spec.drawings[k]) >= i {
                self.anchor_lines[n].1 += by;
                self.page_tops[n] += by;
            }
        }
        for l in &mut self.lines[i..] {
            l.top += by;
            l.page_from += by;
            l.from += by;
        }
        self.height += by;
    }

    /// The first line after the last page or column break before `line`.
    fn part_start(&self, line: usize) -> usize {
        self.lines[..line].iter().rposition(Line::breaks).map_or(0, |k| k + 1)
    }

    /// Where line `i` counts from for the page it goes on: above its floats, when it has any, so
    /// they go on the page they were placed on, whichever one the text goes on.
    pub fn anchor_top(&self, spec: &ParaSpec, i: usize) -> f64 {
        let here = spec.drawings.iter().enumerate().filter(|(k, f)| self.float_line(*k, f) == i);
        let tops = here.map(|(k, _)| self.anchor_lines.iter().position(|l| l.0 == k).map_or(0.0, |n| self.page_tops[n]));
        tops.min_by(f64::total_cmp).unwrap_or(self.lines[i].page_from)
    }

    /// Where a drawing anchored on line `line` is placed from when it's placed from its paragraph: the
    /// top of that, or of what comes after the last page or column break before the line.
    pub fn placed_from(&self, line: usize) -> f64 {
        self.start_of(self.part_start(line))
    }

    /// Where line `i` could start with nothing in its way on its page: a paragraph's first at its top.
    fn start_of(&self, i: usize) -> f64 {
        if i == 0 {
            0.0
        } else {
            self.lines[i].from
        }
    }
}

impl ParaSpec {
    /// The floats where they go, with those placed from a line placed from where `lines`
    /// ([`ParaLayout::anchor_lines`]) has it.
    pub fn placed_floats<'a>(&'a self, lines: &'a [(usize, f64)]) -> impl Iterator<Item = Float> + 'a {
        self.drawings.iter().enumerate().map(move |(i, f)| match lines.iter().find(|l| l.0 == i) {
            Some(&(_, top)) => Float { from_line: false, ..f.down(top) },
            None => f.clone(),
        })
    }
}

/// How many lines of a paragraph can turn out too tall for the place they were given beside floats.
const MAX_TALLER: usize = 32;

/// [`layout`], clear of `gaps`, measured from the paragraph's top.
fn lay_out(ctx: &mut Ctx, spec: &ParaSpec, width: f64, gaps: &[Gap]) -> ParaLayout {
    // A line's height isn't known until what's on it is. One that reaches down into something it
    // was thought to end above is laid out again as tall as it was, and one whose picture is wider
    // than the room beside something, with room for that.
    let mut taller = Vec::new();
    loop {
        let (out, reaches) = lay_out_lines(ctx, spec, width, gaps, &taller);
        match reaches {
            Some(line) if taller.len() < MAX_TALLER => taller.push(line),
            _ => return out,
        }
    }
}

/// What a line needs that it wasn't given beside what's in its way.
#[derive(Copy, Clone)]
struct Need {
    line: usize,
    height: f64,
    /// From where it starts to the end of its last picture.
    width: f64,
}

/// Lays out the lines, with what the ones in `taller` need. Answers the first line that needs more.
fn lay_out_lines(ctx: &mut Ctx, spec: &ParaSpec, width: f64, gaps: &[Gap], taller: &[Need]) -> (ParaLayout, Option<Need>) {
    let pieces = pieces(ctx, spec);
    let levels = bidi_levels(&bidi_text(ctx, spec), spec.rtl);
    let mut b = Builder {
        ctx,
        spec,
        width,
        lines: Vec::new(),
        frags: Vec::new(),
        x: 0.0,
        line_start: 0,
        top: 0.0,
        pending_tabs: Vec::new(),
        levels,
        skipped: 0.0,
        page_from: 0.0,
        from: 0.0,
        room: (f64::NEG_INFINITY, f64::INFINITY),
        rooms: Vec::new(),
        room_at: 0,
        room_start: 0,
        done: Vec::new(),
        splits: Vec::new(),
        bidi: false,
        origin: 0.0,
        gaps,
        taller,
        cleared: (0.0, 0.0),
        picture: 0.0,
        narrow: None,
        reaches: None,
    };
    b.start_line(true);
    let mut i = 0;
    while i < pieces.len() {
        // The run of pieces up to the next break opportunity is a word: it moves to the next
        // line whole unless it doesn't fit on one by itself.
        let mut j = i;
        while !pieces[j].break_after && j + 1 < pieces.len() && !matches!(pieces[j + 1].kind, PieceKind::End(..) | PieceKind::Tab(_)) {
            j += 1;
        }
        if let PieceKind::End(end, style) = pieces[i].kind {
            b.finish_line(pieces[i].start, pieces[i].end, end, style);
            if end != LineEnd::Para {
                b.start_line(false);
            }
            i += 1;
            continue;
        }
        if let PieceKind::Tab(style) = pieces[i].kind {
            b.place_tab(&pieces[i], style);
            i += 1;
            continue;
        }
        let word = &pieces[i..=j];
        // Spaces at the word's end hang past the line, even when a change of format splits them
        // into pieces of their own.
        let mut word_width = 0.0;
        let mut spaces = 0.0;
        for p in word {
            if p.width > 0.0 {
                word_width += spaces + p.width;
                spaces = 0.0;
            }
            spaces += p.trailing;
        }
        // What follows a tab goes up to its stop, which can be past the right indent.
        let limit = b.pending_tabs.last().map_or(0.0, |(_, stop, _)| *stop).max(b.right());
        // Nothing to show (a bookmark, spaces) never wraps: it stays with the line it ends,
        // even when that line's trailing spaces hang past the edge.
        if word_width > 0.0 && b.x + word_width > limit + 0.01 {
            b.wrap_word(word[0].start, word_width);
        }
        if b.x + word_width > b.right() + 0.01 && !b.has_content() {
            // Longer than a whole line: break it between characters.
            for p in word {
                b.place_split(p);
            }
        } else {
            for p in word {
                b.place(p);
            }
        }
        i = j + 1;
    }
    let (above, below) = spec.frame_room();
    if above + below > 0.0 {
        make_room(&mut b.lines, above, below);
    }
    let height = b.lines.last().map(|l| l.top + l.height).unwrap_or(0.0);
    let reaches = b.reaches;
    let out = ParaLayout {
        width,
        lines: b.lines,
        space_before: spec.space_before,
        space_after: spec.space_after,
        height,
        anchor_lines: Vec::new(),
        page_tops: Vec::new(),
    };
    (out, reaches)
}

/// Makes the first line taller by `above` and the last by `below`, for the paragraph's borders. As
/// part of a line, a border stays with its text where the paragraph is cut across pages.
fn make_room(lines: &mut [Line], above: f64, below: f64) {
    let last = lines.len().saturating_sub(1);
    for (i, l) in lines.iter_mut().enumerate() {
        let (top, bottom) = l.filled.unwrap_or((0.0, l.height));
        if i == 0 {
            l.filled = Some((top + above, bottom + above));
            l.baseline += above;
            l.height += above;
        } else {
            l.top += above;
            l.page_from += above;
            l.from += above;
        }
        if i == last {
            l.filled = l.filled.or(Some((top, bottom)));
            l.height += below;
        }
    }
}

/// True when `text` contains only ASCII letters, digits and spaces, where UAX #14 break
/// opportunities fall strictly after runs of spaces (and at the end of the text).
#[inline]
fn is_simple_ascii_words(text: &str) -> bool {
    text.bytes().all(|b| b.is_ascii_alphanumeric() || b == b' ')
}

fn pieces(ctx: &mut Ctx, spec: &ParaSpec) -> Vec<Piece> {
    let text = spec.text.as_str();
    let mut space_cache: Option<(StyleId, f64)> = None;
    let mut space_width = |ctx: &mut Ctx, style: StyleId| -> f64 {
        if let Some((cached_style, w)) = space_cache {
            if cached_style == style {
                return w;
            }
        }
        let w = ctx.width(style, " ");
        space_cache = Some((style, w));
        w
    };

    // Fast path for the common single-run paragraph (plain text covering the whole paragraph):
    // streams word breaks directly without allocating an intermediate `Vec<u32>`.
    if let [item] = spec.items.as_slice() {
        if let ItemKind::Text(style) = item.kind {
            if item.start == 0 && item.end as usize == text.len() {
                let mut out = Vec::with_capacity((text.len() / 5).max(4) + 1);
                let mut start = 0usize;
                if is_simple_ascii_words(text) {
                    let b = text.as_bytes();
                    let len = b.len();
                    while start < len {
                        let mut p = start;
                        while p < len && b[p] != b' ' {
                            p += 1;
                        }
                        let body_end = p;
                        while p < len && b[p] == b' ' {
                            p += 1;
                        }
                        let spaces = p - body_end;
                        let width = if body_end > start { ctx.width(style, &text[start..body_end]) } else { 0.0 };
                        let trailing = if spaces > 0 { space_width(ctx, style) * spaces as f64 } else { 0.0 };
                        out.push(Piece {
                            start: start as u32,
                            end: p as u32,
                            width,
                            trailing,
                            kind: PieceKind::Text(style),
                            break_after: true,
                        });
                        start = p;
                    }
                } else {
                    for (cut, opp) in linebreaks(text) {
                        if opp != BreakOpportunity::Allowed && opp != BreakOpportunity::Mandatory {
                            continue;
                        }
                        if cut <= start {
                            continue;
                        }
                        let seg = &text[start..cut];
                        let body = seg.trim_end_matches(' ');
                        let spaces = seg.len() - body.len();
                        let width = ctx.width(style, body);
                        let trailing = if spaces > 0 { space_width(ctx, style) * spaces as f64 } else { 0.0 };
                        out.push(Piece {
                            start: start as u32,
                            end: cut as u32,
                            width,
                            trailing,
                            kind: PieceKind::Text(style),
                            break_after: true,
                        });
                        start = cut;
                    }
                    if text.len() > start {
                        let seg = &text[start..];
                        let body = seg.trim_end_matches(' ');
                        let spaces = seg.len() - body.len();
                        let width = ctx.width(style, body);
                        let trailing = if spaces > 0 { space_width(ctx, style) * spaces as f64 } else { 0.0 };
                        out.push(Piece {
                            start: start as u32,
                            end: text.len() as u32,
                            width,
                            trailing,
                            kind: PieceKind::Text(style),
                            break_after: false,
                        });
                    }
                }
                let end = text.len() as u32;
                out.push(Piece {
                    start: end,
                    end,
                    width: 0.0,
                    trailing: 0.0,
                    kind: PieceKind::End(LineEnd::Para, None),
                    break_after: true,
                });
                return out;
            }
        }
    }

    let breaks: Vec<u32> = linebreaks(text)
        .filter(|(_, o)| *o == BreakOpportunity::Allowed || *o == BreakOpportunity::Mandatory)
        .map(|(i, _)| i as u32)
        .collect();
    let can_break = |at: u32| breaks.binary_search(&at).is_ok();
    let mut out = Vec::with_capacity(spec.items.len() * 4);
    for (i, item) in spec.items.iter().enumerate() {
        match &item.kind {
            ItemKind::Text(style) => {
                let lo = breaks.partition_point(|&b| b <= item.start);
                let mut start = item.start;
                let mut idx = lo;
                while idx < breaks.len() && breaks[idx] < item.end {
                    let cut = breaks[idx];
                    idx += 1;
                    if cut <= start {
                        continue;
                    }
                    let seg = &text[start as usize..cut as usize];
                    let body = seg.trim_end_matches(' ');
                    let spaces = seg.len() - body.len();
                    let width = ctx.width(*style, body);
                    let trailing = if spaces > 0 { space_width(ctx, *style) * spaces as f64 } else { 0.0 };
                    out.push(Piece { start, end: cut, width, trailing, kind: PieceKind::Text(*style), break_after: true });
                    start = cut;
                }
                if item.end > start {
                    let cut = item.end;
                    let seg = &text[start as usize..cut as usize];
                    let body = seg.trim_end_matches(' ');
                    let spaces = seg.len() - body.len();
                    let width = ctx.width(*style, body);
                    let trailing = if spaces > 0 { space_width(ctx, *style) * spaces as f64 } else { 0.0 };
                    let break_after = breaks.get(idx) == Some(&cut);
                    out.push(Piece { start, end: cut, width, trailing, kind: PieceKind::Text(*style), break_after });
                }
            }
            ItemKind::Tab(style) => out.push(Piece {
                start: item.start,
                end: item.end,
                width: 0.0,
                trailing: 0.0,
                kind: PieceKind::Tab(*style),
                break_after: true,
            }),
            ItemKind::Break(style) => out.push(Piece {
                start: item.start,
                end: item.end,
                width: 0.0,
                trailing: 0.0,
                kind: PieceKind::End(LineEnd::Break, Some(*style)),
                break_after: true,
            }),
            ItemKind::PageBreak | ItemKind::ColumnBreak => {
                let end = if item.kind == ItemKind::PageBreak { LineEnd::PageBreak } else { LineEnd::ColumnBreak };
                out.push(Piece {
                    start: item.start,
                    end: item.end,
                    width: 0.0,
                    trailing: 0.0,
                    kind: PieceKind::End(end, None),
                    break_after: true,
                })
            }
            ItemKind::Object { width, height, depth, inline } => out.push(Piece {
                start: item.start,
                end: item.end,
                width: *width,
                trailing: 0.0,
                kind: PieceKind::Object { inline: *inline, height: *height, depth: *depth },
                break_after: true,
            }),
            ItemKind::Atomic { text: shown, style, inline } => {
                let body = shown.trim_end_matches(' ');
                let spaces = shown.len() - body.len();
                let break_after = match spec.items.get(i + 1).map(|next| &next.kind) {
                    // Between two parts of one object, the words decide.
                    Some(ItemKind::Atomic { text: next, .. }) if item.start == item.end => {
                        let pair: String = shown.chars().next_back().into_iter().chain(next.chars().next()).collect();
                        break_offsets(&pair).first().is_some_and(|&b| b < pair.len())
                    }
                    _ => can_break(item.end),
                };
                // One wider than the text under it takes its own width.
                let over = spec.rubies.iter().find(|r| r.inline == *inline && item.end > item.start);
                let guide = over.map_or(0.0, |r| ctx.width(r.style, &r.text));
                out.push(Piece {
                    start: item.start,
                    end: item.end,
                    width: ctx.width(*style, body).max(guide),
                    trailing: if spaces > 0 { space_width(ctx, *style) * spaces as f64 } else { 0.0 },
                    kind: PieceKind::Atomic { text: shown.clone(), style: *style, inline: *inline },
                    break_after,
                })
            }
            ItemKind::Hidden => out.push(Piece {
                start: item.start,
                end: item.end,
                width: 0.0,
                trailing: 0.0,
                kind: PieceKind::Hidden,
                break_after: can_break(item.end),
            }),
        }
    }
    let end = text.len() as u32;
    // A page break at the paragraph's end keeps the paragraph mark (and bookmarks after it) on its
    // line, as Word does, so the next paragraph starts at the top of the page.
    let shown = out.iter().rposition(|p| !matches!(p.kind, PieceKind::Hidden));
    if let Some(i) = shown.filter(|&i| matches!(out[i].kind, PieceKind::End(LineEnd::PageBreak, _))) {
        out.truncate(i + 1);
        out[i].end = end;
        return out;
    }
    out.push(Piece { start: end, end, width: 0.0, trailing: 0.0, kind: PieceKind::End(LineEnd::Para, None), break_after: true });
    out
}

/// Where a line may break in `text`, its end included.
pub fn break_offsets(text: &str) -> Vec<usize> {
    linebreaks(text).map(|(i, _)| i).collect()
}

struct Builder<'a, 'b, 'c> {
    ctx: &'a mut Ctx<'b>,
    spec: &'c ParaSpec,
    width: f64,
    lines: Vec<Line>,
    frags: Vec<Frag>,
    x: f64,
    line_start: u32,
    top: f64,
    /// Center, right and decimal tabs on this line: (frag index, stop, kind).
    pending_tabs: Vec<(usize, f64, TabKind)>,
    /// Each byte's bidi embedding level, when the paragraph has any right-to-left text or
    /// direction (`None` for plain left-to-right text, which needs no reordering).
    levels: Option<Vec<u8>>,
    /// How far this line moved down to clear what's in its way, and the stretch it has beside that,
    /// from the start edge: no limit when nothing is, as an indent can reach past the column.
    skipped: f64,
    room: (f64, f64),
    /// Every such stretch from the start edge on, with something in the way between each two, which
    /// one the line has got to, and where in the text that starts.
    rooms: Vec<(f64, f64)>,
    room_at: usize,
    room_start: u32,
    /// The frags in the stretches before it, and where each of those but the first starts.
    done: Vec<Frag>,
    splits: Vec<usize>,
    /// See [`Line`]'s fields.
    bidi: bool,
    origin: f64,
    /// See [`Line::page_from`].
    page_from: f64,
    /// See [`Line::from`].
    from: f64,
    /// All that's in the paragraph's way.
    gaps: &'a [Gap],
    /// See [`lay_out_lines`].
    taller: &'a [Need],
    /// How tall a line, and how wide a picture, has a clear place here.
    cleared: (f64, f64),
    /// From where the stretch the line has got to starts to the end of its last picture there.
    picture: f64,
    /// How wide a picture is that's wider than the room it has.
    narrow: Option<f64>,
    reaches: Option<Need>,
}

/// The text as Word orders it. In a right-to-left run Word takes two numbers joined by a slash or a
/// hyphen as two, the first on the right, where the bidi algorithm keeps them as one: resolution
/// 78/265 shows as 265/78 in Arabic, and 2024-2025 as 2025-2024. Swapping the mark for one of the
/// same length that doesn't join numbers has that effect. Longer ones (dates, phone numbers) stay:
/// no file from Word showed what it does with those.
fn bidi_text<'a>(ctx: &Ctx, spec: &'a ParaSpec) -> std::borrow::Cow<'a, str> {
    let mut out = std::borrow::Cow::Borrowed(spec.text.as_str());
    if !spec.rtl {
        return out;
    }
    let in_run = |at: usize| {
        let i = spec.items.partition_point(|i| i.end as usize <= at);
        spec.items.get(i).is_some_and(|i| matches!(i.kind, ItemKind::Text(s) if ctx.styles.get(s).rtl))
    };
    let mut at = 0;
    for token in spec.text.split_inclusive(|c: char| !(c.is_ascii_alphanumeric() || matches!(c, '/' | '-' | '.' | ',' | ':'))) {
        let pair = token.trim_end_matches(|c: char| !c.is_ascii_digit());
        if let Some((a, b)) = pair.split_once(['/', '-']) {
            let number = |s: &str| !s.is_empty() && s.bytes().all(|b| b.is_ascii_digit());
            let mark = at + a.len();
            if number(a) && number(b) && in_run(mark) {
                out.to_mut().replace_range(mark..=mark, "*");
            }
        }
        at += token.len();
    }
    out
}

/// The paragraph's bidi embedding levels by byte, or `None` when it's left to right with
/// nothing right to left in it.
fn bidi_levels(text: &str, rtl: bool) -> Option<Vec<u8>> {
    if !rtl && text.is_ascii() {
        return None;
    }
    if !rtl
        && !text.chars().any(|c| {
            matches!(bidi_class(c), BidiClass::R | BidiClass::AL | BidiClass::AN | BidiClass::RLE | BidiClass::RLO | BidiClass::RLI)
        })
    {
        return None;
    }
    let base = if rtl { Level::rtl() } else { Level::ltr() };
    let info = BidiInfo::new(text, Some(base));
    Some(info.levels.iter().map(|l| l.number()).collect())
}

/// Whether the first letter in `s` that has a direction is right to left (`None` with none).
pub fn first_strong_rtl(s: &str) -> Option<bool> {
    s.chars().find_map(|c| match bidi_class(c) {
        BidiClass::L => Some(false),
        BidiClass::R | BidiClass::AL => Some(true),
        _ => None,
    })
}

/// The order to show `levels`' runs in, left to right (rule L2 of the bidi algorithm).
fn visual_order(levels: &[u8]) -> Vec<usize> {
    let mut order: Vec<usize> = (0..levels.len()).collect();
    let (Some(&max), Some(&min)) = (levels.iter().max(), levels.iter().min()) else { return order };
    let lowest_odd = min | 1;
    let mut level = max;
    while level >= lowest_odd {
        let mut i = 0;
        while i < order.len() {
            if levels[order[i]] >= level {
                let mut j = i;
                while j < order.len() && levels[order[j]] >= level {
                    j += 1;
                }
                order[i..j].reverse();
                i = j;
            } else {
                i += 1;
            }
        }
        level -= 1;
    }
    order
}

impl Builder<'_, '_, '_> {
    fn left(&self, first: bool) -> f64 {
        if self.room_at > 0 {
            return self.spec.indent_start.max(self.room.0);
        }
        let beside = self.spec.beside.filter(|(n, _)| self.lines.len() < *n as usize).map_or(0.0, |(_, w)| w);
        let more = if first { self.spec.first_line } else { 0.0 };
        // An indent counts from what's in the way when that reaches further. What hangs (a list
        // number) doesn't go back over it.
        (self.spec.indent_start + more.min(0.0)).max(self.room.0) + more.max(0.0) + beside
    }

    fn right(&self) -> f64 {
        if self.spec.nowrap {
            return f64::INFINITY;
        }
        self.edge().max(self.x.min(self.width))
    }

    /// Where this line's text ends: the end indent, or what's in its way before it.
    fn edge(&self) -> f64 {
        (self.width - self.spec.indent_end).min(self.room.1)
    }

    /// Where a gap is from the start edge, the right one in a right-to-left paragraph.
    fn across(&self, g: &Gap) -> (f64, f64) {
        if self.spec.rtl {
            (self.width - g.x.1, self.width - g.x.0)
        } else {
            g.x
        }
    }

    /// Finds the line about to start a place clear of what's in its way: every stretch beside it with
    /// room for text, or below it.
    fn clear_gaps(&mut self, first: bool) {
        (self.skipped, self.room, self.page_from) = (0.0, (f64::NEG_INFINITY, f64::INFINITY), self.top);
        (self.from, self.room_at, self.room_start) = (self.top, 0, self.line_start);
        self.rooms.clear();
        if self.gaps.is_empty() {
            return;
        }
        let (m, _) = self.ctx.metrics(self.spec.mark);
        let line = self.lines.len();
        let needs = self.taller.iter().filter(|n| n.line == line);
        let (height, wide) = needs.fold((m.ascent + m.descent, 0.0), |(h, w), n| (n.height.max(h), n.width.max(w)));
        self.cleared = (height, wide);
        // (`left` adds a first line's indent and a drop cap's room after what's in the way.)
        let start = self.spec.indent_start + if first { self.spec.first_line.min(0.0) } else { 0.0 };
        let mut end = self.width - self.spec.indent_end;
        let more = self.left(first) - start;
        let (mut y, mut column) = (self.top, self.top);
        if self.lines.last().is_some_and(Line::breaks) {
            // What's anchored before the break isn't on the page or in the column after it.
            let before = |g: &&Gap| !g.table && g.at.is_none_or(|at| at < self.line_start);
            y = self.gaps.iter().filter(before).map(|g| g.y.1).fold(y, f64::max);
            (self.page_from, self.from) = (y, y);
        }
        loop {
            self.skipped = y - self.top;
            let in_way = |g: &&Gap| g.after <= self.line_start && g.y.0 < y + height - 0.01 && g.y.1 > y + 0.01;
            let gaps = self.gaps.iter().filter(in_way);
            let mut beside: Vec<((f64, f64), &Gap)> = gaps.map(|g| (self.across(g), g)).filter(|(x, _)| x.0 < end && x.1 > start).collect();
            sort_by(&mut beside, |a, b| a.0 .0.total_cmp(&b.0 .0));
            let Some(&(_, next)) = beside.iter().min_by(|a, b| a.1.y.1.total_cmp(&b.1.y.1)) else { return };
            // (An indent and a drop cap take their room from the first.)
            let most = end - start - more;
            let mut rooms: Vec<(f64, f64)> = Vec::new();
            let mut from = start;
            for (left, right) in beside.iter().map(|b| b.0).chain([(end, end)]) {
                let taken = if rooms.is_empty() { more } else { 0.0 };
                if left - from - taken >= LEAST_BESIDE.min(most) - 0.01 {
                    rooms.push((from, left));
                }
                from = from.max(right);
            }
            let fits = |(k, r): (usize, &(f64, f64))| r.1 - r.0 - if k == 0 { more } else { 0.0 } >= wide.min(most) - 0.01;
            if rooms.iter().enumerate().any(fits) {
                self.room = rooms[0];
                self.rooms = rooms;
                return;
            }
            if !next.table && self.page_from == y {
                self.page_from = next.y.1;
            }
            y = next.y.1;
            // In the next column, it starts over at the top of that.
            if let Some(c) = self.spec.columns.iter().rev().find(|c| c.0 > column + 0.01 && c.0 <= y + 0.01) {
                (column, self.page_from, self.from, self.width) = (c.0, c.0, c.0, c.1);
                end = self.width - self.spec.indent_end;
            }
        }
    }

    /// Goes on past what's in the line's way, or on the next line, from `at` in the text.
    fn wrap(&mut self, at: u32) {
        if self.room_at + 1 < self.rooms.len() {
            self.finish_room(at, LineEnd::Wrap);
            self.splits.push(self.done.len());
            self.room_at += 1;
            (self.room, self.room_start, self.picture) = (self.rooms[self.room_at], at, 0.0);
            self.x = self.left(false);
        } else {
            self.finish_line(at, at, LineEnd::Wrap, None);
            self.start_line(false);
        }
    }

    /// Finds a word `width` wide that starts at `at` a place, when it doesn't fit where the line has
    /// got to: the next stretch or line it fits in, or a line of its own to be broken on.
    fn wrap_word(&mut self, at: u32, width: f64) {
        let fits = |b: &Self| b.x + width <= b.right() + 0.01;
        while !fits(self) {
            let further = self.rooms.iter().skip(self.room_at + 1);
            let further = further.map(|r| r.1 - r.0.max(self.spec.indent_start)).any(|w| w >= width - 0.01);
            if further || self.has_content() {
                self.wrap(at);
            } else if self.done.is_empty() {
                return;
            } else {
                // None of the line's other stretches has room either.
                self.room_at = self.rooms.len() - 1;
                self.wrap(at);
            }
        }
    }

    /// Whether there's something in the stretch the line has got to.
    fn has_content(&self) -> bool {
        self.frags.iter().any(|f| !matches!(f.kind, FragKind::Label { .. }))
    }

    fn start_line(&mut self, first: bool) {
        self.frags.clear();
        self.pending_tabs.clear();
        if let Some(c) = self.spec.columns.iter().rev().find(|c| c.0 <= self.top + 0.01) {
            self.width = c.1;
        }
        self.clear_gaps(first);
        (self.picture, self.narrow) = (0.0, None);
        self.x = self.left(first);
        if first {
            if let Some(label) = &self.spec.label {
                // The label hangs at the first line's indent; the text starts at the next stop after
                // it, the paragraph's indent or a tab stop (Word's tab after the number).
                let w = self.ctx.width(label.style, &label.text);
                let at = self.x;
                self.frags.push(Frag {
                    x: at,
                    width: w,
                    start: 0,
                    end: 0,
                    kind: FragKind::Label { text: label.text.clone(), style: label.style },
                    space: 0.0,
                    rtl: false,
                });
                self.x = self.next_stop(at + w).pos;
            }
            if let (Some(label), Some(_)) = (self.frags.first(), self.spec.line_em) {
                // PowerPoint has no tab after a label: text follows one that's wider than its indent.
                self.x = (label.x + label.width).max(self.spec.indent_start);
            }
        }
    }

    /// The next tab stop after `x`: a set stop, or the next default one.
    fn next_stop(&self, x: f64) -> Tab {
        let set = self.spec.tabs.iter().find(|t| t.pos > x + 0.5).copied();
        // A hanging indent is a stop too: text after a number lines up with the lines below.
        let indent = self.spec.indent_start;
        if x < indent - 0.5 && set.is_none_or(|t| t.pos > indent) {
            return Tab { pos: indent, kind: TabKind::Left, leader: None };
        }
        if let Some(t) = set {
            return t;
        }
        let step = if self.spec.default_tab > 1.0 { self.spec.default_tab } else { 48.0 };
        Tab { pos: ((x + 0.5) / step).floor() * step + step, kind: TabKind::Left, leader: None }
    }

    fn place(&mut self, p: &Piece) {
        let (kind, width) = match &p.kind {
            PieceKind::Text(s) => (FragKind::Text(*s), p.width + p.trailing),
            PieceKind::Object { inline, height, depth } => (FragKind::Object { inline: *inline, height: *height, depth: *depth }, p.width),
            PieceKind::Atomic { text, style, inline } => {
                (FragKind::Atomic { text: text.clone(), style: *style, inline: *inline }, p.width + p.trailing)
            }
            PieceKind::Hidden => return,
            PieceKind::Tab(_) | PieceKind::End(..) => unreachable!(),
        };
        // Text in the same style as the last fragment joins it.
        if let (FragKind::Text(s), Some(last)) = (&kind, self.frags.last_mut()) {
            if last.kind == FragKind::Text(*s) && last.end == p.start {
                last.end = p.end;
                last.width += width;
                self.x += width;
                return;
            }
        }
        if matches!(kind, FragKind::Object { .. }) {
            self.picture = self.picture.max(self.x + width - self.left(self.lines.is_empty()));
        }
        self.frags.push(Frag { x: self.x, width, start: p.start, end: p.end, kind, space: 0.0, rtl: false });
        self.x += width;
    }

    /// Places a piece too long for a line. ASCII pieces (URLs, identifiers, hashes) use exponential
    /// and binary search over character boundaries so long tokens examine O(N log L) bytes total;
    /// non-ASCII text keeps sequential splitting so shaped scripts whose prefix widths can shrink
    /// (e.g. Arabic ligatures) preserve exact break points.
    fn place_split(&mut self, p: &Piece) {
        let PieceKind::Text(style) = p.kind else {
            if self.x + p.width > self.right() && self.has_content() {
                self.wrap(p.start);
            }
            return self.place(p);
        };
        let text = &self.spec.text[p.start as usize..p.end as usize];
        let mut seg_start = p.start;
        if text.is_ascii() && self.ctx.host.monotonic_ascii() {
            let len = text.len();
            let mut lo_idx = 0usize;
            while lo_idx < len {
                seg_start = p.start + lo_idx as u32;
                let avail = self.right() + 0.01 - self.x;
                // Exponential (galloping) search from `lo_idx` to bracket the wrap point in O(log L)
                // without hashing the entire remaining suffix on every line.
                let mut step = 1usize;
                let mut fit_hi = lo_idx;
                let mut fit_w: Option<f64> = None;
                let mut over_hi = len;
                loop {
                    let probe = (lo_idx + step).min(len);
                    let cand = &self.spec.text[seg_start as usize..p.start as usize + probe];
                    let w = self.ctx.width(style, cand);
                    if w <= avail {
                        fit_hi = probe;
                        fit_w = Some(w);
                        if probe == len {
                            break;
                        }
                        step *= 2;
                    } else {
                        over_hi = probe;
                        break;
                    }
                }
                if fit_hi == len {
                    break;
                }
                if fit_hi == lo_idx {
                    if self.has_content() {
                        self.wrap(seg_start);
                        continue;
                    }
                    if lo_idx + 1 == len {
                        // Only one character left on a fresh line: keep it without a trailing blank wrap.
                        break;
                    }
                    // A fresh line always takes at least one character.
                    let at = seg_start + 1;
                    let dw = self.ctx.width(style, &self.spec.text[seg_start as usize..at as usize]);
                    self.place(&Piece {
                        start: seg_start,
                        end: at,
                        width: dw,
                        trailing: 0.0,
                        kind: PieceKind::Text(style),
                        break_after: false,
                    });
                    self.wrap(at);
                    lo_idx += 1;
                    continue;
                }
                // Binary search within `(fit_hi, over_hi)` for the largest prefix that fits.
                let mut lo = fit_hi;
                let mut hi = over_hi - 1;
                while lo < hi {
                    let mid = lo + (hi - lo).div_ceil(2);
                    let cand = &self.spec.text[seg_start as usize..p.start as usize + mid];
                    let w = self.ctx.width(style, cand);
                    if w <= avail {
                        lo = mid;
                        fit_w = Some(w);
                    } else {
                        hi = mid - 1;
                    }
                }
                let at = p.start + lo as u32;
                let dw = fit_w.unwrap_or_else(|| self.ctx.width(style, &self.spec.text[seg_start as usize..at as usize]));
                self.place(&Piece {
                    start: seg_start,
                    end: at,
                    width: dw,
                    trailing: 0.0,
                    kind: PieceKind::Text(style),
                    break_after: false,
                });
                self.wrap(at);
                lo_idx = lo;
            }
            seg_start = p.start + lo_idx as u32;
        } else {
            let mut iter = text.char_indices().peekable();
            while let Some((i, _)) = iter.next() {
                let next = iter.peek().map(|(n, _)| *n).unwrap_or(text.len());
                let upto = &self.spec.text[seg_start as usize..p.start as usize + next];
                let w = self.ctx.width(style, upto);
                // A line takes at least one character; one already holding the start of the word
                // (from a run before this one) may take none of this run's.
                let at = p.start + i as u32;
                if self.x + w > self.right() + 0.01 && (at > seg_start || self.has_content()) {
                    if at > seg_start {
                        let done = &self.spec.text[seg_start as usize..at as usize];
                        let dw = self.ctx.width(style, done);
                        self.place(&Piece {
                            start: seg_start,
                            end: at,
                            width: dw,
                            trailing: 0.0,
                            kind: PieceKind::Text(style),
                            break_after: false,
                        });
                    }
                    self.wrap(at);
                    seg_start = at;
                }
            }
        }
        let rest = &self.spec.text[seg_start as usize..p.end as usize];
        let body = rest.trim_end_matches(' ');
        let w = self.ctx.width(style, body);
        let trailing = if rest.len() > body.len() { self.ctx.width(style, " ") * (rest.len() - body.len()) as f64 } else { 0.0 };
        self.place(&Piece { start: seg_start, end: p.end, width: w, trailing, kind: PieceKind::Text(style), break_after: p.break_after });
    }

    fn place_tab(&mut self, p: &Piece, style: StyleId) {
        // Text after a center or right tab moves back from its stop, so the next stop counts from
        // where that text really ends.
        self.resolve_tabs();
        let Tab { pos: mut stop, kind, leader } = self.next_stop(self.x);
        // A stop that's set can be past the right indent, up to the margin: a contents entry's page
        // number, with the text kept clear of the numbers.
        let set = self.spec.tabs.iter().any(|t| t.pos == stop) && self.room.1 >= self.width - self.spec.indent_end;
        let edge = if set { self.right().max(self.width) } else { self.right() };
        // A right tab set past the margin goes to the margin, as in Word.
        if set && kind == TabKind::Right && self.x < edge - 0.5 {
            stop = stop.min(edge);
        }
        if stop > edge + 0.5 && self.has_content() {
            // No stop left on the line: the tab moves to the next line, like a word.
            self.wrap(p.start);
            return self.place_tab(p, style);
        }
        let width = if kind == TabKind::Left { (stop - self.x).max(0.0) } else { 0.0 };
        if kind != TabKind::Left {
            self.pending_tabs.push((self.frags.len(), stop, kind));
        }
        self.frags.push(Frag { x: self.x, width, start: p.start, end: p.end, kind: FragKind::Tab(style, leader), space: 0.0, rtl: false });
        self.x += width;
    }

    /// Sizes the center, right and decimal tabs waiting on the text after them.
    fn resolve_tabs(&mut self) {
        for (index, stop, kind) in std::mem::take(&mut self.pending_tabs) {
            let after: f64 = self.frags[index + 1..].iter().map(|f| f.width).sum();
            let tab_x = self.frags[index].x;
            let want = match kind {
                TabKind::Center => stop - after / 2.0,
                TabKind::Decimal(mark) => stop - self.before_mark(index + 1, mark).unwrap_or(after),
                _ => stop - after,
            };
            let width = (want - tab_x).max(0.0);
            self.frags[index].width = width;
            let mut x = tab_x + width;
            for f in &mut self.frags[index + 1..] {
                f.x = x;
                x += f.width;
            }
            self.x = x;
        }
    }

    /// How wide the frags from `from` on are, up to the first `mark` in them.
    fn before_mark(&mut self, from: usize, mark: char) -> Option<f64> {
        let mut before = 0.0;
        for f in &self.frags[from..] {
            let shown = match &f.kind {
                FragKind::Text(s) => Some((*s, &self.spec.text[f.start as usize..f.end as usize])),
                FragKind::Atomic { text, style, .. } => Some((*style, text.as_str())),
                _ => None,
            };
            if let Some((style, number)) = shown.and_then(|(s, t)| Some((s, &t[..t.find(mark)?]))) {
                return Some(before + self.ctx.width(style, number));
            }
            before += f.width;
        }
        None
    }

    /// Puts a finished line's frags in bidi order, then mirrors a right-to-left paragraph's
    /// line, whose frags were placed from the start edge. Text whose direction changes is split
    /// into a frag per run. Tabs and the label stay where they are: each stretch between them is
    /// reordered on its own. Says whether the line needed any of this.
    fn reorder(&mut self, frags: &mut Vec<Frag>, from: u32, to: u32) -> bool {
        let rtl = self.spec.rtl;
        let Some(levels) = &self.levels else { return false };
        let text = self.spec.text.as_str();
        let to = to.min(text.len() as u32).max(from);
        // The line's levels, with rule L1: separators, and spaces before them or at the end of
        // the line, go back to the paragraph's level.
        let base = rtl as u8;
        let mut line: Vec<u8> = levels[from as usize..to as usize].to_vec();
        let mut trailing = true;
        for (i, c) in text[from as usize..to as usize].char_indices().rev() {
            let class = bidi_class(c);
            let reset = match class {
                BidiClass::S | BidiClass::B => {
                    trailing = true;
                    true
                }
                BidiClass::WS
                | BidiClass::FSI
                | BidiClass::LRI
                | BidiClass::RLI
                | BidiClass::PDI
                | BidiClass::BN
                | BidiClass::LRE
                | BidiClass::RLE
                | BidiClass::LRO
                | BidiClass::RLO
                | BidiClass::PDF => trailing,
                _ => {
                    trailing = false;
                    false
                }
            };
            if reset {
                line[i..i + c.len_utf8()].fill(base);
            }
        }
        let level_at = |offset: u32| -> u8 { line.get(offset.saturating_sub(from) as usize).copied().unwrap_or(base) };

        // Split text frags where the level changes.
        let mut runs: Vec<(Frag, u8)> = Vec::with_capacity(frags.len());
        let last = frags.len().saturating_sub(1);
        for (index, f) in frags.drain(..).enumerate() {
            match f.kind {
                FragKind::Text(style) if f.end > f.start => {
                    let s = &text[f.start as usize..f.end as usize];
                    let mut cuts: Vec<(u32, u32, u8)> = Vec::new();
                    for (i, c) in s.char_indices() {
                        let at = f.start + i as u32;
                        let l = level_at(at);
                        match cuts.last_mut() {
                            Some(last) if last.2 == l => last.1 = at + c.len_utf8() as u32,
                            _ => cuts.push((at, at + c.len_utf8() as u32, l)),
                        }
                    }
                    if cuts.len() <= 1 {
                        let l = cuts.first().map(|c| c.2).unwrap_or(base);
                        runs.push((f, l));
                        continue;
                    }
                    for (a, b, l) in cuts {
                        let part = &text[a as usize..b as usize];
                        // Justifying stretched every space but those ending the line.
                        let mut spaces = part.matches(' ').count();
                        if index == last && b == f.end {
                            spaces -= part.len() - part.trim_end_matches(' ').len();
                        }
                        let width = self.ctx.width(style, part) + spaces as f64 * f.space;
                        // Where the frag started, so the stretch keeps its place on the line.
                        runs.push((Frag { x: f.x, width, start: a, end: b, kind: f.kind.clone(), space: f.space, rtl: false }, l));
                    }
                }
                FragKind::Tab(..) | FragKind::Label { .. } => runs.push((f, base)),
                _ => {
                    let l = level_at(f.start);
                    runs.push((f, l));
                }
            }
        }

        // Lay each stretch between tabs out again in visual order, from the start edge.
        let mut mixed = rtl;
        let mut i = 0;
        while i < runs.len() {
            if matches!(runs[i].0.kind, FragKind::Tab(..) | FragKind::Label { .. }) {
                i += 1;
                continue;
            }
            let mut j = i;
            while j < runs.len() && !matches!(runs[j].0.kind, FragKind::Tab(..) | FragKind::Label { .. }) {
                j += 1;
            }
            let stretch = &mut runs[i..j];
            let levels: Vec<u8> = stretch.iter().map(|r| r.1).collect();
            if levels.iter().any(|&l| l != base) {
                mixed = true;
                let mut order = visual_order(&levels);
                if rtl {
                    // From the start edge, which is the right.
                    order.reverse();
                }
                let mut x = stretch[0].0.x;
                let mut placed = vec![0.0; stretch.len()];
                for &k in &order {
                    placed[k] = x;
                    x += stretch[k].0.width;
                }
                for (k, r) in stretch.iter_mut().enumerate() {
                    r.0.x = placed[k];
                }
            }
            i = j;
        }
        for (mut f, l) in runs {
            f.rtl = l % 2 == 1;
            if rtl {
                f.x = self.width - f.x - f.width;
            }
            frags.push(f);
        }
        mixed
    }

    /// Aligns what's in the stretch the line has got to, up to `to` in the text, and puts it with
    /// what's before it on the line.
    fn finish_room(&mut self, to: u32, ends: LineEnd) {
        self.resolve_tabs();
        let mut frags = std::mem::take(&mut self.frags);
        // Trailing spaces hang past the end: they don't count for alignment.
        let mut content_end = self.x;
        if let Some(last) = frags.iter().rev().find(|f| !matches!(f.kind, FragKind::Label { .. })) {
            let shown = match &last.kind {
                FragKind::Text(s) => Some((*s, &self.spec.text[last.start as usize..last.end as usize])),
                FragKind::Atomic { text, style, .. } => Some((*style, text.as_str())),
                _ => None,
            };
            if let Some((s, text)) = shown {
                let spaces = text.len() - text.trim_end_matches(' ').len();
                if spaces > 0 {
                    content_end = last.x + last.width - self.ctx.width(s, " ") * spaces as f64;
                }
            }
        }
        let free = self.edge() - content_end;
        let free = if self.spec.nowrap { free } else { free.max(0.0) };
        // Lines are laid out from the start edge; a right-to-left paragraph is mirrored after,
        // so its right alignment is no shift at all.
        let shift = match (self.spec.align, self.spec.rtl) {
            (Align::Center, _) => free / 2.0,
            (Align::Right, false) | (Align::Left, true) => free,
            _ => 0.0,
        };
        if self.spec.align == Align::Justify && ends == LineEnd::Wrap && free > 0.0 {
            let stretch_from = frags.iter().rposition(|f| matches!(f.kind, FragKind::Tab(..))).map(|i| i + 1).unwrap_or(0);
            let count = |f: &Frag| -> usize {
                let text = &self.spec.text[f.start as usize..f.end as usize];
                match f.kind {
                    FragKind::Text(_) => text.matches(' ').count(),
                    // It's drawn as it is: only the room after it can stretch.
                    FragKind::Atomic { text: ref shown, .. } => shown.len() - shown.trim_end_matches(' ').len(),
                    _ => 0,
                }
            };
            let last_index = frags.len().saturating_sub(1);
            let mut spaces: usize = frags[stretch_from..].iter().map(count).sum();
            if let Some(last) = frags.get(last_index) {
                let text = match &last.kind {
                    FragKind::Atomic { text, .. } => text,
                    _ => &self.spec.text[last.start as usize..last.end as usize],
                };
                spaces -= text.len() - text.trim_end_matches(' ').len();
            }
            if spaces > 0 {
                let each = free / spaces as f64;
                let mut add = 0.0;
                for (i, f) in frags.iter_mut().enumerate().skip(stretch_from) {
                    f.x += add;
                    if let FragKind::Text(_) = f.kind {
                        let text = &self.spec.text[f.start as usize..f.end as usize];
                        let mut n = text.matches(' ').count();
                        if i == last_index {
                            n -= text.len() - text.trim_end_matches(' ').len();
                        }
                        f.space = each;
                        f.width += each * n as f64;
                        add += each * n as f64;
                    } else if i != last_index {
                        let n = count(f) as f64;
                        f.width += each * n;
                        add += each * n;
                    }
                }
            }
        } else if shift != 0.0 {
            for f in &mut frags {
                f.x += shift;
            }
        }
        self.bidi |= self.reorder(&mut frags, self.room_start, to);
        if self.room_at == 0 {
            // `self.x` is where the next glyph would be placed, before the alignment shift.
            // An empty line has no fragment to move, so the caret has to remember it.
            let origin = self.x + shift;
            self.origin = if self.spec.rtl { self.width - origin } else { origin };
        }
        let room = self.edge() - self.left(self.lines.is_empty());
        if self.room.0 > f64::NEG_INFINITY && self.picture > room.max(self.cleared.1) + 0.01 {
            self.narrow = Some(self.narrow.map_or(self.picture, |n| n.max(self.picture)));
        }
        self.done.append(&mut frags);
    }

    fn finish_line(&mut self, end_start: u32, end_end: u32, ends: LineEnd, break_style: Option<StyleId>) {
        self.finish_room(if ends == LineEnd::Wrap { end_start } else { end_end }, ends);
        let frags = std::mem::take(&mut self.done);
        let mut splits = std::mem::take(&mut self.splits);
        splits.retain(|&k| 0 < k && k < frags.len());
        splits.dedup();
        let bidi = std::mem::take(&mut self.bidi);

        // Height: the tallest text and objects on the line, then line spacing.
        let mut ascent: f64 = 0.0;
        let mut descent: f64 = 0.0;
        let mut gap: f64 = 0.0;
        let mut any = false;
        let mut object: f64 = 0.0;
        let mut object_depth: f64 = 0.0;
        for f in &frags {
            match &f.kind {
                FragKind::Text(s) | FragKind::Tab(s, _) | FragKind::Atomic { style: s, .. } | FragKind::Label { style: s, .. } => {
                    let (m, _) = self.ctx.metrics(*s);
                    ascent = ascent.max(m.ascent);
                    descent = descent.max(m.descent);
                    gap = gap.max(m.gap);
                    any = true;
                    // A phonetic guide makes room for itself above the line.
                    if let FragKind::Atomic { inline, .. } = &f.kind {
                        if let Some(r) = self.spec.rubies.iter().find(|r| r.inline == *inline) {
                            let (m, _) = self.ctx.metrics(r.style);
                            ascent = ascent.max(r.raise + m.ascent);
                        }
                    }
                }
                FragKind::Object { height, depth, .. } => {
                    object = object.max(*height);
                    object_depth = object_depth.max(*depth);
                    any = true;
                }
            }
        }
        let text_descent = descent;
        let picture_sets_height = object > ascent;
        ascent = ascent.max(object);
        descent = descent.max(object_depth);
        if !any || frags.iter().all(|f| matches!(f.kind, FragKind::Object { .. })) {
            let (m, _) = self.ctx.metrics(break_style.unwrap_or(self.spec.mark));
            if !any {
                ascent = m.ascent;
            }
            descent = descent.max(m.descent);
            gap = gap.max(m.gap);
        }
        let mut text_line = None;
        if let Some(em) = self.spec.line_em {
            // The biggest text sets the line, and its font only says how much is above the baseline.
            // A list label doesn't count: it's often in a symbol font.
            let mut best = None;
            for f in &frags {
                if let FragKind::Text(s) | FragKind::Atomic { style: s, .. } = &f.kind {
                    let px = self.ctx.styles.get(*s).full_px;
                    if best.is_none_or(|(most, _)| px > most) {
                        best = Some((px, *s));
                    }
                }
            }
            let mark = break_style.unwrap_or(self.spec.mark);
            let (px, s) = best.unwrap_or_else(|| (self.ctx.styles.get(mark).full_px, mark));
            let (m, _) = self.ctx.metrics(s);
            descent = (px * em * m.descent / m.height().max(0.01)).max(object_depth);
            ascent = (px * em - descent).max(object);
            gap = 0.0;
            text_line = Some(px * em);
        }
        // The line gap goes above the text, as Word puts it.
        let natural = ascent + descent + if self.spec.line_gap { gap } else { 0.0 };
        let single = match self.spec.grid {
            Some(pitch) if pitch > 0.0 => (natural / pitch - 0.001).ceil().max(1.0) * pitch,
            _ => natural,
        };
        let under = descent + (single - natural) / 2.0;
        let (height, baseline) = match self.spec.spacing {
            // PowerPoint puts the baseline of a line that's been set apart three quarters down it,
            // once that's lower than where the font puts it.
            Spacing::Multiple(m) if self.spec.line_em.is_some() && m > 1.0 => (natural * m, (natural * m * 0.75).max(ascent)),
            Spacing::Exactly(h) if self.spec.line_em.is_some() => (h, h * 0.75),
            Spacing::Multiple(m) => {
                // PowerPoint tightens a line with an equation by as much as one of text alone.
                let h = text_line.map_or(single * m, |text| single - text * (1.0 - m));
                (h, h - under)
            }
            Spacing::Exactly(h) => (h, if natural > 0.0 { h * ascent / natural } else { h * 0.8 }),
            Spacing::AtLeast(h) => {
                let h = h.max(single);
                (h, h - under)
            }
        };
        let start = self.line_start;
        let end = if ends == LineEnd::Wrap { end_start } else { end_end };
        let filled = picture_sets_height.then(|| ((baseline - ascent).clamp(0.0, height), (baseline + text_descent).clamp(0.0, height)));
        let top = self.top + self.skipped;
        if self.reaches.is_none() && !self.gaps.is_empty() {
            let all = [(f64::NEG_INFINITY, f64::INFINITY)];
            let rooms = if self.rooms.is_empty() { &all[..] } else { &self.rooms[..=self.room_at] };
            let hit = |g: &Gap| {
                let (left, right) = self.across(g);
                let (from, to) = (self.spec.indent_start + self.spec.first_line.min(0.0), self.width - self.spec.indent_end);
                g.after <= self.line_start
                    && g.y.0 < top + height - 0.01
                    && g.y.1 > top + 0.01
                    && rooms.iter().any(|r| left < r.1.min(to) && right > r.0.max(from))
            };
            if self.narrow.is_some() || height > self.cleared.0 + 0.01 && self.gaps.iter().any(hit) {
                self.reaches = Some(Need { line: self.lines.len(), height, width: self.narrow.unwrap_or(self.cleared.1) });
            }
        }
        self.lines.push(Line {
            top,
            page_from: self.page_from,
            from: self.from,
            height,
            baseline,
            start,
            end,
            text_end: end_start,
            frags,
            ends,
            origin: self.origin,
            bidi,
            splits,
            filled,
        });
        self.top = top + height;
        self.line_start = end;
    }
}

// ---- positions in a laid-out paragraph ----

impl Line {
    /// The left and right of what the line shows of objects that start in `from..=to` and go on to
    /// the next line, which take up no text here.
    pub fn parts_in(&self, from: u32, to: u32) -> Option<(f64, f64)> {
        let part = |f: &&Frag| matches!(f.kind, FragKind::Atomic { .. }) && f.start == f.end && from <= f.start && f.start <= to;
        self.frags.iter().filter(part).fold(None, |span, f| {
            let (l, r) = span.unwrap_or((f.x, f.x + f.width));
            Some((l.min(f.x), r.max(f.x + f.width)))
        })
    }
}

impl ParaLayout {
    /// The line an offset is on. An offset where a line wraps belongs to the next line, unless
    /// `before` asks for the end of the earlier one (the caret after the last character typed).
    pub fn line_of(&self, offset: u32, before: bool) -> usize {
        for (i, l) in self.lines.iter().enumerate() {
            let last = i + 1 == self.lines.len();
            if offset < l.end || last || (offset == l.end && (before || l.ends != LineEnd::Wrap)) {
                if offset == l.end && l.ends != LineEnd::Wrap && l.ends != LineEnd::Para && l.text_end < l.end && !before && !last {
                    // Right after a line break: the next line.
                    return i + 1;
                }
                return i;
            }
            // An object that starts here and wraps: the caret before it is where it starts.
            if offset == l.end && l.parts_in(offset, offset).is_some() {
                return i;
            }
        }
        0
    }

    /// Where the caret for `offset` stands: x from the paragraph's left, and the line.
    pub fn caret(&self, ctx: &mut Ctx, spec: &ParaSpec, offset: u32, before: bool) -> (f64, usize) {
        let li = self.line_of(offset, before);
        let line = &self.lines[li];
        (x_in_line(ctx, spec, line, offset), li)
    }

    /// The offset nearest `x` on line `li`.
    pub fn offset_at(&self, ctx: &mut Ctx, spec: &ParaSpec, li: usize, x: f64) -> u32 {
        let line = &self.lines[li.min(self.lines.len() - 1)];
        let frags: Vec<&Frag> = line.frags.iter().filter(|f| !matches!(f.kind, FragKind::Label { .. })).collect();
        // The end of a wrapped line is the start of the next; a click past it goes before its
        // trailing space instead.
        let line_end = if line.ends == LineEnd::Wrap {
            let text = &spec.text[line.start as usize..line.end as usize];
            let trimmed = text.trim_end_matches(' ').len();
            if trimmed < text.len() {
                line.start + trimmed as u32
            } else {
                prev_boundary(&spec.text, line.end).max(line.start)
            }
        } else {
            line.end
        };
        let Some(first) = frags.first() else { return line.start };
        if !line.bidi {
            if x <= first.x {
                return first.start;
            }
            let labels = line.frags.len() - frags.len();
            for (k, f) in frags.iter().enumerate() {
                if x >= f.x + f.width {
                    continue;
                }
                if let Some(before) = k.checked_sub(1).map(|k| frags[k]).filter(|_| line.splits.contains(&(k + labels))) {
                    // In what the line goes around: the end of the text at this side of it, or
                    // the start of the text at that one.
                    let end = before.x + before.width;
                    if x < (end + f.x) / 2.0 {
                        let text = &spec.text[before.start as usize..before.end as usize];
                        return before.start + text.trim_end_matches(' ').len() as u32;
                    }
                }
                return match f.kind {
                    FragKind::Text(_) => {
                        let text = &spec.text[f.start as usize..f.end as usize];
                        let mut bounds: Vec<(u32, f64)> = Vec::new();
                        let mut pos = f.start;
                        let mut px = f.x;
                        // Binary-search character boundaries for O(log C) width measurements.
                        let offsets: Vec<u32> =
                            std::iter::once(f.start).chain(text.char_indices().map(|(i, c)| f.start + (i + c.len_utf8()) as u32)).collect();
                        let mut lo = 0usize;
                        let mut hi = offsets.len() - 1;
                        while lo + 1 < hi {
                            let mid = (lo + hi) / 2;
                            let mx = frag_x(ctx, spec, f, offsets[mid]);
                            if x < mx {
                                hi = mid;
                            } else {
                                lo = mid;
                                px = mx;
                                pos = offsets[mid];
                            }
                        }
                        if lo + 1 < offsets.len() {
                            let next = offsets[lo + 1];
                            let nx = if bounds.is_empty() { frag_x(ctx, spec, f, next) } else { px };
                            let _ = &mut bounds;
                            return if x < (px + nx) / 2.0 { pos } else { next }.min(line_end);
                        }
                        pos.min(line_end)
                    }
                    _ => {
                        if x < f.x + f.width / 2.0 {
                            f.start
                        } else {
                            f.end.min(line_end)
                        }
                    }
                };
            }
            return line_end;
        }
        // Mixed directions: the frag under x (or the nearest), then its nearest boundary. Past
        // the end of the line (the left of a right-to-left one) is the line's end.
        let left = frags.iter().map(|f| f.x).fold(f64::INFINITY, f64::min);
        let right = frags.iter().map(|f| f.x + f.width).fold(f64::NEG_INFINITY, f64::max);
        if (spec.rtl && x <= left) || (!spec.rtl && x >= right) {
            return line_end;
        }
        let distance = |f: &Frag| {
            if x < f.x {
                f.x - x
            } else if x > f.x + f.width {
                x - f.x - f.width
            } else {
                0.0
            }
        };
        let f = frags.iter().min_by(|a, b| distance(a).total_cmp(&distance(b))).copied().unwrap_or(first);
        let off = match f.kind {
            FragKind::Text(_) => {
                let text = &spec.text[f.start as usize..f.end as usize];
                let mut best = (f.start, (frag_x(ctx, spec, f, f.start) - x).abs());
                for (i, c) in text.char_indices() {
                    let next = f.start + (i + c.len_utf8()) as u32;
                    let d = (frag_x(ctx, spec, f, next) - x).abs();
                    if d < best.1 {
                        best = (next, d);
                    }
                }
                best.0
            }
            _ => {
                let before = if f.rtl { x > f.x + f.width / 2.0 } else { x < f.x + f.width / 2.0 };
                if before {
                    f.start
                } else {
                    f.end
                }
            }
        };
        off.min(line_end)
    }
}

/// The x of `offset` inside frag `f`, which holds it.
pub fn frag_x(ctx: &mut Ctx, spec: &ParaSpec, f: &Frag, offset: u32) -> f64 {
    if offset <= f.start {
        return f.start_x();
    }
    match f.kind {
        FragKind::Text(style) => {
            let part = &spec.text[f.start as usize..offset.min(f.end) as usize];
            let spaces = part.matches(' ').count() as f64;
            let advance = ctx.width(style, part) + spaces * f.space;
            if f.rtl {
                f.x + f.width - advance
            } else {
                f.x + advance
            }
        }
        _ => f.end_x(),
    }
}

/// Where text changes direction one offset shows in two places: after the character before it,
/// and before the one after it. The second, when there is one and it's elsewhere.
pub fn other_x_in_line(ctx: &mut Ctx, spec: &ParaSpec, line: &Line, offset: u32) -> Option<f64> {
    if !line.bidi {
        return None;
    }
    let f = line.frags.iter().find(|f| !matches!(f.kind, FragKind::Label { .. }) && f.start == offset && f.end > offset)?;
    let x = f.start_x();
    ((x - x_in_line(ctx, spec, line, offset)).abs() > 0.5).then_some(x)
}

/// The x of `offset` on `line`. Where two frags meet, the caret stands after the character
/// before it, as Word puts it.
pub fn x_in_line(ctx: &mut Ctx, spec: &ParaSpec, line: &Line, offset: u32) -> f64 {
    let mut last_x = None;
    for (k, f) in line.frags.iter().enumerate() {
        if matches!(f.kind, FragKind::Label { .. }) {
            continue;
        }
        // Where the text goes on past what's in its way, it's past it, as on the next line.
        if offset == f.end && line.splits.contains(&(k + 1)) {
            return line.frags[k + 1].start_x();
        }
        if offset < f.start {
            return last_x.unwrap_or(f.start_x());
        }
        if offset <= f.end {
            return frag_x(ctx, spec, f, offset);
        }
        last_x = Some(f.end_x());
    }
    // No text on this line. `origin` is the aligned start, including a list label and indents.
    last_x.unwrap_or(line.origin)
}

/// The character boundary before `offset`.
pub fn prev_boundary(text: &str, offset: u32) -> u32 {
    let mut i = (offset as usize).min(text.len());
    if i == 0 {
        return 0;
    }
    i -= 1;
    while i > 0 && !text.is_char_boundary(i) {
        i -= 1;
    }
    i as u32
}

/// The character boundary after `offset`.
pub fn next_boundary(text: &str, offset: u32) -> u32 {
    let mut i = offset as usize + 1;
    if i >= text.len() {
        return text.len() as u32;
    }
    while i < text.len() && !text.is_char_boundary(i) {
        i += 1;
    }
    i as u32
}

/// The word around `offset`: letters and digits, or a run of anything else that isn't space.
pub fn word_at(text: &str, offset: u32) -> (u32, u32) {
    let kind = |c: char| {
        if in_word(c) || c == '_' {
            1
        } else if c.is_whitespace() {
            0
        } else {
            2
        }
    };
    let at = (offset as usize).min(text.len());
    let after = text[at..].chars().next();
    let before = text[..at].chars().next_back();
    let k = match (before.map(kind), after.map(kind)) {
        (_, Some(1)) | (Some(1), _) => 1,
        (_, Some(k)) if k != 0 => k,
        (Some(k), _) => k,
        _ => return (offset, offset),
    };
    let start = text[..at].char_indices().rev().take_while(|(_, c)| kind(*c) == k).last().map(|(i, _)| i).unwrap_or(at);
    let end = at + text[at..].chars().take_while(|c| kind(*c) == k).map(char::len_utf8).sum::<usize>();
    (start as u32, end as u32)
}

/// Where a word movement from `offset` lands: the start of the previous word, or the end of
/// the next, as Option-arrow (Ctrl-arrow) does.
pub fn word_move(text: &str, offset: u32, forward: bool) -> u32 {
    let at = (offset as usize).min(text.len());
    if forward {
        let rest = &text[at..];
        let skip_space: usize = rest.chars().take_while(|c| !c.is_alphanumeric()).map(char::len_utf8).sum();
        let word: usize = rest[skip_space..].chars().take_while(|c| in_word(*c)).map(char::len_utf8).sum();
        (at + skip_space + word) as u32
    } else {
        let head = &text[..at];
        let skip_space: usize = head.chars().rev().take_while(|c| !c.is_alphanumeric()).map(char::len_utf8).sum();
        let word: usize = head[..at - skip_space].chars().rev().take_while(|c| in_word(*c)).map(char::len_utf8).sum();
        (at - skip_space - word) as u32
    }
}

/// A character that's part of a word: letters and digits, apostrophes, the marks written over
/// and under letters (Hebrew points, Arabic vowels, accents), and Hebrew's geresh and gershayim
/// (צה״ל).
fn in_word(c: char) -> bool {
    c.is_alphanumeric()
        || matches!(c, '\'' | '’' | '\u{5F3}' | '\u{5F4}')
        || matches!(c as u32, 0x0300..=0x036F | 0x0591..=0x05C7 | 0x0610..=0x061A | 0x064B..=0x065F | 0x0670 | 0x06D6..=0x06ED)
}

impl Item {
    pub fn style(&self) -> Option<StyleId> {
        match &self.kind {
            ItemKind::Text(s) | ItemKind::Tab(s) | ItemKind::Break(s) => Some(*s),
            ItemKind::Atomic { style, .. } => Some(*style),
            _ => None,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::measure::FixedMeasurer;
    use office_core::drawing::{Rgb, Rgba};
    use office_core::model::RunProps;
    use office_core::units::FontSize;

    fn setup() -> (FixedMeasurer, Measure, Styles, StyleId) {
        let mut measure = Measure::new();
        let mut styles = Styles::new();
        // 10 px text: 5 px per character, 2.5 per space; ascent 8, descent 2.
        let props = RunProps { size: Some(FontSize::from_points(7.5)), ..Default::default() };
        let s = styles.add(&mut measure, TextStyle::from_props(&props, 10.0, &|_| Rgba { rgb: Rgb::BLACK, alpha: 1.0 }));
        (FixedMeasurer::default(), measure, styles, s)
    }

    fn lines_text(spec: &ParaSpec, l: &ParaLayout) -> Vec<String> {
        l.lines.iter().map(|line| spec.text[line.start as usize..line.end as usize].to_string()).collect()
    }

    #[test]
    fn wraps_at_spaces() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let spec = ParaSpec::plain("aaaa bbbb cccc dddd", s);
        // 4 letters = 20 px, a space 2.5: two words fit in 45 px.
        let l = layout(&mut ctx, &spec, 45.0);
        assert_eq!(lines_text(&spec, &l), vec!["aaaa bbbb ", "cccc dddd"]);
        assert_eq!(l.lines[0].height, 10.0);
        assert_eq!(l.lines[1].top, 10.0);
        assert_eq!(l.height, 20.0);
        assert_eq!(l.lines[0].ends, LineEnd::Wrap);
        assert_eq!(l.lines[1].ends, LineEnd::Para);
    }

    #[test]
    fn breaks_long_words_between_characters() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let spec = ParaSpec::plain("abcdefghij", s);
        let l = layout(&mut ctx, &spec, 22.0);
        assert_eq!(lines_text(&spec, &l), vec!["abcd", "efgh", "ij"]);
    }

    #[test]
    fn line_breaks_and_empty_paragraphs() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let spec = ParaSpec::plain("one\ntwo", s);
        let l = layout(&mut ctx, &spec, 500.0);
        assert_eq!(lines_text(&spec, &l), vec!["one\n", "two"]);
        assert_eq!(l.lines[0].ends, LineEnd::Break);
        let empty = layout(&mut ctx, &ParaSpec::plain("", s), 500.0);
        assert_eq!(empty.lines.len(), 1);
        assert_eq!(empty.height, 10.0);
    }

    #[test]
    fn alignment_and_justification() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let mut spec = ParaSpec::plain("ab cd", s);
        spec.align = Align::Right;
        let l = layout(&mut ctx, &spec, 100.0);
        // "ab cd" is 22.5 px wide.
        assert_eq!(l.lines[0].frags[0].x, 77.5);
        spec.align = Align::Center;
        let l = layout(&mut ctx, &spec, 100.0);
        assert_eq!(l.lines[0].frags[0].x, 38.75);

        let mut spec = ParaSpec::plain("aa bb cc dd ee", s);
        spec.align = Align::Justify;
        let l = layout(&mut ctx, &spec, 40.0);
        // First line "aa bb cc " (trailing space hangs): 35 px of content, 5 px spread over 2 spaces.
        let f = &l.lines[0].frags[0];
        assert_eq!(f.space, 2.5);
        // The last line isn't stretched.
        assert_eq!(l.lines.last().unwrap().frags[0].space, 0.0);
    }

    #[test]
    fn indents_reach_past_the_column_and_floats_push_text_aside() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        // Out into the margins on both sides: 20 px more room than the column.
        let spec = ParaSpec { indent_start: -10.0, indent_end: -10.0, ..ParaSpec::plain("aaaa bbbb cccc dddd", s) };
        let l = layout(&mut ctx, &spec, 45.0);
        assert_eq!(l.lines[0].frags[0].x, -10.0);
        assert_eq!(lines_text(&spec, &l), vec!["aaaa bbbb cccc ", "dddd"]);
        // A float over the left of the first line moves it right; the second line is clear.
        let float = Float { at: 0, top: 0.0, bottom: 5.0, left: -10.0, right: 10.0, ..Float::default() };
        let spec = ParaSpec { drawings: vec![float], ..ParaSpec::plain("aaaa bbbb cccc dddd eeee ffff gggg hhhh", s) };
        let l = layout(&mut ctx, &spec, 200.0);
        assert_eq!(l.lines[0].frags[0].x, 10.0);
    }

    #[test]
    fn an_indent_and_a_drop_cap_count_once_beside_a_gap() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let gap = |x| vec![Gap { x, y: (0.0, 15.0), table: false, at: None, after: 0 }];
        for (around, from) in [(Vec::new(), 0.0), (gap((250.0, 300.0)), 0.0), (gap((0.0, 50.0)), 50.0)] {
            let words = "aaaa ".repeat(40);
            let first = ParaSpec { first_line: 20.0, around: around.clone(), ..ParaSpec::plain(&words, s) };
            assert_eq!(layout(&mut ctx, &first, 300.0).lines[0].frags[0].x, from + 20.0);
            let cap = ParaSpec { beside: Some((1, 30.0)), around, ..ParaSpec::plain(&words, s) };
            assert_eq!(layout(&mut ctx, &cap, 300.0).lines[0].frags[0].x, from + 30.0);
        }
        // With no room left after the indent, the line goes below.
        let first = ParaSpec { first_line: 200.0, around: gap((150.0, 300.0)), ..ParaSpec::plain("aaaa", s) };
        assert_eq!(layout(&mut ctx, &first, 300.0).lines[0].top, 15.0);
    }

    #[test]
    fn floats_placed_from_their_line_are_placed_where_it_was() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        // Two words a line; anchored at "cccc", on the second line, and as wide as the text.
        let float = Float { at: 10, top: 0.0, bottom: 30.0, left: f64::MIN, right: f64::MAX, from_line: true, ..Float::default() };
        let spec = ParaSpec { drawings: vec![float], ..ParaSpec::plain("aaaa bbbb cccc dddd eeee ffff", s) };
        let l = layout(&mut ctx, &spec, 45.0);
        assert_eq!(l.anchor_lines, vec![(0, 10.0)]);
        // The first line stays; the second goes below the float.
        assert_eq!((l.lines[0].top, l.lines[1].top), (0.0, 40.0));
        assert_eq!((l.anchor_top(&spec, 0), l.anchor_top(&spec, 1)), (0.0, 10.0));
        let placed: Vec<Float> = spec.placed_floats(&l.anchor_lines).collect();
        assert_eq!((placed[0].top, placed[0].bottom, placed[0].from_line), (10.0, 40.0, false));
    }

    #[test]
    fn unwrapped_lines_hang_over_the_box() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        // "ab cd" is 22.5 px wide, in a box of 10 and then of 100.
        for (align, narrow, wide) in [(Align::Left, 0.0, 0.0), (Align::Center, -6.25, 38.75), (Align::Right, -12.5, 77.5)] {
            let spec = ParaSpec { align, nowrap: true, ..ParaSpec::plain("ab cd", s) };
            for (width, x) in [(10.0, narrow), (100.0, wide)] {
                let l = layout(&mut ctx, &spec, width);
                assert_eq!((l.lines.len(), l.lines[0].frags[0].x), (1, x));
                assert_eq!(l.caret(&mut ctx, &spec, 5, false), (x + 22.5, 0));
                assert_eq!(l.offset_at(&mut ctx, &spec, 0, x + 1.0), 0);
            }
        }
    }

    #[test]
    fn tabs_and_labels() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let mut spec = ParaSpec::plain("a\tb", s);
        spec.default_tab = 48.0;
        let l = layout(&mut ctx, &spec, 500.0);
        assert_eq!(l.lines[0].frags[1].width, 43.0);
        assert_eq!(l.lines[0].frags[2].x, 48.0);

        spec.tabs = vec![Tab { pos: 200.0, kind: TabKind::Right, leader: None }];
        let l = layout(&mut ctx, &spec, 500.0);
        let b = &l.lines[0].frags[2];
        assert_eq!(b.x + b.width, 200.0);

        let mut spec = ParaSpec::plain("item", s);
        spec.indent_start = 24.0;
        spec.first_line = -24.0;
        spec.label = Some(Label { text: "1.".into(), style: s });
        let l = layout(&mut ctx, &spec, 500.0);
        assert_eq!(l.lines[0].frags[0].x, 0.0);
        assert_eq!(l.lines[0].frags[1].x, 24.0);

        // A stop between the label and the indent comes first.
        spec.tabs = vec![Tab { pos: 18.0, kind: TabKind::Left, leader: None }];
        assert_eq!(layout(&mut ctx, &spec, 500.0).lines[0].frags[1].x, 18.0);

        // Left, center and right, as headers and footers have them.
        let mut spec = ParaSpec::plain("a\tbb\tccc", s);
        spec.tabs = vec![Tab { pos: 200.0, kind: TabKind::Center, leader: None }, Tab { pos: 400.0, kind: TabKind::Right, leader: None }];
        let l = layout(&mut ctx, &spec, 400.0);
        let (b, c) = (&l.lines[0].frags[2], &l.lines[0].frags[4]);
        assert_eq!((l.lines.len(), b.x + b.width / 2.0, c.x + c.width), (1, 200.0, 400.0));
        // The right one can be set a little past the margin: the text ends at the margin.
        let l = layout(&mut ctx, &spec, 396.0);
        assert_eq!((l.lines.len(), l.lines[0].frags.last().map(|f| f.x + f.width)), (1, Some(396.0)));
    }

    /// Contents entries as Word sets them: a number, a tab to the hanging indent, the text kept
    /// clear of the page numbers by a right indent, and dots up to the number past it.
    #[test]
    fn tabs_in_a_contents_entry() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let mut spec = ParaSpec::plain("1\taa bb\t7", s);
        (spec.indent_start, spec.first_line, spec.indent_end) = (24.0, -24.0, 40.0);
        let right = Tab { pos: 200.0, kind: TabKind::Right, leader: Some('.') };
        spec.tabs = vec![right];
        let l = layout(&mut ctx, &spec, 200.0);
        assert_eq!(l.lines.len(), 1);
        let f = &l.lines[0].frags;
        assert_eq!(f[2].x, 24.0);
        assert_eq!(f.last().map(|f| f.x + f.width), Some(200.0));
        assert!(f.iter().any(|f| matches!(f.kind, FragKind::Tab(_, Some('.')))));
        // Dots to a stop of their own, then the number after another.
        spec.first_line = 0.0;
        spec.text = "aa bb\t\t7".into();
        spec.items = ParaSpec::plain(&spec.text, s).items;
        spec.tabs = vec![Tab { pos: 161.0, kind: TabKind::Left, leader: Some('.') }, right];
        let l = layout(&mut ctx, &spec, 200.0);
        assert_eq!(l.lines.len(), 1);
        assert_eq!(l.lines[0].frags.last().map(|f| f.x + f.width), Some(200.0));
        // Text too long for the line still wraps at the right indent.
        spec.text = "aaaa bbbb cccc dddd eeee ffff gggg\t7".into();
        spec.items = ParaSpec::plain(&spec.text, s).items;
        spec.tabs = vec![right];
        let l = layout(&mut ctx, &spec, 200.0);
        assert!(l.lines.len() > 1 && l.lines[0].frags.iter().all(|f| f.x + f.width <= 165.0 + 0.01));
    }

    #[test]
    fn each_tab_goes_to_a_stop_of_its_own() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        // A header: left, centered at 100 and right-aligned at 200. Letters are 5 px wide.
        let mut spec = ParaSpec::plain("ab\tcd\tef", s);
        spec.tabs = vec![Tab { pos: 100.0, kind: TabKind::Center, leader: None }, Tab { pos: 200.0, kind: TabKind::Right, leader: None }];
        let l = layout(&mut ctx, &spec, 200.0);
        let x: Vec<f64> = l.lines[0].frags.iter().filter(|f| matches!(f.kind, FragKind::Text(_))).map(|f| f.x).collect();
        assert_eq!((l.lines.len(), x), (1, vec![0.0, 95.0, 190.0]));
    }

    #[test]
    fn a_decimal_tab_lines_up_the_points() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let mut start = |text: &str, mark: char| {
            let mut spec = ParaSpec::plain(text, s);
            spec.tabs = vec![Tab { pos: 100.0, kind: TabKind::Decimal(mark), leader: None }];
            layout(&mut ctx, &spec, 200.0).lines[0].frags[1].x
        };
        // Letters are 5 px wide. A number without a point ends at the stop.
        assert_eq!(
            [start("\t3.14159", '.'), start("\t1,234.5", '.'), start("\t1.234,5", ','), start("\t42", '.')],
            [95.0, 75.0, 75.0, 90.0]
        );
    }

    #[test]
    fn spacing() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let mut spec = ParaSpec::plain("x", s);
        spec.spacing = Spacing::Multiple(2.0);
        let l = layout(&mut ctx, &spec, 100.0);
        assert_eq!((l.lines[0].height, l.lines[0].baseline), (20.0, 18.0));
        spec.spacing = Spacing::Exactly(30.0);
        assert_eq!(layout(&mut ctx, &spec, 100.0).lines[0].height, 30.0);
        spec.spacing = Spacing::AtLeast(4.0);
        assert_eq!(layout(&mut ctx, &spec, 100.0).lines[0].height, 10.0);
    }

    #[test]
    fn line_height_from_the_texts_size() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        // 10 px text with ascent 8 and descent 2: lines of 12, with 9.6 above the baseline.
        let mut spec = ParaSpec { line_em: Some(1.2), ..ParaSpec::plain("a\nb", s) };
        let l = layout(&mut ctx, &spec, 100.0);
        assert!((l.lines[0].height - 12.0).abs() < 1e-9 && (l.lines[0].baseline - 9.6).abs() < 1e-9, "{:?}", l.lines[0]);
        // Tighter spacing comes off the top.
        spec.spacing = Spacing::Multiple(0.5);
        let l = layout(&mut ctx, &spec, 100.0);
        assert!((l.lines[1].top - 6.0).abs() < 1e-9 && (l.lines[1].baseline - 3.6).abs() < 1e-9, "{:?}", l.lines[1]);
        // A little wider leaves the first baseline where it was (10 px text: 9.6), not above it.
        spec.spacing = Spacing::Multiple(1.01);
        let l = layout(&mut ctx, &spec, 100.0);
        assert!((l.lines[0].baseline - 9.6).abs() < 1e-9, "{:?}", l.lines[0]);
        // Wider or exact spacing puts the baseline three quarters down the line.
        for (spacing, height) in [(Spacing::Multiple(1.5), 18.0), (Spacing::Exactly(20.0), 20.0)] {
            spec.spacing = spacing;
            let l = layout(&mut ctx, &spec, 100.0);
            assert!((l.lines[0].height - height).abs() < 1e-9 && (l.lines[0].baseline - height * 0.75).abs() < 1e-9, "{:?}", l.lines[0]);
        }
    }

    #[test]
    fn objects_sit_on_the_baseline() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let mut spec = ParaSpec::plain("a\u{FFFC}b", s);
        spec.items = vec![
            Item { start: 0, end: 1, kind: ItemKind::Text(s) },
            Item { start: 1, end: 4, kind: ItemKind::Object { width: 50.0, height: 40.0, depth: 0.0, inline: 1 } },
            Item { start: 4, end: 5, kind: ItemKind::Text(s) },
        ];
        let l = layout(&mut ctx, &spec, 500.0);
        assert_eq!(l.lines[0].height, 42.0);
        assert_eq!(l.lines[0].baseline, 40.0);
        assert_eq!(l.lines[0].frags[2].x, 55.0);
    }

    #[test]
    fn caret_and_selection_beside_a_picture_leave_out_the_spacing_above_it() {
        use crate::display::{caret_rect, selection_rects};
        use crate::flow::{Keep, ParaBox};
        use crate::pos::Path;
        use std::sync::Arc;
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        // A 40 px picture alone in its paragraph, at 1.5 lines: the line is (40 + 2) * 1.5 = 63
        // px, with the picture at its bottom.
        let mut spec = ParaSpec::plain("\u{FFFC}", s);
        spec.items = vec![Item { start: 0, end: 3, kind: ItemKind::Object { width: 50.0, height: 40.0, depth: 0.0, inline: 0 } }];
        spec.spacing = Spacing::Multiple(1.5);
        let l = layout(&mut ctx, &spec, 500.0);
        assert_eq!((l.lines[0].height, l.lines[0].baseline), (63.0, 61.0));
        let p = ParaBox { path: Path::top(0), spec: Arc::new(spec), layout: Arc::new(l), keep: Keep::default(), y: 0.0, around: None };
        assert_eq!(caret_rect(&mut ctx, &p, 0.0, 0.0, 0, false), (0.0, 21.0, 40.0));
        assert_eq!(selection_rects(&mut ctx, &p, 0.0, 0.0, 0, 3, false), vec![(0.0, 21.0, 50.0, 40.0)]);
        // Text beside it: down to the bottom of the text.
        let mut spec = ParaSpec::plain("\u{FFFC}a", s);
        spec.items = vec![
            Item { start: 0, end: 3, kind: ItemKind::Object { width: 50.0, height: 40.0, depth: 0.0, inline: 0 } },
            Item { start: 3, end: 4, kind: ItemKind::Text(s) },
        ];
        spec.spacing = Spacing::Multiple(1.5);
        let l = layout(&mut ctx, &spec, 500.0);
        let p = ParaBox { path: Path::top(0), spec: Arc::new(spec), layout: Arc::new(l), keep: Keep::default(), y: 0.0, around: None };
        assert_eq!(caret_rect(&mut ctx, &p, 0.0, 0.0, 4, false), (55.0, 21.0, 42.0));
        // Text taller than a small picture: the whole line, as before.
        let mut spec = ParaSpec::plain("a\u{FFFC}", s);
        spec.items = vec![
            Item { start: 0, end: 1, kind: ItemKind::Text(s) },
            Item { start: 1, end: 4, kind: ItemKind::Object { width: 5.0, height: 5.0, depth: 0.0, inline: 0 } },
        ];
        spec.spacing = Spacing::Multiple(1.5);
        let l = layout(&mut ctx, &spec, 500.0);
        assert_eq!(l.lines[0].filled, None);
        let p = ParaBox { path: Path::top(0), spec: Arc::new(spec), layout: Arc::new(l), keep: Keep::default(), y: 0.0, around: None };
        assert_eq!(caret_rect(&mut ctx, &p, 0.0, 0.0, 0, false), (0.0, 0.0, 15.0));
    }

    #[test]
    fn carets_and_hits() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let spec = ParaSpec::plain("aaaa bbbb cccc", s);
        let l = layout(&mut ctx, &spec, 45.0);
        // Offset 10 is where line two starts.
        assert_eq!(l.caret(&mut ctx, &spec, 10, false), (0.0, 1));
        assert_eq!(l.caret(&mut ctx, &spec, 10, true).1, 0);
        assert_eq!(l.caret(&mut ctx, &spec, 2, false), (10.0, 0));
        assert_eq!(l.offset_at(&mut ctx, &spec, 0, 11.0), 2);
        assert_eq!(l.offset_at(&mut ctx, &spec, 0, 12.6), 3);
        // Past the end of a wrapped line: before its trailing space.
        assert_eq!(l.offset_at(&mut ctx, &spec, 0, 44.0), 9);
        assert_eq!(l.offset_at(&mut ctx, &spec, 1, 400.0), 14);
    }

    #[test]
    fn empty_aligned_lines_position_carets_and_selections() {
        use crate::display::{caret_rect, selection_rects};
        use crate::flow::{Keep, ParaBox};
        use crate::pos::Path;
        use std::sync::Arc;

        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        for align in [Align::Center, Align::Right] {
            for (indent_start, indent_end, first_line) in [(0.0, 0.0, 0.0), (20.0, 10.0, 15.0), (20.0, 10.0, -10.0)] {
                for text in ["", "\nab", "ab\n", "\n\n"] {
                    let mut spec = ParaSpec::plain(text, s);
                    spec.align = align;
                    spec.indent_start = indent_start;
                    spec.indent_end = indent_end;
                    spec.first_line = first_line;
                    let l = layout(&mut ctx, &spec, 100.0);
                    let p = ParaBox {
                        path: Path::top(0),
                        spec: Arc::new(spec.clone()),
                        layout: Arc::new(l.clone()),
                        keep: Keep::default(),
                        y: 3.0,
                        around: None,
                    };
                    for (li, line) in l.lines.iter().enumerate().filter(|(_, line)| line.frags.is_empty()) {
                        let base = indent_start + if li == 0 { first_line } else { 0.0 };
                        let factor = if align == Align::Center { 0.5 } else { 1.0 };
                        let expected = base + (100.0 - indent_end - base).max(0.0) * factor;
                        assert_eq!(l.caret(&mut ctx, &spec, line.start, false), (expected, li), "{align:?}, {text:?}, line {li}");
                        assert_eq!(caret_rect(&mut ctx, &p, 7.0, 11.0, line.start, false), (7.0 + expected, 14.0 + line.top, line.height));
                        let rects = selection_rects(&mut ctx, &p, 7.0, 11.0, line.start, line.end, true);
                        assert!(rects.contains(&(7.0 + expected, 14.0 + line.top, 5.0, line.height)), "{align:?}, {text:?}: {rects:?}");

                        // A typed 5 px glyph takes half/all its width off the aligned origin.
                        let mut typed_text = text.to_string();
                        typed_text.insert(line.start as usize, 'x');
                        let mut typed = ParaSpec::plain(&typed_text, s);
                        typed.align = align;
                        typed.indent_start = indent_start;
                        typed.indent_end = indent_end;
                        typed.first_line = first_line;
                        let typed_layout = layout(&mut ctx, &typed, 100.0);
                        assert_eq!(typed_layout.lines[li].frags[0].x + 5.0 * factor, expected);
                    }
                }
            }
        }
    }

    #[test]
    fn empty_list_line_caret_starts_after_the_label() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        for (align, expected) in [(Align::Left, 24.0), (Align::Center, 57.0), (Align::Right, 90.0)] {
            let mut spec = ParaSpec::plain("", s);
            spec.align = align;
            spec.indent_start = 24.0;
            spec.indent_end = 10.0;
            spec.first_line = -24.0;
            spec.label = Some(Label { text: "1.".into(), style: s });
            let l = layout(&mut ctx, &spec, 100.0);
            assert_eq!(l.caret(&mut ctx, &spec, 0, false), (expected, 0));
            let mut typed = ParaSpec::plain("x", s);
            typed.align = align;
            typed.indent_start = spec.indent_start;
            typed.indent_end = spec.indent_end;
            typed.first_line = spec.first_line;
            typed.label = spec.label.clone();
            let typed_layout = layout(&mut ctx, &typed, 100.0);
            let shift = match align {
                Align::Center => 2.5,
                Align::Right => 5.0,
                _ => 0.0,
            };
            assert_eq!(typed_layout.lines[0].frags[1].x + shift, expected);
        }
    }

    /// Each text frag on a line: its text, x, width and direction.
    fn frags_of(spec: &ParaSpec, line: &Line) -> Vec<(String, f64, f64, bool)> {
        line.frags
            .iter()
            .filter(|f| matches!(f.kind, FragKind::Text(_)))
            .map(|f| (spec.text[f.start as usize..f.end as usize].to_string(), f.x, f.width, f.rtl))
            .collect()
    }

    #[test]
    fn right_to_left_paragraphs_start_at_the_right() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        // Six letters and a space: 32.5 px.
        let mut spec = ParaSpec::plain("אבג דהו", s);
        spec.rtl = true;
        spec.align = Align::Right;
        let l = layout(&mut ctx, &spec, 100.0);
        assert_eq!(frags_of(&spec, &l.lines[0]), vec![("אבג דהו".into(), 67.5, 32.5, true)]);
        // The caret starts at the right and moves left as the text goes on.
        assert_eq!(l.caret(&mut ctx, &spec, 0, false).0, 100.0);
        assert_eq!(l.caret(&mut ctx, &spec, 2, false).0, 95.0);
        assert_eq!(l.caret(&mut ctx, &spec, spec.text.len() as u32, false).0, 67.5);
        assert_eq!(l.offset_at(&mut ctx, &spec, 0, 99.0), 0);
        assert_eq!(l.offset_at(&mut ctx, &spec, 0, 94.0), 2);
        assert_eq!(l.offset_at(&mut ctx, &spec, 0, 10.0), spec.text.len() as u32);

        // Indents count from the right; "left" alignment is the far side.
        spec.indent_start = 20.0;
        let l = layout(&mut ctx, &spec, 100.0);
        assert_eq!(frags_of(&spec, &l.lines[0])[0].1, 47.5);
        spec.align = Align::Left;
        spec.indent_end = 10.0;
        let l = layout(&mut ctx, &spec, 100.0);
        assert_eq!(frags_of(&spec, &l.lines[0])[0].1, 10.0);
        spec.align = Align::Center;
        let l = layout(&mut ctx, &spec, 100.0);
        assert_eq!(frags_of(&spec, &l.lines[0])[0].1, 28.75);

        // An empty line's caret stands at the right.
        let mut empty = ParaSpec::plain("", s);
        empty.rtl = true;
        empty.align = Align::Right;
        empty.indent_start = 15.0;
        let l = layout(&mut ctx, &empty, 100.0);
        assert_eq!(l.caret(&mut ctx, &empty, 0, false).0, 85.0);
    }

    #[test]
    fn right_to_left_wrapping_justification_labels_and_tabs() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let mut spec = ParaSpec::plain("אאאא בבבב גגגג", s);
        spec.rtl = true;
        spec.align = Align::Justify;
        let l = layout(&mut ctx, &spec, 45.0);
        assert_eq!(lines_text(&spec, &l), vec!["אאאא בבבב ", "גגגג"]);
        // The first line fills the width, from the right; the last starts at the right.
        let first = &frags_of(&spec, &l.lines[0])[0];
        assert!(first.3 && (first.1 - (45.0 - first.2)).abs() < 1e-9, "{first:?}");
        assert_eq!(frags_of(&spec, &l.lines[1])[0].1, 25.0);

        // A list label hangs at the right, the text starts left of it.
        let mut spec = ParaSpec::plain("אב", s);
        spec.rtl = true;
        spec.align = Align::Right;
        spec.indent_start = 24.0;
        spec.first_line = -24.0;
        spec.label = Some(Label { text: "1.".into(), style: s });
        let l = layout(&mut ctx, &spec, 100.0);
        let label = &l.lines[0].frags[0];
        assert!(matches!(label.kind, FragKind::Label { .. }) && label.rtl);
        assert_eq!((label.x, label.width), (90.0, 10.0));
        assert_eq!(frags_of(&spec, &l.lines[0])[0].1, 66.0);

        // Tab stops count from the right too.
        let mut spec = ParaSpec::plain("א\tב", s);
        spec.rtl = true;
        spec.align = Align::Right;
        spec.default_tab = 48.0;
        let l = layout(&mut ctx, &spec, 500.0);
        let f = frags_of(&spec, &l.lines[0]);
        assert_eq!((f[0].1, f[1].1), (495.0, 447.0));
    }

    #[test]
    fn numbers_joined_by_a_slash_read_from_the_right_in_a_right_to_left_run() {
        let (mut host, mut measure, mut styles, s) = setup();
        let props = RunProps { size: Some(FontSize::from_points(7.5)), rtl: Some(true), ..Default::default() };
        let run = styles.add(&mut measure, TextStyle::from_props(&props, 10.0, &|_| Rgba { rgb: Rgb::BLACK, alpha: 1.0 }));
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        // What's shown, from left to right.
        let mut shown = |text: &str, style: StyleId| {
            let mut spec = ParaSpec::plain(text, style);
            spec.rtl = true;
            let l = layout(&mut ctx, &spec, 200.0);
            let mut frags = frags_of(&spec, &l.lines[0]);
            frags.sort_by(|a, b| a.1.total_cmp(&b.1));
            frags.into_iter().map(|f| f.0).collect::<String>()
        };
        assert_eq!((shown("78/265", run), shown("24-9", run)), ("265/78".into(), "9-24".into()));
        assert_eq!(shown("אב 2024-2025.", run), ".2025-2024אב ");
        for same in ["2025-12-22", "17/10/1445", "1-800-555-0100", "3.5-4.5"] {
            assert_eq!(shown(same, run), same);
        }
        // As Word does, only in such a run, and not in a name in Latin letters.
        assert_eq!((shown("78/265", s), shown("A/78/265", run), shown("1,5", run)), ("78/265".into(), "A/78/265".into(), "1,5".into()));
    }

    #[test]
    fn mixed_directions_reorder_by_the_bidi_algorithm() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        // English inside Hebrew: the Hebrew before it is rightmost, the English keeps its order.
        let mut spec = ParaSpec::plain("אבג abc דהו", s);
        spec.rtl = true;
        spec.align = Align::Right;
        let l = layout(&mut ctx, &spec, 100.0);
        assert_eq!(
            frags_of(&spec, &l.lines[0]),
            vec![("אבג ".into(), 82.5, 17.5, true), ("abc".into(), 67.5, 15.0, false), (" דהו".into(), 50.0, 17.5, true)]
        );
        let abc = "אבג ".len() as u32;
        // In the English the caret moves right; where the runs meet it follows the text before.
        assert_eq!(l.caret(&mut ctx, &spec, abc, false).0, 82.5);
        assert_eq!(l.caret(&mut ctx, &spec, abc + 1, false).0, 72.5);
        assert_eq!(l.caret(&mut ctx, &spec, abc + 3, false).0, 82.5);
        assert_eq!(l.offset_at(&mut ctx, &spec, 0, 73.0), abc + 1);
        assert_eq!(l.offset_at(&mut ctx, &spec, 0, 56.0), spec.text.len() as u32 - 2);

        // Numbers in right-to-left text read left to right; the full stop ends up at the left.
        let mut spec = ParaSpec::plain("אבג 123.", s);
        spec.rtl = true;
        spec.align = Align::Right;
        let l = layout(&mut ctx, &spec, 100.0);
        assert_eq!(
            frags_of(&spec, &l.lines[0]),
            vec![("אבג ".into(), 82.5, 17.5, true), ("123".into(), 67.5, 15.0, false), (".".into(), 62.5, 5.0, true)]
        );

        // Hebrew inside an English paragraph runs right to left in place.
        let spec = ParaSpec::plain("ab אבג cd", s);
        let l = layout(&mut ctx, &spec, 100.0);
        assert_eq!(
            frags_of(&spec, &l.lines[0]),
            vec![("ab ".into(), 0.0, 12.5, false), ("אבג".into(), 12.5, 15.0, true), (" cd".into(), 27.5, 12.5, false)]
        );
        // Two letters into the Hebrew: 5 px left of its right edge.
        assert_eq!(l.caret(&mut ctx, &spec, 3 + 2, false).0, 22.5);
        // Plain left-to-right text isn't touched.
        let spec = ParaSpec::plain("ab cd", s);
        let l = layout(&mut ctx, &spec, 100.0);
        assert!(!l.lines[0].bidi && !l.lines[0].frags[0].rtl);
    }

    #[test]
    fn mixed_lines_keep_their_place() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let starts = |spec: &ParaSpec, l: &ParaLayout| frags_of(spec, &l.lines[0]).iter().map(|f| f.1).fold(f64::INFINITY, f64::min);
        let ends = |spec: &ParaSpec, l: &ParaLayout| frags_of(spec, &l.lines[0]).iter().map(|f| f.1 + f.2).fold(0.0, f64::max);
        // Centered: "abc אבג" is 32.5 px.
        let mut spec = ParaSpec::plain("abc אבג", s);
        spec.align = Align::Center;
        let l = layout(&mut ctx, &spec, 100.0);
        assert_eq!(starts(&spec, &l), 33.75);
        // Indented, and after a list label.
        let mut spec = ParaSpec::plain("see שלום here", s);
        spec.indent_start = 24.0;
        spec.first_line = -24.0;
        spec.label = Some(Label { text: "1.".into(), style: s });
        let l = layout(&mut ctx, &spec, 200.0);
        assert_eq!(starts(&spec, &l), 24.0);
        // After a right tab.
        let mut spec = ParaSpec::plain("a\tאבג abc", s);
        spec.tabs = vec![Tab { pos: 200.0, kind: TabKind::Right, leader: None }];
        let l = layout(&mut ctx, &spec, 500.0);
        let after: Vec<_> = frags_of(&spec, &l.lines[0]).into_iter().skip(1).collect();
        assert_eq!(after.iter().map(|f| f.1 + f.2).fold(0.0, f64::max), 200.0, "{after:?}");
        // A right-to-left paragraph's start indent, and its far-side alignment.
        let mut spec = ParaSpec::plain("אבג abc דהו", s);
        spec.rtl = true;
        spec.align = Align::Right;
        spec.indent_start = 20.0;
        let l = layout(&mut ctx, &spec, 100.0);
        assert_eq!(ends(&spec, &l), 80.0);
        let mut spec = ParaSpec::plain("abc דהו", s);
        spec.rtl = true;
        let l = layout(&mut ctx, &spec, 100.0);
        assert_eq!(starts(&spec, &l), 0.0);
        // Justified: the space ending the line isn't stretched.
        // 45 px of text on a 50 px line: 2.5 px more for each of the two spaces inside it, and
        // the trailing one hangs 2.5 px past the end.
        let mut spec = ParaSpec::plain("abc אבג dd ee", s);
        spec.align = Align::Justify;
        let l = layout(&mut ctx, &spec, 50.0);
        let first = frags_of(&spec, &l.lines[0]);
        assert_eq!(first.iter().map(|f| f.1 + f.2).fold(0.0, f64::max), 52.5, "{first:?}");
    }

    #[test]
    fn selections_across_directions_cover_each_piece() {
        use crate::display::selection_rects;
        use crate::flow::{Keep, ParaBox};
        use crate::pos::Path;
        use std::sync::Arc;

        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let mut spec = ParaSpec::plain("אבג abc דהו", s);
        spec.rtl = true;
        spec.align = Align::Right;
        let l = layout(&mut ctx, &spec, 100.0);
        let p =
            ParaBox { path: Path::top(0), spec: Arc::new(spec.clone()), layout: Arc::new(l), keep: Keep::default(), y: 0.0, around: None };
        // From the second Hebrew letter to the middle of the English: two pieces apart.
        let from = 2;
        let to = "אבג a".len() as u32;
        let rects = selection_rects(&mut ctx, &p, 0.0, 0.0, from, to, false);
        assert_eq!(rects, vec![(67.5, 0.0, 5.0, 10.0), (82.5, 0.0, 12.5, 10.0)]);
        // Everything: one rectangle, a little past the end at the left.
        let rects = selection_rects(&mut ctx, &p, 0.0, 0.0, 0, spec.text.len() as u32, true);
        assert_eq!(rects, vec![(45.0, 0.0, 55.0, 10.0)]);
    }

    #[test]
    fn words() {
        assert_eq!(word_at("hello, world", 2), (0, 5));
        assert_eq!(word_at("hello, world", 5), (0, 5));
        assert_eq!(word_at("hello, world", 7), (7, 12));
        assert_eq!(word_move("hello, world", 0, true), 5);
        assert_eq!(word_move("hello, world", 5, true), 12);
        assert_eq!(word_move("hello, world", 12, false), 7);
        assert_eq!(word_move("hello, world", 7, false), 0);
        // Hebrew with points, and an abbreviation with gershayim, are each one word.
        let pointed = "שָׁלוֹם עוֹלָם";
        assert_eq!(word_at(pointed, 2), (0, "שָׁלוֹם".len() as u32));
        assert_eq!(word_move(pointed, 0, true), "שָׁלוֹם".len() as u32);
        let abbr = "של צה״ל היום";
        assert_eq!(word_at(abbr, "של צ".len() as u32), ("של ".len() as u32, "של צה״ל".len() as u32));
    }

    #[test]
    fn layout_keys_follow_content() {
        let (_, _, _, s) = setup();
        let a = ParaSpec::plain("abc", s);
        let mut b = a.clone();
        assert_eq!(a.key(100.0), b.key(100.0));
        assert_ne!(a.key(100.0), a.key(101.0));
        b.align = Align::Center;
        assert_ne!(a.key(100.0), b.key(100.0));
    }

    #[test]
    fn simple_ascii_breaks_match_uax14() {
        for s in ["", " ", "   ", "hello", "  hello", "hello  ", "a b c", "  a  b  123  ", "foo123 bar456"] {
            assert!(is_simple_ascii_words(s), "{s:?}");
            let expected: Vec<usize> = linebreaks(s)
                .filter(|(_, o)| *o == BreakOpportunity::Allowed || *o == BreakOpportunity::Mandatory)
                .map(|(i, _)| i)
                .collect();
            let b = s.as_bytes();
            let mut got = Vec::new();
            let mut p = 0;
            while p < b.len() {
                while p < b.len() && b[p] != b' ' {
                    p += 1;
                }
                while p < b.len() && b[p] == b' ' {
                    p += 1;
                }
                got.push(p);
            }
            assert_eq!(got, expected, "mismatch for {s:?}");
        }
    }

    #[test]
    fn place_split_uses_logarithmic_measurements_and_exact_breaks() {
        use crate::measure::Font;
        struct CountHost(FixedMeasurer, usize, usize);
        impl Measurer for CountHost {
            fn width(&mut self, font: &Font, text: &str) -> f64 {
                self.1 += 1;
                self.2 += text.len();
                self.0.width(font, text)
            }
            fn metrics(&mut self, font: &Font) -> Metrics {
                self.0.metrics(font)
            }
            fn monotonic_ascii(&self) -> bool {
                true
            }
        }
        let (_, mut measure, mut styles, s) = setup();
        let mut host = CountHost(FixedMeasurer::default(), 0, 0);
        // Distinct chars prevent cache aliasing so total examined bytes reflects real hashing work.
        let url: String = (0..4000).map(|i| (b'a' + (i % 26) as u8) as char).collect();
        let l = {
            let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
            let spec = ParaSpec::plain(&url, s);
            layout(&mut ctx, &spec, 100.0)
        };
        assert_eq!(l.lines.len(), 200);
        for (idx, line) in l.lines.iter().enumerate() {
            assert_eq!((line.start, line.end), ((idx * 20) as u32, ((idx + 1) * 20) as u32));
        }
        // Galloping + binary search examines O(N log L) bytes (~15x N), not O(N^2 / L) (~400,000+ bytes).
        assert!(host.2 < 100_000, "expected subquadratic examined bytes, got {} bytes across {} calls", host.2, host.1);

        // Non-ASCII shaped text whose prefix width shrinks preserves sequential break behavior.
        struct NonMonotonic;
        impl Measurer for NonMonotonic {
            fn width(&mut self, _font: &Font, text: &str) -> f64 {
                match text.chars().count() {
                    1 => 94.14,
                    2 => 103.56,
                    3 => 87.50,
                    n => n as f64 * 40.0,
                }
            }
            fn metrics(&mut self, _font: &Font) -> Metrics {
                Metrics { ascent: 8.0, descent: 2.0, gap: 0.0 }
            }
        }
        let (_, mut nm_measure, mut nm_styles, ns) = setup();
        let mut nm_host = NonMonotonic;
        let mut ctx = Ctx { host: &mut nm_host, measure: &mut nm_measure, styles: &mut nm_styles };
        let l_ar = layout(&mut ctx, &ParaSpec::plain("بلاكم", ns), 10.0);
        // At 10px (0.1x of 100px width): 1 char = 9.414 <= 10.0, 2 chars = 10.356 > 10.0, 3 chars = 8.750.
        // Sequential splitting breaks after 1 char.
        assert_eq!(&"بلاكم"[l_ar.lines[0].start as usize..l_ar.lines[0].end as usize], "ب");

        // Custom measurers that do not opt into `monotonic_ascii()` also keep sequential ASCII splitting.
        // Prefixes 1..=5 measure 9.0, 9.5, 10.5, 9.0, 20.0 at 10px: galloping (1, 2, 4) would skip
        // index 3's overflow and take 4 chars, whereas sequential splitting breaks after 2 chars.
        struct NonMonotonicAscii;
        impl Measurer for NonMonotonicAscii {
            fn width(&mut self, _font: &Font, text: &str) -> f64 {
                match text.len() {
                    1 => 90.0,
                    2 => 95.0,
                    3 => 105.0,
                    4 => 90.0,
                    n => n as f64 * 40.0,
                }
            }
            fn metrics(&mut self, _font: &Font) -> Metrics {
                Metrics { ascent: 8.0, descent: 2.0, gap: 0.0 }
            }
        }
        let (_, mut am_measure, mut am_styles, ans) = setup();
        let mut am_host = NonMonotonicAscii;
        let mut ctx = Ctx { host: &mut am_host, measure: &mut am_measure, styles: &mut am_styles };
        let l_ascii_nm = layout(&mut ctx, &ParaSpec::plain("abcde", ans), 10.0);
        assert_eq!(&"abcde"[l_ascii_nm.lines[0].start as usize..l_ascii_nm.lines[0].end as usize], "ab");

        // Single oversized char on an empty line stays on 1 line (no trailing empty wrap).
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let single = ParaSpec::plain("W", s);
        let l_single = layout(&mut ctx, &single, 1.0);
        assert_eq!(l_single.lines.len(), 1);
        assert_eq!((l_single.lines[0].start, l_single.lines[0].end), (0, 1));
    }

    #[test]
    fn a_picture_doesnt_go_over_what_the_text_goes_around() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        // 60 px of room above the gap at the right, 300 px beside it.
        let gap = Gap { x: (300.0, 500.0), y: (60.0, 160.0), table: true, at: None, after: 0 };
        for (before, (w, h)) in [
            ("", (400.0, 120.0)),
            ("", (200.0, 120.0)),
            ("", (400.0, 40.0)),
            ("some text ", (400.0, 120.0)),
            ("some text ", (200.0, 120.0)),
        ] {
            for align in [Align::Left, Align::Right] {
                for rtl in [false, true] {
                    let mut spec = ParaSpec::plain(&format!("{before}\u{fffc} and more text after it"), s);
                    let (a, b) = (before.len() as u32, before.len() as u32 + 3);
                    let end = spec.text.len() as u32;
                    let text = |start, end| Item { start, end, kind: ItemKind::Text(s) };
                    let picture = Item { start: a, end: b, kind: ItemKind::Object { width: w, height: h, depth: 0.0, inline: 1 } };
                    spec.items = [text(0, a), picture, text(b, end)].into_iter().filter(|i| i.start < i.end).collect();
                    (spec.align, spec.rtl, spec.around) = (align, rtl, vec![gap]);
                    let l = layout(&mut ctx, &spec, 500.0);
                    for line in &l.lines {
                        for f in &line.frags {
                            let top = if matches!(f.kind, FragKind::Object { .. }) { line.top + line.baseline - h } else { line.top };
                            // (A space at a line's end hangs past it.)
                            let clear = f.x + f.width <= 303.0 || top + 0.5 >= gap.y.1 || line.top + line.height <= gap.y.0 + 0.5;
                            assert!(clear, "{before:?} {w}x{h} {align:?} rtl {rtl}: {f:?} on a line at {}", line.top);
                        }
                    }
                }
            }
        }
        // Nor one after a list number, which takes some of the room.
        for rtl in [false, true] {
            let mut spec = ParaSpec::plain("\u{fffc}", s);
            spec.items = vec![Item { start: 0, end: 3, kind: ItemKind::Object { width: 280.0, height: 40.0, depth: 0.0, inline: 0 } }];
            (spec.label, spec.indent_start, spec.first_line) = (Some(Label { text: "1.".into(), style: s }), 40.0, -40.0);
            let x = if rtl { (0.0, 200.0) } else { (300.0, 500.0) };
            (spec.rtl, spec.around) = (rtl, vec![Gap { x, y: (0.0, 100.0), table: false, at: None, after: 0 }]);
            assert_eq!(layout(&mut ctx, &spec, 500.0).lines[0].top, 100.0, "rtl {rtl}");
        }
    }

    #[test]
    fn a_line_goes_on_past_what_is_in_the_middle_of_it() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        let around = |x| vec![Gap { x, y: (0.0, 15.0), table: false, at: None, after: 0 }];
        // "aaaa " is 22.5 px wide: four fit in the 100 on each side of the gap.
        let words = "aaaa ".repeat(30);
        for align in [Align::Left, Align::Right, Align::Center, Align::Justify] {
            let spec = ParaSpec { align, around: around((100.0, 200.0)), ..ParaSpec::plain(&words, s) };
            let l = layout(&mut ctx, &spec, 300.0);
            let line = &l.lines[0];
            let [a, b] = &line.frags[..] else { panic!("{line:?}") };
            assert_eq!((line.splits.as_slice(), a.start, a.end, b.start, b.end), (&[1][..], 0, 20, 20, 40));
            // (Without the space each ends with.)
            let (left, right) = match align {
                Align::Left => (0.0, 200.0),
                Align::Right => (12.5, 212.5),
                Align::Center => (6.25, 206.25),
                _ => (0.0, 200.0),
            };
            assert_eq!((a.x, b.x), (left, right), "{align:?}");
            assert_eq!((l.lines[1].top, l.lines[2].top, l.lines[2].splits.len()), (10.0, 20.0, 0));
            // The caret and clicks on either side of it.
            assert_eq!(l.caret(&mut ctx, &spec, 20, false), (b.x, 0));
            assert_eq!(l.offset_at(&mut ctx, &spec, 0, 120.0), 19);
            assert_eq!(l.offset_at(&mut ctx, &spec, 0, 185.0), 20);
            assert_eq!(l.offset_at(&mut ctx, &spec, 0, b.x + 1.0), 20);
        }
        // Not where one side has less than an inch, and an indent only counts for the side it's on.
        for (x, from) in [((60.0, 150.0), 150.0), ((200.0, 260.0), 40.0)] {
            let spec = ParaSpec { indent_start: 40.0, around: around(x), ..ParaSpec::plain(&words, s) };
            let l = layout(&mut ctx, &spec, 300.0);
            assert_eq!((l.lines[0].splits.len(), l.lines[0].frags[0].x), (0, from));
        }
        // A word too long for one side goes in the other, and one too long for both is broken.
        let text = format!("aaaa {} bbbb", "c".repeat(26));
        let spec = ParaSpec { around: around((110.0, 160.0)), ..ParaSpec::plain(&text, s) };
        let l = layout(&mut ctx, &spec, 300.0);
        assert_eq!((l.lines[0].frags[1].start, l.lines[0].frags[1].x), (5, 160.0));
        let spec = ParaSpec { around: around((110.0, 200.0)), ..ParaSpec::plain(&"c".repeat(50), s) };
        assert_eq!(layout(&mut ctx, &spec, 300.0).lines[0].frags.len(), 2);
    }

    #[test]
    fn text_is_whole_and_clear_of_whatever_is_in_its_way() {
        let (mut host, mut measure, mut styles, s) = setup();
        let mut ctx = Ctx { host: &mut host, measure: &mut measure, styles: &mut styles };
        for seed in 1..=3000u64 {
            let mut state = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15);
            let mut next = |n: u64| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                (state >> 11) % n
            };
            let around: Vec<Gap> = (0..1 + next(4))
                .map(|_| {
                    let (x, y) = (next(500) as f64 - 50.0, next(80) as f64 - 10.0);
                    Gap { x: (x, x + 10.0 + next(200) as f64), y: (y, y + 1.0 + next(60) as f64), table: next(2) == 0, at: None, after: 0 }
                })
                .collect();
            let mut text = String::new();
            for _ in 0..1 + next(60) {
                let kinds = if next(4) == 0 { 6 } else { 4 };
                let word = ["a", "word", "אבגד", "longerwords", "\t", "\n"][next(kinds) as usize];
                text += &word.repeat(if next(30) == 0 { 12 } else { 1 });
                text += " ";
            }
            let mut spec = ParaSpec::plain(&text, s);
            spec.align = [Align::Left, Align::Center, Align::Right, Align::Justify][next(4) as usize];
            (spec.rtl, spec.first_line, spec.indent_start) = (next(3) == 0, next(60) as f64 - 30.0, next(50) as f64);
            spec.around = around;
            let l = layout(&mut ctx, &spec, 400.0);
            let mut at = 0;
            for line in &l.lines {
                assert_eq!(line.start, at, "seed {seed}");
                let mut seen = at;
                for f in line.frags.iter().filter(|_| !line.bidi) {
                    assert_eq!(f.start, seen, "seed {seed}");
                    seen = f.end;
                }
                at = line.end;
                for (k, f) in line.frags.iter().enumerate() {
                    if matches!(f.kind, FragKind::Tab(..)) || f.width > 390.0 {
                        continue;
                    }
                    // (Spaces hang past the end of a line, on its end side.)
                    let shown = spec.text[f.start as usize..f.end as usize].trim_end_matches(' ');
                    let hangs = f.width - ctx.width(s, shown) - f.space * shown.matches(' ').count() as f64;
                    let (x0, x1) = if spec.rtl { (f.x + hangs, f.x + f.width) } else { (f.x, f.x + f.width - hangs) };
                    let hit =
                        |g: &&Gap| g.x.0 < x1 - 0.1 && g.x.1 > x0 + 0.1 && g.y.0 < line.top + line.height - 0.1 && g.y.1 > line.top + 0.1;
                    let tabbed = line.frags[..k].iter().any(|f| matches!(f.kind, FragKind::Tab(..)));
                    assert!(
                        shown.is_empty() || tabbed || spec.around.iter().find(hit).is_none(),
                        "seed {seed}: {f:?} on {line:?} {:?}",
                        spec.around
                    );
                }
            }
            assert_eq!(at as usize, text.len(), "seed {seed}");
        }
    }
}
