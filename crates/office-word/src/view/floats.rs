//! Tables that float (`w:tblpPr`): where the file puts them. They're placed as their page fills
//! ([`super::units`]), or with the rest of a header, footer, note or cell.

use office_core::model::Table;
use office_core::units::Emu;
use office_core::xml::{ns, Element};
use office_engine::floats::TableFloat;
use office_engine::measure::Measurer;
use office_engine::para::Ctx;
use office_engine::pos::Pos;

use super::extras::twips_px;
use super::resolve::emu_px;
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

/// Where a table `own` wide in text `width` wide starts, and how it floats, when the file places
/// it. One that leaves no room beside it, right where it's anchored, is as good as in the text.
/// `page` is the page it's on, when it isn't in a cell or a note.
pub(super) fn of_table(t: &Table, own: f64, width: f64, page: Option<PageRoom>) -> Option<(f64, Option<TableFloat>)> {
    let p = position(t).filter(|_| page.is_none_or(|p| p.floats))?;
    let px = |k: &str| p.attr_ns(ns::W, k).and_then(|v| v.parse::<i64>().ok()).map_or(0.0, twips_px);
    let (spec, offset) = (p.attr_ns(ns::W, "tblpXSpec"), px("tblpX"));
    let (from, page_y) = (p.attr_ns(ns::W, "horzAnchor"), page.filter(|_| p.attr_ns(ns::W, "vertAnchor") != Some("text")));
    let gaps = ["topFromText", "rightFromText", "bottomFromText", "leftFromText"].map(|k| px(k).max(0.0));
    let on = |x_on_paper: bool, across: (f64, f64)| (along(across, own, spec, offset), x_on_paper);
    // (In one column, everything counts from its text.)
    let (x, x_on_paper) = match page {
        Some(p) if from == Some("page") => on(p.columns, (if p.columns { 0.0 } else { -p.left }, p.width)),
        Some(p) if from == Some("margin") && p.columns => on(true, (p.left, p.text_width)),
        _ => on(false, (0.0, width)),
    };
    let y = match page_y {
        Some(page) => {
            let down = if p.attr_ns(ns::W, "vertAnchor") == Some("page") { (0.0, page.height) } else { (page.top, page.text_height) };
            // Its height isn't known yet, so what's placed by its middle or its bottom waits for that.
            down.0 + if p.attr_ns(ns::W, "tblpYSpec").is_some() { 0.0 } else { px("tblpY") }
        }
        None => px("tblpY").max(0.0),
    };
    let align = page_y.zip(p.attr_ns(ns::W, "tblpYSpec")).map_or((0.0, 0.0), |(page, spec)| {
        let height = if p.attr_ns(ns::W, "vertAnchor") == Some("page") { page.height } else { page.text_height };
        match spec {
            "center" => (0.5, height),
            "bottom" | "outside" => (1.0, height),
            _ => (0.0, height),
        }
    });
    let float = TableFloat { x, x_on_paper, y, y_on_paper: page_y.is_some(), align, gaps };
    let beside = (x - gaps[3]).max(width - x - own - gaps[1]);
    let wide = page.is_some_and(|p| p.columns) && own > width + 0.5;
    let in_text = page_y.is_none() && !x_on_paper && beside < BESIDE && float.y < 24.0 && !wide;
    Some((if x_on_paper { 0.0 } else { x }, (!in_text).then_some(float)))
}

impl WordView {
    /// The position at a point of a page in a table that floats there.
    pub(super) fn hit_float(&mut self, host: &mut dyn Measurer, parts: &[PagePart], x: f64, y: f64) -> Option<Pos> {
        let WordView { sections, measure, styles, .. } = self;
        let mut ctx = Ctx { host, measure, styles };
        parts.iter().find_map(|p| sections[p.section].flow.hit_float(&mut ctx, x - p.body_x, y - p.body_y + p.top, (p.top, p.bottom)))
    }
}
