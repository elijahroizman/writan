//! A table row's cells as a Word file has them. The model gives every grid column a cell, covered by a neighbor's
//! span or not. Word stores none under a span across, and a bare `w:vMerge` for each row of a span down.
//!
//! A merge someone tracked keeps the cells that went into it until it's accepted. One merged into the cell above has
//! `w:cellMerge` where `w:vMerge` would be. One merged into the cell before it is marked deleted (`w:cellDel`), and
//! that cell already has the width of them all, with its old one in a
//! `w:tcPrChange` by the same author at the same time. The model has both kinds as covered cells that still hold what was
//! in them.

use super::val;
use crate::model::{Cell, Table};
use crate::xml::{ns, Element};

/// The tracked changes to a cell itself.
pub const CELL_MARKS: [&str; 3] = ["cellIns", "cellDel", "cellMerge"];

/// What a change's element is called for a while when only others are being accepted or rejected.
pub const SET_ASIDE: &str = "writanHidden";

/// One of a row's cells in the file.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Tc {
    pub col: usize,
    /// How many columns it's across, without the cells merged into it by a change still to be accepted.
    pub span: usize,
    /// It's part of the cell above.
    pub goes_on: bool,
    /// It's part of the cell before it, by such a change.
    pub joined: bool,
}

/// A cell's tracked change by its name, `aside` or not.
pub fn cell_mark<'a>(cell: &'a Cell, name: &str, aside: bool) -> Option<&'a Element> {
    let named = |e: &&Element| e.local == *name || aside && e.local.strip_prefix(SET_ASIDE) == Some(name);
    cell.origin.get()?.child(ns::W, "tcPr")?.elements().filter(|e| e.in_ns(ns::W)).find(named)
}

/// Whether a cell's properties say that it's part of the one above.
pub fn goes_on(tc_pr: &Element) -> bool {
    match tc_pr.child(ns::W, "vMerge") {
        Some(m) => val(m) != Some("restart"),
        None => tc_pr.child(ns::W, "cellMerge").and_then(|m| m.attr_ns(ns::W, "vMerge")) == Some("cont"),
    }
}

/// A cell's width in its properties, in twips, when it has one of its own.
pub fn cell_width(tc_pr: &Element) -> Option<i64> {
    let w = tc_pr.child(ns::W, "tcW").filter(|w| w.attr_ns(ns::W, "type") == Some("dxa"))?;
    w.attr_ns(ns::W, "w")?.parse().ok().filter(|w| *w > 0)
}

/// How much wider the tracked change in `lead`'s properties made it, if that's the change `gone` was made in, too.
pub(super) fn grown(lead: &Element, gone: &Element) -> Option<i64> {
    let change = lead.child(ns::W, "tcPrChange")?;
    let same = |k: &str| change.attr_ns(ns::W, k) == gone.attr_ns(ns::W, k);
    let was = change.child(ns::W, "tcPr").and_then(cell_width)?;
    (same("author") && same("date")).then_some(cell_width(lead)? - was)
}

/// The cells the file has for row `r`, from the left.
pub fn tcs(t: &Table, r: usize) -> Vec<Tc> {
    let Some(row) = t.rows.get(r) else { return Vec::new() };
    let mut out: Vec<Tc> = Vec::with_capacity(row.cells.len());
    let mut c = 0;
    while c < row.cells.len() {
        let cell = &row.cells[c];
        let owner = if cell.covered { t.owner(r, c) } else { None };
        let joined = owner.is_some_and(|(_, oc)| oc < c) && cell_mark(cell, "cellDel", true).is_some();
        let most = match owner {
            // Up to where the cell it's in ends.
            Some((or, oc)) => (oc + t.rows[or].cells[oc].col_span.max(1) as usize).saturating_sub(c),
            None => cell.col_span.max(1) as usize,
        };
        if cell.covered && !joined && owner.is_some_and(|(or, _)| or == r) {
            // (Past the span its owner says, in a table made wrong.)
            c += 1;
            continue;
        }
        let ends = |x: &Cell| !x.covered || cell_mark(x, "cellDel", true).is_some();
        let span = 1 + row.cells[c + 1..].iter().take(most.saturating_sub(1)).take_while(|x| !ends(x)).count();
        out.push(Tc { col: c, span, goes_on: cell.covered && !joined, joined });
        c += span;
    }
    out
}
