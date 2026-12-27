//! What the format painter does with table cells: a cell's shading, borders, margins and alignment, with
//! what its table's style gives it, on other cells.

use office_core::formats::docx::read_shading;
use office_core::model::{Block, Cell, Origin, Table};
use office_core::xml::{ns, Element, Node, XmlDoc};
use office_engine::painter::{settle, Kind};
use office_engine::pos::{self, Path};

use super::commands::TC_PR;
use super::resolve::cell_parts;
use super::track::change_element;
use super::WordView;
use crate::word;

/// The lists of sides in a `w:tcPr`.
const SIDES: [&str; 2] = ["tcBorders", "tcMar"];
/// What makes a cell look as it does, as [`flat`] has it.
const LOOK: &[&[&str]] = &[
    &["tcBorders.top"],
    &["tcBorders.left"],
    &["tcBorders.bottom"],
    &["tcBorders.right"],
    &["tcBorders.tl2br"],
    &["tcBorders.tr2bl"],
    &["shd"],
    &["noWrap"],
    &["tcMar.top"],
    &["tcMar.left"],
    &["tcMar.bottom"],
    &["tcMar.right"],
    &["textDirection"],
    &["tcFitText"],
    &["vAlign"],
];

const CELL: Kind = Kind { order: LOOK, off_attr: |_| None, off_child: off };

/// What turns off a property a table's style has.
fn off(name: &str) -> Option<Element> {
    let el = Element::new(ns::W, name);
    let val = |v: &str| el.clone().with_attr(ns::W, "val", v);
    Some(match name.split_once('.') {
        Some(("tcBorders", _)) => val("nil"),
        // Word's own margins.
        Some((_, side)) => {
            let w = if matches!(side, "left" | "right") { "108" } else { "0" };
            el.clone().with_attr(ns::W, "w", w).with_attr(ns::W, "type", "dxa")
        }
        None => match name {
            "shd" => val("clear").with_attr(ns::W, "color", "auto").with_attr(ns::W, "fill", "auto"),
            "vAlign" => val("top"),
            "textDirection" => val("lrTb"),
            _ => val("0"),
        },
    })
}

/// What a `w:tcPr` says about its cell's look, each side a child of its own, so one can be inherited and
/// another not.
fn flat(pr: &Element) -> Element {
    let mut out = Element::new(ns::W, "tcPr");
    for e in pr.elements().filter(|e| e.in_ns(ns::W)) {
        if SIDES.contains(&e.local.as_str()) {
            for side in e.elements() {
                put_side(&mut out, &e.local, side, &side.local);
            }
        } else if LOOK.iter().any(|slot| slot[0] == e.local) {
            out.place(e.clone(), LOOK);
        }
    }
    out
}

fn put_side(out: &mut Element, list: &str, side: &Element, name: &str) {
    let name = match name {
        "start" => "left",
        "end" => "right",
        name => name,
    };
    let local = format!("{list}.{name}");
    if LOOK.iter().any(|slot| slot[0] == local) {
        out.place(Element { local: local.into(), ..side.clone() }, LOOK);
    }
}

/// A cell's own `w:tcPr`, with what the model says in it.
fn markup(cell: &Cell, theme: &office_core::drawing::Theme) -> Element {
    let mut pr = cell.origin.get().and_then(|o| o.child(ns::W, "tcPr")).cloned().unwrap_or_else(|| Element::new(ns::W, "tcPr"));
    if pr.child(ns::W, "shd").and_then(read_shading) != cell.fill {
        pr.clear(ns::W, &["shd"]);
        if let Some(c) = &cell.fill {
            let hex = c.resolve(&|n| theme.scheme_color(n)).rgb.hex();
            let shd = Element::new(ns::W, "shd").with_attr(ns::W, "val", "clear").with_attr(ns::W, "color", "auto");
            pr.place(shd.with_attr(ns::W, "fill", hex), TC_PR);
        }
    }
    pr
}

/// `pr` with the look `flat` has, in place of its own.
fn with_look(mut pr: Element, flat: &Element) -> Element {
    pr.clear(ns::W, &SIDES);
    for slot in LOOK {
        pr.clear(ns::W, slot);
    }
    for e in flat.elements() {
        let Some((list, side)) = e.local.split_once('.') else {
            pr.place(e.clone(), TC_PR);
            continue;
        };
        if pr.child(ns::W, list).is_none() {
            pr.place(Element::new(ns::W, list), TC_PR);
        }
        if let Some(l) = pr.child_mut(ns::W, list) {
            l.push(Element { local: side.into(), ..e.clone() });
        }
    }
    pr
}

/// The markup of a table's style: that of each style it's based on, the root first.
fn styles<'a>(v: &WordView, sheet: &'a XmlDoc, t: &Table) -> Vec<&'a Element> {
    let id = t.style.as_deref().or(v.extras.default_table.as_deref());
    let chain = word(&v.doc).zip(id).map(|(w, id)| w.styles.chain(id)).unwrap_or_default();
    let find = |id: &str| sheet.root.elements().find(|e| e.is(ns::W, "style") && e.attr_ns(ns::W, "styleId") == Some(id));
    chain.iter().filter_map(|s| find(&s.id)).collect()
}

/// The parts of a table's style that are for one cell, the least important first, and which of the cell's
/// sides are the part's own: top, right, bottom and left.
fn parts<'a>(v: &WordView, styles: &[&'a Element], t: &Table, r: usize, c: usize) -> Vec<(&'a Element, [bool; 4])> {
    let id = t.style.as_deref().or(v.extras.default_table.as_deref());
    let bands = id.and_then(|id| v.extras.table_styles.get(id)).map_or([None; 2], |look| look.bands);
    let mut out = Vec::new();
    for part in cell_parts(t, bands, r, c).iter().rev() {
        for s in styles {
            let own = s.children_named(ns::W, "tblStylePr").filter(|p| p.attr_ns(ns::W, "type") == Some(part.name));
            out.extend(own.map(|p| (p, part.edges)));
        }
    }
    out
}

/// What a cell gets from its table and the table's style, as [`flat`] has it.
fn inherited(v: &WordView, styles: &[&Element], t: &Table, r: usize, c: usize) -> Element {
    let mut out = Element::new(ns::W, "tcPr");
    let Some(cell) = t.rows.get(r).and_then(|row| row.cells.get(c)) else { return out };
    let ncols = t.columns.len().max(t.rows.iter().map(|r| r.cells.len()).max().unwrap_or(0));
    let last = (r + cell.row_span.max(1) as usize >= t.rows.len(), c + cell.col_span.max(1) as usize >= ncols);
    let sides = |out: &mut Element, b: &Element, edges: [bool; 4]| {
        let named = [("top", "top", "insideH"), ("right", "end", "insideV"), ("bottom", "bottom", "insideH"), ("left", "start", "insideV")];
        for ((side, strict, inside), edge) in named.into_iter().zip(edges) {
            let outer = || b.child(ns::W, side).or_else(|| b.child(ns::W, strict));
            if let Some(e) = if edge { outer() } else { b.child(ns::W, inside) } {
                put_side(out, "tcBorders", e, side);
            }
        }
    };
    let whole = |out: &mut Element, pr: Option<&Element>| {
        let Some(pr) = pr else { return };
        if let Some(b) = pr.child(ns::W, "tblBorders") {
            sides(out, b, [r == 0, last.1, last.0, c == 0]);
        }
        for side in pr.child(ns::W, "tblCellMar").into_iter().flat_map(Element::elements) {
            put_side(out, "tcMar", side, &side.local);
        }
        if let Some(shd) = pr.child(ns::W, "shd") {
            out.place(shd.clone(), LOOK);
        }
    };
    let lay = |out: &mut Element, pr: Option<&Element>| {
        for e in pr.map(flat).iter().flat_map(Element::elements) {
            out.place(e.clone(), LOOK);
        }
    };
    for s in styles {
        whole(&mut out, s.child(ns::W, "tblPr"));
        lay(&mut out, s.child(ns::W, "tcPr"));
    }
    whole(&mut out, t.origin.get().and_then(|o| o.child(ns::W, "tblPr")));
    for (part, edges) in parts(v, styles, t, r, c) {
        let Some(mut pr) = part.child(ns::W, "tcPr").cloned() else { continue };
        if let Some(b) = pr.child(ns::W, "tcBorders").cloned() {
            sides(&mut out, &b, edges);
            for name in ["tl2br", "tr2bl"] {
                b.child(ns::W, name).into_iter().for_each(|e| put_side(&mut out, "tcBorders", e, name));
            }
            pr.clear(ns::W, &["tcBorders"]);
        }
        lay(&mut out, Some(&pr));
    }
    // One that says it has none has none.
    let none = |e: &Element| e.local.starts_with("tcBorders") && matches!(e.attr_ns(ns::W, "val"), Some("nil" | "none"));
    out.children.retain(|n| !matches!(n, Node::Element(e) if none(e)));
    out
}

impl WordView {
    fn table_of(&self, path: &Path) -> Option<(Path, usize, usize, &Table)> {
        let (table, r, c) = path.cell()?;
        match pos::blocks_at(self.blocks(self.story), table.container())?.get(table.block() as usize)? {
            Block::Table(t) => Some((table, r as usize, c as usize, t)),
            _ => None,
        }
    }

    /// The `w:rPr`s text at `path` gets from the style of the table it's in, the least important first.
    pub(super) fn table_ink(&self, sheet: &XmlDoc, path: &Path) -> Vec<Element> {
        let Some((_, r, c, t)) = self.table_of(path) else { return Vec::new() };
        let styles = styles(self, sheet, t);
        let parts = parts(self, &styles, t, r, c).into_iter().map(|p| p.0);
        styles.iter().copied().chain(parts).filter_map(|s| s.child(ns::W, "rPr").cloned()).collect()
    }

    /// How the cell around `path` looks: what it says itself, and what it inherits.
    pub(super) fn cell_look(&self, sheet: &XmlDoc, path: &Path) -> Option<(Element, Element)> {
        let (_, r, c, t) = self.table_of(path)?;
        let own = flat(&markup(t.rows.get(r)?.cells.get(c)?, &self.theme()));
        Some((own, inherited(self, &styles(self, sheet, t), t, r, c)))
    }

    /// Gives the cells around `paths` a copied look, and what's beside them the same line between them.
    pub(super) fn paint_cells(&mut self, sheet: &XmlDoc, paths: &[Path], (own, under): &(Element, Element)) {
        let mut tables: Vec<(Path, Vec<(usize, usize)>)> = Vec::new();
        for (table, r, c, _) in paths.iter().filter_map(|p| self.table_of(p)) {
            match tables.iter_mut().find(|t| t.0 == table) {
                Some((_, cells)) if cells.contains(&(r, c)) => {}
                Some((_, cells)) => cells.push((r, c)),
                None => tables.push((table, vec![(r, c)])),
            }
        }
        let theme = self.theme();
        for (path, cells) in tables {
            let there = pos::blocks_at(self.blocks(self.story), path.container()).and_then(|b| b.get(path.block() as usize));
            let Some(Block::Table(was)) = there else { continue };
            let was = was.clone();
            let styles = styles(self, sheet, &was);
            let mut now = was.clone();
            for &(r, c) in &cells {
                let Some(cell) = now.rows.get_mut(r).and_then(|row| row.cells.get_mut(c)).filter(|c| !c.covered) else { continue };
                let under_it = inherited(self, &styles, &was, r, c);
                let look = settle(own, under, &under_it, &CELL);
                self.put_cell(cell, |pr| with_look(pr, &look), &theme);
                let (down, across) = (cell.row_span.max(1) as usize, cell.col_span.max(1) as usize);
                let beside = (r..r + down).flat_map(|r| [(r, c.checked_sub(1), "left", "right"), (r, Some(c + across), "right", "left")]);
                let above =
                    (c..c + across).flat_map(|c| [(r.wrapping_sub(1), Some(c), "top", "bottom"), (r + down, Some(c), "bottom", "top")]);
                for (r, c, mine, theirs) in beside.chain(above) {
                    let side =
                        |look: &Element, side: &str| look.elements().find(|e| e.local.strip_prefix("tcBorders.") == Some(side)).cloned();
                    let Some((r, c)) = c.filter(|&c| was.rows.get(r).is_some_and(|row| c < row.cells.len())).and_then(|c| {
                        if was.rows[r].cells[c].covered {
                            was.owner(r, c)
                        } else {
                            Some((r, c))
                        }
                    }) else {
                        continue;
                    };
                    let facing = |pr: Element| {
                        let mut next = flat(&pr);
                        // One it only inherits is only in the way of a line that's said here.
                        let Some(line) = side(&look, mine).or_else(|| {
                            side(&next, theirs)?;
                            side(&under_it, mine).or_else(|| off("tcBorders.top"))
                        }) else {
                            return pr;
                        };
                        put_side(&mut next, "tcBorders", &line, theirs);
                        with_look(pr, &next)
                    };
                    self.put_cell(&mut now.rows[r].cells[c], facing, &theme);
                }
            }
            let changed =
                was.rows.iter().zip(&now.rows).flat_map(|(a, b)| a.cells.iter().zip(&b.cells)).any(|(a, b)| a.origin.id() != b.origin.id());
            if changed {
                self.replace_table(path, now, cells[0], true);
            }
        }
    }

    /// Changes a cell's `w:tcPr`. While changes are tracked, it says what it was.
    fn put_cell(&self, cell: &mut Cell, change: impl FnOnce(Element) -> Element, theme: &office_core::drawing::Theme) {
        let was = markup(cell, theme);
        let mut pr = change(was.clone());
        if flat(&pr).same_content(&flat(&was)) {
            return;
        }
        if self.tracking() && pr.child(ns::W, "tcPrChange").is_none() {
            let mut ids = self.change_ids();
            pr.push(change_element("tcPrChange", &ids.take()).with_child(was));
            self.ids_used(ids);
        }
        cell.fill = pr.child(ns::W, "shd").and_then(read_shading);
        let mut tc = cell.origin.get().cloned().unwrap_or_else(|| Element::new(ns::W, "tc"));
        tc.clear(ns::W, &["tcPr"]);
        tc.children.insert(0, Node::Element(pr));
        cell.origin = Origin::new(tc);
    }
}
