//! Tables: what a row looks like is said apart from what's in it (`\trowd` to `\cellx`).

use crate::word::grid::{grid, GridRow};
use crate::word::model::*;

#[derive(Clone, Default)]
struct CellDef {
    cell: Cell,
    merged: bool,
}

#[derive(Clone, Default)]
pub struct RowDef {
    left: i32,
    ends: Vec<i32>,
    cells: Vec<CellDef>,
    /// The cell whose words are being read, until its side comes.
    now: CellDef,
    row: Row,
    borders: Sides<Border>,
    inside: [Option<Border>; 2],
    padding: Sides<i32>,
    align: Option<&'static str>,
    width: (i32, i32),
    fits: bool,
    rtl: bool,
    spacing: Option<i32>,
    place: Option<TablePlace>,
}

fn side<T>(s: &mut Sides<T>, i: usize) -> Option<&mut Option<T>> {
    [&mut s.top, &mut s.left, &mut s.bottom, &mut s.right].into_iter().nth(i)
}

impl RowDef {
    pub fn cell_border(&mut self, i: usize) -> Option<&mut Option<Border>> {
        let c = &mut self.now.cell;
        match i {
            4 => Some(&mut c.diagonal_down),
            5 => Some(&mut c.diagonal_up),
            i => side(&mut c.borders, i),
        }
    }

    pub fn border(&mut self, i: usize) -> Option<&mut Option<Border>> {
        match i {
            4 | 5 => self.inside.get_mut(i - 4),
            i => side(&mut self.borders, i),
        }
    }

    /// Reads a word about the row or one of its cells. Returns whether it was one.
    pub fn word(&mut self, name: &str, n: i32, color: Ink) -> bool {
        let c = &mut self.now.cell;
        let mut place = |f: &mut dyn FnMut(&mut TablePlace)| {
            f(self.place.get_or_insert_with(|| TablePlace { h_anchor: "text", v_anchor: "text", ..TablePlace::default() }));
        };
        match name {
            "cellx" => {
                // A side before the last one makes no cell.
                let before = self.ends.last().copied().unwrap_or(self.left);
                if self.ends.len() < 63 {
                    self.ends.push(n.max(before));
                    self.cells.push(std::mem::take(&mut self.now));
                }
            }
            "trleft" => self.left = n,
            "trgaph" => {
                let gap = Some(n.clamp(0, 2000));
                (self.padding.left, self.padding.right) = (self.padding.left.or(gap), self.padding.right.or(gap));
            }
            "trrh" => {
                self.row.height = Some(n.saturating_abs()).filter(|h| *h > 0);
                self.row.exact_height = n < 0;
            }
            "trhdr" => self.row.header = true,
            "trkeep" => self.row.cant_split = true,
            "trqc" => self.align = Some("center"),
            "trqr" => self.align = Some("right"),
            "taprtl" | "rtlrow" => self.rtl = true,
            "trautofit" => self.fits = n != 0,
            "trftsWidth" => self.width.0 = n,
            "trwWidth" => self.width.1 = n,
            "trpaddl" => self.padding.left = Some(n),
            "trpaddr" => self.padding.right = Some(n),
            "trpaddt" => self.padding.top = Some(n),
            "trpaddb" => self.padding.bottom = Some(n),
            "trspdl" => self.spacing = Some(n).filter(|n| *n > 0),
            "clmgf" => {}
            "clmrg" => self.now.merged = true,
            "clvmgf" => c.down = Merge::Start,
            "clvmrg" => c.down = Merge::Continue,
            "clvertalc" => c.align = Some("center"),
            "clvertalb" => c.align = Some("bottom"),
            "cltxtbrl" => c.direction = Some("tbRl"),
            "cltxbtlr" => c.direction = Some("btLr"),
            "cltxlrtbv" => c.direction = Some("lrTbV"),
            "cltxtbrlv" => c.direction = Some("tbRlV"),
            "clNoWrap" => c.no_wrap = true,
            "clcbpat" => super::shade_word(&mut c.shade, "fill", n, color),
            "clcfpat" => super::shade_word(&mut c.shade, "front", n, color),
            "clshdng" => super::shade_word(&mut c.shade, "strength", n, color),
            // Word has always taken these two for each other.
            "clpadt" => c.padding.left = Some(n),
            "clpadl" => c.padding.top = Some(n),
            "clpadb" => c.padding.bottom = Some(n),
            "clpadr" => c.padding.right = Some(n),
            "tphcol" => place(&mut |p| p.h_anchor = "text"),
            "tphmrg" => place(&mut |p| p.h_anchor = "margin"),
            "tphpg" => place(&mut |p| p.h_anchor = "page"),
            "tpvpara" => place(&mut |p| p.v_anchor = "text"),
            "tpvmrg" => place(&mut |p| p.v_anchor = "margin"),
            "tpvpg" => place(&mut |p| p.v_anchor = "page"),
            "tposx" | "tposnegx" => place(&mut |p| p.x = n),
            "tposy" | "tposnegy" => place(&mut |p| p.y = n),
            "tposxc" => place(&mut |p| p.x_align = Some("center")),
            "tposxr" => place(&mut |p| p.x_align = Some("right")),
            "tposyc" => place(&mut |p| p.y_align = Some("center")),
            "tposyb" => place(&mut |p| p.y_align = Some("bottom")),
            "tposyt" => place(&mut |p| p.y_align = Some("top")),
            "tdfrmtxtLeft" => place(&mut |p| p.distance[0] = n),
            "tdfrmtxtRight" => place(&mut |p| p.distance[1] = n),
            "tdfrmtxtTop" => place(&mut |p| p.distance[2] = n),
            "tdfrmtxtBottom" => place(&mut |p| p.distance[3] = n),
            _ => return false,
        }
        true
    }
}

/// A table being read: its rows so far, the row's cells, and the cell's blocks.
#[derive(Default)]
pub struct Open {
    pub rows: Vec<(RowDef, Vec<Vec<Block>>)>,
    pub cells: Vec<Vec<Block>>,
    pub blocks: Vec<Block>,
}

impl Open {
    fn close(mut self) -> Vec<Block> {
        // Text in a table with no cells is only text.
        if self.rows.is_empty() && self.cells.is_empty() {
            return self.blocks;
        }
        if !self.blocks.is_empty() {
            self.cells.push(self.blocks);
        }
        // A row cut short looks like the one before.
        if !self.cells.is_empty() {
            let def = self.rows.last().map(|(d, _)| d.clone()).unwrap_or_default();
            self.rows.push((def, self.cells));
        }
        build(self.rows).into_iter().map(Block::Table).collect()
    }
}

/// Puts the tables deeper than `depth` where they belong, and opens those missing.
pub fn settle(tables: &mut Vec<Open>, out: &mut Vec<Block>, depth: usize) {
    while tables.len() > depth {
        let done = tables.pop().map(Open::close).unwrap_or_default();
        tables.last_mut().map_or(&mut *out, |t| &mut t.blocks).extend(done);
    }
    while tables.len() < depth {
        tables.push(Open::default());
    }
}

fn build(rows: Vec<(RowDef, Vec<Vec<Block>>)>) -> Option<Table> {
    let first = &rows.first()?.0;
    let table = Table {
        width: match first.width {
            (2, n) => Some(Width::Percent(n)),
            (3, n) if n > 0 => Some(Width::Twips(n)),
            _ => None,
        },
        align: first.align,
        borders: first.borders,
        inside_h: first.inside[0],
        inside_v: first.inside[1],
        // Without words for it, text goes right up to a cell's side.
        padding: Sides { left: first.padding.left.or(Some(0)), right: first.padding.right.or(Some(0)), ..first.padding },
        spacing: first.spacing.map(|s| s.saturating_mul(2)),
        fixed: !first.fits,
        rtl: first.rtl,
        place: first.place.clone(),
        ..Table::default()
    };
    let rows = rows.into_iter().map(|(mut def, contents)| {
        // More cells than were said get an inch each.
        while def.ends.len() < contents.len() {
            let before = def.ends.last().copied().unwrap_or(def.left);
            def.ends.push(before.saturating_add(1440));
        }
        let mut row = GridRow { edges: vec![def.left], row: def.row, merged: Vec::new() };
        let mut cells = def.cells.into_iter();
        for (blocks, end) in contents.into_iter().zip(def.ends) {
            let c = cells.next().unwrap_or_default();
            row.edges.push(end);
            row.merged.push(c.merged);
            row.row.cells.push(Cell { blocks, ..c.cell });
        }
        row
    });
    Some(grid(table, rows.collect()))
}
