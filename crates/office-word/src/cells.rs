//! Tables' cells: taken apart into the ones the file has and put together again, and the tracked changes to them
//! (see `tcs` in office-core for what those look like).

use office_core::formats::docx::{cell_mark, cell_width, goes_on, tcs, Tc, CELL_MARKS, SET_ASIDE};
use office_core::model::{Block, Cell, Change, Inline, Origin, Paragraph, Row, Table};
use office_core::units::Emu;
use office_core::xml::{ns, Element};

use crate::revisions::RevisionKind;
use crate::styles::CELL;

/// One of a row's cells in the file, out of the table. The rest is as [`Tc`] has it.
pub(crate) struct Part {
    pub cell: Cell,
    pub span: usize,
    pub goes_on: bool,
    pub joined: bool,
}

impl Part {
    pub fn new(cell: Cell, span: usize) -> Part {
        Part { cell, span, goes_on: false, joined: false }
    }
}

pub(crate) type Parts = Vec<Vec<Part>>;

/// Takes the cells out of a table's rows.
pub(crate) fn take_apart(t: &mut Table) -> Parts {
    let all: Vec<Vec<Tc>> = (0..t.rows.len()).map(|r| tcs(t, r)).collect();
    let out = |cells: &mut [Cell], at: Tc| {
        let mut cell = std::mem::take(&mut cells[at.col]);
        (cell.covered, cell.col_span, cell.row_span) = (false, 1, 1);
        Part { cell, span: at.span, goes_on: at.goes_on, joined: at.joined }
    };
    all.into_iter().zip(&mut t.rows).map(|(at, row)| at.into_iter().map(|at| out(&mut row.cells, at)).collect()).collect()
}

/// Puts cells in a table's rows, and works out what each spans. One that goes on from a cell that isn't above it any
/// more, or that has another width, is a cell of its own.
pub(crate) fn put_together(t: &mut Table, rows: Parts) {
    // Each cell with what's joined to it: where it starts, how many columns it's across, and whether it goes on.
    let mut all: Vec<Vec<(usize, usize, bool)>> = Vec::with_capacity(rows.len());
    for (row, parts) in t.rows.iter_mut().zip(rows) {
        let mut cells: Vec<Cell> = Vec::new();
        let mut here: Vec<(usize, usize, bool)> = Vec::new();
        for Part { mut cell, span, goes_on, joined } in parts {
            match here.last_mut().filter(|_| joined) {
                Some(lead) => {
                    lead.1 += span;
                    cell.covered = true;
                }
                None => here.push((cells.len(), span, goes_on)),
            }
            cells.push(cell);
            cells.extend((1..span).map(|_| Cell { covered: true, ..Default::default() }));
        }
        for (start, wide, on) in &mut here {
            *on = *on && all.last().is_some_and(|above| above.iter().any(|a| (a.0, a.1) == (*start, *wide)));
            cells[*start].covered = *on;
            if !*on {
                cells[*start].col_span = *wide as u32;
            }
        }
        row.cells = cells;
        all.push(here);
    }
    for r in 0..all.len() {
        for &(start, ..) in all[r].iter().filter(|c| !c.2) {
            let below = all[r + 1..].iter().take_while(|row| row.iter().any(|c| c.0 == start && c.2)).count();
            t.rows[r].cells[start].row_span = 1 + below as u32;
        }
    }
    let wide = t.rows.iter().map(|r| r.cells.len()).max().unwrap_or(0);
    t.columns.resize(wide, t.columns.last().copied().unwrap_or_default());
}

/// Takes out the columns no cell starts in any more. The one before each gets its width.
pub(crate) fn drop_columns(rows: &mut Parts, columns: &mut Vec<Emu>) {
    let mut starts = vec![false; columns.len()];
    for row in rows.iter() {
        let mut c = 0;
        for part in row {
            starts.iter_mut().skip(c).take(1).for_each(|s| *s = true);
            c += part.span;
        }
    }
    for c in (1..columns.len()).rev().filter(|&c| !starts[c]) {
        columns[c - 1].0 += columns[c].0;
        columns.remove(c);
        for row in rows.iter_mut() {
            narrow(row, c);
        }
    }
}

/// [`drop_columns`] for a table whose rows went, with the ones that split its columns up.
pub(crate) fn trim_columns(t: &mut Table) {
    let mut starts = vec![t.rows.is_empty(); t.columns.len()];
    for tc in (0..t.rows.len()).flat_map(|r| tcs(t, r)) {
        starts.iter_mut().skip(tc.col).take(1).for_each(|s| *s = true);
    }
    if starts.iter().skip(1).all(|s| *s) {
        return;
    }
    let mut rows = take_apart(t);
    drop_columns(&mut rows, &mut t.columns);
    put_together(t, rows);
}

/// Takes a column out of the cell that's across it.
fn narrow(row: &mut [Part], column: usize) {
    let mut c = 0;
    if let Some(part) = row.iter_mut().find(|p| {
        c += p.span;
        c > column
    }) {
        part.span -= 1;
    }
}

/// Takes out some of a row's cells, whose room goes to the one before each, or after it at the start of `within`.
/// Says where the ones that are left are.
pub(crate) fn absorb(row: &mut Vec<Part>, within: std::ops::Range<usize>, goes: &mut dyn FnMut(&Part) -> bool) -> std::ops::Range<usize> {
    let rest = row.split_off(within.end);
    let some = row.split_off(within.start);
    let mut room = 0;
    for mut part in some {
        if !goes(&part) {
            part.span += std::mem::take(&mut room);
            row.push(part);
        } else if row.len() > within.start {
            row.last_mut().unwrap().span += part.span;
        } else {
            room += part.span;
        }
    }
    let end = row.len();
    row.extend(rest);
    within.start..end
}

/// Changes a cell's own properties.
pub(crate) fn change_props(cell: &mut Cell, f: impl FnOnce(&mut Element)) {
    let mut tc = cell.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "tc"));
    f(tc.child_or_insert(ns::W, "tcPr"));
    cell.origin = Origin::new(tc);
}

/// How wide some of the columns are together, in twips.
pub(crate) fn across(columns: &[Emu], from: usize, n: usize) -> i64 {
    columns.iter().skip(from).take(n).map(|c| c.twips()).sum()
}

pub(crate) fn set_width(pr: &mut Element, twips: i64) {
    pr.place(Element::new(ns::W, "tcW").with_attr(ns::W, "w", twips.to_string()).with_attr(ns::W, "type", "dxa"), CELL);
}

/// Has each cell say how wide its columns are. Unless `all`, only the ones that say a width, or are new.
pub(crate) fn say_widths(t: &mut Table, all: bool) {
    let columns = t.columns.clone();
    let mut rows = take_apart(t);
    for row in &mut rows {
        let mut c = 0;
        for i in 0..row.len() {
            let own = across(&columns, c, row[i].span);
            let taken: usize = row[i + 1..].iter().take_while(|p| p.joined).map(|p| p.span).sum();
            let whole = if row[i].joined { own } else { own + across(&columns, c + row[i].span, taken) };
            c += row[i].span;
            let cell = &mut row[i].cell;
            // (One the file leaves out has nothing to say it in.)
            let left_out = cell.blocks.is_empty() && cell.origin.get().is_none();
            if left_out || !all && cell.origin.get().is_some() && props(cell).and_then(cell_width).is_none_or(|w| w == whole) {
                continue;
            }
            change_props(cell, |pr| {
                set_width(pr, whole);
                // What a tracked merge made of the cell tells how wide it was.
                if whole != own {
                    if let Some(old) = pr.child_mut(ns::W, "tcPrChange").and_then(|e| e.child_mut(ns::W, "tcPr")) {
                        set_width(old, own);
                    }
                }
            });
        }
    }
    put_together(t, rows);
}

pub(crate) fn props(cell: &Cell) -> Option<&Element> {
    cell.origin.get()?.child(ns::W, "tcPr")
}

/// Whether a table has tracked changes to its cells that are being accepted or rejected.
pub(crate) fn any_marks(t: &Table) -> bool {
    t.rows.iter().flat_map(|r| &r.cells).any(|c| CELL_MARKS.iter().any(|m| cell_mark(c, m, false).is_some()))
}

/// Accepts or rejects the changes to the cells of a table's rows, which are as they were in the file. Says which rows
/// had a merge accepted, that can have left them with nothing of their own.
pub(crate) fn resolve(rows: &mut Parts, columns: &mut Vec<Emu>, accept: bool, count: &mut usize) -> Vec<bool> {
    let mut merged = vec![false; rows.len()];
    let mut gone: Vec<Vec<bool>> = Vec::with_capacity(rows.len());
    for (row, merged) in rows.iter_mut().zip(&mut merged) {
        let mut out: Vec<Part> = Vec::with_capacity(row.len());
        let mut leaves = Vec::with_capacity(row.len());
        for mut part in std::mem::take(row) {
            let [ins, del, merge] = CELL_MARKS.map(|m| cell_mark(&part.cell, m, false).cloned());
            if ins.is_none() && del.is_none() && merge.is_none() {
                out.push(part);
                leaves.push(false);
                continue;
            }
            *count += 1;
            change_props(&mut part.cell, |pr| pr.clear(ns::W, &CELL_MARKS));
            if let Some(merge) = merge {
                let state = merge.attr_ns(ns::W, if accept { "vMerge" } else { "vMergeOrig" });
                part.goes_on = state == Some("cont");
                *merged |= accept && part.goes_on;
            }
            if part.joined && del.is_some() {
                if let Some(lead) = out.last_mut().filter(|_| accept) {
                    lead.span += part.span;
                    *merged = true;
                    continue;
                }
                part.joined = false;
                part.goes_on = props(&part.cell).is_some_and(goes_on);
            } else if del.is_some() && accept || ins.is_some() && !accept {
                leaves.push(true);
                out.push(part);
                continue;
            }
            out.push(part);
            leaves.push(false);
        }
        *row = out;
        gone.push(leaves);
    }
    // A column goes when every cell in it does, but for those that are across others too.
    for c in (0..columns.len()).rev() {
        let mut any = false;
        let all = rows.iter().zip(&gone).all(|(row, gone)| {
            let mut to = 0;
            let at = row.iter().position(|p| {
                to += p.span;
                to > c
            });
            at.is_none_or(|i| {
                any |= gone[i];
                gone[i] || row[i].span > 1
            })
        });
        if any && all {
            columns.remove(c);
            rows.iter_mut().for_each(|row| narrow(row, c));
        }
    }
    // Where only some of them go, the cell beside each takes its room.
    for (row, gone) in rows.iter_mut().zip(gone) {
        let mut out: Vec<Part> = Vec::with_capacity(row.len());
        let mut room = 0;
        for (mut part, gone) in std::mem::take(row).into_iter().zip(gone) {
            match out.last_mut().filter(|_| gone) {
                Some(before) => before.span += part.span,
                None if gone => room += part.span,
                None if part.span > 0 => {
                    part.span += std::mem::take(&mut room);
                    out.push(part);
                }
                None => {}
            }
        }
        if room > 0 {
            let blocks = vec![Block::Paragraph(Paragraph::default())];
            out.push(Part::new(Cell { blocks, ..Default::default() }, room));
        }
        *row = out;
    }
    drop_columns(rows, columns);
    merged
}

/// The columns' widths as the cells in just one say them, for after a change to those is rejected.
pub(crate) fn widths_from_cells(t: &mut Table) {
    for (c, width) in t.columns.iter_mut().enumerate() {
        let own = t.rows.iter().filter_map(|r| r.cells.get(c)).filter(|x| !x.covered && x.col_span <= 1);
        if let Some(w) = own.filter_map(props).find_map(cell_width) {
            if width.twips() != w {
                *width = Emu::from_twips(w);
            }
        }
    }
}

/// Notes how wide the columns were before the first tracked change to them, as Word does (`w:tblGridChange`).
pub(crate) fn keep_grid(before: &Table, after: &mut Table, id: impl FnOnce() -> Change) {
    let kept = after.origin.get().and_then(|o| o.path(ns::W, &["tblGrid", "tblGridChange"])).is_some();
    if kept || before.columns.is_empty() || before.columns == after.columns {
        return;
    }
    let mut was = Element::new(ns::W, "tblGrid");
    for c in &before.columns {
        was.push(Element::new(ns::W, "gridCol").with_attr(ns::W, "w", c.twips().to_string()));
    }
    let change = Element::new(ns::W, "tblGridChange").with_attr(ns::W, "id", id().id).with_child(was);
    let mut root = after.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "tbl"));
    if root.child(ns::W, "tblGrid").is_none() {
        root.place(Element::new(ns::W, "tblGrid"), &[&["tblPr"], &["tblGrid"], &["tr"]]);
    }
    root.child_or_insert(ns::W, "tblGrid").push(change);
    after.origin = Origin::new(root);
}

/// Once the last change to a table is rejected, its columns are as wide as they were. (After one is accepted, what was
/// kept isn't what the rest go back to.)
pub(crate) fn settle_grid(t: &mut Table, accept: bool, settled: bool) {
    let kept = t.origin.get().and_then(|o| o.path(ns::W, &["tblGrid", "tblGridChange"]));
    let Some(kept) = kept.filter(|_| settled) else { return };
    let changed = |o: &Origin, props: &str| {
        o.get().and_then(|o| o.child(ns::W, props)).is_some_and(|pr| {
            pr.elements().any(|e| {
                let name = e.local.strip_prefix(SET_ASIDE).unwrap_or(&e.local);
                CELL_MARKS.contains(&name) || matches!(name, "ins" | "del" | "tblPrChange" | "trPrChange" | "tcPrChange")
            })
        })
    };
    let left = changed(&t.origin, "tblPr")
        || t.rows.iter().any(|r| changed(&r.origin, "trPr") || r.cells.iter().any(|c| changed(&c.origin, "tcPr")));
    if left && !accept {
        return;
    }
    let was: Vec<Emu> = kept
        .child(ns::W, "tblGrid")
        .into_iter()
        .flat_map(Element::elements)
        .filter_map(|c| c.attr_ns(ns::W, "w")?.parse().ok())
        .map(Emu::from_twips)
        .collect();
    let mut root = t.origin.get().cloned().unwrap();
    root.child_or_insert(ns::W, "tblGrid").clear(ns::W, &["tblGridChange"]);
    t.origin = Origin::new(root);
    if !accept && was.len() == t.columns.len() {
        t.columns = was;
        say_widths(t, false);
    }
}

/// Changes to a table that count as one.
pub(crate) struct Group {
    pub kind: RevisionKind,
    pub text: &'static str,
    pub change: Change,
    /// The elements that say so, by name and id.
    pub marks: Vec<(String, Change)>,
    /// The text it put in (`false`) or took out (`true`).
    pub runs: Vec<(bool, Change)>,
    /// The first of its cells.
    pub at: (usize, usize),
}

pub(crate) fn change_of(el: &Element) -> Change {
    Change {
        id: el.attr_ns(ns::W, "id").unwrap_or("").to_string(),
        author: el.attr_ns(ns::W, "author").unwrap_or("").to_string(),
        date: el.attr_ns(ns::W, "date").map(str::to_string),
    }
}

pub(crate) fn together(a: &Change, b: &Change) -> bool {
    a.author == b.author && a.date == b.date
}

impl Group {
    fn new(kind: RevisionKind, text: &'static str, el: &Element, at: (usize, usize)) -> Group {
        let mut g = Group { kind, text, change: change_of(el), marks: Vec::new(), runs: Vec::new(), at };
        g.add(el);
        g
    }

    fn add(&mut self, el: &Element) {
        self.marks.push((el.local.to_string(), change_of(el)));
    }

    /// Whether a change in the table's text is part of this one.
    pub fn has(&self, id: &str, author: &str, date: Option<&str>) -> bool {
        let is = |c: &Change| c.id == id && c.author == author && c.date.as_deref() == date;
        self.marks.iter().any(|m| is(&m.1)) || self.runs.iter().any(|r| is(&r.1))
    }

    /// Takes in what moving `blocks` marked: `del` where they were, or `ins` and `pPrChange` where they went.
    fn add_text(&mut self, blocks: &[Block], names: &[&str], keys: &[Change]) {
        let mine = |el: &Element| names.contains(&&*el.local) && keys.iter().any(|k| together(k, &change_of(el)));
        let mut found: Vec<Element> = Vec::new();
        for b in blocks {
            match b {
                Block::Paragraph(p) => {
                    self.add_paragraph(p, names, keys);
                    if let Some(pr) = p.origin.get().and_then(|o| o.child(ns::W, "pPr")) {
                        let mark = pr.child(ns::W, "rPr").into_iter().flat_map(Element::elements);
                        found.extend(pr.elements().chain(mark).filter(|e| mine(e)).cloned());
                    }
                }
                Block::Table(t) => {
                    for row in &t.rows {
                        let pr = row.origin.get().and_then(|o| o.child(ns::W, "trPr"));
                        found.extend(pr.into_iter().flat_map(Element::elements).filter(|e| mine(e)).cloned());
                        row.cells.iter().for_each(|c| self.add_text(&c.blocks, names, keys));
                    }
                }
                Block::Raw { .. } => {}
            }
        }
        found.iter().for_each(|el| self.add(el));
    }

    fn add_paragraph(&mut self, p: &Paragraph, names: &[&str], keys: &[Change]) {
        for i in &p.content {
            let origin = match i {
                Inline::Text(r) => {
                    for (deleted, change) in [(false, &r.tracked.inserted), (true, &r.tracked.deleted)] {
                        let Some(change) = change.as_deref().filter(|c| keys.iter().any(|k| together(k, c))) else { continue };
                        let run = (deleted, change.clone());
                        if names.contains(&if deleted { "del" } else { "ins" }) && self.runs.last() != Some(&run) {
                            self.runs.push(run);
                        }
                    }
                    continue;
                }
                Inline::Raw { xml } => Some(xml),
                Inline::Image(img) => img.origin.get(),
                Inline::Break { origin, .. } => origin.get(),
            };
            let Some(el) = origin else { continue };
            // (One can be in another: someone's deletion in someone else's insertion.)
            for el in std::iter::once(el).chain(el.child(ns::W, "del")) {
                if names.contains(&&*el.local) && keys.iter().any(|k| together(k, &change_of(el))) {
                    self.add(el);
                }
            }
        }
    }
}

/// A row put in or taken out by `mark`, when its cells are marked with it, as Word does.
pub(crate) fn row_group(row: &Row, mark: &Element, at: (usize, usize)) -> Option<Group> {
    let mut g = Group::new(RevisionKind::Row, "", mark, at);
    let name = if mark.local == "ins" { "cellIns" } else { "cellDel" };
    let same = |el: &&Element| together(&change_of(el), &g.change);
    let cells: Vec<&Element> = row.cells.iter().filter_map(|c| cell_mark(c, name, false)).filter(same).collect();
    cells.iter().for_each(|el| g.add(el));
    (!cells.is_empty()).then_some(g)
}

/// The tracked changes to a table, its rows' and its cells' properties: each merge with the text it moved, the cells
/// put in or taken out at one time, and how the table looks.
pub(crate) fn groups(t: &Table) -> Vec<Group> {
    let mut out: Vec<Group> = Vec::new();
    let changed = |el: Option<&Element>, name: &str| el.and_then(|e| e.child(ns::W, name)).cloned();
    let mut looks: Vec<(Element, (usize, usize))> = Vec::new();
    looks.extend(changed(t.origin.get().and_then(|o| o.child(ns::W, "tblPr")), "tblPrChange").map(|e| (e, (0, 0))));
    for (r, row) in t.rows.iter().enumerate() {
        looks.extend(changed(row.origin.get().and_then(|o| o.child(ns::W, "trPr")), "trPrChange").map(|e| (e, (r, 0))));
        looks.extend(row.cells.iter().enumerate().filter_map(|(c, cell)| Some((changed(props(cell), "tcPrChange")?, (r, c)))));
    }
    let marked = |c: &Cell| CELL_MARKS.iter().any(|m| cell_mark(c, m, false).is_some());
    if t.rows.iter().flat_map(|r| &r.cells).any(marked) {
        merges(t, &mut looks, &mut out);
        put_in_or_out(t, &mut looks, &mut out);
    }
    for (el, at) in looks {
        let change = change_of(&el);
        // (Without a date there's no telling what was changed at once.)
        let same = |g: &&mut Group| g.kind == RevisionKind::Formatting && change.date.is_some() && together(&g.change, &change);
        match out.iter_mut().find(same) {
            Some(g) => g.add(&el),
            None => out.push(Group::new(RevisionKind::Formatting, "", &el, at)),
        }
    }
    out
}

fn merges(t: &Table, looks: &mut Vec<(Element, (usize, usize))>, out: &mut Vec<Group>) {
    let all: Vec<Vec<Tc>> = (0..t.rows.len()).map(|r| tcs(t, r)).collect();
    for (r, row) in t.rows.iter().enumerate() {
        for (c, lead) in row.cells.iter().enumerate().filter(|(_, x)| !x.covered && (x.col_span > 1 || x.row_span > 1)) {
            let (rows, cols) = (r..r + lead.row_span.max(1) as usize, c..c + lead.col_span.max(1) as usize);
            let inside = |at: &(usize, usize)| rows.contains(&at.0) && cols.contains(&at.1);
            let within: Vec<(usize, Tc)> = (rows.start..rows.end.min(all.len()))
                .flat_map(|r| all[r].iter().map(move |tc| (r, *tc)))
                .filter(|(r, tc)| inside(&(*r, tc.col)))
                .collect();
            let mark = |(r, tc): &(usize, Tc)| {
                let cell = &t.rows[*r].cells[tc.col];
                let merge = cell_mark(cell, "cellMerge", false).filter(|m| m.attr_ns(ns::W, "vMerge").is_some());
                merge.or_else(|| cell_mark(cell, "cellDel", false).filter(|_| tc.joined))
            };
            let marks: Vec<&Element> = within.iter().filter_map(mark).collect();
            let Some((first, rest)) = marks.split_first() else { continue };
            let mut g = Group::new(RevisionKind::Cells, "Merged", first, (r, c));
            rest.iter().for_each(|el| g.add(el));
            let keys: Vec<Change> = marks.iter().map(|m| change_of(m)).collect();
            looks.retain(|(el, at)| {
                let part = inside(at) && el.local == "tcPrChange";
                if part {
                    g.add(el);
                }
                !part
            });
            g.add_text(&lead.blocks, &["ins", "pPrChange"], &keys);
            for (r, tc) in within.iter().filter(|w| (w.0, w.1.col) != (rows.start, cols.start)) {
                g.add_text(&t.rows[*r].cells[tc.col].blocks, &["del"], &keys);
            }
            out.push(g);
        }
    }
}

fn put_in_or_out(t: &Table, looks: &mut Vec<(Element, (usize, usize))>, out: &mut Vec<Group>) {
    let from = out.len();
    // The columns each group has cells in, and whether some of them were split off another.
    let mut more: Vec<(std::collections::BTreeSet<usize>, bool)> = Vec::new();
    let all: Vec<Vec<Tc>> = (0..t.rows.len()).map(|r| tcs(t, r)).collect();
    for (r, row) in t.rows.iter().enumerate() {
        // Word marks the cells of a row that's put in or taken out as well as the row.
        let whole = |name: &str, el: &Element| {
            let mark = row.origin.get().and_then(|o| o.path(ns::W, &["trPr", name]));
            mark.is_some_and(|m| together(&change_of(m), &change_of(el)))
        };
        for tc in all[r].iter().filter(|tc| !tc.joined) {
            let cell = &row.cells[tc.col];
            let split = cell_mark(cell, "cellMerge", false).filter(|m| m.attr_ns(ns::W, "vMerge").is_none());
            let ins = cell_mark(cell, "cellIns", false).filter(|m| !whole("ins", m));
            let del = cell_mark(cell, "cellDel", false).filter(|m| !whole("del", m));
            for (el, text) in [(split, "Inserted"), (ins, "Inserted"), (del, "Deleted")] {
                let Some(el) = el else { continue };
                let change = change_of(el);
                let known = (from..out.len()).find(|&i| out[i].text == text && together(&out[i].change, &change));
                let i = known.unwrap_or_else(|| {
                    out.push(Group { marks: Vec::new(), ..Group::new(RevisionKind::Cells, text, el, (r, tc.col)) });
                    more.push(Default::default());
                    out.len() - 1
                });
                out[i].add(el);
                if text == "Deleted" {
                    let keys = [out[i].change.clone()];
                    out[i].add_text(&cell.blocks, &["del"], &keys);
                }
                more[i - from].0.extend(tc.col..tc.col + tc.span);
                more[i - from].1 |= split.is_some();
            }
        }
    }
    for (g, (columns, split)) in out[from..].iter_mut().zip(more) {
        let name = if g.text == "Deleted" { "cellDel" } else { "cellIns" };
        let whole = columns.iter().all(|&c| {
            all.iter().enumerate().all(|(r, row)| {
                let at = row.iter().find(|tc| (tc.col..tc.col + tc.span).contains(&c));
                at.is_none_or(|tc| {
                    tc.span > 1 || cell_mark(&t.rows[r].cells[tc.col], name, false).is_some_and(|m| together(&change_of(m), &g.change))
                })
            })
        });
        let mut narrower = false;
        if g.text == "Inserted" {
            looks.retain(|(el, _)| {
                let part = el.local == "tcPrChange" && together(&change_of(el), &g.change);
                if part {
                    narrower = true;
                    g.add(el);
                }
                !part
            });
        }
        if whole && !split {
            g.kind = RevisionKind::Column;
        } else if split || narrower {
            g.text = "Split";
            // The rows it made are part of it.
            for row in &t.rows {
                let mark = row.origin.get().and_then(|o| o.path(ns::W, &["trPr", "ins"]));
                mark.filter(|m| together(&change_of(m), &g.change)).into_iter().for_each(|m| g.add(m));
            }
        }
    }
}
