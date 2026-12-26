//! Tables.

use crate::odf::text::{borders, shade, sides};
use crate::odf::{percent, twips, Element};
use crate::word::model::{Block, Border, Cell, Inline, Merge, Paragraph, Row, Sides, Table, Width};

use super::{Odt, Place};

/// Word opens no table with more columns.
const MOST_COLUMNS: usize = 63;

/// A cell that goes on in the rows below it.
#[derive(Clone)]
struct Down {
    rows: usize,
    span: usize,
    cell: Cell,
}

fn count(e: &Element, name: &str) -> usize {
    e.attr(name).and_then(|v| v.parse::<usize>().ok()).unwrap_or(1).max(1)
}

impl<'a> Odt<'a> {
    fn table_props(&self, family: &str, e: &Element, group: &str) -> Option<&'a Element> {
        self.scope.styles.style(family, e.attr("table:style-name")?)?.child(group)
    }

    pub fn table(&mut self, e: &'a Element, out: &mut Vec<Block>) {
        let props = self.table_props("table", e, "style:table-properties");
        let get = |name: &str| props.and_then(|p| p.attr(name));
        let mut breaks = false;
        if self.place == Place::Body {
            let page =
                e.attr("table:style-name").and_then(|n| self.scope.styles.style("table", n)).and_then(|s| s.attr("style:master-page-name"));
            let page = page.filter(|p| !p.is_empty());
            let number = get("style:page-number").and_then(|n| n.parse().ok());
            let starts = page.is_some_and(|p| self.start_page(p, number, out));
            breaks = !starts && (page.is_some() || get("fo:break-before") == Some("page") || std::mem::take(&mut self.pages.break_next));
            if breaks {
                self.pages.number += 1;
                self.next_page(out);
            }
            self.pages.break_next = get("fo:break-after") == Some("page");
        }

        let mut widths: Vec<(Option<i32>, f64)> = Vec::new();
        self.columns(e, &mut widths);
        let mut rows: Vec<(&'a Element, bool)> = Vec::new();
        table_rows(e, false, &mut rows);
        if widths.is_empty() {
            let most = rows
                .iter()
                .take(100)
                .map(|r| r.0.elements().map(|c| count(c, "table:number-columns-repeated").min(MOST_COLUMNS)).sum())
                .max();
            widths = vec![(None, 1.0); most.unwrap_or(1).clamp(1, MOST_COLUMNS)];
        }
        let edge = |name: &str| get(name).or_else(|| get("fo:margin")).and_then(twips).unwrap_or(0);
        let (left, right) = (edge("fo:margin-left"), edge("fo:margin-right"));
        let (inserted, deleted) = (self.inserting.last().map(|i| i.1.clone()), self.deleting.clone());
        let align = get("table:align").unwrap_or("margins");
        let full = self.width.saturating_sub(left).saturating_sub(right).max(200);
        let own = get("style:rel-width")
            .and_then(percent)
            .map(|p| (p / 100.0 * self.width as f64) as i32)
            .or_else(|| get("style:width").and_then(twips));
        let width = if align == "margins" { full } else { own.filter(|w| *w > 0).unwrap_or(full) };
        let grid = grid(&widths, width);
        let mut table = Table {
            width: Some(Width::Twips(grid.iter().sum())),
            align: match align {
                "center" => Some("center"),
                "right" => Some("right"),
                _ => None,
            },
            indent: Some(left).filter(|l| *l != 0 && matches!(align, "left" | "margins")),
            padding: Sides { top: Some(0), left: Some(0), bottom: Some(0), right: Some(0) },
            fixed: true,
            rtl: matches!(get("style:writing-mode"), Some("rl-tb" | "rl")),
            ..Table::default()
        };
        let behind = get("fo:background-color").and_then(shade);
        let mut down: Vec<Option<Down>> = vec![None; grid.len()];
        for (row, header) in rows {
            let repeated = count(row, "table:number-rows-repeated").min(self.repeats / grid.len().max(1)).max(1);
            for _ in 0..repeated {
                self.repeats = self.repeats.saturating_sub(grid.len());
                let done = self.row(row, header, &grid, &mut down, behind);
                // Rows after the first that can't be at the top of every page.
                table.rows.push(done);
                if out.len() + table.rows.len() > 200_000 {
                    break;
                }
            }
        }
        if inserted.is_some() || deleted.is_some() {
            for r in &mut table.rows {
                (r.inserted, r.deleted) = (inserted.clone(), deleted.clone());
            }
        }
        // Only the first rows can be headers.
        let first = table.rows.iter().position(|r| !r.header).unwrap_or(table.rows.len());
        table.rows.iter_mut().skip(first).for_each(|r| r.header = false);
        if first == table.rows.len() {
            table.rows.iter_mut().for_each(|r| r.header = false);
        }
        // A cell can't go down past the last row.
        table.grid = grid;
        if breaks {
            if let Some(Block::Paragraph(p)) = table.rows.first_mut().and_then(|r| r.cells.first_mut()).and_then(|c| c.blocks.first_mut()) {
                p.para.page_break_before = Some(true);
            }
        }
        // Word has no space around tables: it's the paragraph before's and the one after's.
        let above = edge("fo:margin-top");
        if let Some(Block::Paragraph(p)) = out.last_mut().filter(|_| above > 0) {
            let style = p.para.style.as_ref().and_then(|id| self.doc.styles.iter().find(|s| s.id == *id));
            let before = p.para.after.or_else(|| style?.para.after).unwrap_or(0);
            p.para.after = Some(before.saturating_add(above));
        } else if above > 0 && out.is_empty() {
            let mut space = super::page::small();
            space.para.before = Some(above);
            out.push(Block::Paragraph(space));
        }
        if !self.waiting.is_empty() {
            let waiting: Vec<Inline> = std::mem::take(&mut self.waiting);
            if let Some(Block::Paragraph(p)) = table.rows.first_mut().and_then(|r| r.cells.first_mut()).and_then(|c| c.blocks.first_mut()) {
                p.content.splice(0..0, waiting);
            } else {
                self.waiting = waiting;
            }
        }
        out.push(Block::Table(table));
    }

    /// Each column's width, and its share where that's what the file has.
    fn columns(&self, e: &Element, out: &mut Vec<(Option<i32>, f64)>) {
        for c in e.elements() {
            match c.name.as_str() {
                "table:table-column" => {
                    let props = self.table_props("table-column", c, "style:table-column-properties");
                    let width = props.and_then(|p| p.attr("style:column-width")).and_then(twips).filter(|w| *w > 0);
                    let share =
                        props.and_then(|p| p.attr("style:rel-column-width")).and_then(|v| v.trim_end_matches('*').parse::<f64>().ok());
                    for _ in 0..count(c, "table:number-columns-repeated").min(MOST_COLUMNS) {
                        if out.len() < MOST_COLUMNS {
                            out.push((width, share.filter(|s| *s > 0.0 && s.is_finite()).unwrap_or(1.0)));
                        }
                    }
                }
                "table:table-columns" | "table:table-header-columns" | "table:table-column-group" => self.columns(c, out),
                _ => {}
            }
        }
    }

    fn row(
        &mut self,
        e: &'a Element,
        header: bool,
        grid: &[i32],
        down: &mut [Option<Down>],
        behind: Option<crate::word::model::Shade>,
    ) -> Row {
        let props = self.table_props("table-row", e, "style:table-row-properties");
        let get = |name: &str| props.and_then(|p| p.attr(name));
        let exact = get("style:row-height").and_then(twips).filter(|h| *h > 0);
        let mut row = Row {
            height: exact.or_else(|| get("style:min-row-height").and_then(twips)).filter(|h| *h > 0),
            exact_height: exact.is_some(),
            header,
            cant_split: get("fo:keep-together") == Some("always"),
            ..Row::default()
        };
        let behind = get("fo:background-color").and_then(shade).or(behind);
        let mut at = 0;
        // The cells above that go on down here.
        let go_on = |at: &mut usize, row: &mut Row, down: &mut [Option<Down>]| {
            while let Some(above) = down.get_mut(*at).and_then(|d| d.as_mut()).filter(|d| d.rows > 0) {
                above.rows -= 1;
                *at += above.span;
                row.cells.push(Cell { down: Merge::Continue, ..above.cell.clone() });
            }
        };
        for c in e.elements() {
            let covered = c.name == "table:covered-table-cell";
            if c.name != "table:table-cell" && !covered {
                continue;
            }
            for _ in 0..count(c, "table:number-columns-repeated").min(MOST_COLUMNS) {
                if covered {
                    // Under the cell above, or beside the one before, which has its columns already. Text
                    // in it doesn't show.
                    go_on(&mut at, &mut row, down);
                    continue;
                }
                go_on(&mut at, &mut row, down);
                if at >= grid.len() {
                    // Past what Word can have: the last cell takes its text.
                    let mut blocks = Vec::new();
                    self.cell_blocks(c, grid.last().copied().unwrap_or(1000), &mut blocks);
                    if let Some(last) = row.cells.last_mut() {
                        last.blocks.extend(blocks);
                    }
                    continue;
                }
                let free = down[at..].iter().take_while(|d| d.as_ref().is_none_or(|d| d.rows == 0)).count().max(1);
                let span = count(c, "table:number-columns-spanned").min(grid.len() - at).min(free);
                let mut cell = self.cell(c, grid[at..at + span].iter().sum(), behind);
                cell.span = span as u32;
                let rows = count(c, "table:number-rows-spanned");
                if rows > 1 {
                    cell.down = Merge::Start;
                    down[at] = Some(Down { rows: rows - 1, span, cell: Cell { blocks: Vec::new(), ..cell.clone() } });
                }
                row.cells.push(cell);
                at += span;
            }
        }
        // Word counts a row's least height without the space in its cells.
        if let Some(height) = row.height.as_mut().filter(|_| !row.exact_height) {
            let most = |side: fn(&Sides<i32>) -> Option<i32>| row.cells.iter().filter_map(|c| side(&c.padding)).max().unwrap_or(0);
            *height = height.saturating_sub(most(|p| p.top)).saturating_sub(most(|p| p.bottom)).max(0);
        }
        go_on(&mut at, &mut row, down);
        row.after = grid.len().saturating_sub(at) as u32;
        // Every column goes on, even in a row that leaves some out.
        for d in down.iter_mut().skip(at).flatten() {
            d.rows = 0;
        }
        row
    }

    fn cell(&mut self, e: &'a Element, width: i32, behind: Option<crate::word::model::Shade>) -> Cell {
        let props = self.table_props("table-cell", e, "style:table-cell-properties");
        let mut out = Cell { width: Some(Width::Twips(width)), shade: behind, ..Cell::default() };
        let mut inner = width;
        if let Some(p) = props {
            let line = |b: Option<Border>| b.filter(|b| *b != Border::NONE).map(|b| Border { space: 0, ..b });
            let [top, left, bottom, right] = borders(p).map(line);
            out.borders = Sides { top, left, bottom, right };
            let [top, left, bottom, right] = sides(p, "fo:padding").map(|v| v.and_then(twips).filter(|v| *v > 0));
            out.padding = Sides { top, left, bottom, right };
            inner = width.saturating_sub(left.unwrap_or(0)).saturating_sub(right.unwrap_or(0));
            out.shade = p.attr("fo:background-color").and_then(shade).filter(|s| s.fill != crate::word::model::Ink::Auto).or(behind);
            out.align = match p.attr("style:vertical-align") {
                Some("middle") => Some("center"),
                Some("bottom") => Some("bottom"),
                _ => None,
            };
            out.direction = match p.attr("style:writing-mode") {
                Some("tb-rl" | "tb") => Some("tbRl"),
                Some("bt-lr") => Some("btLr"),
                _ => None,
            };
        }
        self.cell_blocks(e, inner.max(200), &mut out.blocks);
        out
    }

    fn cell_blocks(&mut self, e: &'a Element, width: i32, out: &mut Vec<Block>) {
        let whole = std::mem::replace(&mut self.width, width);
        let place = if self.place == Place::Body { Place::Cell } else { self.place };
        let place = std::mem::replace(&mut self.place, place);
        self.blocks(e, out);
        if !self.waiting.is_empty() {
            let waiting = std::mem::take(&mut self.waiting);
            match out.last_mut() {
                Some(Block::Paragraph(p)) => p.content.extend(waiting),
                _ => out.push(Block::Paragraph(Paragraph { content: waiting, ..Paragraph::default() })),
            }
        }
        self.place = place;
        self.width = whole;
    }
}

fn table_rows<'a>(e: &'a Element, header: bool, out: &mut Vec<(&'a Element, bool)>) {
    for r in e.elements() {
        match r.name.as_str() {
            "table:table-row" => out.push((r, header)),
            "table:table-header-rows" => table_rows(r, true, out),
            "table:table-rows" | "table:table-row-group" => table_rows(r, header, out),
            _ => {}
        }
    }
}

/// The columns' widths in twips, to come to this together.
fn grid(widths: &[(Option<i32>, f64)], whole: i32) -> Vec<i32> {
    let known = widths.iter().all(|w| w.0.is_some());
    let share = |w: &(Option<i32>, f64)| if known { w.0.unwrap_or(0) as f64 } else { w.1 };
    let all: f64 = widths.iter().map(share).sum();
    // Lengths that nearly come to it are more exact than shares.
    if known && (all - whole as f64).abs() < whole as f64 * 0.02 {
        return widths.iter().map(|w| w.0.unwrap_or(0)).collect();
    }
    widths.iter().map(|w| ((share(w) / all * whole as f64).round() as i32).max(20)).collect()
}
