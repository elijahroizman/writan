//! Comments on paper: listed on pages of their own, or the notes that always show, where they are.

use std::sync::Arc;

use office_core::formats::xlsx::comments;
use office_core::model::CellRef;
use office_core::xml::Element;
use office_engine::display::{self, r, Item, NoObjects, Sink};
use office_engine::flow::{BlockBox, FlowLayout, Keep, ParaBox};
use office_engine::measure::Measurer;
use office_engine::para::{Ctx, ParaSpec};
use office_engine::pos::Path;

use super::page_setup::CommentsAs;
use super::{style_of, Grid, SheetsView};
use crate::{CellFormat, Font};

/// Between two comments, in pixels.
const GAP: f64 = 14.0;
/// The size of a note's text where its box doesn't say, in points.
const NOTE_PT: f64 = 9.0;

/// Where a note's box is, from where it is from its cell.
fn note_box(grid: &Grid, at: CellRef, [c0, x0, r0, y0, c1, x1, r1, y1]: [i64; 8]) -> (f64, f64, f64, f64) {
    let place = |from: u32, by: i64| (i64::from(from) + by).clamp(0, i64::from(u32::MAX)) as u32;
    let (left, right) = (grid.x(place(at.col, c0)) + x0 as f64, grid.x(place(at.col, c1)) + x1 as f64);
    let (top, bottom) = (grid.y(place(at.row, r0)) + y0 as f64, grid.y(place(at.row, r1)) + y1 as f64);
    (left, top, (right - left).max(8.0), (bottom - top).max(8.0))
}

impl SheetsView {
    /// Where the notes that print on the sheet are, if they do.
    pub(super) fn printed_notes(&self, sheet: usize, grid: &Grid) -> Vec<(f64, f64, f64, f64)> {
        if self.page_setup(sheet).comments != CommentsAs::OnSheet {
            return Vec::new();
        }
        let place = |c: &Element| Some(note_box(grid, comments::cell(c)?, comments::shown_box(c)?));
        self.comment_els(sheet).filter_map(place).collect()
    }

    /// Lays out text, some of it bold, `width` pixels across.
    fn lay_out(&mut self, host: &mut dyn Measurer, pieces: &[(&str, bool)], font: &Font, width: f64) -> FlowLayout {
        let mut ctx = Ctx { host, measure: &mut self.measure, styles: &mut self.styles };
        let mut spec: Option<ParaSpec> = None;
        for (text, bold) in pieces.iter().filter(|p| !p.0.is_empty()) {
            let format = CellFormat { font: Font { bold: *bold, ..font.clone() }, ..CellFormat::default() };
            let style = style_of(&self.doc, ctx.styles, ctx.measure, &format);
            let spec = spec.get_or_insert_with(|| ParaSpec::plain("", style));
            let start = spec.text.len() as u32;
            spec.text.push_str(text);
            spec.items.extend(ParaSpec::plain(text, style).items.into_iter().map(|mut item| {
                item.start += start;
                item.end += start;
                item
            }));
        }
        let Some(spec) = spec.map(Arc::new) else {
            return FlowLayout { height: 0.0, floats: Vec::new(), may_float: false, blocks: Vec::new() };
        };
        let layout = self.cache.layout(&mut ctx, &spec, width);
        let height = layout.height;
        let block = BlockBox::Para(ParaBox { path: Path::top(0), spec, layout, keep: Keep::default(), y: 0.0, around: None });
        FlowLayout { height, floats: Vec::new(), may_float: false, blocks: vec![block] }
    }

    fn draw(&mut self, host: &mut dyn Measurer, flow: &FlowLayout, x: f64, y: f64, out: &mut Vec<Item>) {
        let mut ctx = Ctx { host, measure: &mut self.measure, styles: &mut self.styles };
        let links = |_: &Path, _: u32| None;
        let mut sink = Sink { objects: &mut NoObjects, links: &links, out };
        display::paint_flow(&mut ctx, flow, x, y, (f64::MIN, f64::MAX), &mut sink);
    }

    /// A sheet's comments as they're listed after its pages, each page `width` by `height` pixels.
    pub fn comment_pages(&mut self, host: &mut dyn Measurer, sheet: usize, width: f64, height: f64) -> Vec<Vec<Item>> {
        let font = crate::excel(&self.doc).and_then(|x| x.styles.normal_font()).cloned().unwrap_or_default();
        let mut pages: Vec<Vec<Item>> = Vec::new();
        let mut y = f64::INFINITY;
        for c in self.comments(sheet) {
            let cell = CellRef::new(c.row, c.col).to_string();
            let what = if c.note { "Note: " } else { "Comment: " };
            let mut said = vec![(what, c.first.author, c.first.text)];
            said.extend(c.replies.into_iter().map(|p| ("Reply: ", p.author, p.text)));
            let mut lines = vec![self.lay_out(host, &[("Cell: ", true), (&cell, false)], &font, width)];
            for (what, author, text) in &said {
                // Excel starts a note with who wrote it.
                let by = if author.is_empty() || text.starts_with(&format!("{author}:")) { String::new() } else { format!("{author}: ") };
                lines.push(self.lay_out(host, &[(what, true), (&by, false), (text, false)], &font, width));
            }
            let mut gap = GAP;
            for (i, flow) in lines.iter().enumerate() {
                // Its cell stays with the start of what it says.
                let first = |f: &FlowLayout| match f.blocks.first() {
                    Some(BlockBox::Para(p)) => p.layout.lines.first().map_or(0.0, |l| l.top + l.height),
                    _ => 0.0,
                };
                let needs = if i == 0 { flow.height + lines.get(1).map_or(0.0, first) } else { first(flow) };
                if y + gap + needs > height {
                    pages.push(Vec::new());
                    (y, gap) = (0.0, 0.0);
                }
                let mut from = 0.0;
                y += gap;
                // As much as fits on each page, a whole number of lines.
                loop {
                    let to = match flow.blocks.first() {
                        Some(BlockBox::Para(p)) => {
                            let ends = p.layout.lines.iter().map(|l| l.top + l.height);
                            ends.rev().find(|end| *end > from && y + end - from <= height)
                        }
                        _ => None,
                    };
                    let to = to.unwrap_or(flow.height).max(from);
                    let mut items = Vec::new();
                    self.draw(host, flow, 0.0, -from, &mut items);
                    let whole = from == 0.0 && to >= flow.height - 0.5;
                    let out = pages.last_mut().expect("a page was started");
                    out.push(Item::Group {
                        x: 0.0,
                        y: r(y),
                        w: r(width),
                        h: r(to - from),
                        rot: 0.0,
                        fh: false,
                        fv: false,
                        clip: !whole,
                        id: None,
                        items,
                    });
                    y += to - from;
                    from = to;
                    if from >= flow.height - 0.5 {
                        break;
                    }
                    pages.push(Vec::new());
                    y = 0.0;
                }
                gap = 0.0;
            }
        }
        pages
    }

    /// The notes that always show, in the sheet's pixels.
    pub fn shown_notes(&mut self, host: &mut dyn Measurer, sheet: usize) -> Vec<Item> {
        let shown: Vec<(CellRef, [i64; 8], String)> =
            self.comment_els(sheet).filter_map(|c| Some((comments::cell(c)?, comments::shown_box(c)?, comments::said(c)))).collect();
        if shown.is_empty() {
            return Vec::new();
        }
        let grid = self.grid(sheet).clone();
        let normal = crate::excel(&self.doc).and_then(|x| x.styles.normal_font()).cloned().unwrap_or_default();
        let font = Font { size: Some(NOTE_PT), ..normal };
        let mut out = Vec::new();
        for (at, place, text) in shown {
            let (left, top, w, h) = note_box(&grid, at, place);
            let x = if grid.rtl { grid.x(grid.cols) - left - w } else { left };
            let mut items = vec![Item::Rect { x: 0.0, y: 0.0, w: r(w), h: r(h), fill: Some("#ffffe1".into()) }];
            let flow = self.lay_out(host, &[(&text, false)], &font, (w - 8.0).max(1.0));
            self.draw(host, &flow, 4.0, 3.0, &mut items);
            out.push(Item::Group { x: r(x), y: r(top), w: r(w), h: r(h), rot: 0.0, fh: false, fv: false, clip: true, id: None, items });
            out.push(Item::Path {
                x: r(x),
                y: r(top),
                d: format!("M0 0H{}V{}H0Z", r(w), r(h)),
                fill: None,
                stroke: Some("#000000".into()),
                sw: 1.0,
                dash: "solid",
                ink: false,
            });
        }
        out
    }

    /// A paint style like `style` in black, for printing in black and white.
    pub fn black_style(&mut self, style: u32) -> u32 {
        let mut own = self.styles.get(office_engine::para::StyleId(style)).clone();
        own.color = office_core::drawing::Rgba { rgb: office_core::drawing::Rgb::BLACK, alpha: 1.0 };
        own.highlight = None;
        self.styles.add(&mut self.measure, own).0
    }
}

#[cfg(test)]
mod tests {
    use office_core::model::Kind;
    use office_engine::measure::FixedMeasurer;

    use super::super::page_setup::{ErrorsAs, PagePatch};
    use super::super::CommentOp;
    use super::*;

    fn note(v: &mut SheetsView, row: u32, text: &str) {
        let id = format!("{{00000000-0000-0000-0000-{row:012}}}");
        let date = "2026-12-27T09:00:00.00Z".to_string();
        v.comment(0, &CommentOp::Add { row, col: 1, note: true, id, author: "Cy".into(), date, text: text.into() }).unwrap();
    }

    fn texts(items: &[Item]) -> String {
        let one = |i: &Item| match i {
            Item::Text { text, .. } => text.clone(),
            Item::Group { items, .. } => texts(items),
            _ => String::new(),
        };
        items.iter().map(one).filter(|t| !t.is_empty()).collect::<Vec<_>>().join("|")
    }

    #[test]
    fn comments_are_listed_on_pages_of_their_own() {
        let mut v = SheetsView::blank(Kind::Sheets);
        assert!(v.comment_pages(&mut FixedMeasurer::default(), 0, 400.0, 300.0).is_empty());
        (0..30).for_each(|row| note(&mut v, row, &format!("note {row}")));
        let pages = v.comment_pages(&mut FixedMeasurer::default(), 0, 400.0, 300.0);
        assert!(pages.len() > 2, "{}", pages.len());
        let all = pages.iter().map(|p| texts(p)).collect::<Vec<_>>().join("|").replace('|', "");
        for row in 0..30 {
            assert!(all.contains(&format!("Cell: B{}", row + 1)) && all.contains(&format!("note {row}")), "{all}");
        }
        let low = |i: &Item| if let Item::Group { y, h, .. } = i { y + h } else { 0.0 };
        assert!(pages.iter().flatten().all(|i| low(i) <= 300.5));
        // One longer than a page goes on over the next, whole lines at a time.
        let mut v = SheetsView::blank(Kind::Sheets);
        note(&mut v, 0, &"word ".repeat(2000));
        let pages = v.comment_pages(&mut FixedMeasurer::default(), 0, 400.0, 300.0);
        assert!(pages.len() > 3 && pages.iter().flatten().all(|i| low(i) <= 300.5));
    }

    #[test]
    fn a_note_beside_the_last_cell_prints_whole() {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.set_input(0, CellRef::new(0, 0), "x");
        note(&mut v, 0, "beside it");
        let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        let name = pkg.part_names().find(|n| n.ends_with(".vml")).unwrap().to_string();
        let shown = String::from_utf8(pkg.part(&name).unwrap().to_vec()).unwrap().replace("visibility:hidden", "visibility:visible");
        pkg.replace(&name, shown.into_bytes()).unwrap();
        let mut v = SheetsView::open(&pkg.to_bytes().unwrap(), "b.xlsx").unwrap();
        let host = &mut FixedMeasurer::default();
        assert_eq!(v.print_ranges(host, 0)[0].range.end, CellRef::new(0, 0));
        v.set_page_setup(0, &PagePatch { comments: Some(CommentsAs::OnSheet), ..Default::default() }).unwrap();
        let end = v.print_ranges(host, 0)[0].range.end;
        let Item::Group { x, y, w, h, .. } = v.shown_notes(host, 0).remove(0) else { panic!("a note") };
        let grid = v.grid(0);
        assert!(grid.x(end.col + 1) >= x + w - 1.0 && grid.y(end.row + 1) >= y + h - 1.0, "{end:?}");
    }

    #[test]
    fn a_page_says_how_errors_and_colors_print() {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.set_input(0, CellRef::new(0, 0), "=1/0");
        let patch = PagePatch {
            black_and_white: Some(true),
            draft: Some(true),
            errors: Some(ErrorsAs::Dashes),
            comments: Some(CommentsAs::AtEnd),
            show_breaks: Some(false),
            ..Default::default()
        };
        v.set_page_setup(0, &patch).unwrap();
        let mut v = SheetsView::open(&v.save().unwrap(), "b.xlsx").unwrap();
        let p = v.page_setup(0);
        assert!(p.black_and_white && p.draft && !p.show_breaks && !p.own, "it still gets its size from Writan");
        assert_eq!((p.errors, p.comments), (ErrorsAs::Dashes, CommentsAs::AtEnd));
        let mut shows = |errors| texts(&v.paint_inner(&mut FixedMeasurer::default(), 0, 0..1, 0..1, false, errors).items);
        assert_eq!([shows(ErrorsAs::Shown), shows(ErrorsAs::Blank), shows(ErrorsAs::Dashes)], ["#DIV/0!", "", "--"]);
        let usual = PagePatch {
            black_and_white: Some(false),
            draft: Some(false),
            errors: Some(ErrorsAs::Shown),
            comments: Some(CommentsAs::None),
            show_breaks: Some(true),
            ..Default::default()
        };
        v.set_page_setup(0, &usual).unwrap();
        let xml = v.sheets()[0].origin.get().unwrap().to_xml_string();
        assert!(!xml.contains("pageSetup") && !xml.contains("autoPageBreaks"), "{xml}");
    }
}
