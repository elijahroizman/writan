//! What a protected sheet lets people do (`sheetProtection`), and changing that. The app and agents' tools ask before they
//! run a command (`protectionRefuses` in `src/engine/sheets/engine.ts`), as the engine itself moves formulas in locked cells
//! when rows go in elsewhere, and works them out.

use office_core::model::{CellRef, Range, Sheet};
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

    fn locks(&self, sheet: usize) -> impl Fn(CellRef) -> bool + '_ {
        let s = &self.sheets()[sheet];
        let open = open_ranges(s);
        let styles = crate::excel(&self.doc).map(|x| &x.styles);
        move |at| styles.is_none_or(|x| x.locks(super::lines::style_at(s, at))) && !open.iter().any(|r| r.contains(at))
    }

    /// Whether any cell of a range is locked, on a sheet that's protected.
    pub fn locked_in(&self, sheet: usize, range: Range) -> bool {
        let Some(s) = self.sheets().get(sheet).filter(|s| markup(s).is_some()) else { return false };
        let locked = self.locks(sheet);
        // Past the cells in use, a column is locked all the way down or not at all, and so is a row across.
        let used = super::lines::end_of_use(s).unwrap_or(CellRef::new(0, 0));
        let styled = super::lines::column_styles(s).map(|c| c.1 + 1).filter(|&c| c < crate::MAX_COLS).max().unwrap_or(0);
        let rows = s.rows.last().map_or(0, |r| r.index).max(used.row) + 1;
        let cols = used.col.max(styled) + 1;
        let last = (range.end.row.min(rows.max(range.start.row)), range.end.col.min(cols.max(range.start.col)));
        (range.start.row..=last.0).any(|r| (range.start.col..=last.1).any(|c| locked(CellRef::new(r, c))))
            // An open range can end past them.
            || !open_ranges(s).is_empty() && locked(range.end)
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
        self.sheets()
            .get(sheet)
            .is_some_and(|s| markup(s).is_some() && crate::excel(&self.doc).is_some_and(|x| x.styles.hides(super::lines::style_at(s, at))))
    }

    pub fn password_check(&self, sheet: usize) -> Option<PasswordCheck> {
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
        let end = super::lines::end_of_use(&self.sheets()[sheet]).unwrap_or(CellRef::new(0, 0));
        let to = if anchor != focus {
            let (a, b) =
                (CellRef::new(anchor.0.min(focus.0), anchor.1.min(focus.1)), CellRef::new(anchor.0.max(focus.0), anchor.1.max(focus.1)));
            (any && !self.locked_in(sheet, Range { start: a, end: b })).then_some((anchor, focus))
        } else if open(focus) {
            Some((focus, focus))
        } else if sheet != now.sheet {
            let first = (0..=end.row).flat_map(|r| (0..=end.col).map(move |c| (r, c))).find(|&at| open(at)).unwrap_or((0, 0));
            Some((first, first))
        } else {
            let step = (i64::from(focus.0) - i64::from(now.focus.0), i64::from(focus.1) - i64::from(now.focus.1));
            let on =
                |n: i64| Some((u32::try_from(i64::from(focus.0) + step.0 * n).ok()?, u32::try_from(i64::from(focus.1) + step.1 * n).ok()?));
            let next =
                (step.0.abs() + step.1.abs() == 1).then(|| (1..).map_while(on).take_while(|at| at.0 <= end.row + 1 && at.1 <= end.col + 1));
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
