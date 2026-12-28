//! Merging and splitting a table's cells, its columns' widths and its header rows.
//! Like `table_make`, the code loads on demand, and a change is an ordinary step that puts the table in place of the old one.

use office_core::formats::docx::{cell_mark, cell_width, tcs, CELL_MARKS};
use office_core::model::{Block, Cell, Change, Origin, Paragraph, Row, Table};
use office_core::units::Emu;
use office_core::xml::{ns, Element};
use office_engine::flow::{self, BlockBox, Resolver};
use office_engine::measure::Measurer;
use office_engine::para::{self, Ctx};
use office_engine::pos::Path;
use office_engine::text;
use serde::Deserialize;

use super::track::{change_element, delete_all, insert_in_para, restate_cell, set_mark_change};
use super::WordView;
use crate::cells::{
    absorb, across, change_of, change_props, drop_columns, put_together, say_widths, set_width, take_apart, together, Part, Parts,
};
use crate::styles::{CELL, TABLE};

/// The narrowest a column gets, in twips: Word's, which leaves room for a letter between the cells' margins.
const LEAST: i64 = 360;
/// The widest a table gets, 22 inches, and the most columns.
const MOST: i64 = 31_680;
const MOST_COLUMNS: usize = 63;

/// What to change of the caret's table. What's left out stays.
#[derive(Debug, Default, Deserialize)]
#[serde(rename_all = "camelCase", default)]
pub struct CellsDraft {
    /// Makes the selected cells one.
    pub merge: bool,
    /// Cuts the caret's cell into rows and columns.
    pub split: Option<(u32, u32)>,
    /// How wide the selected columns are, in twips.
    pub width: Option<i64>,
    /// How wide every column is, and where the table starts from the margin.
    pub widths: Option<Vec<i64>>,
    pub indent: Option<i64>,
    /// Makes the selected columns alike, or with none selected, all of them.
    pub even: bool,
    /// Makes the selected columns, `column`, or with neither all of them, as wide as their text.
    pub contents: bool,
    pub column: Option<usize>,
    /// Makes the table as wide as the text around it.
    pub fit: bool,
    /// Repeats the first row on each page, or the selected rows if that's one of them.
    pub header_rows: Option<bool>,
    /// The table, when it isn't the caret's.
    pub table: Option<Vec<u32>>,
}

fn w(name: &str, v: impl ToString) -> Element {
    Element::new(ns::W, name).with_attr(ns::W, "val", v.to_string())
}

fn blank() -> Vec<Block> {
    vec![Block::Paragraph(Paragraph::default())]
}

fn is_blank(blocks: &[Block]) -> bool {
    match blocks {
        [] => true,
        [Block::Paragraph(p)] => text::len(p) == 0 && p.content.is_empty(),
        _ => false,
    }
}

/// Which of a row's parts start in some columns.
fn inside(row: &[Part], from: usize, to: usize) -> std::ops::Range<usize> {
    let start = |to: usize| {
        let mut c = 0;
        let before = |p: &&Part| {
            c += p.span;
            c - p.span < to
        };
        row.iter().take_while(before).count()
    };
    start(from)..start(to + 1)
}

/// Makes a table's columns this wide, in twips, and what its cells and the table say of it.
fn set_widths(t: &mut Table, widths: &[i64]) {
    let was = across(&t.columns, 0, t.columns.len());
    for (c, w) in t.columns.iter_mut().zip(widths) {
        *c = Emu::from_twips((*w).clamp(LEAST, MOST));
    }
    say_widths(t, true);
    let now = across(&t.columns, 0, t.columns.len());
    let said = t.origin.get().and_then(|o| o.path(ns::W, &["tblPr", "tblW"])).and_then(|e| e.attr_ns(ns::W, "type"));
    if now != was && matches!(said, Some("pct" | "dxa")) {
        let mut root = t.origin.get().cloned().unwrap();
        let width = Element::new(ns::W, "tblW").with_attr(ns::W, "w", now.to_string()).with_attr(ns::W, "type", "dxa");
        root.child_or_insert(ns::W, "tblPr").place(width, TABLE);
        t.origin = Origin::new(root);
    }
}

impl WordView {
    /// Changes the caret's table, or the one `draft` names. Says whether it could.
    pub(super) fn change_cells(&mut self, host: &mut dyn Measurer, draft: &CellsDraft) -> bool {
        if draft.merge {
            return self.merge_cells();
        }
        if let Some((rows, cols)) = draft.split {
            return self.split_cell(rows as usize, cols as usize);
        }
        let (path, t, one) = match &draft.table {
            Some(path) => {
                let path = Path(path.clone());
                let blocks = office_engine::pos::blocks_at(self.blocks(self.story), path.container());
                let Some(Block::Table(t)) = blocks.and_then(|b| b.get(path.block() as usize)) else { return false };
                (path, t.clone(), None)
            }
            None => {
                let Some((path, r, c, t)) = self.table_at_caret() else { return false };
                (path, t.clone(), Some((r as usize, c as usize)))
            }
        };
        let t = self.with_grid(&path, t);
        let mut to = t.clone();
        let [rows, cols] = match (self.cells_selected(), one) {
            (Some((_, cells)), Some(_)) => cells,
            (None, Some((r, c))) => [(r, r), (c, c)],
            _ => [(0, 0), (0, t.columns.len() - 1)],
        };
        let now: Vec<i64> = t.columns.iter().map(|c| c.twips()).collect();
        if let Some(widths) = draft.widths.as_ref().filter(|w| w.len() == now.len()) {
            set_widths(&mut to, widths);
        }
        if let Some(width) = draft.width {
            let widths: Vec<i64> = now.iter().enumerate().map(|(c, w)| if (cols.0..=cols.1).contains(&c) { width } else { *w }).collect();
            set_widths(&mut to, &widths);
        }
        if draft.even {
            let cols = if cols.1 > cols.0 { cols.0..=cols.1 } else { 0..=now.len() - 1 };
            let each = now[cols.clone()].iter().sum::<i64>() / cols.clone().count() as i64;
            let widths: Vec<i64> = now.iter().enumerate().map(|(c, w)| if cols.contains(&c) { each } else { *w }).collect();
            set_widths(&mut to, &widths);
        }
        if draft.contents {
            let wanted = self.text_widths(host, &path, &t);
            let cols = draft.column.map_or(if cols.1 > cols.0 { cols } else { (0, now.len() - 1) }, |c| (c, c));
            let mut widths = now.clone();
            for c in cols.0..=cols.1.min(now.len() - 1) {
                widths[c] = wanted[c].unwrap_or(now[c]);
            }
            // As wide as the page at most: the widest give way.
            let room = self.text_beside(&path, &t).twips().max(LEAST * now.len() as i64);
            let mut over = widths.iter().sum::<i64>() - room;
            while over > 0 && draft.column.is_none() {
                let most = *widths.iter().max().unwrap();
                let next = widths.iter().copied().filter(|w| *w < most).max().unwrap_or(LEAST).max(LEAST);
                let alike = widths.iter().filter(|w| **w == most).count() as i64;
                let less = (most - next).min((over + alike - 1) / alike).max(1);
                widths.iter_mut().filter(|w| **w == most).for_each(|w| *w -= less);
                over -= less * alike;
            }
            set_widths(&mut to, &widths);
        }
        if draft.fit {
            let (all, room) = (now.iter().sum::<i64>().max(1), self.text_beside(&path, &t).twips());
            let mut before = 0;
            let widths: Vec<i64> = now
                .iter()
                .map(|w| {
                    let from = before * room / all;
                    before += w;
                    before * room / all - from
                })
                .collect();
            set_widths(&mut to, &widths);
        }
        if let Some(indent) = draft.indent {
            let mut root = to.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "tbl"));
            let indent = indent.clamp(-MOST, MOST);
            let ind = Element::new(ns::W, "tblInd").with_attr(ns::W, "w", indent.to_string()).with_attr(ns::W, "type", "dxa");
            root.child_or_insert(ns::W, "tblPr").place(ind, TABLE);
            to.origin = Origin::new(root);
        }
        if let Some(on) = draft.header_rows {
            // Header rows are the first ones, so only a selection that starts there can say how many.
            let last = if on && rows.0 == 0 { rows.1 } else { 0 };
            for (r, row) in to.rows.iter_mut().enumerate() {
                let header = on && r <= last;
                if row.header != header {
                    row.header = header;
                    self.mark_row_look(&t.rows[r], row);
                }
            }
        }
        if self.tracking() {
            self.mark_table(&t, &mut to);
        }
        let (r, c) = self.table_at_caret().filter(|at| at.0 == path).map_or((0, 0), |(_, r, c, _)| (r as usize, c as usize));
        self.put_resized(path, to, (r, c), true);
        true
    }

    /// A table with a width for each of its columns, which some files leave to its cells, or out.
    fn with_grid(&self, path: &Path, mut t: Table) -> Table {
        let columns = t.columns.len().max(t.rows.iter().map(|r| r.cells.len()).max().unwrap_or(0)).max(1);
        if t.columns.len() < columns || t.columns.iter().any(|c| c.0 <= 0) {
            t.columns.resize(columns, Emu(0));
            crate::cells::widths_from_cells(&mut t);
            let left = self.text_beside(path, &t).twips() - across(&t.columns, 0, columns);
            let none = t.columns.iter().filter(|c| c.0 <= 0).count().max(1) as i64;
            t.columns.iter_mut().filter(|c| c.0 <= 0).for_each(|c| *c = Emu::from_twips((left / none).max(LEAST)));
        }
        t
    }

    /// How wide each of a table's columns has to be for no line of its text to wrap, in twips. `None` for one that only
    /// has cells that are across others too.
    fn text_widths(&mut self, host: &mut dyn Measurer, path: &Path, t: &Table) -> Vec<Option<i64>> {
        const WIDE: f64 = 1e5;
        let story = self.story;
        let WordView { doc, extras, labels, measure, styles, cache, specs, .. } = self;
        let blocks = super::drawings::story_blocks(doc, story);
        let mut ctx = Ctx { host, measure, styles };
        let mut r = super::resolve::WordResolver {
            doc,
            extras,
            story: blocks,
            labels,
            label_prefix: &[],
            fields: None,
            note: None,
            grid: None,
            page: None,
            specs,
        };
        let look = r.table(path, t, WIDE);
        let mut out: Vec<Option<i64>> = vec![None; t.columns.len()];
        for (row, cells) in t.rows.iter().enumerate() {
            for (c, cell) in cells.cells.iter().enumerate().filter(|(_, x)| !x.covered && x.col_span <= 1) {
                let Some(look) = look.cells.get(row).and_then(|l| l.get(c)).filter(|l| l.turn == 0) else { continue };
                let at = [&path.0[..], &[row as u32, c as u32]].concat();
                let flow = flow::layout(&mut ctx, cache, &mut r, &cell.blocks, &at, WIDE);
                let wide = flow.blocks.iter().map(|b| match b {
                    BlockBox::Para(p) => {
                        let line = |l: &para::Line| {
                            let left = l.frags.iter().map(|f| f.x).fold(f64::MAX, f64::min);
                            let right = l.frags.iter().map(|f| f.x + f.width).fold(f64::MIN, f64::max);
                            (right - left).max(0.0)
                        };
                        let indents = p.spec.indent_start + p.spec.indent_end + p.spec.first_line.max(0.0);
                        p.layout.lines.iter().map(line).fold(0.0, f64::max) + indents
                    }
                    BlockBox::Table(t) => t.width,
                    _ => 0.0,
                });
                // (A pixel more, for a line that just fits to fit.)
                let px = wide.fold(0.0, f64::max) + look.margins[1] + look.margins[3] + 1.0;
                out[c] = Some(out[c].unwrap_or(LEAST).max((px * 15.0).ceil() as i64));
            }
        }
        out
    }

    /// Makes the selected cells one, which gets all their text.
    fn merge_cells(&mut self) -> bool {
        let Some((path, [rows, cols])) = self.cells_selected() else { return false };
        let Some(Block::Table(t)) =
            office_engine::pos::blocks_at(self.blocks(self.story), path.container()).and_then(|b| b.get(path.block() as usize))
        else {
            return false;
        };
        let mut t = self.with_grid(&path, t.clone());
        if t.owner(rows.0, cols.0).is_none_or(|o| t.owner(rows.1, cols.1) == Some(o)) {
            return false;
        }
        let tracked = self.tracking();
        let leads = |r: usize| tcs(&t, r).iter().map(|tc| !tc.goes_on && !tc.joined && t.rows[r].cells[tc.col].row_span > 1).collect();
        let tall: Vec<Vec<bool>> = (0..t.rows.len()).map(leads).collect();
        if tracked {
            self.take_in_merges(&mut t, rows, cols);
        }
        // Cells this author put in, which aren't accepted yet, need no mark to go: another one of theirs, or one that was
        // there, takes their room.
        let new: Vec<Vec<bool>> = (0..t.rows.len())
            .map(|r| tcs(&t, r).iter().map(|tc| tracked && !tc.joined && self.is_new_cell(&t.rows[r], &t.rows[r].cells[tc.col])).collect())
            .collect();
        let mut parts = take_apart(&mut t);
        let lead = |parts: &Parts, r: usize| {
            let at = inside(&parts[r], cols.0, cols.1);
            at.clone().find(|&i| !new[r][i]).unwrap_or(at.start)
        };
        let leads: Vec<usize> = (0..parts.len()).map(|r| if (rows.0..=rows.1).contains(&r) { lead(&parts, r) } else { 0 }).collect();
        let mut moved = Vec::new();
        for (r, row) in parts.iter_mut().enumerate().take(rows.1 + 1).skip(rows.0) {
            for i in inside(row, cols.0, cols.1) {
                let part = &row[i];
                if (r > rows.0 || i != leads[r]) && !part.goes_on && !part.joined && !is_blank(&part.cell.blocks) {
                    moved.extend(part.cell.blocks.iter().cloned());
                }
            }
        }
        if tracked {
            // The text shows in both places until the merge is accepted: where it goes gets a copy.
            Self::without_changes(&mut moved);
            self.copy_notes(&mut moved);
            self.copy_parts(&mut moved);
            self.paste_notes(&mut moved);
            self.paste_parts(&mut moved);
            self.settle_pasted(&mut moved);
            self.mark_merge(&t.columns, &mut parts, (&tall, &new, &leads), rows, cols);
        } else {
            for (r, row) in parts.iter_mut().enumerate().take(rows.1 + 1).skip(rows.0) {
                let at = inside(row, cols.0, cols.1);
                let lead = &mut row[at.start];
                lead.span = cols.1 - cols.0 + 1;
                lead.goes_on = r > rows.0;
                change_props(&mut lead.cell, |pr| {
                    pr.clear(ns::W, &CELL_MARKS);
                    set_width(pr, across(&t.columns, cols.0, lead.span));
                });
                if lead.goes_on {
                    lead.cell.blocks = blank();
                }
                row.drain(at.start + 1..at.end);
            }
        }
        let lead = inside(&parts[rows.0], cols.0, cols.1).start;
        self.add_moved(&mut parts[rows.0][lead].cell.blocks, moved, tracked);
        // What only a merged cell is across is one column, and one row.
        drop_columns(&mut parts, &mut t.columns);
        if !tracked {
            for r in (rows.0 + 1..=rows.1).rev().filter(|&r| parts[r].iter().all(|p| p.goes_on)).collect::<Vec<_>>() {
                parts.remove(r);
                t.rows.remove(r);
            }
        }
        put_together(&mut t, parts);
        self.put_resized(path, t, (rows.0, cols.0), false);
        true
    }

    /// Makes merges among some cells that aren't accepted yet part of the one that's made of them now: the cells they
    /// took in are told by one change, and rejecting it takes back all the text that moved.
    fn take_in_merges(&self, t: &mut Table, rows: (usize, usize), cols: (usize, usize)) {
        let cells = || (rows.0..=rows.1).flat_map(|r| (cols.0..=cols.1).map(move |c| (r, c)));
        let merge = |(r, c): (usize, usize)| {
            let cell = &t.rows[r].cells[c];
            let gone = || cell_mark(cell, "cellDel", false).filter(|_| tcs(t, r).iter().any(|tc| tc.col == c && tc.joined));
            // (One without `vMerge` is a split.)
            let merge = cell_mark(cell, "cellMerge", false).filter(|m| m.attr_ns(ns::W, "vMerge").is_some());
            merge.or_else(gone).map(change_of)
        };
        let earlier: Vec<Change> = cells().filter_map(merge).collect();
        if earlier.is_empty() {
            return;
        }
        let mut ids = self.change_ids();
        let now = ids.take();
        self.ids_used(ids);
        let restate = |c: &Change| earlier.iter().any(|e| together(e, c)).then(|| Change { id: c.id.clone(), ..now.clone() });
        for (r, c) in cells() {
            restate_cell(&mut t.rows[r].cells[c], &restate);
        }
    }

    /// Marks a merge for review: every cell stays in the file, with its text marked as gone from it and what it was.
    /// Which of the parts were the first of a cell over several rows (`tall`), which just go (`new`), and which one of a
    /// row's the others go into.
    fn mark_merge(
        &self,
        columns: &[Emu],
        parts: &mut Parts,
        (tall, new, leads): (&[Vec<bool>], &[Vec<bool>], &[usize]),
        rows: (usize, usize),
        cols: (usize, usize),
    ) {
        let mut ids = self.change_ids();
        for r in rows.0..=rows.1 {
            let at = inside(&parts[r], cols.0, cols.1);
            let stay: Vec<bool> = at.clone().map(|i| i == leads[r] || !new[r][i]).collect();
            // What the ones that stay were before: how wide, and whether first of a cell over several rows.
            let had: Vec<(i64, bool)> = at
                .clone()
                .filter(|&i| stay[i - at.start])
                .map(|i| (across(columns, parts[r][..i].iter().map(|p| p.span).sum(), parts[r][i].span), tall[r][i]))
                .collect();
            let is_new = new[r][leads[r]];
            let joined: i64 = had[1..].iter().map(|h| h.0).sum();
            let mut left = stay.iter();
            let alone = parts[r].len();
            let at = absorb(&mut parts[r], at, &mut |_| left.next() == Some(&false));
            let wider = at.len() > 1 || parts[r].len() < alone;
            for i in at.clone() {
                let part = &mut parts[r][i];
                let was = if part.goes_on { Some("cont") } else { had[i - at.start].1.then_some("rest") };
                let own = had[i - at.start].0;
                if i == at.start && is_new {
                    if r > rows.0 {
                        part.cell.blocks = blank();
                    }
                } else if i > at.start || r > rows.0 {
                    delete_all(&mut part.cell.blocks, &mut ids);
                }
                if i > at.start {
                    if part.joined {
                        continue;
                    }
                    (part.joined, part.goes_on) = (true, false);
                    let gone = change_element("cellDel", &ids.take());
                    change_props(&mut part.cell, |pr| {
                        // What it was before a merge that isn't accepted either.
                        let before = pr.child(ns::W, "cellMerge").map(|m| m.attr_ns(ns::W, "vMergeOrig").map(str::to_string));
                        pr.clear(ns::W, &["vMerge", "cellIns", "cellDel", "cellMerge"]);
                        match before.as_ref().map_or(was, |b| b.as_deref()) {
                            Some("cont") => pr.place(Element::new(ns::W, "vMerge"), CELL),
                            Some(_) => pr.place(w("vMerge", "restart"), CELL),
                            None => {}
                        }
                        set_width(pr, own);
                        pr.place(gone, CELL);
                    });
                    continue;
                }
                // A new cell goes when it's rejected, merged or not: only one that was there has something to say.
                let below = (rows.0 + 1..=rows.1).any(|r| !new[r][leads[r]]);
                let now = if is_new {
                    was
                } else if r > rows.0 {
                    Some("cont")
                } else {
                    (below || was.is_some()).then_some("rest")
                };
                part.goes_on = r > rows.0;
                change_props(&mut part.cell, |pr| {
                    if pr.child(ns::W, "tcW").is_none() {
                        set_width(pr, own);
                    }
                    if wider {
                        // The cells merged into it are told by how much wider it got in the same change. A cell can say
                        // only one change to how it looks, so an earlier one is part of this from here on.
                        let whole = across(columns, cols.0, cols.1 - cols.0 + 1);
                        let mut old = pr.path(ns::W, &["tcPrChange", "tcPr"]).cloned().unwrap_or_else(|| {
                            let mut old = pr.clone();
                            old.clear(ns::W, &CELL_MARKS);
                            old
                        });
                        let was = cell_width(&old).unwrap_or(own);
                        set_width(&mut old, if joined > 0 { was.min(whole - joined) } else { was });
                        pr.place(change_element("tcPrChange", &ids.take()).with_child(old), CELL);
                        set_width(pr, whole);
                    }
                    if now != was {
                        let before = pr.child(ns::W, "cellMerge").map(|m| m.attr_ns(ns::W, "vMergeOrig").map(str::to_string));
                        let mut merge = change_element("cellMerge", &ids.take());
                        if let Some(before) = before.unwrap_or(was.map(str::to_string)) {
                            merge.set_attr(ns::W, "vMergeOrig", before);
                        }
                        if let Some(now) = now {
                            merge.set_attr(ns::W, "vMerge", now);
                        }
                        pr.clear(ns::W, &["vMerge"]);
                        pr.place(merge, CELL);
                    }
                });
            }
        }
        self.ids_used(ids);
    }

    /// Puts the text of merged cells after what's in the one that gets it.
    fn add_moved(&self, blocks: &mut Vec<Block>, mut moved: Vec<Block>, tracked: bool) {
        if moved.is_empty() {
            return;
        }
        let empty = is_blank(blocks);
        if !tracked {
            if empty {
                blocks.clear();
            }
            blocks.append(&mut moved);
            return;
        }
        for b in &mut moved {
            match b {
                // (Its paragraphs get ids of their own.)
                Block::Paragraph(p) => {
                    if let Some(mut o) = p.origin.get().cloned() {
                        o.attrs.retain(|a| a.ns.as_deref() != Some(ns::W14));
                        p.origin = Origin::new(o);
                    }
                }
                Block::Table(t) => {
                    for row in &mut t.rows {
                        self.mark_row(row, true);
                    }
                }
                Block::Raw { .. } => {}
            }
        }
        let first = blocks.len();
        if let (true, Some(Block::Paragraph(into)), [Block::Paragraph(p), ..]) = (empty, blocks.last_mut(), &moved[..]) {
            // The first goes in the paragraph that's there, whose own formatting comes back if it's rejected.
            let was = into.clone();
            (into.props, into.content) = (p.props.clone(), p.content.clone());
            if into.props != was.props {
                self.mark_paragraph(&was, into);
            }
            moved.remove(0);
        }
        blocks.append(&mut moved);
        let mut ids = self.change_ids();
        let last = blocks.len() - 1;
        for (i, b) in blocks.iter_mut().enumerate().skip(first.saturating_sub(1)) {
            let Block::Paragraph(p) = b else { continue };
            if i >= first || empty {
                insert_in_para(p, 0, text::len(p), &mut ids);
            }
            if i < last {
                set_mark_change(p, Some(("ins", &ids.take())));
            }
        }
        self.ids_used(ids);
    }

    /// Cuts the caret's cell into rows and columns, along the lines the table has where it can. All the text stays in
    /// the first.
    fn split_cell(&mut self, rows: usize, cols: usize) -> bool {
        let Some((path, r, c, t)) = self.table_at_caret() else { return false };
        let (r, c) = (r as usize, c as usize);
        let mut t = self.with_grid(&path, t.clone());
        let (tall, wide) = (t.rows[r].cells[c].row_span.max(1) as usize, t.rows[r].cells[c].col_span.max(1) as usize);
        let (rows, cols) = (rows.clamp(1, 200), cols.clamp(1, MOST_COLUMNS));
        if rows * cols < 2 || t.columns.len() + cols.saturating_sub(wide) > MOST_COLUMNS {
            return false;
        }
        let tracked = self.tracking();
        // Splitting what's only merged for now takes the merge back.
        if self.take_back_merge(&path, (r as u32, c as u32)) {
            return true;
        }
        let look = super::commands::cell_look(&t.rows[r].cells[c]);
        let mut parts = take_apart(&mut t);
        // Where it's cut, by column: along the ones there are, or new ones that split those up.
        let columns = t.columns.len();
        let mut cuts: Vec<usize> = if cols <= wide {
            (0..=cols).map(|k| c + wide * k / cols).collect()
        } else {
            let whole = across(&t.columns, c, wide);
            let each = whole / cols as i64;
            if each < 20 {
                return false;
            }
            // (A line that's all but there is the one.)
            let near = (each / 4).min(60);
            let mut cuts = vec![c];
            for k in 1..cols {
                let want = whole * k as i64 / cols as i64;
                let (mut at, mut x) = (c, 0);
                while x + t.columns[at].twips() <= want + near {
                    x += t.columns[at].twips();
                    at += 1;
                }
                if want > x + near {
                    let rest = t.columns[at].twips() - (want - x);
                    t.columns[at] = Emu::from_twips(want - x);
                    t.columns.insert(at + 1, Emu::from_twips(rest));
                    for row in &mut parts {
                        let mut to = 0;
                        if let Some(p) = row.iter_mut().find(|p| {
                            to += p.span;
                            to > at
                        }) {
                            p.span += 1;
                        }
                    }
                    at += 1;
                }
                cuts.push(at);
            }
            cuts
        };
        let whole = wide + t.columns.len() - columns;
        if cols > wide {
            cuts.push(c + whole);
        }
        // New rows go below, where every other cell is one with the cell above.
        for at in (r + tall..).take(rows.saturating_sub(tall)) {
            let mut below: Vec<Part> = Vec::new();
            for p in &parts[at - 1] {
                match below.last_mut().filter(|_| p.joined) {
                    Some(lead) => lead.span += p.span,
                    None => {
                        let mut cell =
                            Cell { blocks: blank(), fill: p.cell.fill.clone(), origin: p.cell.origin.clone(), ..Default::default() };
                        // (Of a column that's being put in or taken out, the new cell is part too.)
                        office_core::formats::docx::controls::put_around(&mut cell, Vec::new());
                        change_props(&mut cell, |pr| {
                            pr.clear(ns::W, &["cellMerge", "tcPrChange", "vMerge"]);
                            if pr.child(ns::W, "tcW").is_none() {
                                set_width(pr, across(&t.columns, below.iter().map(|p: &Part| p.span).sum(), p.span));
                            }
                        });
                        below.push(Part { goes_on: true, ..Part::new(cell, p.span) });
                    }
                }
            }
            let mut row = Row::default();
            if tracked {
                self.mark_row(&mut row, true);
            }
            t.rows.insert(at, row);
            parts.insert(at, below);
        }
        let height = tall.max(rows);
        let mut ids = self.change_ids();
        // (An id that's taken counts as a change to sign.)
        let new = tracked.then(|| change_element("cellIns", &ids.take()));
        let starts: Vec<usize> = (0..rows).map(|k| r + if rows > tall { k } else { tall * k / rows }).collect();
        for (at, row) in parts.iter_mut().enumerate().take(r + height).skip(r) {
            let i = inside(row, c, c + whole - 1).start;
            let own_row = t.rows[at].origin.get().and_then(|o| o.path(ns::W, &["trPr", "ins"])).is_some();
            let (leads, there) = (starts.contains(&at), at < r + tall && !own_row);
            let mut plain = row[i].cell.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "tc"));
            office_core::formats::docx::controls::bare(&mut plain);
            plain.child_or_insert(ns::W, "tcPr").clear(ns::W, &["cellIns", "cellDel", "cellMerge", "tcPrChange", "vMerge", "gridSpan"]);
            let fill = row[i].cell.fill.clone();
            let mut cut: Vec<Part> = Vec::with_capacity(cols);
            for (k, edge) in cuts.windows(2).enumerate() {
                let span = edge[1] - edge[0];
                let width = across(&t.columns, edge[0], span);
                let mut part = if k == 0 {
                    std::mem::replace(&mut row[i], Part::new(Cell::default(), 1))
                } else {
                    let mark = Paragraph { mark: look.clone(), ..Default::default() };
                    let cell = Cell {
                        blocks: vec![Block::Paragraph(mark)],
                        fill: fill.clone(),
                        origin: Origin::new(plain.clone()),
                        ..Default::default()
                    };
                    Part::new(cell, span)
                };
                let was = part.goes_on || at == r && tall > 1;
                part.span = span;
                part.goes_on = !leads;
                change_props(&mut part.cell, |pr| {
                    if tracked && there && k == 0 && cols > 1 && pr.child(ns::W, "tcPrChange").is_none() {
                        let mut old = pr.clone();
                        old.clear(ns::W, &CELL_MARKS);
                        pr.place(change_element("tcPrChange", &ids.take()).with_child(old), CELL);
                    }
                    set_width(pr, width);
                    if let Some(new) = new.clone().filter(|_| there && k > 0) {
                        pr.place(new, CELL);
                    }
                    // A cell over several rows that's cut between them says what it was part of.
                    if tracked && there && k == 0 && was && rows > 1 && (leads || at == r) {
                        let mut merge = change_element("cellMerge", &ids.take());
                        merge.set_attr(ns::W, "vMergeOrig", if at == r { "rest" } else { "cont" });
                        if starts.iter().find(|s| **s > at).copied().unwrap_or(r + height) > at + 1 {
                            merge.set_attr(ns::W, "vMerge", "rest");
                        }
                        pr.clear(ns::W, &["vMerge"]);
                        pr.place(merge, CELL);
                    }
                });
                cut.push(part);
            }
            row.splice(i..=i, cut);
        }
        if tracked {
            self.ids_used(ids);
        }
        put_together(&mut t, parts);
        self.put_resized(path, t, (r, c), true);
        true
    }
}
