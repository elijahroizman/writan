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

use super::extras::twips_px;
use super::resolve::emu_px;
use super::{paginate, part_at, PagePart, WordView};
use crate::sections::Section;

/// The least room beside a table that text goes into, in pixels (an inch).
const BESIDE: f64 = 96.0;

/// How often the pages are cut again before every table still moving goes in the text, or the
/// four rounds each table gets where that's more.
const MOST_ROUNDS: usize = 60;

/// What a table's place is measured from, across the page, in pixels.
#[derive(Copy, Clone, Debug, PartialEq)]
pub struct PageRoom {
    pub width: f64,
    pub height: f64,
    pub left: f64,
    /// How far down the paper its text starts, and the height of that text.
    pub top: f64,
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
        let (left, top) = (emu_px(s.margin_left), emu_px(s.margin_top));
        let size = (emu_px(s.page_width), emu_px(s.page_height));
        PageRoom { width: size.0, height: size.1, left, top, text_height: height, columns, floats }
    }

    pub(super) fn key(&self) -> ([u64; 5], bool, bool) {
        ([self.width, self.height, self.left, self.top, self.text_height].map(f64::to_bits), self.columns, self.floats)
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

/// What's known of each table that floats: its section, its place in that one's flow, and where it goes.
type Places = Vec<(usize, usize, Fixed)>;

/// Goes in the text after all.
const SITS: Fixed = Fixed { y: None, page: (0.0, 0.0), in_text: true };

/// A table placed on a page: its place in [`Places`], and where it is on the paper.
struct OnPaper {
    at: usize,
    page: usize,
    x: (f64, f64),
    y: f64,
    height: f64,
}

impl WordView {
    /// Places the tables that float on their pages and cuts the pages again, until both agree.
    /// They can chase each other over a page's end: the table pushes its own paragraph to the
    /// next page, which brings the text back. One still moving a few rounds after those before it
    /// settled goes in the text. The ones after it move with it, and get rounds of their own.
    pub(super) fn settle_floats(&mut self, host: &mut dyn Measurer) {
        let (mut last, mut in_text) = (Places::new(), Places::new());
        let (mut settled, mut rounds) = (None, 0);
        // Nothing moved in the last round: a table that still leaves something no room goes in the text.
        let mut still = false;
        let most = MOST_ROUNDS.max(4 * self.sections.iter().map(|s| s.flow.floats.len()).sum::<usize>());
        for round in 1.. {
            let (sunk, mut want): (Places, Places) = self.float_places(still).into_iter().partition(|w| w.2.in_text);
            in_text.extend(sunk);
            want.extend(&in_text);
            let mut moved: Vec<(usize, usize)> = Vec::new();
            for (now, before) in [(&want, &last), (&last, &want)] {
                moved.extend(now.iter().filter(|a| !before.iter().any(|b| near(a, b))).map(|a| (a.0, a.1)));
            }
            let Some(&first) = moved.iter().min() else {
                if still {
                    return;
                }
                still = true;
                continue;
            };
            still = false;
            rounds = if Some(first) > settled { 1 } else { rounds + 1 };
            settled = settled.max(Some(first));
            if rounds == 4 || round >= most {
                moved.retain(|&at| at == first || round >= most);
                moved.dedup();
                want.retain(|w| !moved.contains(&(w.0, w.1)));
                in_text.retain(|w| !moved.contains(&(w.0, w.1)));
                in_text.extend(moved.iter().map(|&(si, i)| (si, i, SITS)));
                want.extend(moved.iter().map(|&(si, i)| (si, i, SITS)));
                (settled, rounds) = (None, 0);
            }
            for si in 0..self.sections.len() {
                let places: Vec<(usize, Fixed)> = want.iter().filter(|w| w.0 == si).map(|w| (w.1, w.2)).collect();
                self.place_floats(host, si, &places);
            }
            let (pages, cache) = paginate::paginate_incremental(self, host, None, None);
            self.pages = pages;
            self.pagination_cache = cache;
            last = want;
        }
    }

    fn place_floats(&mut self, host: &mut dyn Measurer, si: usize, places: &[(usize, Fixed)]) {
        let WordView { sections, cache, measure, styles, extras, .. } = self;
        let sf = &mut sections[si];
        if places.is_empty() && sf.flow.floats.is_empty() {
            return;
        }
        let width = super::flow_width(&sf.section);
        let mut ctx = Ctx { host, measure, styles };
        let (height, floats) = floats::place(&mut ctx, cache, &mut sf.flow.blocks, width, !extras.adds_spacing, places);
        (sf.flow.height, sf.flow.floats) = (height, floats);
    }

    /// Moves the tables that would go past the paper's edge to between the margins, clear of the
    /// others placed on their page and its notes. One with no room there goes in the text, where it's split.
    fn keep_on_paper(&self, out: &mut Places, tables: Vec<OnPaper>, settled: bool) {
        let past = |t: &OnPaper| t.y < -0.01 || t.y + t.height > self.pages[t.page].height + 0.01;
        let (past, mut placed): (Vec<OnPaper>, Vec<OnPaper>) = tables.into_iter().partition(past);
        for mut t in past {
            let p = &self.pages[t.page];
            let top = p.body_y - p.repeat.map_or(0.0, |r| r.1);
            let bottom = p.notes_bottom;
            // Its notes are in the way, too, each with the line above them.
            let notes = super::note_places(p).into_iter().map(|n| {
                let (y, height) = (n.y + n.slice.top - super::NOTE_SEPARATOR, n.slice.bottom - n.slice.top + super::NOTE_SEPARATOR);
                OnPaper { at: usize::MAX, page: t.page, x: (n.x, n.x + n.width), y, height }
            });
            let notes: Vec<OnPaper> = notes.collect();
            let (from, down) = (t.y, t.y < 0.0);
            t.y = if down { top } else { bottom - t.height };
            let meets = |t: &OnPaper, o: &OnPaper| {
                o.page == t.page && o.x.0 < t.x.1 && t.x.0 < o.x.1 && o.y < t.y + t.height - 0.01 && t.y < o.y + o.height - 0.01
            };
            while let Some(o) = placed.iter().chain(&notes).find(|o| meets(&t, o)) {
                t.y = if down { o.y + o.height } else { o.y - t.height };
            }
            let place = &mut out[t.at].2;
            if t.y >= top - 0.01 && t.y + t.height <= bottom + 0.01 {
                place.y = place.y.map(|y| y + t.y - from);
                placed.push(t);
            } else if settled {
                // (Until then, what's in its way can still go to another page.)
                *place = SITS;
            }
        }
    }

    /// Where the tables that float go, with the pages as they are now cut: for good, when `settled`.
    fn float_places(&self, settled: bool) -> Places {
        let blocks: &[Block] = match &self.doc.body {
            Body::Flow { blocks } => blocks,
            _ => &[],
        };
        let (mut out, mut on_paper) = (Places::new(), Vec::new());
        for (si, sf) in self.sections.iter().enumerate() {
            for &i in &sf.flow.floats {
                let (BlockBox::Table(t), Some(Block::Table(model))) = (&sf.flow.blocks[i], blocks.get(sf.first as usize + i)) else {
                    continue;
                };
                let Some((float, at)) = t.floating() else { continue };
                let (page, part) = part_at(&self.pages, si, at);
                let p = &self.pages[page];
                // It leaves no room for a row, which can't go on the next page without taking it along.
                if settled && part.body_y + part.content_bottom - part.top > part.notes_bottom + 0.6 {
                    out.push((si, i, SITS));
                    continue;
                }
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
                    let x = part.body_x + t.x;
                    on_paper.push(OnPaper { at: out.len(), page, x: (x, x + t.width), y, height: t.height });
                    out.push((si, i, Fixed { y: Some(part.top + y - part.body_y), page: stretch, in_text: false }));
                } else if !last && t.y + t.height + float.gaps[2] > part.bottom + 0.01 {
                    // The page ends beside it: the text on the next one has nothing to go around.
                    out.push((si, i, Fixed { y: None, page: stretch, in_text: false }));
                }
            }
        }
        self.keep_on_paper(&mut out, on_paper, settled);
        out
    }

    /// The position at a point of a page in a table that floats there.
    pub(super) fn hit_float(&mut self, host: &mut dyn Measurer, parts: &[PagePart], x: f64, y: f64) -> Option<Pos> {
        let WordView { sections, measure, styles, .. } = self;
        let mut ctx = Ctx { host, measure, styles };
        parts.iter().find_map(|p| sections[p.section].flow.hit_float(&mut ctx, x - p.body_x, y - p.body_y + p.top, (p.top, p.bottom)))
    }
}

fn near((sa, ia, a): &(usize, usize, Fixed), (sb, ib, b): &(usize, usize, Fixed)) -> bool {
    let close = |a: f64, b: f64| (a - b).abs() < 0.01;
    let y = match (a.y, b.y) {
        (Some(a), Some(b)) => close(a, b),
        (a, b) => a.is_none() && b.is_none(),
    };
    sa == sb && ia == ib && a.in_text == b.in_text && y && close(a.page.0, b.page.0) && close(a.page.1, b.page.1)
}
