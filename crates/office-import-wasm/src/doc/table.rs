//! Tables. Each row says where its cells' sides are, and the new format wants one grid for all rows.

use office_legacy::records::{u16_at, u32_at};

use super::props::{across, anchors, border, down, ink, long_list, shade, Changes};
use crate::word::model::*;

#[derive(Clone, Default)]
struct CellProps {
    flags: u16,
    borders: Sides<Border>,
    diagonals: [Option<Border>; 2],
    shade: Option<Shade>,
    padding: Sides<i32>,
    vertical: Option<Merge>,
    align: Option<u8>,
    direction: Option<u16>,
}

/// A row's properties (`TAP`).
#[derive(Clone, Default)]
pub struct RowProps {
    edges: Vec<i32>,
    cells: Vec<CellProps>,
    align: Option<&'static str>,
    height: i32,
    header: bool,
    cant_split: bool,
    borders: Sides<Border>,
    inside: [Option<Border>; 2],
    padding: Sides<i32>,
    spacing: Option<i32>,
    width: Option<Width>,
    fits: bool,
    rtl: bool,
    place: TablePlace,
    placed: bool,
}

/// The cells from the first to before the last that a property is for.
fn range<'a>(cells: &'a mut [CellProps], v: &[u8]) -> &'a mut [CellProps] {
    let (first, last) = (v.first().copied().unwrap_or(0) as usize, v.get(1).copied().unwrap_or(0) as usize);
    let last = last.min(cells.len());
    &mut cells[first.min(last)..last]
}

fn sides<T: Copy>(s: &mut Sides<T>, which: u8, v: T) {
    for (bit, side) in [(1, &mut s.top), (2, &mut s.left), (4, &mut s.bottom), (8, &mut s.right)] {
        if which & bit != 0 {
            *side = Some(v);
        }
    }
}

/// One of a cell's own borders. Nothing there leaves the table's in place, and all ones takes it away.
fn cell_border(v: &[u8]) -> Option<Border> {
    v.iter().any(|b| *b != 0).then(|| if v.starts_with(&[0xFF; 4]) { Border::NONE } else { border(v) })
}

fn width(v: &[u8]) -> Option<Width> {
    let n = u16_at(v, 1)? as i16 as i32;
    match v.first()? {
        1 => Some(Width::Auto),
        2 => Some(Width::Percent(n)),
        3 => Some(Width::Twips(n)),
        _ => None,
    }
}

impl RowProps {
    pub fn read(list: &[u8], data: &[u8]) -> RowProps {
        let mut row = RowProps { fits: false, ..RowProps::default() };
        row.apply(list, data, true);
        row
    }

    fn apply(&mut self, list: &[u8], data: &[u8], outer: bool) {
        for (id, v) in Changes(list) {
            let first = v.first().copied().unwrap_or(0);
            let word = u16_at(v, 0).unwrap_or(0) as i16 as i32;
            match id {
                0x6645 | 0x6646 if outer => {
                    if let Some(more) = u32_at(v, 0).and_then(|at| long_list(data, at)) {
                        self.apply(more, data, false);
                    }
                }
                0xD608 => self.define(v),
                0x5400 | 0x548A => self.align = [None, Some("center"), Some("right")].get(word as usize).copied().flatten(),
                0x9601 => {
                    // Moves the whole row.
                    let from = self.edges.first().copied().unwrap_or(0) + self.gap();
                    self.edges.iter_mut().for_each(|e| *e = e.saturating_add(word - from));
                }
                0x9602 => {
                    let gap = Some(word.clamp(0, 2000));
                    (self.padding.left, self.padding.right) = (gap, gap);
                }
                0x3403 | 0x3466 => self.cant_split = first != 0,
                0x3404 => self.header = first != 0,
                0x9407 => self.height = word,
                0x560B => self.rtl = word != 0,
                0x3615 => self.fits = first != 0,
                0xF614 => self.width = width(v),
                0xD605 | 0xD613 => {
                    let size = if id == 0xD605 { 4 } else { 8 };
                    let mut all = v.chunks_exact(size).map(|b| Some(border(b)));
                    let mut next = || all.next().flatten();
                    self.borders = Sides { top: next(), left: next(), bottom: next(), right: next() };
                    self.inside = [next(), next()];
                }
                0xD609 => {
                    for (cell, v) in self.cells.iter_mut().zip(v.as_chunks::<2>().0) {
                        cell.shade = shade(v);
                    }
                }
                0xD612 | 0xD616 | 0xD60C => {
                    let from = [(0xD612, 0), (0xD616, 22), (0xD60C, 44)].iter().find(|f| f.0 == id).map_or(0, |f| f.1);
                    for (cell, v) in self.cells.iter_mut().skip(from).zip(v.as_chunks::<10>().0) {
                        cell.shade = shade(v);
                    }
                }
                0xD61A..=0xD61D => {
                    for (cell, v) in self.cells.iter_mut().zip(v.as_chunks::<4>().0) {
                        let b = &mut cell.borders;
                        let side = match id {
                            0xD61A => &mut b.top,
                            0xD61B => &mut b.left,
                            0xD61C => &mut b.bottom,
                            _ => &mut b.right,
                        };
                        if let Some(side) = side {
                            side.color = ink(v);
                        }
                    }
                }
                0xD620 | 0xD62F => {
                    let which = v.get(2).copied().unwrap_or(0);
                    let b = border(v.get(3..).unwrap_or(&[]));
                    for cell in range(&mut self.cells, v) {
                        sides(&mut cell.borders, which, b);
                        for (bit, line) in [0x10, 0x20].into_iter().zip(&mut cell.diagonals) {
                            if which & bit != 0 {
                                *line = Some(b);
                            }
                        }
                    }
                }
                0xD62D => range(&mut self.cells, v).iter_mut().for_each(|c| c.shade = v.get(2..).and_then(shade)),
                0xD62E => range(&mut self.cells, v).iter_mut().step_by(2).for_each(|c| c.shade = v.get(2..).and_then(shade)),
                0xD62B => {
                    if let Some(cell) = self.cells.get_mut(first as usize) {
                        cell.vertical = Some(match v.get(1) {
                            Some(1) => Merge::Continue,
                            Some(3) => Merge::Start,
                            _ => Merge::No,
                        });
                    }
                }
                0xD62C => range(&mut self.cells, v).iter_mut().for_each(|c| c.align = v.get(2).copied()),
                0x7629 => range(&mut self.cells, v).iter_mut().for_each(|c| c.direction = u16_at(v, 2)),
                0xD632 | 0xD634 => {
                    // Only a size in twips.
                    if let (Some(which), Some(3), Some(size)) = (v.get(2), v.get(3), u16_at(v, 4)) {
                        if id == 0xD634 {
                            sides(&mut self.padding, *which, size as i32);
                        } else {
                            range(&mut self.cells, v).iter_mut().for_each(|c| sides(&mut c.padding, *which, size as i32));
                        }
                    }
                }
                0xD633 => {
                    if v.get(3) == Some(&3) {
                        self.spacing = u16_at(v, 4).map(|s| s as i32).filter(|s| *s > 0);
                    }
                }
                0x7623 => {
                    let (from, to) = (first as usize, v.get(1).copied().unwrap_or(0) as usize);
                    let size = u16_at(v, 2).unwrap_or(0) as i32;
                    for i in from..to.min(self.edges.len().saturating_sub(1)) {
                        let more = size - (self.edges[i + 1] - self.edges[i]);
                        self.edges[i + 1..].iter_mut().for_each(|e| *e = e.saturating_add(more));
                    }
                }
                0x360D => {
                    let (h, v) = anchors(first);
                    (self.place.h_anchor, self.place.v_anchor) = (h.unwrap_or("text"), v.unwrap_or("text"));
                    self.placed = true;
                }
                0x940E => {
                    let (x, align) = across(word);
                    (self.place.x, self.place.x_align) = (x.unwrap_or(0), align);
                    self.placed = true;
                }
                0x940F => {
                    let (y, align) = down(word);
                    (self.place.y, self.place.y_align) = (y.unwrap_or(0), align);
                    self.placed = true;
                }
                0x9410 => self.place.distance[0] = word,
                0x941E => self.place.distance[1] = word,
                0x9411 => self.place.distance[2] = word,
                0x941F => self.place.distance[3] = word,
                _ => {}
            }
        }
    }

    fn gap(&self) -> i32 {
        self.padding.left.unwrap_or(0)
    }

    /// Where the sides of its cells are, and how each looks.
    fn define(&mut self, v: &[u8]) {
        let count = v.first().copied().unwrap_or(0).min(63) as usize;
        self.edges = (0..=count).map_while(|i| u16_at(v, 1 + i * 2)).map(|e| e as i16 as i32).collect();
        // Sides that go back would make a cell of no width.
        for i in 1..self.edges.len() {
            self.edges[i] = self.edges[i].max(self.edges[i - 1]);
        }
        let rest = v.get(1 + (count + 1) * 2..).unwrap_or(&[]);
        self.cells = (0..self.edges.len().saturating_sub(1))
            .map(|i| {
                let v = rest.get(i * 20..).unwrap_or(&[]);
                let side = |n: usize| v.get(4 + n * 4..8 + n * 4).and_then(cell_border);
                CellProps {
                    flags: u16_at(v, 0).unwrap_or(0),
                    borders: Sides { top: side(0), left: side(1), bottom: side(2), right: side(3) },
                    ..CellProps::default()
                }
            })
            .collect();
    }
}

/// Sides closer than this are one side.
const NEAR: i32 = 12;

/// The rows of a table with what's in their cells, as a table.
pub fn build(rows: Vec<(RowProps, Vec<Vec<Block>>)>) -> Option<Table> {
    let mut grid: Vec<i32> = rows.iter().flat_map(|(p, _)| p.edges.iter().copied()).collect();
    grid.sort_unstable();
    grid.dedup_by(|a, b| *a - *b < NEAR);
    let column = |edge: i32| grid.partition_point(|g| *g <= edge).saturating_sub(1);
    let first = rows.first()?.0.clone();
    let mut table = Table {
        width: first.width,
        align: first.align,
        borders: first.borders,
        inside_h: first.inside[0],
        inside_v: first.inside[1],
        padding: first.padding,
        spacing: first.spacing,
        fixed: !first.fits,
        rtl: first.rtl,
        grid: grid.windows(2).map(|w| w[1] - w[0]).collect(),
        ..Table::default()
    };
    // Its side is where the line is, as the new format counts too.
    table.indent = grid.first().copied().filter(|_| first.align.is_none());
    if first.placed
        && (first.place.x != 0
            || first.place.y != 0
            || !matches!(first.place.x_align, None | Some("left"))
            || first.place.h_anchor != "text")
    {
        table.place = Some(TablePlace {
            h_anchor: if first.place.h_anchor.is_empty() { "text" } else { first.place.h_anchor },
            v_anchor: if first.place.v_anchor.is_empty() { "text" } else { first.place.v_anchor },
            y_align: first.place.y_align.filter(|a| *a != "inline"),
            ..first.place
        });
    }
    for (props, contents) in rows {
        let mut row = Row {
            height: Some(props.height.abs()).filter(|h| *h > 0),
            exact_height: props.height < 0,
            header: props.header,
            cant_split: props.cant_split,
            ..Row::default()
        };
        let edge = |i: usize| props.edges.get(i).copied();
        row.before = edge(0).map_or(0, |e| column(e) as u32);
        let last = props.edges.last().map_or(0, |e| column(*e));
        row.after = grid.len().saturating_sub(1 + last) as u32;
        for (i, blocks) in contents.into_iter().enumerate() {
            let p = props.cells.get(i).cloned().unwrap_or_default();
            let (from, to) = (edge(i).map_or(last, column), edge(i + 1).map_or(last, column));
            // Merged into the one before it.
            if p.flags & 3 == 2 {
                if let Some(before) = row.cells.last_mut() {
                    before.span += (to - from) as u32;
                    if let (Some(Width::Twips(w)), Some(a), Some(b)) = (&mut before.width, edge(i), edge(i + 1)) {
                        *w += b - a;
                    }
                    before.borders.right = p.borders.right.or(before.borders.right);
                    continue;
                }
            }
            let down = p.vertical.unwrap_or(match p.flags >> 5 & 3 {
                1 => Merge::Continue,
                2 | 3 => Merge::Start,
                _ => Merge::No,
            });
            row.cells.push(Cell {
                width: edge(i).zip(edge(i + 1)).map(|(a, b)| Width::Twips(b - a)),
                span: (to - from) as u32,
                down,
                borders: p.borders,
                diagonal_down: p.diagonals[0],
                diagonal_up: p.diagonals[1],
                shade: p.shade,
                padding: p.padding,
                align: [None, Some("center"), Some("bottom")].get(p.align.map_or(p.flags >> 7 & 3, u16::from) as usize).copied().flatten(),
                direction: match p.direction.unwrap_or(p.flags >> 2 & 7) {
                    1 => Some("tbRl"),
                    3 => Some("btLr"),
                    4 => Some("lrTbV"),
                    5 => Some("tbRlV"),
                    _ => None,
                },
                no_wrap: p.flags & 0x2000 != 0,
                blocks,
            });
        }
        table.rows.push(row);
    }
    Some(table)
}
