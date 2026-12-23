//! Tables that float (`w:tblpPr`): where the file puts them. They're placed as their page fills
//! ([`super::units`]), or with the rest of a header, footer, note or cell. Text in a frame
//! (`w:framePr`) is laid out as a table that floats with one cell.

use office_core::model::{Block, Document, Paragraph, Table};
use office_core::units::Emu;
use office_core::xml::{ns, Element};
use office_engine::floats::TableFloat;
use office_engine::flow::{self, BlockBox, Cache, FlowLayout, Resolver, TableBox};
use office_engine::measure::Measurer;
use office_engine::para::Ctx;
use office_engine::pos::{Path, Pos};

use super::extras::{twips_px, Extras, FrameProps};
use super::resolve::{emu_px, style_of, WordResolver};
use super::{PagePart, WordView};
use crate::sections::Section;

/// The least room beside a table that text goes into, in pixels (an inch).
const BESIDE: f64 = 96.0;

/// What a table's place is measured from, across the page, in pixels.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PageRoom {
    pub width: f64,
    pub height: f64,
    pub left: f64,
    /// How far down the paper its text starts, and the height of that text.
    pub top: f64,
    pub text_height: f64,
    pub text_width: f64,
    /// Its text is in columns.
    pub columns: bool,
    /// Its tables can float: not those in a content control, which is laid out by itself.
    pub floats: bool,
    /// For a header or footer, where its text starts, down the paper.
    pub story: Option<f64>,
}

impl PageRoom {
    pub(super) fn of(s: &Section) -> PageRoom {
        let height = emu_px(Emu(s.page_height.0 - s.margin_top.0 - s.margin_bottom.0)).max(24.0);
        let columns = s.column_boxes().len() > 1;
        let (left, top) = (emu_px(s.margin_left), emu_px(s.margin_top));
        let size = (emu_px(s.page_width), emu_px(s.page_height));
        PageRoom {
            width: size.0,
            height: size.1,
            left,
            top,
            text_height: height,
            text_width: emu_px(s.text_width()).max(24.0),
            columns,
            floats: true,
            story: None,
        }
    }

    pub(super) fn key(&self) -> ([u64; 7], bool, bool) {
        let story = self.story.unwrap_or(-1.0);
        (
            [self.width, self.height, self.left, self.top, self.text_height, self.text_width, story].map(f64::to_bits),
            self.columns,
            self.floats,
        )
    }
}

fn position(t: &Table) -> Option<&Element> {
    t.origin.get()?.path(ns::W, &["tblPr", "tblpPr"]).filter(|p| !p.attrs.is_empty())
}

/// Where along `(from, size)` something `own` long goes, as the file's alignment or offset says.
fn along((from, size): (f64, f64), own: f64, align: Option<&str>, offset: f64) -> f64 {
    match align {
        Some("center") => from + (size - own) / 2.0,
        Some("right" | "bottom" | "outside") => from + size - own,
        Some("left" | "top" | "inside") => from,
        _ => from + offset,
    }
}

/// What the file calls the parts of where something floats: what it's measured from and how far from it
/// or how it's aligned, across and down.
type Names = [&'static str; 6];
const TABLE: Names = ["horzAnchor", "tblpX", "tblpXSpec", "vertAnchor", "tblpY", "tblpYSpec"];
const FRAME: Names = ["hAnchor", "x", "xAlign", "vAnchor", "y", "yAlign"];

/// Where something `own` wide floats in text `width` wide, as `get` reads it from the file.
fn placed<'a>(
    get: impl Fn(&str) -> Option<&'a str>,
    [h_anchor, x, x_align, v_anchor, y, y_align]: Names,
    gaps: [f64; 4],
    own: f64,
    width: f64,
    page: Option<PageRoom>,
) -> TableFloat {
    let px = |k: &str| get(k).and_then(|v| v.parse::<i64>().ok()).map_or(0.0, twips_px);
    let on = |x_on_paper: bool, across: (f64, f64)| (along(across, own, get(x_align), px(x)), x_on_paper);
    // (In one column, everything counts from its text.)
    let (x, x_on_paper) = match page {
        Some(p) if get(h_anchor) == Some("page") => on(p.columns, (if p.columns { 0.0 } else { -p.left }, p.width)),
        Some(p) if get(h_anchor) == Some("margin") && p.columns => on(true, (p.left, p.text_width)),
        _ => on(false, (0.0, width)),
    };
    let Some(page) = page.filter(|_| get(v_anchor) != Some("text")) else {
        return TableFloat { x, x_on_paper, y: px(y).max(0.0), gaps, ..Default::default() };
    };
    let (from, height) = if get(v_anchor) == Some("page") { (0.0, page.height) } else { (page.top, page.text_height) };
    // Its height isn't known yet, so what's placed by its middle or its bottom waits for that.
    let share = match get(y_align) {
        Some("center") => 0.5,
        Some("bottom" | "outside") => 1.0,
        _ => 0.0,
    };
    let (y, align) = if get(y_align).is_some() { (from, (share, height)) } else { (from + px(y), (0.0, 0.0)) };
    TableFloat { x, x_on_paper, y, y_on_paper: true, align, gaps, through: false }
}

/// Where a table `own` wide in text `width` wide starts, and how it floats, when the file places
/// it. One that leaves no room beside it, right where it's anchored, is as good as in the text.
/// `page` is the page it's on, when it isn't in a cell or a note.
pub(super) fn of_table(t: &Table, own: f64, width: f64, page: Option<PageRoom>) -> Option<(f64, Option<TableFloat>)> {
    let p = position(t).filter(|_| page.is_none_or(|p| p.floats))?;
    let get = |k: &str| p.attr_ns(ns::W, k);
    let gap = |k: &str| get(k).and_then(|v| v.parse::<i64>().ok()).map_or(0.0, twips_px).max(0.0);
    let gaps = ["topFromText", "rightFromText", "bottomFromText", "leftFromText"].map(gap);
    let float = placed(get, TABLE, gaps, own, width, page);
    let TableFloat { x, x_on_paper, .. } = float;
    let beside = (x - gaps[3]).max(width - x - own - gaps[1]);
    let wide = page.is_some_and(|p| p.columns) && own > width + 0.5;
    let in_text = !float.y_on_paper && !x_on_paper && beside < BESIDE && float.y < 24.0 && !wide;
    Some((if x_on_paper { 0.0 } else { x }, (!in_text).then_some(float)))
}

/// Where a frame `own` wide in text `width` wide goes.
fn of_frame(f: &FrameProps, own: f64, width: f64, page: PageRoom) -> TableFloat {
    let gap = |k: &str| f.px(k).unwrap_or(0.0).max(0.0);
    let (across, down) = (gap("hSpace"), gap("vSpace"));
    // One that isn't put anywhere down the page is where its text is.
    let in_line = f.px("y").is_none() && f.get("yAlign").is_none_or(|a| a == "inline");
    let get = |k: &str| match k {
        "vAnchor" if in_line => Some("text"),
        "yAlign" => f.get(k).filter(|a| *a != "inline"),
        _ => f.get(k),
    };
    let mut float = placed(get, FRAME, [down, across, down, across], own, width, Some(page));
    match f.get("wrap") {
        Some("none" | "through") => float.through = true,
        // Nothing goes beside it in its column.
        Some("notBeside") if !float.x_on_paper => {
            float.gaps[3] = across.max(float.x);
            float.gaps[1] = across.max(width - float.x - own);
        }
        _ => {}
    }
    float
}

/// The frames a story's blocks are in.
#[derive(Clone, Copy)]
pub(super) struct Frames<'a> {
    pub(super) doc: &'a Document,
    pub(super) extras: &'a Extras,
    pub(super) story: &'a [Block],
}

impl Frames<'_> {
    /// Where the frame a block is in goes, by its style and its own markup, if it's in one. A content
    /// control is in one when all its paragraphs are.
    pub(super) fn of(&self, block: &Block) -> Option<FrameProps> {
        match block {
            Block::Paragraph(p) => self.of_para(p),
            Block::Raw { preview, .. } => {
                let first = self.of(preview.first()?)?;
                preview[1..].iter().all(|b| self.of(b).as_ref() == Some(&first)).then_some(first)
            }
            Block::Table(_) => None,
        }
    }

    pub(super) fn of_para(&self, p: &Paragraph) -> Option<FrameProps> {
        let own = p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "framePr"]));
        let of_style = || self.extras.para_styles.get(&style_of(self.doc, p)?)?.frame.as_deref();
        let style = if self.extras.framing_styles { of_style() } else { None };
        if own.is_none() && style.is_none() {
            return None;
        }
        let mut props = style.cloned().unwrap_or_default();
        own.iter().for_each(|f| props.overlay(&FrameProps::read(f)));
        Some(props).filter(FrameProps::places)
    }

    /// Whether the block before `at` is in the same frame, `own`.
    fn goes_on(&self, at: usize, own: &FrameProps) -> bool {
        // (A section ends its last paragraph's frame.)
        let ends = |b: &Block| matches!(b, Block::Paragraph(p) if p.origin.get().and_then(|o| o.path(ns::W, &["pPr", "sectPr"])).is_some());
        at.checked_sub(1).map(|k| &self.story[k]).is_some_and(|b| self.of(b).as_ref() == Some(own) && !ends(b))
    }

    /// Where to lay blocks out again from after an edit from `from` on: a frame's first block has all
    /// of its text.
    pub(super) fn start(&self, from: u32) -> u32 {
        let mut at = from as usize;
        if let Some(own) = self.story[..at.min(self.story.len())].last().and_then(|b| self.of(b)) {
            while self.goes_on(at, &own) {
                at -= 1;
            }
        }
        at as u32
    }
}

impl WordResolver<'_> {
    pub(super) fn frames(&self) -> Frames<'_> {
        Frames { doc: self.doc, extras: self.extras, story: self.story }
    }

    /// Whether a paragraph is laid out in a frame, and not where its story goes on.
    pub(super) fn framed(&self, path: &Path, p: &Paragraph) -> bool {
        self.page.is_some_and(|page| page.floats) && path.0.len() == 1 && self.frames().of_para(p).is_some()
    }

    /// See [`Resolver::frame`]. (In a cell, a frame's markup is that of the table, which floats.)
    pub(super) fn frame_box(&mut self, ctx: &mut Ctx, cache: &mut Cache, path: &Path, block: &Block, width: f64) -> Option<BlockBox> {
        let page = self.page.filter(|p| p.floats && path.0.len() == 1)?;
        let (frames, story, at) = (self.frames(), self.story, path.block() as usize);
        let props = frames.of(block)?;
        if frames.goes_on(at, &props) {
            return Some(BlockBox::Empty { path: path.clone(), y: 0.0 });
        }
        let same = |k: &usize| frames.goes_on(*k, &props) && frames.of(&story[*k]).as_ref() == Some(&props);
        let end = at + 1 + (at + 1..story.len()).take_while(same).count();
        let larger = self.larger_spacing();
        let mut lay = |across: f64| {
            let lay = |k: usize| flow::layout_own(ctx, cache, self, &story[k], Path::top(k as u32), across);
            let mut blocks: Vec<BlockBox> = (at..end).map(lay).collect();
            let (height, floats) = flow::settle(ctx, cache, &mut blocks, across, larger, None);
            FlowLayout { blocks, height, floats, ..Default::default() }
        };
        // One without a width is as wide as its text.
        let mut own = props.px("w").unwrap_or(width).max(1.0);
        let mut content = lay(own);
        if props.px("w").is_none() {
            let text = flow::longest_line(&content) + 0.5;
            if text < width {
                own = text;
                content = lay(own);
            }
        }
        let height = (props.px("h").unwrap_or(0.0).max(0.0), props.get("hRule") == Some("exact") && props.px("h").is_some());
        let mut float = of_frame(&props, own, width, page);
        // Its text's border is outside it.
        for frame in content.blocks.iter().filter_map(|b| if let BlockBox::Para(p) = b { p.spec.frame.as_deref() } else { None }) {
            for side in [1, 3] {
                let reach = frame.sides[side].as_ref().map_or(0.0, |s| s.space + s.line.width);
                float.gaps[side] = float.gaps[side].max(props.px("hSpace").unwrap_or(0.0).max(0.0) + reach);
            }
        }
        Some(BlockBox::Table(TableBox::framed(path.clone(), width, own, height, float, content)))
    }
}

impl WordView {
    /// The position at a point of a page in a table that floats there.
    pub(super) fn hit_float(&mut self, host: &mut dyn Measurer, parts: &[PagePart], x: f64, y: f64) -> Option<Pos> {
        let WordView { sections, measure, styles, .. } = self;
        let mut ctx = Ctx { host, measure, styles };
        parts.iter().find_map(|p| sections[p.section].flow.hit_float(&mut ctx, x - p.body_x, y - p.body_y + p.top, (p.top, p.bottom)))
    }
}
