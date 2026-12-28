//! Merging and splitting a table's cells, and changing what fills them and single borders. They're for the selected cells, the caret's, or
//! all of a table that's selected as a whole.

use std::collections::BTreeMap;

use office_core::drawing::look::{fill_in, FillLook, LineLook, Reader};
use office_core::drawing::Color;
use office_core::formats::pptx::TC_PR;
use office_core::model::{Block, Cell, FrameContent, Origin, Paragraph, Row, Table};
use office_core::units::Emu;
use office_core::xml::{ns, Element};
use office_engine::pos::{self, Path, Pos, Selection};
use office_engine::text;
use serde::{Deserialize, Serialize};

use super::elements::{cell_text, TextLook};
use super::text::Paint;
use super::{table_style, SlidesView};

/// The borders of a cell in a file.
const SIDES: [&str; 4] = ["lnT", "lnR", "lnB", "lnL"];
/// What a row that doesn't say is high, as [`office_core::formats::pptx`] writes it.
const ROW: i64 = 370_840;
const MOST_ROWS: usize = 50;
const MOST_COLUMNS: usize = 20;

/// Some of a table's cells, with all of any that's partly among them.
#[derive(Clone, Copy, Debug, PartialEq, Serialize)]
struct Cells {
    /// The first and the last row, and column.
    rows: (usize, usize),
    cols: (usize, usize),
}

/// What the inspector shows of the cells.
#[derive(Clone, Debug, Serialize)]
#[serde(rename_all = "camelCase")]
pub struct CellsLook {
    can_merge: bool,
    /// Whether they're one cell, which can be split.
    one: bool,
    /// The lines on each side of them and between them that there are: `null` when they aren't alike.
    borders: BTreeMap<&'static str, Option<LineLook>>,
    /// What fills them, or `null` when that's not alike.
    fill: Option<FillLook>,
    /// How their text looks where the selection starts.
    text: Option<TextLook>,
}

/// What to change of borders. What's left out stays, and so do borders that aren't there, unless they're to be `drawn`.
#[derive(Clone, Debug, Deserialize)]
pub struct Border {
    #[serde(default)]
    pub drawn: bool,
    /// `#RRGGBB`.
    pub color: Option<String>,
    pub width: Option<f64>,
    pub dash: Option<String>,
}

/// A place in the grid: its row and column. A merged cell is over several.
type At = (usize, usize);

fn blank() -> Vec<Block> {
    vec![Block::Paragraph(Paragraph::default())]
}

fn says_nothing(blocks: &[Block]) -> bool {
    blocks.iter().all(|b| matches!(b, Block::Paragraph(p) if text::len(p) == 0))
}

/// How many rows and columns a cell is over, which a damaged file can have go past the table's end.
fn spans(t: &Table, (r, c): At) -> (usize, usize) {
    let cell = &t.rows[r].cells[c];
    let most = |span: u32, room: usize| (span.max(1) as usize).min(room.max(1));
    (most(cell.row_span, t.rows.len() - r), most(cell.col_span, t.columns.len() - c))
}

fn owner(t: &Table, at: At) -> At {
    t.owner(at.0, at.1).unwrap_or(at)
}

impl Cells {
    fn one(&self, t: &Table) -> bool {
        owner(t, (self.rows.0, self.cols.0)) == owner(t, (self.rows.1, self.cols.1))
    }

    fn all(&self) -> impl Iterator<Item = At> + use<> {
        let cols = self.cols.0..=self.cols.1;
        (self.rows.0..=self.rows.1).flat_map(move |r| cols.clone().map(move |c| (r, c)))
    }

    /// The places along one of their sides.
    fn along(&self, side: usize) -> Vec<At> {
        let ((r0, r1), (c0, c1)) = (self.rows, self.cols);
        match side {
            0 => (c0..=c1).map(|c| (r0, c)).collect(),
            1 => (r0..=r1).map(|r| (r, c1)).collect(),
            2 => (c0..=c1).map(|c| (r1, c)).collect(),
            _ => (r0..=r1).map(|r| (r, c0)).collect(),
        }
    }
}

/// The cells a cell is merged from.
fn merged(t: &Table, lead: At) -> Cells {
    let (down, across) = spans(t, lead);
    Cells { rows: (lead.0, lead.0 + down - 1), cols: (lead.1, lead.1 + across - 1) }
}

/// Which borders of its cell are at a place in the grid, and what each is of all the `cells`: top, right, bottom and left.
fn edges(t: &Table, cells: &Cells, (r, c): At) -> [Option<&'static str>; 4] {
    let own = merged(t, owner(t, (r, c)));
    let side = |mine: bool, last: bool, outer, inner| mine.then_some(if last { outer } else { inner });
    [
        side(r == own.rows.0, r == cells.rows.0, "top", "insideH"),
        side(c == own.cols.1, c == cells.cols.1, "right", "insideV"),
        side(r == own.rows.1, r == cells.rows.1, "bottom", "insideH"),
        side(c == own.cols.0, c == cells.cols.0, "left", "insideV"),
    ]
}

/// The line a place in the grid says it has at a side, and not the cell it's merged into.
fn said(t: &Table, (r, c): At, side: usize) -> Option<&Element> {
    t.rows.get(r)?.cells.get(c)?.origin.get()?.child(ns::A, "tcPr")?.child(ns::A, SIDES[side])
}

/// Gives a place in the grid a line at a side, or has it say nothing of one.
fn put(t: &mut Table, (r, c): At, side: usize, ln: Option<Element>) {
    let Some(cell) = t.rows.get_mut(r).and_then(|row| row.cells.get_mut(c)) else { return };
    if ln.is_none() && cell.origin.get().is_none_or(|tc| tc.child(ns::A, "tcPr").is_none()) {
        return;
    }
    change_pr(cell, |pr| match ln {
        Some(ln) => pr.place(Element { local: SIDES[side].into(), ..ln }, TC_PR),
        None => pr.clear(ns::A, &[SIDES[side]]),
    });
}

/// Changes a cell's `a:tcPr`.
fn change_pr(cell: &mut Cell, change: impl FnOnce(&mut Element)) {
    let mut tc = cell.origin.get().cloned().unwrap_or_else(|| Element::new(ns::A, "tc"));
    if tc.child(ns::A, "tcPr").is_none() {
        tc.place(Element::new(ns::A, "tcPr"), &[&["txBody"], &["tcPr"], &["extLst"]]);
    }
    change(tc.child_or_insert(ns::A, "tcPr"));
    cell.origin = Origin::new(tc);
}

/// What a cell is filled with, by itself or else by its table's style.
fn fill_of(t: &Table, at: At, given: Given) -> Option<Element> {
    fill_in(&table_style::cell_markup(&t.rows[at.0].cells[at.1])).cloned().or_else(|| fill_in(&given(t, at)).cloned())
}

/// The line at a side of a place in the grid: what's said there, or else by the cell it's merged into, or else what
/// `given`, the cell's look by the table's style, has.
fn line_at(t: &Table, at: At, side: usize, given: Given) -> Option<Element> {
    let lead = owner(t, at);
    said(t, at, side).or_else(|| said(t, lead, side)).cloned().or_else(|| given(t, lead).child(ns::A, SIDES[side]).cloned())
}

/// What a cell gets from its table's style.
type Given<'a> = &'a dyn Fn(&Table, At) -> Element;

fn no_line() -> Element {
    Element::new(ns::A, "ln").with_attr("", "w", "12700").with_attr("", "cmpd", "sng").with_child(Element::new(ns::A, "noFill"))
}

/// Has a merged cell say itself what's the same all along a side, for apps that look only there.
fn tell_lead(t: &mut Table, lead: At) {
    let cells = merged(t, lead);
    for side in 0..4 {
        let along = cells.along(side);
        let first = said(t, along[0], side).cloned();
        if !along.contains(&lead) && along.iter().all(|&at| said(t, at, side).cloned() == first) {
            put(t, lead, side, first);
        }
    }
}

/// Has some cells that are one now, or were, say only the lines `around` them.
fn say_around(t: &mut Table, cells: &Cells, around: [Vec<(At, Option<Element>)>; 4]) {
    for at in cells.all() {
        (0..4).for_each(|side| put(t, at, side, None));
    }
    for (side, lines) in around.into_iter().enumerate() {
        lines.into_iter().for_each(|(at, ln)| put(t, at, side, ln));
    }
    for at in cells.all().filter(|&(r, c)| !t.rows[r].cells[c].covered).collect::<Vec<_>>() {
        tell_lead(t, at);
    }
}

/// Keeps cells from going on past the table's end, once it has fewer rows or columns.
pub(super) fn fit_spans(t: &mut Table) {
    let (rows, cols) = (t.rows.len(), t.columns.len());
    for (r, row) in t.rows.iter_mut().enumerate() {
        for (c, cell) in row.cells.iter_mut().enumerate() {
            cell.row_span = cell.row_span.min((rows - r) as u32);
            cell.col_span = cell.col_span.min(cols.saturating_sub(c).max(1) as u32);
        }
    }
}

/// Makes some cells one, with all their text and the lines around them.
fn merge(t: &mut Table, cells: &Cells, given: Given) {
    let lead = (cells.rows.0, cells.cols.0);
    let were = [0, 1, 2, 3].map(|side| {
        let line = |at| (at, line_at(t, at, side, given).unwrap_or_else(no_line));
        cells.along(side).into_iter().map(line).collect::<Vec<_>>()
    });
    let is_said = [0, 1, 2, 3].map(|side| cells.along(side).iter().any(|&at| said(t, at, side).or(said(t, owner(t, at), side)).is_some()));
    let mut all = Vec::new();
    // With nothing in any of them, the first one still says how text there looks.
    let empty = Some(t.rows[lead.0].cells[lead.1].blocks.clone()).filter(|b| !b.is_empty()).unwrap_or_else(blank);
    for at in cells.all() {
        let cell = &mut t.rows[at.0].cells[at.1];
        let own = std::mem::replace(&mut cell.blocks, blank());
        if !cell.covered && !says_nothing(&own) {
            all.extend(own);
        }
        (cell.covered, cell.row_span, cell.col_span) = (at != lead, 1, 1);
    }
    let cell = &mut t.rows[lead.0].cells[lead.1];
    (cell.row_span, cell.col_span) = ((cells.rows.1 - lead.0 + 1) as u32, (cells.cols.1 - lead.1 + 1) as u32);
    cell.blocks = if all.is_empty() { empty } else { all };
    // The style draws a side that nothing is said of, if it still draws it the same.
    let now = given(t, lead);
    let around = std::array::from_fn(|side| {
        let style = now.child(ns::A, SIDES[side]).cloned().map_or_else(no_line, |ln| Element { local: "ln".into(), ..ln });
        let same = |ln: &Element| Element { local: "ln".into(), ..ln.clone() }.same_content(&style);
        match !is_said[side] && were[side].iter().all(|(_, ln)| same(ln)) {
            true => Vec::new(),
            false => were[side].iter().map(|(at, ln)| (*at, Some(ln.clone()))).collect(),
        }
    });
    say_around(t, cells, around);
}

/// Where to cut something that's in `sizes` into `n` parts: how many of those are before each cut. It's cut along the lines
/// there are if there are enough. Otherwise the parts are equal, and where there's no line near enough, one is cut in two, with `cut` told which and how large its first part is.
fn cuts(sizes: &mut Vec<i64>, n: usize, cut: &mut dyn FnMut(usize, i64)) -> Vec<usize> {
    if n <= sizes.len() {
        return (0..=n).map(|k| sizes.len() * k / n).collect();
    }
    let whole: i64 = sizes.iter().sum();
    let near = whole / n as i64 / 20;
    let mut out = vec![0];
    for k in 1..n {
        let want = whole * k as i64 / n as i64;
        let (mut at, mut from) = (0, 0);
        while from + sizes[at] <= want + near {
            from += sizes[at];
            at += 1;
        }
        if want - from > near {
            let first = want - from;
            cut(at, first);
            sizes.insert(at + 1, sizes[at] - first);
            sizes[at] = first;
            at += 1;
        }
        out.push(at);
    }
    out.push(sizes.len());
    out
}

/// Cuts a cell into rows and columns, along the lines there are where it can. Its text stays in the first. False when
/// that would be too many, with some of it done.
fn split(t: &mut Table, (r, c): At, rows: usize, cols: usize) -> bool {
    let (down, across) = spans(t, (r, c));
    if rows * cols < 2 {
        return false;
    }
    let mut widths: Vec<i64> = t.columns[c..c + across].iter().map(|w| w.0).collect();
    let mut heights: Vec<i64> = t.rows[r..r + down].iter().map(|row| row.height.map_or(ROW, |h| h.0)).collect();
    if widths.iter().sum::<i64>() < cols as i64 * 20 || heights.iter().sum::<i64>() < rows as i64 * 20 {
        return false;
    }
    // Every other cell across a new line goes on past it.
    let covered = |like: &Cell| Cell { blocks: blank(), covered: true, row_span: 1, col_span: 1, ..like.clone() };
    let col_cuts = cuts(&mut widths, cols, &mut |at, first| {
        let at = c + at;
        let mut owners: Vec<_> = (0..t.rows.len()).filter_map(|r| t.owner(r, at)).collect();
        owners.dedup();
        owners.iter().for_each(|&(r, c)| t.rows[r].cells[c].col_span += 1);
        for row in &mut t.rows {
            let cell = covered(&row.cells[at]);
            row.cells.insert(at + 1, cell);
        }
        t.columns.insert(at + 1, Emu(t.columns[at].0 - first));
        t.columns[at] = Emu(first);
    });
    let row_cuts = cuts(&mut heights, rows, &mut |at, first| {
        let at = r + at;
        let mut owners: Vec<_> = (0..t.columns.len()).filter_map(|c| t.owner(at, c)).collect();
        owners.dedup();
        owners.iter().for_each(|&(r, c)| t.rows[r].cells[c].row_span += 1);
        let row = &mut t.rows[at];
        let height = row.height.map_or(ROW, |h| h.0);
        row.height = Some(Emu(first));
        let new = Row { cells: row.cells.iter().map(covered).collect(), height: Some(Emu(height - first)), ..Default::default() };
        t.rows.insert(at + 1, new);
    });
    if t.rows.len() > MOST_ROWS || t.columns.len() > MOST_COLUMNS {
        return false;
    }
    let all = Cells { rows: (r, r + heights.len() - 1), cols: (c, c + widths.len() - 1) };
    let around = [0, 1, 2, 3].map(|side| {
        let line = |at| (at, said(t, at, side).or(said(t, (r, c), side)).cloned());
        all.along(side).into_iter().map(line).collect()
    });
    let like = t.rows[r].cells[c].clone();
    for down in row_cuts.windows(2) {
        for across in col_cuts.windows(2) {
            let cell = &mut t.rows[r + down[0]].cells[c + across[0]];
            if (down[0], across[0]) != (0, 0) {
                *cell = Cell { blocks: blank(), ..like.clone() };
            }
            (cell.row_span, cell.col_span) = ((down[1] - down[0]) as u32, (across[1] - across[0]) as u32);
        }
    }
    say_around(t, &all, around);
    true
}

impl SlidesView {
    /// Gives `then` the table selected or being edited, which of its cells are selected, and what reads them.
    fn with_cells<T>(&self, then: impl FnOnce(&Table, &Cells, &Reader, Given) -> Option<T>) -> Option<T> {
        let [id] = self.sel.frames[..] else { return None };
        let slide = self.shown()?;
        let FrameContent::Table { table } = &slide.frames.iter().find(|f| f.id == id)?.content else { return None };
        let all = Cells { rows: (0, table.rows.len().checked_sub(1)?), cols: (0, table.columns.len().checked_sub(1)?) };
        // A damaged file's rows may not have all their cells.
        if table.rows.iter().any(|r| r.cells.len() != table.columns.len()) {
            return None;
        }
        let cells = match &self.sel.editing {
            None => all,
            Some(e) => {
                let place =
                    |p: &Pos| p.path.cell().map(|(_, r, c)| (r as usize, c as usize)).filter(|at| at.0 <= all.rows.1 && at.1 <= all.cols.1);
                let (_, at) = (place(&e.sel.anchor)?, place(&e.sel.focus)?);
                let apart = e.sel.anchor.path.cell() != e.sel.focus.path.cell();
                let between = || pos::cells_between(&[Block::Table(table.clone())], &e.sel.anchor.path, &e.sel.focus.path);
                match apart.then(between).flatten() {
                    Some([a, b]) => Cells { rows: (a.1, b.1), cols: (a.2, b.2) },
                    None => merged(table, owner(table, at)),
                }
            }
        };
        self.reading(slide, slide.relationship_part(), |reader, paint| {
            let style = table_style::style_for(&self.tables, table);
            then(table, &cells, reader, &|t, (r, c)| table_style::inherited(paint, t, style, r, c))
        })
    }

    /// How the selected cells look, for the inspector.
    pub fn cells_look(&self) -> Option<CellsLook> {
        self.with_cells(|t, cells, reader, given| {
            let mut borders: BTreeMap<&'static str, Option<LineLook>> = BTreeMap::new();
            for at in cells.all() {
                // Its four sides have it from the same style.
                let once = std::cell::OnceCell::new();
                let given = |t: &Table, at: At| once.get_or_init(|| given(t, at)).clone();
                for (side, edge) in edges(t, cells, at).into_iter().enumerate() {
                    let Some(edge) = edge else { continue };
                    let look = LineLook::read(&line_at(t, at, side, &given).unwrap_or_else(no_line), reader);
                    let same = borders.entry(edge).or_insert_with(|| Some(look.clone()));
                    *same = same.take().filter(|s| *s == look);
                }
            }
            let one = cells.one(t);
            let mut fills = cells.all().filter(|&at| owner(t, at) == at).map(|at| match fill_of(t, at, given) {
                Some(el) => FillLook::read(&el, reader),
                None => Some(FillLook::None),
            });
            let first = fills.next().flatten();
            let fill = first.filter(|f| fills.all(|other| other.as_ref() == Some(f)));
            // The words selected in one cell, or the cells' first.
            let start = self.sel.editing.as_ref().filter(|_| one).and_then(|e| {
                let from = e.sel.ordered().0;
                Some((*from.path.0.last()? as usize, from.offset + u32::from(!e.sel.is_collapsed())))
            });
            let paint = Paint::new(&self.doc, self.shown()?);
            let text = cell_text(
                &paint,
                t,
                table_style::style_for(&self.tables, t),
                owner(t, (cells.rows.0, cells.cols.0)),
                start,
                self.pending.as_ref().filter(|_| start.is_some()),
            );
            Some(CellsLook { can_merge: !one, one, borders, fill, text })
        })
    }

    /// Fills the selected cells.
    pub fn fill_cells(&mut self, fill: &FillLook) -> bool {
        let made = self.with_cells(|t, cells, reader, given| {
            let mut to = t.clone();
            for at in cells.all().filter(|&at| owner(t, at) == at) {
                let el = fill.write(fill_of(t, at, given).as_ref(), reader)?;
                let cell = &mut to.rows[at.0].cells[at.1];
                cell.fill = Some(&el).filter(|el| el.is(ns::A, "solidFill")).and_then(Color::in_drawingml);
                change_pr(cell, |pr| pr.place(el, TC_PR));
            }
            Some(to)
        });
        made.map(|t| self.put_table(t, None)).is_some()
    }

    /// Puts a changed table in place of the one that's selected. The caret goes to `caret`, a cell, if there's one.
    fn put_table(&mut self, table: Table, caret: Option<At>) {
        let id = self.sel.frames[0];
        self.begin_group();
        self.change_slide(self.sel.active, None, |s| {
            if let Some(f) = s.frames.iter_mut().find(|f| f.id == id) {
                f.content = FrameContent::Table { table };
            }
        });
        if let Some(((r, c), e)) = caret.zip(self.sel.editing.as_mut()) {
            let (r, c) = (r as u32, c as u32);
            (e.sel, e.cell) = (Selection::caret(Pos::new(Path(vec![0, r, c, 0]), 0)), Some((r, c)));
        }
        // Done again, the caret goes there too.
        self.history.group_goes_to(self.sel.clone());
        self.end_group();
    }

    /// Makes the selected cells one, which gets all their text.
    pub fn merge_cells(&mut self) -> bool {
        let made = self.with_cells(|t, cells, _, given| {
            let mut to = t.clone();
            (!cells.one(t)).then(|| merge(&mut to, cells, given))?;
            Some((to, (cells.rows.0, cells.cols.0)))
        });
        made.map(|(t, at)| self.put_table(t, Some(at))).is_some()
    }

    /// Cuts the selected cell into rows and columns.
    pub fn split_cell(&mut self, rows: usize, cols: usize) -> bool {
        let made = self.with_cells(|t, cells, _, _| {
            let at = owner(t, (cells.rows.0, cells.cols.0));
            let mut to = t.clone();
            fit_spans(&mut to);
            let done = cells.one(t) && split(&mut to, at, rows.clamp(1, MOST_ROWS), cols.clamp(1, MOST_COLUMNS));
            done.then_some((to, at))
        });
        made.map(|(t, at)| self.put_table(t, Some(at))).is_some()
    }

    /// Changes some borders of the selected cells (`top`, `right`, `bottom`, `left`, `insideH`, `insideV`), or takes them
    /// away without a `line`.
    pub fn set_borders(&mut self, sides: &[String], line: Option<&Border>) -> bool {
        let made = self.with_cells(|t, cells, reader, given| {
            let mut to = t.clone();
            let mut leads = Vec::new();
            for at in cells.all() {
                for (side, edge) in edges(t, cells, at).into_iter().enumerate() {
                    if !edge.is_some_and(|e| sides.iter().any(|s| s == e)) {
                        continue;
                    }
                    let mut ln = Element { local: "ln".into(), ..line_at(t, at, side, given).unwrap_or_else(no_line) };
                    let was = ln.clone();
                    let mut look = LineLook::read(&was, reader);
                    match line {
                        None => look.fill = FillLook::None,
                        Some(l) if look.fill == FillLook::None && !l.drawn => continue,
                        Some(l) => {
                            look.fill = l.color.clone().map_or(look.fill, |hex| FillLook::Color { hex });
                            look.width = l.width.unwrap_or(look.width);
                            look.dash = l.dash.clone().unwrap_or(look.dash);
                        }
                    }
                    look.write(&was, &mut ln, reader)?;
                    // The cell beside says the same of the line between them, as PowerPoint writes it.
                    let next = match side {
                        0 => at.0.checked_sub(1).map(|r| (r, at.1)),
                        1 => Some((at.0, at.1 + 1)),
                        2 => Some((at.0 + 1, at.1)),
                        _ => at.1.checked_sub(1).map(|c| (at.0, c)),
                    };
                    let next = next.filter(|n| n.0 < t.rows.len() && n.1 < t.columns.len());
                    for (at, side) in [Some((at, side)), next.map(|n| (n, (side + 2) % 4))].into_iter().flatten() {
                        // What the rest of a merged cell's side takes from its first cell stays.
                        let lead = owner(t, at);
                        for rest in merged(t, lead).along(side) {
                            if rest != at && said(&to, rest, side).is_none() {
                                put(&mut to, rest, side, Some(line_at(t, rest, side, given).unwrap_or_else(no_line)));
                            }
                        }
                        put(&mut to, at, side, Some(ln.clone()));
                        leads.push(lead);
                    }
                }
            }
            leads.sort_unstable();
            leads.dedup();
            leads.iter().for_each(|&lead| tell_lead(&mut to, lead));
            (!leads.is_empty()).then_some(to)
        });
        made.map(|t| self.put_table(t, None)).is_some()
    }
}

#[cfg(test)]
#[path = "table_cells_tests.rs"]
mod tests;
