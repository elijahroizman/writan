//! Tables that float (`w:tblpPr`): where the file puts them. One placed from the text is placed by
//! the engine as the text is laid out ([`office_engine::floats`]). One placed on the page needs
//! to know its page, which is only known once the pages are cut, so they're cut again after.

use office_core::model::{Block, Body, Table};
use office_core::units::Emu;
use office_core::xml::{ns, Element};
use office_engine::floats::{self, Fixed, TableFloat};
use office_engine::flow::BlockBox;
use office_engine::measure::Measurer;
use office_engine::para::Ctx;
use office_engine::pos::Pos;
use office_engine::FxHashMap;

use super::extras::twips_px;
use super::resolve::emu_px;
use super::{paginate, part_at, PagePart, WordView};
use crate::sections::Section;

/// The least room beside a table that text goes into, in pixels (an inch).
const BESIDE: f64 = 96.0;

/// How often the pages are cut again before every table still moving goes in the text.
const MOST_ROUNDS: usize = 60;

/// What a table's place is measured from, across the page, in pixels.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PageRoom {
    pub width: f64,
    pub left: f64,
    /// The height of a page's text.
    pub text_height: f64,
    /// Its text is in columns. A table keeps to the one it's in, for the text of the next.
    pub columns: bool,
    /// Its tables can float.
    pub floats: bool,
}

impl PageRoom {
    pub(super) fn of(s: &Section, floats: bool) -> PageRoom {
        let height = emu_px(Emu(s.page_height.0 - s.margin_top.0 - s.margin_bottom.0)).max(24.0);
        let columns = s.column_boxes().len() > 1;
        PageRoom { width: emu_px(s.page_width), left: emu_px(s.margin_left), text_height: height, columns, floats }
    }

    pub(super) fn key(&self) -> ([u64; 3], bool, bool) {
        ([self.width, self.left, self.text_height].map(f64::to_bits), self.columns, self.floats)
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
/// it. One that leaves no room beside it, right where it's anchored, is as good as in the text,
/// where it can go on over pages.
pub(super) fn of_table(t: &Table, own: f64, width: f64, page: PageRoom) -> Option<(f64, Option<TableFloat>)> {
    let p = position(t).filter(|_| page.floats)?;
    let px = |k: &str| p.attr_ns(ns::W, k).and_then(|v| v.parse::<i64>().ok()).map_or(0.0, twips_px);
    let on = p.attr_ns(ns::W, "horzAnchor") == Some("page");
    let across = if on && !page.columns { (-page.left, page.width) } else { (0.0, width) };
    let mut x = along(across, own, p.attr_ns(ns::W, "tblpXSpec"), px("tblpX"));
    if page.columns {
        x = x.min(width - own).max(0.0);
    }
    let on_page = p.attr_ns(ns::W, "vertAnchor") != Some("text");
    let float = TableFloat {
        down: if on_page { 0.0 } else { px("tblpY").max(0.0) },
        gaps: ["topFromText", "rightFromText", "bottomFromText", "leftFromText"].map(|k| px(k).max(0.0)),
        // (Leaving room for a line of text beside or under it, or of a footnote.)
        most: page.text_height - 2.0 * super::NOTE_SEPARATOR - 24.0,
        on_page,
    };
    let beside = (x - float.gaps[3]).max(width - x - own - float.gaps[1]);
    let in_text = !on_page && beside < BESIDE && float.down < 24.0;
    Some((x, (!in_text).then_some(float)))
}

type Places = FxHashMap<usize, Fixed>;

impl WordView {
    /// Places the tables that float on their pages and cuts the pages again, until both agree.
    /// They can chase each other over a page's end: the table pushes its own paragraph to the
    /// next page, which brings the text back. One still moving a few rounds after those before it
    /// settled goes in the text. The ones after it move with it, and get rounds of their own.
    pub(super) fn settle_floats(&mut self, host: &mut dyn Measurer) {
        let mut last: Vec<Places> = vec![Places::default(); self.sections.len()];
        let mut in_text: Vec<Places> = last.clone();
        let (mut settled, mut rounds) = (None, 0);
        for round in 1.. {
            let mut want = self.float_places();
            for (want, kept) in want.iter_mut().zip(&in_text) {
                want.extend(kept);
            }
            let moved = |si: usize| {
                let (now, before) = (&want[si], &last[si]);
                let differs = move |k: &&usize| !matches!((now.get(k), before.get(k)), (Some(a), Some(b)) if near(a, b));
                now.keys().chain(before.keys()).filter(differs).copied().collect::<Vec<_>>()
            };
            let moved: Vec<Vec<usize>> = (0..want.len()).map(moved).collect();
            if moved.iter().all(Vec::is_empty) {
                return;
            }
            let first = moved.iter().enumerate().find_map(|(si, m)| Some((si, *m.iter().min()?)));
            rounds = if first > settled { 1 } else { rounds + 1 };
            settled = settled.max(first);
            if rounds == 4 || round >= MOST_ROUNDS {
                let all = moved.iter().enumerate().flat_map(|(si, m)| m.iter().map(move |&i| (si, i)));
                for (si, i) in all.filter(|&at| Some(at) == first || round >= MOST_ROUNDS) {
                    let sits = Fixed { y: None, page: (0.0, 0.0), in_text: true };
                    in_text[si].insert(i, sits);
                    want[si].insert(i, sits);
                }
                (settled, rounds) = (None, 0);
            }
            for (si, places) in want.iter().enumerate() {
                self.place_floats(host, si, places);
            }
            let (pages, cache) = paginate::paginate_incremental(self, host, None, None);
            self.pages = pages;
            self.pagination_cache = cache;
            last = want;
        }
    }

    fn place_floats(&mut self, host: &mut dyn Measurer, si: usize, places: &Places) {
        let WordView { sections, cache, measure, styles, extras, .. } = self;
        let sf = &mut sections[si];
        if places.is_empty() && sf.flow.floats.is_empty() {
            return;
        }
        let width = emu_px(sf.section.text_width()).max(24.0);
        let mut ctx = Ctx { host, measure, styles };
        let (height, floats) = floats::place(&mut ctx, cache, &mut sf.flow.blocks, width, !extras.adds_spacing, places);
        (sf.flow.height, sf.flow.floats) = (height, floats);
    }

    /// Where each section's tables that float go, with the pages as they are now cut.
    fn float_places(&self) -> Vec<Places> {
        let blocks: &[Block] = match &self.doc.body {
            Body::Flow { blocks } => blocks,
            _ => &[],
        };
        let places = |(si, sf): (usize, &super::SectionFlow)| {
            let mut out = Places::default();
            for &i in &sf.flow.floats {
                let (BlockBox::Table(t), Some(Block::Table(model))) = (&sf.flow.blocks[i], blocks.get(sf.first as usize + i)) else {
                    continue;
                };
                let Some((float, at)) = t.floating() else { continue };
                let (page, part) = part_at(&self.pages, si, at);
                let p = &self.pages[page];
                let last = p.parts().filter(|q| q.section == si).last() == Some(part)
                    && self.pages.get(page + 1).is_none_or(|next| next.section != si);
                let end = if last { part.top + part.notes_bottom - part.body_y } else { part.bottom };
                let stretch = (part.top, end);
                if float.on_page {
                    let s = &sf.section;
                    let Some(pos) = position(model) else { continue };
                    let down = if pos.attr_ns(ns::W, "vertAnchor") == Some("page") {
                        (0.0, p.height)
                    } else {
                        let top = emu_px(s.margin_top);
                        (top, p.height - top - emu_px(s.margin_bottom))
                    };
                    let offset = pos.attr_ns(ns::W, "tblpY").and_then(|v| v.parse::<i64>().ok()).map_or(0.0, twips_px);
                    let y = along(down, t.height, pos.attr_ns(ns::W, "tblpYSpec"), offset);
                    out.insert(i, Fixed { y: Some(part.top + y - part.body_y), page: stretch, in_text: false });
                } else if !last && t.y + t.height + float.gaps[2] > part.bottom + 0.01 {
                    // The page ends beside it: the text on the next one has nothing to go around.
                    out.insert(i, Fixed { y: None, page: stretch, in_text: false });
                }
            }
            out
        };
        self.sections.iter().enumerate().map(places).collect()
    }

    /// The position at a point of a page in a table that floats there.
    pub(super) fn hit_float(&mut self, host: &mut dyn Measurer, parts: &[PagePart], x: f64, y: f64) -> Option<Pos> {
        let WordView { sections, measure, styles, .. } = self;
        let mut ctx = Ctx { host, measure, styles };
        parts.iter().find_map(|p| sections[p.section].flow.hit_float(&mut ctx, x - p.body_x, y - p.body_y + p.top, (p.top, p.bottom)))
    }
}

fn near(a: &Fixed, b: &Fixed) -> bool {
    let close = |a: f64, b: f64| (a - b).abs() < 0.01;
    let y = match (a.y, b.y) {
        (Some(a), Some(b)) => close(a, b),
        (a, b) => a.is_none() && b.is_none(),
    };
    a.in_text == b.in_text && y && close(a.page.0, b.page.0) && close(a.page.1, b.page.1)
}
