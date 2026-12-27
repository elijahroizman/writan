//! Dynamic arrays' cells: where each formula's result goes, what's in its way, and what has to
//! be worked out again when that changes.
//!
//! The formula is in one cell, and its result fills the ones below and to the right, which hold
//! only values, marked [`SheetCell::spilled`]. How far it goes is only known once it's worked
//! out, and formulas that read those cells may have been worked out by then. So a pass over the
//! formulas ends by putting each result in place, and another goes over what reads the cells
//! that came or went, until none do.
//!
//! What fills a cell isn't part of the document: it isn't undone, sent to other copies or
//! compared with theirs, as each works it out for itself. In all of those a filled cell counts
//! as an empty one ([`blanked`]).
//!
//! One Writan can't work out, such as STOCKHISTORY's, keeps what the file says it came to. That's
//! held with its formula ([`held`]), to fill its cells again after they moved or it was put back.

use std::rc::Rc;

use office_core::formats::xlsx::HELD;
use office_core::model::{Body, CellRef, Document, Origin, Range, Sheet, SheetCell, Spilled, Value};
use office_core::xml::{ns, Element};
use office_engine::FxHashMap;

use crate::calc::{CalcEngine, Rect};
use crate::eval::V;
use crate::formula::Expr;
use crate::{Arrays, CellKey, FxHashSet, SubsetEval};

/// How many times an array may change size in one go. One that still does reads what it fills, or
/// what depends on that, and never comes to rest.
const MOST_TURNS: u32 = 20;

/// What the engine keeps of arrays between passes, besides [`Arrays`].
#[derive(Default)]
pub(crate) struct Spills {
    /// The arrays something is in the way of, and the cells they'd fill.
    blocked: FxHashMap<CellKey, Rect>,
    /// Cells no array fills any more, still to be emptied.
    pub(crate) released: Vec<CellKey>,
    /// Arrays to work out again, as what was in their way may be gone, or something now is.
    pub(crate) again: Vec<CellKey>,
    /// How often each has changed size, while one change is worked out.
    pub(crate) turns: FxHashMap<CellKey, u32>,
}

impl Spills {
    pub(crate) fn pending(&self) -> bool {
        !self.released.is_empty() || !self.again.is_empty()
    }

    pub(crate) fn remap(&mut self, map: impl Fn(CellKey) -> CellKey) {
        self.blocked = self.blocked.drain().map(|(k, v)| (map(k), v)).collect();
        self.released.iter_mut().for_each(|k| *k = map(*k));
        self.again.iter_mut().for_each(|k| *k = map(*k));
    }
}

/// The array markup of a cell's formula.
fn array(cell: &SheetCell) -> Option<(&Element, &Element)> {
    let c = cell.origin.get()?;
    let f = c.child(ns::X, "f").filter(|f| f.attr("t") == Some("array"))?;
    Some((c, f))
}

/// Whether a cell's formula is an array, dynamic or entered with Ctrl+Shift+Enter.
pub(crate) fn is_array(cell: &SheetCell) -> bool {
    array(cell).is_some()
}

/// Whether a cell's formula is a dynamic array.
pub(crate) fn is_dynamic(cell: &SheetCell) -> bool {
    array(cell).is_some_and(|(c, _)| c.attr("cm").is_some())
}

/// The markup of a dynamic array's formula at `at`, before it's worked out. `mark` says it's
/// one, in the workbook's cell metadata.
pub(crate) fn markup(text: &str, at: CellRef, mark: u32) -> Origin {
    let f = Element::new(ns::X, "f").with_attr("", "t", "array").with_attr("", "ref", at.to_string()).with_text(text);
    Origin::new(Element::new(ns::X, "c").with_attr("", "cm", mark.to_string()).with_child(f))
}

/// What an array that can't be worked out came to when its file was saved, by row.
fn held(cell: &SheetCell) -> Option<Vec<Vec<Value>>> {
    serde_json::from_str(&cell.origin.get()?.child(ns::X, HELD)?.text()).ok()
}

/// Puts what [`held`] gives in a cell's markup, as text, or takes it out.
pub(crate) fn hold(origin: &mut Origin, values: Option<String>) {
    let Some(c) = origin.get().filter(|c| values.is_some() || c.child(ns::X, HELD).is_some()) else { return };
    let mut c = c.clone();
    c.children.retain(|n| !matches!(n, office_core::xml::Node::Element(e) if e.is(ns::X, HELD)));
    if let Some(values) = values {
        c.children.push(office_core::xml::Node::Element(Element::new(ns::X, HELD).with_text(values)));
    }
    *origin = Origin::new(c);
}

/// The text of what a cell's formula holds, if it's an array that holds its results.
pub(crate) fn held_text(cell: &SheetCell) -> Option<String> {
    Some(cell.origin.get()?.child(ns::X, HELD)?.text())
}

/// Whether Writan may not be able to work a formula out: something in it needs a service, another
/// workbook or the computer Excel is on, or isn't a function it or the workbook has. `names` are the
/// workbook's, with what they stand for.
fn needs_more(formula: &Expr, names: &[(String, Expr)]) -> bool {
    let mut stack = vec![formula];
    let mut followed = vec![false; names.len()];
    while let Some(e) = stack.pop() {
        if let Expr::Name(_, name) | Expr::Call(name, _) = e {
            for (i, (_, body)) in names.iter().enumerate().filter(|(_, (n, _))| n.eq_ignore_ascii_case(name)) {
                if !std::mem::replace(&mut followed[i], true) {
                    stack.push(body);
                }
            }
        }
        match e {
            Expr::Call(name, args) => {
                let known = match crate::functions::find(name) {
                    // These ask about the computer, or how a word is read, now and then.
                    Some(f) => !f.needs_service() && !matches!(f.name, "CELL" | "INFO" | "PHONETIC"),
                    None => name == crate::formula::APPLY || names.iter().any(|(n, _)| n.eq_ignore_ascii_case(name)),
                };
                if !known {
                    return true;
                }
                stack.extend(args);
            }
            Expr::Ref(r) if r.sheet.as_deref().is_some_and(|s| s.starts_with('[')) => return true,
            Expr::Name(Some(on), _) if on.starts_with('[') => return true,
            Expr::Neg(e) | Expr::Percent(e) => stack.push(e),
            Expr::Binary(_, a, b) => stack.extend([&**a, &**b]),
            Expr::Array(rows) => stack.extend(rows.iter().flatten()),
            _ => {}
        }
    }
    false
}

/// Says in an array formula's markup which cells it fills.
fn set_range(origin: &mut Origin, range: &str) {
    let Some(mut c) = origin.get().cloned() else { return };
    let Some(f) = c.child_mut(ns::X, "f").filter(|f| f.attr("ref") != Some(range)) else { return };
    f.set_attr("", "ref", range);
    *origin = Origin::new(c);
}

/// A cell as the document has it, without what an array put there or how far its own goes.
pub(crate) fn blanked(cell: &SheetCell) -> std::borrow::Cow<'_, SheetCell> {
    use std::borrow::Cow;
    if cell.spilled.yes() {
        return Cow::Owned(SheetCell { value: Value::Empty, spilled: Spilled::No, ..cell.clone() });
    }
    let start = array(cell).filter(|(c, _)| c.attr("cm").is_some()).and_then(|(_, f)| f.attr("ref")?.split_once(':'));
    if let Some((start, _)) = start {
        let mut out = cell.clone();
        set_range(&mut out.origin, start);
        return Cow::Owned(out);
    }
    Cow::Borrowed(cell)
}

/// [`blanked`], and no cell at all if that's all it was there for.
pub(crate) fn own(cell: Option<&SheetCell>) -> Option<SheetCell> {
    cell.filter(|c| !is_ghost(c)).map(|c| blanked(c).into_owned())
}

/// Whether a cell has nothing of an array's: it's [`own`] as it is. Nearly every one is.
#[inline]
pub(crate) fn is_plain(cell: &SheetCell) -> bool {
    !cell.spilled.yes() && cell.origin.get().is_none()
}

/// Marks the cells a workbook's dynamic arrays fill, by what their formulas say.
pub(crate) fn mark_filled(doc: &mut Document) {
    for s in sheets(doc) {
        let arrays = s.rows.iter().flat_map(|r| r.cells.iter().map(|c| (CellRef::new(r.index, c.col), c)));
        let ranges: Vec<Range> = arrays
            .filter(|(_, c)| is_dynamic(c))
            .filter_map(|(at, c)| Range::parse(array(c)?.1.attr("ref")?).filter(|r| r.start == at && r.end != at))
            .collect();
        for range in ranges {
            for row in s.rows.iter_mut().filter(|r| (range.start.row..=range.end.row).contains(&r.index)) {
                for cell in row.cells.iter_mut().filter(|c| (range.start.col..=range.end.col).contains(&c.col)) {
                    if !crate::cell_has_formula(cell) {
                        cell.spilled = Spilled::Made;
                    }
                }
            }
        }
    }
}

/// A sheet's rows and what's in them of its own.
pub(crate) fn own_rows(s: &Sheet) -> impl Iterator<Item = (&office_core::model::SheetRow, Vec<&SheetCell>)> {
    let rows = s.rows.iter().map(|r| (r, r.cells.iter().filter(|c| !is_ghost(c)).collect::<Vec<_>>()));
    rows.filter(|(r, cells)| !cells.is_empty() || r.cells.is_empty() || r.origin.get().is_some())
}

/// Whether a cell is there only because an array fills it.
pub(crate) fn is_ghost(cell: &SheetCell) -> bool {
    matches!(cell.spilled, Spilled::Made) && cell.style.is_none()
}

/// Empties every cell the sheet's dynamic arrays fill, before its cells move.
pub(crate) fn fold(s: &mut Sheet) {
    s.rows.retain_mut(|row| {
        let before = row.cells.len();
        row.cells.retain(|c| !is_ghost(c));
        for cell in &mut row.cells {
            if cell.spilled.yes() || is_dynamic(cell) {
                *cell = blanked(cell).into_owned();
            }
        }
        // A row made for them goes too.
        row.cells.len() == before || !row.cells.is_empty() || row.origin.get().is_some()
    });
}

/// An array formula's markup where its cell is moved to: a dynamic one's starts anew, and the
/// range one entered with Ctrl+Shift+Enter fills moves along. Any other cell needs none.
pub(crate) fn moved(cell: &SheetCell, to: CellRef) -> Origin {
    let Some(((_, f), text)) = array(cell).zip(cell.formula.as_deref()) else { return Origin::default() };
    if is_dynamic(cell) {
        let mark = cell.origin.get().and_then(|c| c.attr("cm")?.parse().ok()).unwrap_or(1);
        let mut origin = markup(text, to, mark);
        if let Some(values) = held_text(cell) {
            hold(&mut origin, Some(values));
        }
        return origin;
    }
    // Measured from its own start: in what undo or sharing holds, the range may have moved before the cell.
    let Some(Range { start, end }) = f.attr("ref").and_then(Range::parse) else { return Origin::default() };
    let end = CellRef::new(to.row + end.row - start.row, to.col + end.col - start.col);
    let f = Element::new(ns::X, "f").with_attr("", "t", "array").with_attr("", "ref", Range { start: to, end }.to_string());
    Origin::new(Element::new(ns::X, "c").with_child(f.with_text(text.as_str())))
}

fn text_of((r0, r1, c0, c1): Rect) -> String {
    let (start, end) = (CellRef::new(r0, c0), CellRef::new(r1, c1));
    if start == end {
        start.to_string()
    } else {
        Range { start, end }.to_string()
    }
}

fn holds((r0, r1, c0, c1): Rect, (_, r, c): CellKey) -> bool {
    (r0..=r1).contains(&r) && (c0..=c1).contains(&c)
}

fn cells(sheet: usize, (r0, r1, c0, c1): Rect) -> impl Iterator<Item = CellKey> {
    (r0..=r1).flat_map(move |r| (c0..=c1).map(move |c| (sheet, r, c)))
}

fn sheets_of(doc: &Document) -> &[Sheet] {
    match &doc.body {
        Body::Workbook { sheets } => sheets,
        _ => &[],
    }
}

fn sheets(doc: &mut Document) -> &mut [Sheet] {
    match &mut doc.body {
        Body::Workbook { sheets } => sheets,
        _ => &mut [],
    }
}

/// Empties a cell an array filled, unless something else is in it now.
fn empty(doc: &mut Document, (s, r, c): CellKey) {
    let Some(s) = sheets(doc).get_mut(s) else { return };
    let at = CellRef::new(r, c);
    if let Some(cell) = s.cell(at).filter(|c| c.spilled.yes()) {
        let left = (!is_ghost(cell)).then(|| blanked(cell).into_owned());
        crate::view::commands::put_cell(s, at, left);
    }
}

/// The cells `rows` by `cols` from an array's own on.
fn rect_of(key: CellKey, rows: usize, cols: usize) -> Rect {
    (key.1, key.1.saturating_add((rows as u32).saturating_sub(1)), key.2, key.2.saturating_add((cols as u32).saturating_sub(1)))
}

/// Puts an array's results in its cells, all but its own.
fn fill<R: IntoIterator<Item = Value>>(sheet: &mut Sheet, key: CellKey, grid: impl IntoIterator<Item = R>) {
    for (r, row) in grid.into_iter().enumerate() {
        for (c, value) in row.into_iter().enumerate().skip(usize::from(r == 0)) {
            let at = CellRef::new(key.1 + r as u32, key.2 + c as u32);
            let there = sheet.cell(at).is_some();
            let cell = crate::view::commands::new_cell(sheet, at);
            if cell.value != value {
                cell.value = value;
            }
            if !cell.spilled.yes() {
                cell.spilled = if there { Spilled::Over } else { Spilled::Made };
            }
        }
    }
}

impl CalcEngine {
    fn is_dynamic(&self, key: &CellKey) -> Option<Rect> {
        self.arrays.anchors.get(key).filter(|(_, dynamic)| *dynamic).map(|(rect, _)| *rect)
    }

    /// Lets go of the cells the array at `key` fills, all but its own.
    fn collapse(&mut self, key: CellKey) {
        let Some(rect) = self.is_dynamic(&key) else { return };
        for cell in cells(key.0, rect).filter(|c| *c != key) {
            if self.arrays.children.get(&cell) == Some(&key) {
                self.arrays.children.remove(&cell);
                self.spills.released.push(cell);
            }
        }
        self.arrays.anchors.insert(key, ((key.1, key.1, key.2, key.2), true));
        self.spills.again.push(key);
    }

    /// Notes that a cell was typed over, cleared or given another formula: the array that filled
    /// it, or was, or that it was in the way of, is worked out again. `false` for an array entered
    /// with Ctrl+Shift+Enter, whose range is its own.
    pub(crate) fn cell_edited(&mut self, key: CellKey, after: Option<&SheetCell>) -> bool {
        // As nearly always, with no array there or anywhere.
        if after.is_none_or(|c| c.origin.get().is_none()) && self.arrays.anchors.is_empty() && self.spills.blocked.is_empty() {
            return true;
        }
        let is_array = after.is_some_and(|c| array(c).is_some());
        if is_array && !after.is_some_and(is_dynamic) {
            return false;
        }
        if let Some(&(_, dynamic)) = self.arrays.anchors.get(&key) {
            if !dynamic {
                return false;
            }
            self.collapse(key);
            self.arrays.anchors.remove(&key);
            self.spills.blocked.remove(&key);
        }
        if let Some(&anchor) = self.arrays.children.get(&key) {
            if self.is_dynamic(&anchor).is_none() {
                return false;
            }
            self.collapse(anchor);
        }
        self.spills.again.extend(self.spills.blocked.iter().filter(|(k, rect)| k.0 == key.0 && holds(**rect, key)).map(|(k, _)| *k));
        if is_array {
            self.arrays.anchors.insert(key, ((key.1, key.1, key.2, key.2), true));
            self.spills.again.push(key);
        }
        true
    }

    /// Notes that ranges on a sheet that are in arrays' way came or went.
    pub(crate) fn ranges_changed<'a>(&mut self, sheet: usize, ranges: impl Iterator<Item = &'a Range>) {
        for range in ranges {
            let over = |(k, (r0, r1, c0, c1)): &(CellKey, Rect)| {
                let rect = Range { start: CellRef::new(*r0, *c0), end: CellRef::new(*r1, *c1) };
                k.0 == sheet && crate::view::commands::overlaps(&rect, range)
            };
            let filled = self.arrays.anchors.iter().filter(|(_, (_, dynamic))| *dynamic).map(|(k, (rect, _))| (*k, *rect));
            let blocked = self.spills.blocked.iter().map(|(k, rect)| (*k, *rect));
            let found: Vec<CellKey> = filled.chain(blocked).filter(over).map(|(k, _)| k).collect();
            self.spills.again.extend(found);
        }
    }

    /// For a workbook just opened: marks the cells its dynamic arrays fill.
    pub(crate) fn adopt(&mut self, doc: &mut Document) {
        let anchors: Vec<CellKey> = self.arrays.anchors.iter().filter(|(_, (_, dynamic))| *dynamic).map(|(k, _)| *k).collect();
        for key in anchors {
            let Some(rect) = self.is_dynamic(&key) else { continue };
            // One whose range isn't what it says: a program that isn't Excel wrote it.
            let own = |c: &CellKey| self.parsed.contains_key(c) || self.arrays.children.get(c) != Some(&key);
            if cells(key.0, rect).filter(|c| *c != key).any(|c| own(&c)) {
                self.collapse(key);
                continue;
            }
            for (s, r, c) in cells(key.0, rect).filter(|c| *c != key) {
                if let Some(s) = sheets(doc).get_mut(s) {
                    if s.cell(CellRef::new(r, c)).is_some() {
                        s.cell_mut(CellRef::new(r, c)).spilled = Spilled::Made;
                    }
                }
            }
        }
        self.hold_results(doc);
    }

    /// `keys`, with the cells the arrays among them fill.
    pub(crate) fn with_filled(&self, keys: &[CellKey]) -> Vec<CellKey> {
        let filled = keys.iter().filter_map(|k| Some(cells(k.0, self.is_dynamic(k)?))).flatten();
        keys.iter().copied().chain(filled).collect()
    }

    /// The arrays something is in the way of.
    pub(crate) fn blocked(&self) -> &FxHashMap<CellKey, Rect> {
        &self.spills.blocked
    }

    /// The arrays whose cells say something is in their way, for a workbook whose arrays haven't been put
    /// in place yet: #SPILL!, or #VALUE! as a file has it.
    pub(crate) fn shown_blocked(&self, doc: &Document) -> FxHashMap<CellKey, Rect> {
        let shows = |k: &CellKey| {
            let value = sheets_of(doc).get(k.0).map(|s| s.value(CellRef::new(k.1, k.2)));
            matches!(value, Some(Value::Error(e)) if matches!(&**e, "#SPILL!" | "#VALUE!"))
        };
        let alone = |(k, (rect, dynamic)): &(&CellKey, &(Rect, bool))| *dynamic && *rect == (k.1, k.1, k.2, k.2) && shows(k);
        self.arrays.anchors.iter().filter(alone).map(|(k, (rect, _))| (*k, *rect)).collect()
    }

    /// The arrays that hold their results. What reads one can be worked out from its cells, as they
    /// show what it came to.
    pub(crate) fn holders(&self, doc: &Document) -> FxHashSet<CellKey> {
        let holds = |k: &CellKey| {
            let cell = sheets_of(doc).get(k.0).and_then(|s| s.cell(CellRef::new(k.1, k.2)));
            cell.and_then(|c| c.origin.get()).is_some_and(|c| c.child(ns::X, HELD).is_some())
        };
        self.arrays.anchors.iter().filter(|(k, (_, dynamic))| *dynamic && holds(k)).map(|(k, _)| *k).collect()
    }

    /// Fills the cells of arrays that hold their results again, after those moved or were let go of,
    /// before anything that reads them is worked out.
    pub(crate) fn refill(&mut self, doc: &mut Document, holders: &FxHashSet<CellKey>) {
        let mut keys: Vec<CellKey> = holders.iter().filter(|k| self.is_dynamic(k) == Some((k.1, k.1, k.2, k.2))).copied().collect();
        keys.sort_unstable();
        for key in keys {
            let at = CellRef::new(key.1, key.2);
            let Some(values) = sheets_of(doc).get(key.0).and_then(|s| s.cell(at)).and_then(held) else { continue };
            let rect = rect_of(key, values.len(), values.first().map_or(0, Vec::len));
            if self.in_the_way(doc, key, rect).is_none_or(|others| !others.is_empty()) {
                continue;
            }
            self.arrays.children.extend(cells(key.0, rect).filter(|c| *c != key).map(|c| (c, key)));
            self.arrays.anchors.insert(key, (rect, true));
            let Some(sheet) = sheets(doc).get_mut(key.0) else { continue };
            set_range(&mut sheet.cell_mut(at).origin, &text_of(rect));
            if let Some(first) = values.first().and_then(|r| r.first()) {
                sheet.cell_mut(at).value = first.clone();
            }
            fill(sheet, key, values);
        }
    }

    /// Keeps what the arrays that can't be worked out fill, and those that read them, with their
    /// formulas.
    fn hold_results(&self, doc: &mut Document) {
        let filled = |(key, (rect, dynamic)): &(&CellKey, &(Rect, bool))| *dynamic && *rect != (key.1, key.1, key.2, key.2);
        if !self.arrays.anchors.iter().any(|a| filled(&a)) {
            return;
        }
        let names: Vec<(String, Expr)> = crate::names(doc).iter().map(|n| (n.name.clone(), crate::parse_formula(&n.formula))).collect();
        let mut keys: Vec<CellKey> = self.parsed.iter().filter(|(_, e)| needs_more(e, &names)).map(|(k, _)| *k).collect();
        if keys.is_empty() {
            return;
        }
        // What reads them, or any cell they fill. INDIRECT and OFFSET may.
        keys.extend(self.dynamic_formulas());
        keys.extend(self.readers(&self.with_filled(&keys)));
        for key in keys {
            let Some((r0, r1, c0, c1)) = self.is_dynamic(&key).filter(|rect| *rect != (key.1, key.1, key.2, key.2)) else { continue };
            let Some(sheet) = sheets(doc).get_mut(key.0) else { continue };
            let values: Vec<Vec<&Value>> = (r0..=r1).map(|r| (c0..=c1).map(|c| sheet.value(CellRef::new(r, c))).collect()).collect();
            let Ok(text) = serde_json::to_string(&values) else { continue };
            hold(&mut sheet.cell_mut(CellRef::new(key.1, key.2)).origin, Some(text));
        }
    }

    /// For a graph built again: cells marked as filled whose array is gone are emptied, and an
    /// array something was put in the way of lets go of the rest.
    pub(crate) fn rejoin(&mut self, doc: &mut Document) {
        let mut anchors: Vec<CellKey> = Vec::new();
        for (&key, &(rect, dynamic)) in &self.arrays.anchors {
            let taken = |cell: CellKey| {
                let there = sheets_of(doc).get(cell.0).and_then(|s| s.cell(CellRef::new(cell.1, cell.2)));
                // Something typed there since, or nothing at all as it was put back to what it was
                // before, or another array that says it fills it too.
                there.is_none_or(|c| crate::cell_has_formula(c) || !c.spilled.yes()) || self.arrays.children.get(&cell) != Some(&key)
            };
            if dynamic && cells(key.0, rect).filter(|c| *c != key).any(taken) {
                anchors.push(key);
            }
        }
        anchors.into_iter().for_each(|a| self.collapse(a));
        let mut orphans = Vec::new();
        for (s, sheet) in sheets_of(doc).iter().enumerate() {
            for row in &sheet.rows {
                let marked = row.cells.iter().filter(|c| c.spilled.yes()).map(|c| (s, row.index, c.col));
                orphans.extend(marked.filter(|key| !self.arrays.children.contains_key(key)));
            }
        }
        orphans.into_iter().for_each(|key| empty(doc, key));
        self.spills.released.clear();
        // Everything is worked out next anyway.
        self.spills.again.clear();
    }

    /// Empties the cells arrays have let go of, and returns them with the arrays to work out again.
    pub(crate) fn take_pending(&mut self, doc: &mut Document) -> Vec<CellKey> {
        let mut out = std::mem::take(&mut self.spills.released);
        out.iter().for_each(|key| empty(doc, *key));
        let freed = |(k, rect): &(&CellKey, &Rect)| out.iter().any(|c| c.0 == k.0 && holds(**rect, *c));
        self.spills.again.extend(self.spills.blocked.iter().filter(freed).map(|(k, _)| *k));
        out.append(&mut self.spills.again);
        out.retain(|k| !self.arrays.anchors.contains_key(k) || self.parsed.contains_key(k));
        out
    }

    /// Puts a cell wherever one of `keys`, sorted, entered with Ctrl+Shift+Enter fills one that isn't there, as after a
    /// row went in among them: what reads a range only reads the cells there are.
    pub(crate) fn make_room(&self, doc: &mut Document, keys: &[CellKey]) {
        for (key, (rect, dynamic)) in &self.arrays.anchors {
            if *dynamic || keys.binary_search(key).is_err() {
                continue;
            }
            let Some(sheet) = sheets(doc).get_mut(key.0) else { continue };
            for (_, r, c) in cells(key.0, *rect) {
                sheet.cell_mut(CellRef::new(r, c));
            }
        }
    }

    /// The arrays that have to give way for the one at `key` to fill `rect`, or `None` if something
    /// else is in it. Of two that want a cell, the one whose formula comes first in the sheet has
    /// it, whichever was there before, so that every copy of a shared workbook shows the same.
    fn in_the_way(&self, doc: &Document, key: CellKey, rect: Rect) -> Option<Vec<CellKey>> {
        let (r0, r1, c0, c1) = rect;
        if r1 >= crate::MAX_ROWS || c1 >= crate::MAX_COLS {
            return None;
        }
        let Body::Workbook { sheets } = &doc.body else { return None };
        let sheet = &sheets[key.0];
        let range = Range { start: CellRef::new(r0, c0), end: CellRef::new(r1, c1) };
        if sheet.merges.iter().any(|m| crate::view::commands::overlaps(m, &range)) || self.tables.iter().any(|t| t.overlaps(key.0, &range))
        {
            return None;
        }
        let mut others = Vec::new();
        for row in sheet.rows[sheet.rows.partition_point(|r| r.index < r0)..].iter().take_while(|r| r.index <= r1) {
            for c in row.cells[row.cells.partition_point(|c| c.col < c0)..].iter().take_while(|c| c.col <= c1) {
                let at = (key.0, row.index, c.col);
                match self.arrays.children.get(&at) {
                    _ if at == key => {}
                    Some(anchor) if *anchor == key || others.contains(anchor) => {}
                    Some(anchor) if *anchor > key && self.is_dynamic(anchor).is_some() => others.push(*anchor),
                    Some(_) => return None,
                    None if crate::cell_has_formula(c) || !c.value.is_empty() && !c.spilled.yes() => return None,
                    None => {}
                }
            }
        }
        Some(others)
    }

    /// Puts the results of the dynamic arrays among `keys` in their cells. Returns the cells whose
    /// readers have to be worked out again, and the arrays that do as something left their way.
    pub(crate) fn place(&mut self, doc: &mut Document, keys: &[CellKey], ev: &mut SubsetEval) -> (Vec<CellKey>, Vec<CellKey>) {
        let mut changed = Vec::new();
        let mut freed = Vec::new();
        let mut displaced = Vec::new();
        if self.arrays.anchors.is_empty() {
            return (changed, displaced);
        }
        for &key in keys {
            let Some(old) = self.is_dynamic(&key) else { continue };
            let single = (key.1, key.1, key.2, key.2);
            let mut grid: Option<Rc<Vec<Vec<V>>>> = ev.spilled.remove(&key);
            if ev.kept.binary_search(&key).is_ok() {
                let sheet = &sheets_of(doc)[key.0];
                if let Some(values) = sheet.cell(CellRef::new(key.1, key.2)).and_then(held) {
                    // What the file says it came to, whatever was there since.
                    let at = |r: usize, c: usize| (key.0, key.1 + r as u32, key.2 + c as u32);
                    for (r, row) in values.iter().enumerate() {
                        for (c, v) in row.iter().enumerate() {
                            let cell = at(r, c);
                            if sheet.value(CellRef::new(cell.1, cell.2)) != v {
                                changed.push(cell);
                                // `A1#` reads the formula's cell alone.
                                changed.push(key);
                            }
                        }
                    }
                    if let Some(first) = values.first().and_then(|r| r.first()) {
                        ev.results.retain(|r| r.0 != key);
                        ev.results.push((key, first.clone()));
                    }
                    grid = Some(Rc::new(values.iter().map(|r| r.iter().map(V::from_value).collect()).collect()));
                } else if old != single || grid.is_none() {
                    // Its cells still show what it came to. One typed since fills them once.
                    continue;
                }
            }
            let wanted = grid.as_ref().map_or(single, |g| rect_of(key, g.len(), g.first().map_or(0, Vec::len)));
            let restless = self.spills.turns.get(&key).is_some_and(|n| *n >= MOST_TURNS);
            let others = match wanted != single {
                true if restless => None,
                true => self.in_the_way(doc, key, wanted),
                false => Some(Vec::new()),
            };
            let blocked = others.is_none();
            // What its cell shows, which isn't among the results if it's what it already did.
            let put = |results: &mut Vec<(CellKey, Value)>, value: Value| {
                results.retain(|r| r.0 != key);
                results.push((key, value));
            };
            for other in others.into_iter().flatten() {
                let Some(rect) = self.is_dynamic(&other) else { continue };
                for cell in cells(other.0, rect).filter(|c| *c != other) {
                    self.arrays.children.remove(&cell);
                    empty(doc, cell);
                    freed.push(cell);
                    changed.push(cell);
                }
                self.arrays.anchors.insert(other, ((other.1, other.1, other.2, other.2), true));
                displaced.push(other);
            }
            let new = if blocked { single } else { wanted };
            if blocked {
                // What read it in this pass knew only if it was blocked before.
                if self.spills.blocked.insert(key, wanted).is_none() {
                    changed.push(key);
                }
                put(&mut ev.results, Value::Error("#SPILL!".into()));
            } else if self.spills.blocked.remove(&key).is_some() {
                changed.push(key);
                if let Some(first) = grid.as_ref().and_then(|g| g.first()?.first()) {
                    put(&mut ev.results, first.to_value());
                }
            }
            if new != old {
                *self.spills.turns.entry(key).or_default() += 1;
                for cell in cells(key.0, old).filter(|c| *c != key && !holds(new, *c)) {
                    self.arrays.children.remove(&cell);
                    empty(doc, cell);
                    freed.push(cell);
                    changed.push(cell);
                }
                for cell in cells(key.0, new).filter(|c| *c != key && !holds(old, *c)) {
                    self.arrays.children.insert(cell, key);
                    changed.push(cell);
                }
                self.arrays.anchors.insert(key, (new, true));
                changed.push(key);
            }
            let Some(sheet) = sheets(doc).get_mut(key.0) else { continue };
            set_range(&mut sheet.cell_mut(CellRef::new(key.1, key.2)).origin, &text_of(new));
            let Some(grid) = grid.filter(|_| !blocked) else { continue };
            // Blank only in what a file said: in a result it's a 0 already.
            let value = |v: &V| if matches!(v, V::Empty) { Value::Empty } else { v.to_value() };
            fill(sheet, key, grid.iter().map(|row| row.iter().map(value)));
        }
        // One that gave way and was worked out in this pass too has found that out already.
        displaced.retain(|k| !self.spills.blocked.contains_key(k));
        let waiting = self.spills.blocked.iter().filter(|(k, rect)| freed.iter().any(|c| c.0 == k.0 && holds(**rect, *c)));
        displaced.extend(waiting.map(|(k, _)| *k));
        (changed, displaced)
    }
}

impl Arrays {
    pub(crate) fn has_dynamic(&self) -> bool {
        self.anchors.values().any(|(_, dynamic)| *dynamic)
    }
}

/// Where the workbook's cell metadata says a formula is a dynamic array (`cm`): the entry it has,
/// or the one it will.
pub(crate) fn mark(doc: &Document) -> u32 {
    let entries = || {
        let pkg = doc.package.as_ref()?;
        let part = pkg.related(&pkg.main_part().ok()?, "sheetMetadata").ok()?.into_iter().next()?.1;
        Some(find_mark(&pkg.xml_shared(&part).ok()?.root))
    };
    entries().map_or(1, |found| found.unwrap_or_else(|count| count + 1))
}

/// The entry for dynamic arrays in the metadata part, or how many entries there are.
fn find_mark(root: &Element) -> Result<u32, u32> {
    let list = |name: &str| root.child(ns::X, name).into_iter().flat_map(|l| l.elements());
    let kind = list("metadataTypes").position(|t| t.attr("name") == Some("XLDAPR")).map(|i| (i + 1).to_string());
    // Which of that kind's entries say it's dynamic, not one collapsed or from Ctrl+Shift+Enter.
    let future = root.children_named(ns::X, "futureMetadata").find(|f| f.attr("name") == Some("XLDAPR"));
    let dynamic: Vec<String> = future
        .into_iter()
        .flat_map(|f| f.elements())
        .enumerate()
        .filter(|(_, bk)| {
            let text = bk.to_xml_string();
            text.contains(r#"fDynamic="1""#) && !text.contains(r#"fCollapsed="1""#)
        })
        .map(|(i, _)| i.to_string())
        .collect();
    let is = |bk: &Element| {
        let mut entries = bk.elements();
        let first = entries
            .next()
            .is_some_and(|rc| rc.attr("t") == kind.as_deref() && rc.attr("v").is_some_and(|v| dynamic.iter().any(|d| d == v)));
        kind.is_some() && first && entries.next().is_none()
    };
    list("cellMetadata").position(is).map(|i| i as u32 + 1).ok_or(list("cellMetadata").count() as u32)
}

const DYNAMIC: &str = "http://schemas.microsoft.com/office/spreadsheetml/2017/dynamicarray";

/// Puts the entry [`mark`] gives in the workbook's metadata, if a formula uses it and it's not there.
pub(crate) fn write_mark(doc: &Document, pkg: &mut office_core::opc::Package) -> office_core::Result<()> {
    let Body::Workbook { sheets } = &doc.body else { return Ok(()) };
    let used = |mark: &str| {
        let mut cells = sheets.iter().flat_map(|s| &s.rows).flat_map(|r| &r.cells);
        cells.any(|c| c.origin.get().is_some_and(|o| o.attr("cm") == Some(mark)))
    };
    let main = pkg.main_part()?;
    let part = pkg.related(&main, "sheetMetadata")?.into_iter().next().map(|p| p.1);
    let mut xml = match &part {
        Some(part) => pkg.xml(part)?,
        None => office_core::xml::parse(format!(r#"<metadata xmlns="{}" xmlns:xda="{DYNAMIC}"/>"#, ns::X).as_bytes())
            .map_err(|message| office_core::Error::Xml { part: "xl/metadata.xml".into(), message })?,
    };
    let Err(count) = find_mark(&xml.root) else { return Ok(()) };
    if !used(&(count + 1).to_string()) {
        return Ok(());
    }
    let read = |text: &str| {
        let wrapped = format!(r#"<x xmlns="{}" xmlns:xda="{DYNAMIC}">{text}</x>"#, ns::X);
        office_core::xml::parse_element(&wrapped).ok().and_then(|x| x.elements().next().cloned())
    };
    let root = &mut xml.root;
    let types = root.child(ns::X, "metadataTypes");
    let known = types.and_then(|t| t.elements().position(|t| t.attr("name") == Some("XLDAPR"))).map(|i| i + 1);
    // Adds `entry` to the list called `name`, which goes before those in `before`.
    let mut add = |name: &str, own: Option<&str>, entry: &str, before: &[&str]| -> usize {
        let is = |e: &Element| e.is(ns::X, name) && (own.is_none() || e.attr("name") == own);
        if !root.elements().any(is) {
            let mut list = Element::new(ns::X, name);
            if let Some(own) = own {
                list.set_attr("", "name", own);
            }
            let at = root.children.iter().position(|n| matches!(n, office_core::xml::Node::Element(e) if before.contains(&&*e.local)));
            root.children.insert(at.unwrap_or(root.children.len()), office_core::xml::Node::Element(list));
        }
        let Some(list) = root.elements_mut().find(|e| is(e)) else { return 0 };
        if let Some(entry) = read(entry) {
            list.push(entry);
        }
        let count = list.elements().count();
        list.set_attr("", "count", count.to_string());
        count
    };
    let after = ["metadataStrings", "mdxMetadata", "futureMetadata", "cellMetadata", "valueMetadata", "extLst"];
    let kind = known.unwrap_or_else(|| {
        add(
            "metadataTypes",
            None,
            r#"<metadataType name="XLDAPR" minSupportedVersion="120000" copy="1" pasteAll="1" pasteValues="1" merge="1" splitFirst="1" rowColShift="1" clearFormats="1" clearComments="1" assign="1" coerce="1" cellMeta="1"/>"#,
            &after,
        )
    });
    let entry = add(
        "futureMetadata",
        Some("XLDAPR"),
        r#"<bk><extLst><ext uri="{bdbb8cdc-fa1e-496e-a857-3c3f30c029c3}"><xda:dynamicArrayProperties fDynamic="1" fCollapsed="0"/></ext></extLst></bk>"#,
        &after[3..],
    );
    add("cellMetadata", None, &format!(r#"<bk><rc t="{kind}" v="{}"/></bk>"#, entry - 1), &after[4..]);
    let name = part.clone().unwrap_or_else(|| "xl/metadata.xml".into());
    pkg.put_xml(&name, &xml, "application/vnd.openxmlformats-officedocument.spreadsheetml.sheetMetadata+xml");
    if part.is_none() {
        pkg.relate(&main, "sheetMetadata", &name)?;
    }
    Ok(())
}
