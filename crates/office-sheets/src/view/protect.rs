//! What a protected sheet lets people do (`sheetProtection`), and changing that. The app and agents' tools ask before they
//! run a command (`protectionRefuses` in `src/engine/sheets/engine.ts`), as the engine itself moves formulas in locked cells
//! when rows go in elsewhere, and works them out.

use office_core::model::{CellRef, Document, Range, Sheet};
use office_core::units::parse_bool;
use office_core::xml::{ns, Element};
use serde::{Deserialize, Serialize};

use super::{SheetSel, SheetsView};
use crate::rules::WORKSHEET;

/// What Excel's list has, by the attribute for each, and whether it's closed when the markup doesn't say (ISO 29500-1,
/// 18.3.1.85). An attribute that's on closes it.
const PARTS: [(&str, bool); 15] = [
    ("selectLockedCells", false),
    ("selectUnlockedCells", false),
    ("formatCells", true),
    ("formatColumns", true),
    ("formatRows", true),
    ("insertColumns", true),
    ("insertRows", true),
    ("insertHyperlinks", true),
    ("deleteColumns", true),
    ("deleteRows", true),
    ("sort", true),
    ("autoFilter", true),
    ("pivotTables", true),
    ("objects", false),
    ("scenarios", false),
];

/// What the page has to know of a sheet's protection.
#[derive(Clone, Debug, Serialize)]
pub struct Protection {
    /// Whether it takes a password to change it.
    pub password: bool,
    /// What's still allowed, by [`PARTS`]' names.
    pub allows: Vec<&'static str>,
}

/// A protection to put on a sheet, or the end of the one there is when it's off.
#[derive(Clone, Debug, Default, Deserialize)]
#[serde(default)]
pub struct ProtectionDraft {
    pub on: bool,
    pub allows: Vec<String>,
    /// The new password's, in base64. (The page checks the old one: it's the page that knows what was typed.)
    pub hash: String,
    pub salt: String,
    pub spins: u32,
}

/// What there is to check a password with. `older` is the 16-bit hash Excel had before 2013.
#[derive(Clone, Debug, Serialize)]
pub struct PasswordCheck {
    algorithm: String,
    hash: String,
    salt: String,
    spins: u32,
    older: String,
}

fn markup(s: &Sheet) -> Option<&Element> {
    s.origin.get()?.child(ns::X, "sheetProtection").filter(|p| p.attr("sheet").and_then(parse_bool) == Some(true))
}

fn allows(p: &Element, part: &str) -> bool {
    let closed = PARTS.iter().find(|(name, _)| *name == part).is_none_or(|(_, closed)| *closed);
    !p.attr(part).and_then(parse_bool).unwrap_or(closed)
}

pub(crate) fn hides_formula(doc: &Document, sheet: usize, at: CellRef) -> bool {
    crate::sheet(doc, sheet)
        .is_some_and(|s| markup(s).is_some() && crate::excel(doc).is_some_and(|x| x.styles.hides(super::lines::style_at(s, at))))
}

/// The ranges everyone can edit though their cells are locked: those that take no password and name no people.
fn open_ranges(s: &Sheet) -> Vec<Range> {
    let list = s.origin.get().and_then(|o| o.child(ns::X, "protectedRanges"));
    let ranges = list.into_iter().flat_map(|l| l.children_named(ns::X, "protectedRange"));
    let open = ranges.filter(|r| {
        !["password", "hashValue", "securityDescriptor"].iter().any(|k| r.attr(k).is_some())
            && r.child(ns::X, "securityDescriptor").is_none()
    });
    open.filter_map(|r| r.attr("sqref")).flat_map(str::split_whitespace).filter_map(Range::parse).collect()
}

impl SheetsView {
    /// What the sheet lets people do, if it's protected.
    pub fn protection(&self, sheet: usize) -> Option<Protection> {
        let p = markup(self.sheets().get(sheet)?)?;
        let allows = PARTS.iter().map(|part| part.0).filter(|part| allows(p, part)).collect();
        Some(Protection { password: p.attr("password").or_else(|| p.attr("hashValue")).is_some(), allows })
    }

    /// Whether each cell is locked, on a sheet that's protected.
    pub(super) fn locks(&self, sheet: usize) -> impl Fn(CellRef) -> bool + '_ {
        let s = &self.sheets()[sheet];
        let open = open_ranges(s);
        let styles = crate::excel(&self.doc).map(|x| &x.styles);
        move |at| styles.is_none_or(|x| x.locks(super::lines::style_at(s, at))) && !open.iter().any(|r| r.contains(at))
    }

    /// Whether any cell of a range is locked, on a sheet that's protected.
    pub fn locked_in(&self, sheet: usize, range: Range) -> bool {
        let Some(s) = self.sheets().get(sheet).filter(|s| markup(s).is_some()) else { return false };
        let locked = self.locks(sheet);
        if range.start == range.end {
            return locked(range.start);
        }
        // Those that only have a format can be anywhere.
        if super::commands::existing_cells(Some(s), range).into_iter().any(&locked) {
            return true;
        }
        // Past the cells in use, what's locked changes only where a formatted column or an open range starts or ends.
        let used = super::lines::end_of_use(s).unwrap_or(CellRef::new(0, 0));
        let last_row = s.rows.last().map_or(0, |r| r.index).max(used.row);
        let (mut rows, mut cols) = (Vec::new(), Vec::new());
        for r in open_ranges(s) {
            rows.extend([r.start.row, r.end.row.saturating_add(1)]);
            cols.extend([r.start.col, r.end.col.saturating_add(1)]);
        }
        cols.extend(super::lines::column_styles(s).flat_map(|c| [c.0, c.1 + 1]));
        let lines = |from: u32, to: u32, used: u32, edges: Vec<u32>| -> Vec<u32> {
            let mut out: Vec<u32> = (from..=to.min(used.saturating_add(1).max(from))).collect();
            out.extend(edges.into_iter().filter(|e| (from..=to).contains(e)));
            out
        };
        let rows = lines(range.start.row, range.end.row, last_row, rows);
        let cols = lines(range.start.col, range.end.col, used.col, cols);
        rows.iter().any(|&r| cols.iter().any(|&c| locked(CellRef::new(r, c))))
    }

    /// Leaves out the cells a protected sheet locks.
    pub(super) fn keep_open(&self, sheet: usize, cells: &mut Vec<CellRef>) {
        if self.sheets().get(sheet).and_then(markup).is_some() {
            let locked = self.locks(sheet);
            cells.retain(|&at| !locked(at));
        }
    }

    /// Whether a cell's formula is kept from people.
    pub(super) fn hides_formula(&self, sheet: usize, at: CellRef) -> bool {
        hides_formula(&self.doc, sheet, at)
    }

    /// Whether the sheet lets links go in.
    pub(super) fn takes_links(&self, sheet: usize) -> bool {
        self.sheets().get(sheet).and_then(markup).is_none_or(|p| allows(p, "insertHyperlinks"))
    }

    pub fn password_check(&self, sheet: usize) -> Option<PasswordCheck> {
        super::on_demand::password_check(self, sheet)
    }

    pub(super) fn password_check_inner(&self, sheet: usize) -> Option<PasswordCheck> {
        let p = markup(self.sheets().get(sheet)?)?;
        let text = |k: &str| p.attr(k).unwrap_or("").to_string();
        let spins = p.attr("spinCount").and_then(|v| v.parse().ok()).unwrap_or(0);
        let check = PasswordCheck {
            algorithm: text("algorithmName"),
            hash: text("hashValue"),
            salt: text("saltValue"),
            spins,
            older: text("password"),
        };
        (!check.hash.is_empty() || !check.older.is_empty()).then_some(check)
    }

    /// Protects a sheet, or lets everyone change it again. What was done before stays: undoing it could change what's locked.
    pub fn protect(&mut self, sheet: usize, draft: &ProtectionDraft) -> Result<(), String> {
        self.protect_inner(sheet, draft)
    }

    pub(super) fn protect_inner(&mut self, sheet: usize, draft: &ProtectionDraft) -> Result<(), String> {
        self.change_rules(sheet, |root| {
            root.remove_children(ns::X, "sheetProtection");
            if draft.on {
                let mut p = Element::new(ns::X, "sheetProtection");
                if !draft.hash.is_empty() {
                    p.set_attr("", "algorithmName", "SHA-512");
                    p.set_attr("", "hashValue", &draft.hash);
                    p.set_attr("", "saltValue", &draft.salt);
                    p.set_attr("", "spinCount", draft.spins.to_string());
                }
                p.set_attr("", "sheet", "1");
                for (part, closed) in PARTS {
                    let close = !draft.allows.iter().any(|a| a == part);
                    if close != closed {
                        p.set_attr("", part, if close { "1" } else { "0" });
                    }
                }
                root.place(p, WORKSHEET);
            }
            Ok(())
        })?;
        self.history.forget();
        // FORMULATEXT doesn't tell what's hidden.
        self.recalculate();
        Ok(())
    }

    /// Selects what a person asks for, or what the sheet lets them. A key that goes to the next cell goes on to one that can
    /// be selected.
    pub fn pick(&mut self, sheet: usize, anchor: (u32, u32), focus: (u32, u32)) {
        let now = self.sel;
        let Some(p) = self.sheets().get(sheet).and_then(markup).filter(|p| !allows(p, "selectLockedCells")) else {
            return self.select(sheet, anchor, focus);
        };
        let any = allows(p, "selectUnlockedCells");
        let locked = self.locks(sheet);
        let open = |(r, c): (u32, u32)| any && !locked(CellRef::new(r, c));
        let end = || super::lines::end_of_use(&self.sheets()[sheet]).unwrap_or(CellRef::new(0, 0));
        let to = if anchor != focus {
            let (a, b) =
                (CellRef::new(anchor.0.min(focus.0), anchor.1.min(focus.1)), CellRef::new(anchor.0.max(focus.0), anchor.1.max(focus.1)));
            (any && !self.locked_in(sheet, Range { start: a, end: b })).then_some((anchor, focus))
        } else if open(focus) {
            Some((focus, focus))
        } else if sheet != now.sheet {
            let end = end();
            let first =
                (0..=end.row).take_while(|_| any).flat_map(|r| (0..=end.col).map(move |c| (r, c))).find(|&at| open(at)).unwrap_or((0, 0));
            Some((first, first))
        } else {
            let step = (i64::from(focus.0) - i64::from(now.focus.0), i64::from(focus.1) - i64::from(now.focus.1));
            let on =
                |n: i64| Some((u32::try_from(i64::from(focus.0) + step.0 * n).ok()?, u32::try_from(i64::from(focus.1) + step.1 * n).ok()?));
            let next = Some(any && step.0.abs() + step.1.abs() == 1).filter(|on| *on).map(|_| end());
            let next = next.map(|end| (1..).map_while(on).take_while(move |at| at.0 <= end.row + 1 && at.1 <= end.col + 1));
            next.into_iter().flatten().find(|&at| open(at)).map(|at| (at, at))
        };
        drop(locked);
        if let Some((anchor, focus)) = to {
            self.select(sheet, anchor, focus);
        } else {
            self.sel = SheetSel { sheet, ..now };
        }
    }
}

#[cfg(test)]
mod tests {
    use office_core::model::Kind;

    use super::super::FormatPatch;
    use super::*;

    fn at(a: &str) -> CellRef {
        CellRef::parse(a).unwrap()
    }

    fn r(a: &str) -> Range {
        Range::parse(a).unwrap()
    }

    fn form() -> SheetsView {
        let mut v = SheetsView::blank(Kind::Sheets);
        for (a, text) in [("A1", "Hours"), ("B1", "8"), ("A2", "Pay"), ("B2", "=B1*20")] {
            v.set_input(0, at(a), text);
        }
        v.format(0, r("B1"), &FormatPatch { locked: Some(false), ..Default::default() });
        v.format(0, r("B2"), &FormatPatch { hidden: Some(true), ..Default::default() });
        v
    }

    #[test]
    fn a_protected_sheet_keeps_locked_cells_and_hidden_formulas() {
        let mut v = form();
        assert!(!v.locked_in(0, r("A1:B2")) && v.cell_info(0, at("B2")).input == "=B1*20");
        let allows = ["selectLockedCells", "selectUnlockedCells", "sort"].map(String::from).to_vec();
        v.protect(0, &ProtectionDraft { on: true, allows, ..Default::default() }).unwrap();
        assert!(!v.can_undo(), "undo doesn't go behind it");
        let mut v = SheetsView::open(&v.save().unwrap(), "Book.xlsx").unwrap();
        let p = v.protection(0).unwrap();
        assert_eq!((p.password, p.allows), (false, vec!["selectLockedCells", "selectUnlockedCells", "sort"]));
        assert!(!v.locked_in(0, r("B1")) && v.locked_in(0, r("A1:B1")) && v.locked_in(0, r("C9")));
        let info = v.cell_info(0, at("B2"));
        assert_eq!((info.input.as_str(), info.display.as_str(), info.formula_hidden), ("", "160", true));
        // A copy takes only what it comes to.
        let (text, copied) = v.copy(0, r("B2"), None);
        v.add_sheet();
        v.paste(1, r("A1"), &text, copied);
        assert_eq!(v.cell_info(1, at("A1")).input, "160");
        v.protect(0, &ProtectionDraft::default()).unwrap();
        assert!(v.protection(0).is_none() && v.cell_info(0, at("B2")).input == "=B1*20");
    }

    #[test]
    fn what_a_formula_says_stays_hidden_from_others() {
        let mut v = form();
        v.add_sheet();
        v.set_input(1, at("A1"), "=FORMULATEXT(Sheet1!B2)");
        assert_eq!(v.cell_info(1, at("A1")).display, "=B1*20");
        v.format(0, r("C2:C4"), &FormatPatch { locked: Some(false), ..Default::default() });
        v.protect(0, &ProtectionDraft { on: true, ..Default::default() }).unwrap();
        assert_eq!(v.cell_info(1, at("A1")).display, "#N/A");
        // Filled on, it's what it came to, in the format that's there.
        assert!(v.autofill(0, r("B2"), r("B2:C2")));
        let filled = v.cell_info(0, at("C2"));
        assert!(filled.input == "160" && !filled.locked, "{filled:?}");
    }

    #[test]
    fn gaps_between_open_ranges_are_locked() {
        let mut v = form();
        v.change_rules(0, |root| {
            let open = |a: &str| Element::new(ns::X, "protectedRange").with_attr("", "sqref", a).with_attr("", "name", "Open");
            root.place(Element::new(ns::X, "protectedRanges").with_child(open("A100:A101")).with_child(open("A103")), WORKSHEET);
            Ok(())
        })
        .unwrap();
        v.protect(0, &ProtectionDraft { on: true, ..Default::default() }).unwrap();
        assert!(!v.locked_in(0, r("A100:A101")) && !v.locked_in(0, r("A103")) && v.locked_in(0, r("A100:A103")));
    }

    #[test]
    fn painted_formats_and_sorts_leave_what_is_locked() {
        let mut v = form();
        v.protect(0, &ProtectionDraft { on: true, allows: vec!["formatCells".into(), "sort".into()], ..Default::default() }).unwrap();
        let look = v.read_look(0, r("B1"), true).unwrap();
        assert!(v.give_look(0, r("B2"), &look, true));
        let info = v.cell_info(0, at("B2"));
        assert!(info.locked && info.hidden);
        let key = super::super::SortKey { col: 1, desc: true };
        assert!(v.sort(0, r("B1"), &[key], Some(false)).is_err(), "the cells beside it are locked");
    }

    #[test]
    fn whole_columns_can_be_open() {
        let mut v = form();
        let column = Range { start: at("D1"), end: CellRef::new(crate::MAX_ROWS - 1, 3) };
        v.format(0, column, &FormatPatch { locked: Some(false), ..Default::default() });
        v.protect(0, &ProtectionDraft { on: true, ..Default::default() }).unwrap();
        assert!(!v.locked_in(0, column) && !v.locked_in(0, r("D900:D1000")) && v.locked_in(0, r("D1:E1")));
    }

    #[test]
    fn a_paste_brings_no_formats_to_a_protected_sheet() {
        let mut v = form();
        v.protect(0, &ProtectionDraft { on: true, ..Default::default() }).unwrap();
        v.add_sheet();
        v.set_input(1, at("A1"), "7");
        v.format(1, r("A1"), &FormatPatch { bold: Some(true), ..Default::default() });
        let (text, copied) = v.copy(1, r("A1"), None);
        v.paste(0, r("B1"), &text, copied);
        let info = v.cell_info(0, at("B1"));
        assert!(info.input == "7" && !info.bold && !info.locked, "it's still open");
    }

    #[test]
    fn the_selection_goes_where_the_sheet_lets_it() {
        let mut v = form();
        v.format(0, r("B4"), &FormatPatch { locked: Some(false), ..Default::default() });
        v.set_input(0, at("B4"), "x");
        v.protect(0, &ProtectionDraft { on: true, allows: vec!["selectUnlockedCells".into()], ..Default::default() }).unwrap();
        v.pick(0, (0, 1), (0, 1));
        v.pick(0, (1, 1), (1, 1));
        assert_eq!(v.selection().focus, (3, 1), "a key goes on past the locked ones");
        v.pick(0, (0, 0), (0, 0));
        assert_eq!(v.selection().focus, (3, 1), "a click on a locked one does nothing");
        v.pick(0, (0, 1), (1, 1));
        assert_eq!(v.selection().focus, (3, 1));
    }
}
