//! Positions in a story: a list of blocks (a Word body, header or note; a shape's text; a table
//! on a slide). A paragraph's [`Path`] is its block index, through table cells for paragraphs
//! inside tables: `[block]`, or `[table, row, column, block]`, and so on for nested tables. A
//! [`Pos`] is a paragraph and an offset into its flat text (see [`crate::text`]).
//!
//! Paths compare in reading order, so positions and selections order the way they read.

use std::cmp::Ordering;

use office_core::model::{Block, Paragraph, Table};

/// Where a paragraph is in a story.
#[derive(Clone, Debug, Default, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Path(pub Vec<u32>);

impl Path {
    pub fn top(block: u32) -> Path {
        Path(vec![block])
    }

    /// The paragraph's index among its siblings.
    pub fn block(&self) -> u32 {
        *self.0.last().unwrap_or(&0)
    }

    /// The path of the block list the paragraph is in: empty for the story's own blocks.
    pub fn container(&self) -> &[u32] {
        &self.0[..self.0.len().saturating_sub(1)]
    }

    pub fn sibling(&self, block: u32) -> Path {
        let mut p = self.0.clone();
        if let Some(last) = p.last_mut() {
            *last = block;
        }
        Path(p)
    }

    pub fn depth(&self) -> usize {
        self.0.len() / 3
    }

    /// The cell the paragraph is in, as (table path, row, column), if any.
    pub fn cell(&self) -> Option<(Path, u32, u32)> {
        let n = self.0.len();
        (n >= 4).then(|| (Path(self.0[..n - 3].to_vec()), self.0[n - 3], self.0[n - 2]))
    }
}

/// A place in a story's text.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Pos {
    pub path: Path,
    pub offset: u32,
}

impl Pos {
    pub fn new(path: Path, offset: u32) -> Pos {
        Pos { path, offset }
    }

    pub fn start() -> Pos {
        Pos { path: Path::top(0), offset: 0 }
    }
}

impl PartialOrd for Pos {
    fn partial_cmp(&self, other: &Pos) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for Pos {
    fn cmp(&self, other: &Pos) -> Ordering {
        self.path.cmp(&other.path).then(self.offset.cmp(&other.offset))
    }
}

/// A selection: where it started (`anchor`) and where it's been extended to (`focus`, where the
/// caret shows). Collapsed, it's a caret.
#[derive(Clone, Debug, PartialEq, Eq, Hash)]
pub struct Selection {
    pub anchor: Pos,
    pub focus: Pos,
}

impl Selection {
    pub fn caret(at: Pos) -> Selection {
        Selection { anchor: at.clone(), focus: at }
    }

    pub fn is_collapsed(&self) -> bool {
        self.anchor == self.focus
    }

    pub fn start(&self) -> &Pos {
        if self.anchor <= self.focus {
            &self.anchor
        } else {
            &self.focus
        }
    }

    pub fn end(&self) -> &Pos {
        if self.anchor <= self.focus {
            &self.focus
        } else {
            &self.anchor
        }
    }

    pub fn ordered(&self) -> (Pos, Pos) {
        (self.start().clone(), self.end().clone())
    }
}

/// A press of the pointer on text that a drag carries on from: what it selected, and by what.
/// After a double click a drag adds whole words, after a triple click whole paragraphs, so a
/// hand that moves a pixel before letting go keeps the word it picked.
#[derive(Clone, Debug)]
pub struct Press {
    from: Selection,
    /// How many clicks: 2 for words, 3 or more for paragraphs.
    count: u32,
    /// The selection as the press or its last drag left it. Once anything else has changed it,
    /// the press is over.
    now: Selection,
}

impl Press {
    pub fn new(from: Selection, count: u32) -> Press {
        Press { now: from.clone(), from, count }
    }

    /// Notes what the layer made of the selection after a drag.
    pub fn settle(press: &mut Option<Press>, sel: &Selection) {
        if let Some(p) = press {
            p.now = sel.clone();
        }
    }

    /// The selection with the pointer dragged to `at`, in a paragraph reading `text`, when it was
    /// `sel`.
    pub fn drag(press: &mut Option<Press>, sel: &Selection, at: Pos, text: &str) -> Selection {
        let press = match press {
            Some(p) if p.now == *sel => p,
            _ => press.insert(Press::new(Selection::caret(sel.anchor.clone()), 1)),
        };
        let (a, b) = match press.count {
            0 | 1 => (at.offset, at.offset),
            2 => crate::para::word_at(text, at.offset),
            _ => (0, text.len() as u32),
        };
        let (start, end) = (Pos::new(at.path.clone(), a), Pos::new(at.path, b));
        let (from, to) = press.from.ordered();
        press.now = if start < from { Selection { anchor: to, focus: start } } else { Selection { anchor: from, focus: end.max(to) } };
        press.now.clone()
    }
}

// ---- finding blocks ----

/// The block list at `container` (a path's [`Path::container`]).
pub fn blocks_at<'a>(root: &'a [Block], container: &[u32]) -> Option<&'a [Block]> {
    if container.is_empty() {
        return Some(root);
    }
    let [b, r, c, rest @ ..] = container else { return None };
    match root.get(*b as usize)? {
        Block::Table(t) => blocks_at(&t.rows.get(*r as usize)?.cells.get(*c as usize)?.blocks, rest),
        _ => None,
    }
}

pub fn blocks_at_mut<'a>(root: &'a mut Vec<Block>, container: &[u32]) -> Option<&'a mut Vec<Block>> {
    if container.is_empty() {
        return Some(root);
    }
    let [b, r, c, rest @ ..] = container else { return None };
    match root.get_mut(*b as usize)? {
        Block::Table(t) => blocks_at_mut(&mut t.rows.get_mut(*r as usize)?.cells.get_mut(*c as usize)?.blocks, rest),
        _ => None,
    }
}

/// The paragraph at `path`. An empty path is no paragraph.
pub fn para<'a>(root: &'a [Block], path: &Path) -> Option<&'a Paragraph> {
    if path.0.is_empty() {
        return None;
    }
    match blocks_at(root, path.container())?.get(path.block() as usize)? {
        Block::Paragraph(p) => Some(p),
        _ => None,
    }
}

pub fn para_mut<'a>(root: &'a mut Vec<Block>, path: &Path) -> Option<&'a mut Paragraph> {
    if path.0.is_empty() {
        return None;
    }
    match blocks_at_mut(root, path.container())?.get_mut(path.block() as usize)? {
        Block::Paragraph(p) => Some(p),
        _ => None,
    }
}

/// The first paragraph at or after block `from` of the list at `container`, going into tables.
pub fn first_para_from(root: &[Block], container: &[u32], from: u32) -> Option<Path> {
    let blocks = blocks_at(root, container)?;
    for (i, b) in blocks.iter().enumerate().skip(from as usize) {
        match b {
            Block::Paragraph(_) => return Some(path_of(container, i as u32)),
            Block::Table(t) => {
                for (r, row) in t.rows.iter().enumerate() {
                    for (c, cell) in row.cells.iter().enumerate() {
                        if cell.covered {
                            continue;
                        }
                        let inner = cell_container(container, i as u32, r as u32, c as u32);
                        if let Some(p) = first_para_from(root, &inner, 0) {
                            return Some(p);
                        }
                    }
                }
            }
            Block::Raw { .. } => {}
        }
    }
    None
}

/// The last paragraph at or before block `upto` (inclusive) of the list at `container`.
pub fn last_para_upto(root: &[Block], container: &[u32], upto: u32) -> Option<Path> {
    let blocks = blocks_at(root, container)?;
    let end = (upto as usize + 1).min(blocks.len());
    for i in (0..end).rev() {
        match &blocks[i] {
            Block::Paragraph(_) => return Some(path_of(container, i as u32)),
            Block::Table(t) => {
                for (r, row) in t.rows.iter().enumerate().rev() {
                    for (c, cell) in row.cells.iter().enumerate().rev() {
                        if cell.covered {
                            continue;
                        }
                        let inner = cell_container(container, i as u32, r as u32, c as u32);
                        let n = cell.blocks.len() as u32;
                        if let Some(p) = n.checked_sub(1).and_then(|last| last_para_upto(root, &inner, last)) {
                            return Some(p);
                        }
                    }
                }
            }
            Block::Raw { .. } => {}
        }
    }
    None
}

fn path_of(container: &[u32], block: u32) -> Path {
    let mut v = container.to_vec();
    v.push(block);
    Path(v)
}

fn cell_container(container: &[u32], table: u32, row: u32, col: u32) -> Vec<u32> {
    let mut v = container.to_vec();
    v.extend([table, row, col]);
    v
}

/// The paragraph after `path` in reading order: the next block, into and out of table cells.
pub fn next_para(root: &[Block], path: &Path) -> Option<Path> {
    if let Some(p) = first_para_from(root, path.container(), path.block() + 1) {
        return Some(p);
    }
    // The cell is done: the next cell, then whatever follows the table.
    let (table, row, col) = path.cell()?;
    let Block::Table(t) = blocks_at(root, table.container())?.get(table.block() as usize)? else { return None };
    let mut r = row as usize;
    let mut c = col as usize + 1;
    while r < t.rows.len() {
        while c < t.rows[r].cells.len() {
            if !t.rows[r].cells[c].covered {
                if let Some(p) = first_para_from(root, &cell_container(table.container(), table.block(), r as u32, c as u32), 0) {
                    return Some(p);
                }
            }
            c += 1;
        }
        r += 1;
        c = 0;
    }
    next_para(root, &table).or_else(|| first_para_from(root, table.container(), table.block() + 1)).filter(|p| p > path)
}

/// The paragraph before `path` in reading order.
pub fn prev_para(root: &[Block], path: &Path) -> Option<Path> {
    if path.block() > 0 {
        if let Some(p) = last_para_upto(root, path.container(), path.block() - 1) {
            return Some(p);
        }
    }
    let (table, row, col) = path.cell()?;
    let Block::Table(t) = blocks_at(root, table.container())?.get(table.block() as usize)? else { return None };
    let mut r = row as i64;
    let mut c = col as i64 - 1;
    while r >= 0 {
        while c >= 0 {
            let cell = &t.rows[r as usize].cells[c as usize];
            if !cell.covered {
                let inner = cell_container(table.container(), table.block(), r as u32, c as u32);
                if let Some(p) = (cell.blocks.len() as u32).checked_sub(1).and_then(|last| last_para_upto(root, &inner, last)) {
                    return Some(p);
                }
            }
            c -= 1;
        }
        r -= 1;
        if r >= 0 {
            c = t.rows[r as usize].cells.len() as i64 - 1;
        }
    }
    if table.block() == 0 {
        return prev_para(root, &table.sibling(0)).filter(|p| p < path);
    }
    last_para_upto(root, table.container(), table.block() - 1).or_else(|| prev_para(root, &table))
}

/// A table's cell: the table's path, and its row and column.
pub type CellAt = (Vec<u32>, usize, usize);

/// The table two paths are in, in different cells of it, and those cells' places in the paths.
fn cells_apart<'a>(root: &'a [Block], a: &Path, b: &Path) -> Option<(usize, &'a Table)> {
    let (a, b) = (&a.0, &b.0);
    let mut n = 0;
    while a.len() > n + 3 && b.len() > n + 3 && a[n] == b[n] {
        if a[n + 1..n + 3] != b[n + 1..n + 3] {
            let Block::Table(t) = blocks_at(root, &a[..n])?.get(a[n] as usize)? else { return None };
            return Some((n, t));
        }
        n += 3;
    }
    None
}

/// The first and the last of the cells between two paths in different cells of one table: the corners of a rectangle,
/// with all of any cell that's partly in it.
pub fn cells_between(root: &[Block], a: &Path, b: &Path) -> Option<[CellAt; 2]> {
    let (n, t) = cells_apart(root, a, b)?;
    let (a, b) = (&a.0, &b.0);
    let cell = |p: &[u32]| (p[n + 1] as usize, p[n + 2] as usize);
    let (a_at, b_at) = (cell(a), cell(b));
    let (mut r0, mut r1) = (a_at.0.min(b_at.0), a_at.0.max(b_at.0));
    let (mut c0, mut c1) = (a_at.1.min(b_at.1), a_at.1.max(b_at.1));
    loop {
        let was = (r0, r1, c0, c1);
        for r in was.0..=was.1 {
            for c in was.2..=was.3 {
                let Some((or, oc)) = t.owner(r, c) else { continue };
                let owner = &t.rows[or].cells[oc];
                (r0, c0) = (r0.min(or), c0.min(oc));
                r1 = r1.max((or + owner.row_span.max(1) as usize - 1).min(t.rows.len() - 1));
                c1 = c1.max((oc + owner.col_span.max(1) as usize - 1).min(t.rows[r].cells.len().max(1) - 1));
            }
        }
        if was == (r0, r1, c0, c1) {
            return Some([(a[..=n].to_vec(), r0, c0), (a[..=n].to_vec(), r1, c1)]);
        }
    }
}

/// `sel`, from the start of a cell to the end of one when it's between cells of a table.
pub fn whole_cells(root: &[Block], sel: Selection) -> Selection {
    let Some((n, _)) = cells_apart(root, &sel.anchor.path, &sel.focus.path) else { return sel };
    let end = |p: &Pos, last: bool| {
        let cell = &p.path.0[..n + 3];
        let path = if last { last_para_upto(root, cell, u32::MAX - 1) } else { first_para_from(root, cell, 0) };
        let path = path.unwrap_or_else(|| p.path.clone());
        let offset = if last { para(root, &path).map_or(0, crate::text::len) } else { 0 };
        Pos::new(path, offset)
    };
    let forward = sel.anchor < sel.focus;
    Selection { anchor: end(&sel.anchor, !forward), focus: end(&sel.focus, forward) }
}

/// Every paragraph from `from` to `to` (inclusive) in reading order: in a table, those of the cells between them
/// ([`cells_between`]).
pub fn paras_between(root: &[Block], from: &Path, to: &Path) -> Vec<Path> {
    let mut out = Vec::new();
    if let Some([(table, r0, c0), (_, r1, c1)]) = cells_between(root, from, to) {
        let Some(Block::Table(t)) = blocks_at(root, &table[..table.len() - 1]).and_then(|b| b.get(table[table.len() - 1] as usize)) else {
            return out;
        };
        for (r, row) in t.rows.iter().enumerate().take(r1 + 1).skip(r0) {
            for c in (c0..=c1).filter(|&c| row.cells.get(c).is_some_and(|x| !x.covered)) {
                let cell = [&table[..], &[r as u32, c as u32]].concat();
                let mut at = first_para_from(root, &cell, 0);
                while let Some(p) = at.filter(|p| p.0.starts_with(&cell)) {
                    at = next_para(root, &p);
                    out.push(p);
                }
            }
        }
        return out;
    }
    let mut at = Some(from.clone());
    while let Some(p) = at {
        if &p > to {
            break;
        }
        at = next_para(root, &p);
        out.push(p);
    }
    out
}

/// The story's first and last positions.
pub fn story_start(root: &[Block]) -> Option<Pos> {
    first_para_from(root, &[], 0).map(|p| Pos::new(p, 0))
}

pub fn story_end(root: &[Block]) -> Option<Pos> {
    let last = last_para_upto(root, &[], (root.len() as u32).checked_sub(1)?)?;
    let len = para(root, &last).map(crate::text::len).unwrap_or(0);
    Some(Pos::new(last, len))
}

#[cfg(test)]
mod tests {
    use super::*;
    use office_core::model::{Cell, Row};

    fn p(t: &str) -> Block {
        Block::Paragraph(Paragraph::text(t))
    }

    fn table() -> Block {
        Block::Table(Table {
            columns: vec![Default::default(); 2],
            rows: vec![
                Row { cells: vec![Cell::text("a"), Cell::text("b")], ..Default::default() },
                Row { cells: vec![Cell::text("c"), Cell { covered: true, ..Cell::text("") }], ..Default::default() },
            ],
            ..Default::default()
        })
    }

    #[test]
    fn reading_order_through_tables() {
        let root = vec![p("x"), table(), p("y")];
        let order: Vec<String> = {
            let mut out = Vec::new();
            let mut at = story_start(&root).map(|s| s.path);
            while let Some(path) = at {
                out.push(para(&root, &path).unwrap().plain_text());
                at = next_para(&root, &path);
            }
            out
        };
        assert_eq!(order, vec!["x", "a", "b", "c", "y"]);
        let back: Vec<String> = {
            let mut out = Vec::new();
            let mut at = story_end(&root).map(|s| s.path);
            while let Some(path) = at {
                out.push(para(&root, &path).unwrap().plain_text());
                at = prev_para(&root, &path);
            }
            out
        };
        assert_eq!(back, vec!["y", "c", "b", "a", "x"]);
    }
}
