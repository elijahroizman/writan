//! Drawings placed on the page rather than in the text (`wp:anchor`), in the body, headers and
//! footers and table cells. They are drawn with the page their anchor is on, and text
//! doesn't wrap around them here. Their markup stays as it is in the file.

use office_core::formats::{diagram, dml};
use office_core::model::{Block, Document, Inline};
use office_core::opc::rels::Relationships;
use office_core::opc::Package;
use office_core::units::Emu;
use office_core::xml::{ns, Element};
use office_engine::display::{self, Item};
use office_engine::flow::{BlockBox, FlowLayout, ParaBox};
use office_engine::para::{x_in_line, Ctx};
use office_engine::{pos, text};

use super::{diagram_item, resolve::emu_px, Page, StoryId};
use crate::sections::Section;
use crate::word;

/// A box drawings are placed against: x, y, width and height, in page pixels.
#[derive(Copy, Clone, Debug)]
struct Area {
    x: f64,
    y: f64,
    w: f64,
    h: f64,
}

/// What an anchored drawing can be placed against on its page.
struct Place {
    /// Odd-numbered pages have their inside edge at the left.
    odd: bool,
    page: Area,
    /// Inside the page's margins.
    margin: Area,
    /// The text column, or the table cell, the anchor is in.
    column: Area,
    /// The anchor's paragraph's top, and the line and the character it sits at.
    para_y: f64,
    line_y: f64,
    char_x: f64,
}

impl Place {
    /// Where a drawing `size` long goes along one axis (`wp:positionH`, `wp:positionV`).
    fn along(&self, position: Option<&Element>, horizontal: bool, size: f64) -> f64 {
        let Some(el) = position else { return if horizontal { self.column.x } else { self.para_y } };
        let (page, margin, column) = (self.page, self.margin, self.column);
        let from = el.attr("relativeFrom").unwrap_or(if horizontal { "column" } else { "paragraph" });
        let (start, extent) = if horizontal {
            let left = (page.x, margin.x - page.x);
            let right = (margin.x + margin.w, page.x + page.w - margin.x - margin.w);
            match from {
                "page" => (page.x, page.w),
                "margin" => (margin.x, margin.w),
                "leftMargin" => left,
                "rightMargin" => right,
                "insideMargin" => [right, left][self.odd as usize],
                "outsideMargin" => [left, right][self.odd as usize],
                "character" => (self.char_x, 0.0),
                _ => (column.x, column.w),
            }
        } else {
            let above = (page.y, margin.y - page.y);
            let below = (margin.y + margin.h, page.y + page.h - margin.y - margin.h);
            match from {
                "page" => (page.y, page.h),
                "margin" => (margin.y, margin.h),
                "topMargin" => above,
                "bottomMargin" => below,
                "insideMargin" => [below, above][self.odd as usize],
                "outsideMargin" => [above, below][self.odd as usize],
                "line" => (self.line_y, 0.0),
                _ => (self.para_y, 0.0),
            }
        };
        if let Some(align) = el.child(ns::WP, "align").map(|a| a.text()) {
            let far = match align.trim() {
                "center" => 0.5,
                "right" | "bottom" => 1.0,
                "inside" if horizontal && !self.odd => 1.0,
                "outside" if !horizontal || self.odd => 1.0,
                _ => 0.0,
            };
            return start + (extent - size) * far;
        }
        // Word 2010's share of the length it's measured from, in thousandths of a percent.
        let share = if horizontal { "pctPosHOffset" } else { "pctPosVOffset" };
        if let Some(pct) = el.elements().find_map(|e| find(e, share)).and_then(|e| e.text().trim().parse::<f64>().ok()) {
            return start + extent * pct / 100_000.0;
        }
        start + el.child(ns::WP, "posOffset").and_then(|o| o.text().trim().parse::<f64>().ok()).unwrap_or(0.0) / 9525.0
    }
}

/// The first element named `local` in `el`, itself included, in whatever namespace.
fn find<'a>(el: &'a Element, local: &str) -> Option<&'a Element> {
    if el.local == local {
        return Some(el);
    }
    el.elements().find_map(|e| find(e, local))
}

/// The anchored drawings in a run, but not the ones inside a text box, or the older markup kept
/// for older versions of Word (`mc:Fallback`).
fn anchors<'a>(el: &'a Element, out: &mut Vec<&'a Element>) {
    if el.is(ns::WP, "anchor") {
        out.push(el);
        return;
    }
    if !matches!(el.local.as_str(), "Fallback" | "pict" | "object" | "txbxContent") {
        el.elements().for_each(|e| anchors(e, out));
    }
}

/// A story's floating drawings on one page: those behind its text, and those over it.
pub(super) struct Floating<'a> {
    doc: &'a Document,
    page: &'a Page,
    /// The width of the page's text.
    text_width: f64,
    margin_bottom: f64,
    story: StoryId,
    behind: Vec<(f64, Item)>,
    over: Vec<(f64, Item)>,
}

/// The part a story's markup is in, which its pictures' relationships belong to.
fn story_part(doc: &Document, pkg: &Package, story: StoryId) -> Option<String> {
    let main = pkg.main_part().ok()?;
    match story {
        StoryId::Body => Some(main),
        StoryId::Story(i) => Some(word(doc)?.headers.get(i)?.part.clone()),
        // Word keeps floating drawings out of notes.
        StoryId::Note(_) => None,
    }
}

struct Source<'a> {
    pkg: &'a Package,
    part: String,
    rels: std::sync::Arc<Relationships>,
}

impl<'a> Floating<'a> {
    pub fn new(doc: &'a Document, page: &'a Page, section: &Section, story: StoryId) -> Self {
        let (text_width, margin_bottom) = (emu_px(section.text_width()), emu_px(section.margin_bottom));
        Floating { doc, page, text_width, margin_bottom, story, behind: Vec::new(), over: Vec::new() }
    }

    /// Finds the drawings anchored in the part of `flow` within `rows`, whose top left is at (`x`, `y`) on
    /// the page. `blocks` is the story's.
    pub fn collect(&mut self, ctx: &mut Ctx, blocks: &[Block], flow: &FlowLayout, at: (f64, f64), rows: (f64, f64)) {
        let Some(pkg) = &self.doc.package else { return };
        let Some(part) = story_part(self.doc, pkg, self.story) else { return };
        let Ok(rels) = pkg.rels_shared(&part) else { return };
        let column = Area { x: at.0, y: self.page.body_y, w: self.text_width, h: 0.0 };
        self.flow(ctx, &Source { pkg, part, rels }, blocks, flow, at, rows, (column, false));
    }

    /// The drawings behind the text and over it, each from the bottom one up.
    pub fn layers(mut self) -> (Vec<Item>, Vec<Item>) {
        for list in [&mut self.behind, &mut self.over] {
            list.sort_by(|a, b| a.0.total_cmp(&b.0));
        }
        let items = |list: Vec<(f64, Item)>| list.into_iter().map(|(_, item)| item).collect();
        (items(self.behind), items(self.over))
    }

    #[allow(clippy::too_many_arguments)]
    fn flow(
        &mut self,
        ctx: &mut Ctx,
        src: &Source,
        blocks: &[Block],
        flow: &FlowLayout,
        (x, y): (f64, f64),
        rows: (f64, f64),
        column: (Area, bool),
    ) {
        let start = flow.blocks.partition_point(|b| b.bottom_y() <= rows.0 - 0.01);
        for b in &flow.blocks[start..] {
            if b.top_y() >= rows.1 - 0.01 {
                break;
            }
            match b {
                BlockBox::Para(p) => self.para(ctx, src, blocks, p, (x, y), rows, column),
                BlockBox::Table(t) => t.for_each_cell_in_y_range(rows.0 - t.y, rows.1 - t.y, |cell| {
                    let (dx, dy) = (t.x + cell.x + cell.look.margins[3], t.y + cell.y + cell.content_y);
                    let w = cell.width - cell.look.margins[1] - cell.look.margins[3];
                    let area = Area { x: x + dx, y: y + t.y + cell.y, w, h: cell.height };
                    self.flow(ctx, src, blocks, &cell.content, (x + dx, y + dy), (rows.0 - dy, rows.1 - dy), (area, true));
                }),
                BlockBox::Preview { y: top, flow, blocks, .. } => {
                    self.flow(ctx, src, blocks, flow, (x, y + top), (rows.0 - top, rows.1 - top), column)
                }
                BlockBox::Empty { .. } => {}
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    fn para(
        &mut self,
        ctx: &mut Ctx,
        src: &Source,
        blocks: &[Block],
        pb: &ParaBox,
        (x, y): (f64, f64),
        rows: (f64, f64),
        (column, in_cell): (Area, bool),
    ) {
        let Some(p) = pos::para(blocks, &pb.path) else { return };
        let mut offset = 0;
        for inline in &p.content {
            let at = offset;
            offset += text::inline_len(inline);
            let Inline::Raw { xml } = inline else { continue };
            let mut found = Vec::new();
            anchors(xml, &mut found);
            if found.is_empty() {
                continue;
            }
            // Drawn on the page with the line its anchor is on.
            let line = &pb.layout.lines[pb.layout.line_of(at, false)];
            let top = pb.y + line.top;
            if top < rows.0 - 0.01 || top >= rows.1 - 0.01 {
                continue;
            }
            let page = Area { x: 0.0, y: 0.0, w: self.page.width, h: self.page.height };
            let margin = Area {
                x: self.page.body_x,
                y: self.page.body_y,
                w: self.text_width,
                h: self.page.height - self.page.body_y - self.margin_bottom,
            };
            let place = Place {
                odd: self.page.number % 2 == 1,
                page,
                margin,
                column,
                para_y: y + pb.y.max(rows.0),
                line_y: y + top,
                char_x: x + x_in_line(ctx, &pb.spec, line, at),
            };
            for anchor in found {
                // A drawing laid out in its table cell takes the cell for the page.
                let off = |v: &str| matches!(v, "0" | "false" | "off");
                let place = if in_cell && !anchor.attr("layoutInCell").is_some_and(off) {
                    &Place { page: column, margin: column, ..place }
                } else {
                    &place
                };
                self.anchor(ctx, src, anchor, place);
            }
        }
    }

    fn anchor(&mut self, ctx: &mut Ctx, src: &Source, anchor: &Element, place: &Place) {
        let extent = |k: &str| Emu(anchor.child(ns::WP, "extent").and_then(|e| e.attr(k)).and_then(|v| v.parse().ok()).unwrap_or(0));
        let (cx, cy) = (extent("cx"), extent("cy"));
        let (w, h) = (emu_px(cx), emu_px(cy));
        let x = display::r(place.along(anchor.child(ns::WP, "positionH"), true, w));
        let y = display::r(place.along(anchor.child(ns::WP, "positionV"), false, h));
        let item = if let Some(data) = anchor.path(ns::A, &["graphic", "graphicData"]).filter(|d| diagram::is_diagram(d)) {
            diagram_item(office_slides::view::paint_diagram(self.doc, ctx, &src.part, data, (cx, cy), w, h), x, y, w, h)
        } else {
            let blip = anchor.descendant(ns::A, "blip").and_then(|b| b.attr_ns(ns::R, "embed"));
            let Some(media) = blip.and_then(|id| src.pkg.target(&src.part, src.rels.get(id)?)) else { return };
            Item::Image { x, y, w: display::r(w), h: display::r(h), media, crop: dml::read_src_rect(anchor), id: None }
        };
        let order = anchor.attr("relativeHeight").and_then(|v| v.parse().ok()).unwrap_or(0.0);
        let behind = matches!(anchor.attr("behindDoc"), Some("1" | "true" | "on"));
        if behind { &mut self.behind } else { &mut self.over }.push((order, item));
    }
}
