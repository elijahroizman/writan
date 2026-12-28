//! The workbook's names for ranges and formulas, as people change them. The file says which sheet a name of a sheet's own is
//! for by the sheet's place, and [`DefinedName::sheet`] is that place in the file as it was opened. A sheet that isn't in the
//! file yet has none, so there it's where the sheet is now, after [`NEW_SHEET`], and moves with it
//! ([`SheetsView::names_after`]). A new name is only in the list until [`write`] puts it in the file.

use office_core::model::{Document, Origin, Range};
use office_core::xml::{ns, Element, Node};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::page_setup::place_when_opened;
use super::{valid_table_name, CStep, SheetsView};
use crate::formula::{self, Expr};
use crate::{DefinedName, NEW_SHEET};

/// A name as the page has it: `sheet` is where the sheet it belongs to is now.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Name {
    pub name: String,
    pub sheet: Option<usize>,
    /// What it stands for, as formula text.
    pub refers: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase", tag = "names")]
pub enum Ask {
    /// Makes a name, or changes `was` to `to`, or deletes it. `on` is the sheet that cells without one are on.
    Set { was: Option<Name>, to: Option<Name>, on: usize },
}

/// Whether a name is Excel's or Writan's own, not one someone gave.
fn is_built_in(name: &str) -> bool {
    name.get(..6).is_some_and(|p| p.eq_ignore_ascii_case("_xlnm.")) || name.eq_ignore_ascii_case(crate::SIZE_NAME)
}

/// Where each sheet was in the file, for those that were.
fn places(doc: &Document) -> Vec<Option<usize>> {
    let office_core::model::Body::Workbook { sheets } = &doc.body else { return Vec::new() };
    (0..sheets.len()).map(|i| place_when_opened(doc, i)).collect()
}

/// Where the sheet of a name is now. `None` once it's deleted.
fn sheet_now(places: &[Option<usize>], place: usize) -> Option<usize> {
    match place.checked_sub(NEW_SHEET) {
        Some(at) => (at < places.len()).then_some(at),
        None => places.iter().position(|p| *p == Some(place)),
    }
}

/// Whether a formula has cells without the sheet they're on, which only a cell's formula can.
fn has_bare(e: &Expr) -> bool {
    match e {
        Expr::Ref(r) => r.sheet.is_none(),
        Expr::Neg(a) | Expr::Percent(a) => has_bare(a),
        Expr::Binary(_, a, b) => has_bare(a) || has_bare(b),
        Expr::Call(_, args) => args.iter().any(has_bare),
        _ => false,
    }
}

pub fn answer(v: &mut SheetsView, ask: Ask) -> Result<Value, String> {
    match ask {
        Ask::Set { was, to, on } => v.set_name(was.as_ref(), to, on).map(|()| Value::Null),
    }
}

/// Changes a name in the workbook's markup, if it's there: `None` takes it out.
fn change_markup(origin: &mut Origin, of: &DefinedName, to: Option<&DefinedName>) {
    let Some(workbook) = origin.get() else { return };
    let scope = of.sheet.map(|i| i.to_string());
    let is = |e: &Element| e.attr("name").is_some_and(|n| n.eq_ignore_ascii_case(&of.name)) && e.attr("localSheetId") == scope.as_deref();
    if !workbook.child(ns::X, "definedNames").is_some_and(|l| l.elements().any(is)) {
        return;
    }
    let mut workbook = workbook.clone();
    let Some(list) = workbook.child_mut(ns::X, "definedNames") else { return };
    match to {
        Some(to) => {
            for e in list.elements_mut().filter(|e| is(e)) {
                e.set_attr("", "name", &to.name);
                e.children = vec![Node::Text(to.formula.clone())];
            }
        }
        None => list.children.retain(|n| !matches!(n, Node::Element(e) if is(e))),
    }
    if list.elements().next().is_none() {
        workbook.remove_children(ns::X, "definedNames");
    }
    *origin = Origin::new(workbook);
}

/// Puts the names made here in the workbook as it's saved, where its sheets have the places they have now.
pub(crate) fn write(doc: &Document, workbook: &mut Element) -> bool {
    let places = places(doc);
    let mut changed = false;
    for n in crate::names(doc).iter().filter(|n| !is_built_in(&n.name)) {
        let sheet = n.sheet.map(|place| sheet_now(&places, place));
        // Its sheet is gone, and it with it.
        if sheet == Some(None) {
            continue;
        }
        let scope = sheet.flatten().map(|i| i.to_string());
        let is = |e: &Element| {
            e.attr("name").is_some_and(|name| name.eq_ignore_ascii_case(&n.name)) && e.attr("localSheetId") == scope.as_deref()
        };
        let list = workbook.child(ns::X, "definedNames");
        if list.is_some_and(|l| l.elements().any(is)) {
            continue;
        }
        let mut list = list.cloned().unwrap_or_else(|| Element::new(ns::X, "definedNames"));
        let mut el = Element::new(ns::X, "definedName").with_attr("", "name", &n.name);
        if let Some(scope) = scope {
            el.set_attr("", "localSheetId", scope);
        }
        list.push(el.with_text(&n.formula));
        workbook.place(list, crate::WORKBOOK_ORDER);
        changed = true;
    }
    changed
}

impl SheetsView {
    /// The names that show, in order.
    pub fn names_shown(&self) -> Vec<Name> {
        let places = places(&self.doc);
        let shown = crate::names(&self.doc).iter().filter(|n| !n.hidden && !is_built_in(&n.name));
        let mut out: Vec<Name> = shown
            .filter_map(|n| {
                let sheet = n.sheet.map(|place| sheet_now(&places, place));
                (sheet != Some(None)).then(|| Name { name: n.name.clone(), sheet: sheet.flatten(), refers: n.formula.clone() })
            })
            .collect();
        out.sort_by_key(|n| (n.name.to_lowercase(), n.sheet));
        out
    }

    /// What someone says a name stands for, as the file has it.
    fn name_refers(&self, text: &str, on: usize) -> Result<String, String> {
        let text = text.trim().trim_start_matches('=').trim();
        if text.is_empty() {
            return Err("Say which cells or formula the name is for".into());
        }
        if let (Some(r), Some(s)) = (Range::parse(&text.replace('$', "")), self.sheets().get(on)) {
            let cell = |c: office_core::model::CellRef| format!("${}${}", office_core::model::CellRef::column_name(c.col), c.row + 1);
            let end = if r.end == r.start { String::new() } else { format!(":{}", cell(r.end)) };
            return Ok(format!("{}{}{end}", formula::write_sheet(&s.name), cell(r.start)));
        }
        let parsed = formula::parse(text).map_err(|_| "That isn’t a range or a formula".to_string())?;
        if has_bare(&parsed) {
            return Err("Say which sheet the cells are on, like Sheet1!$A$1".into());
        }
        Ok(text.to_string())
    }

    fn set_name(&mut self, was: Option<&Name>, to: Option<Name>, on: usize) -> Result<(), String> {
        self.editable_rules()?;
        let places = places(&self.doc);
        // As the list has a sheet: by its place in the file, if it has one.
        let scope = |sheet: Option<usize>| sheet.map(|i| places.get(i).copied().flatten().unwrap_or(NEW_SHEET + i));
        let same = |a: &DefinedName, name: &str, sheet: Option<usize>| a.name.eq_ignore_ascii_case(name) && a.sheet == sheet;
        let old = match was {
            Some(was) => {
                let found = crate::names(&self.doc).iter().find(|n| same(n, &was.name, scope(was.sheet)));
                Some(found.cloned().ok_or("That name is gone")?)
            }
            None => None,
        };
        let new = match to {
            Some(to) => {
                let name = to.name.trim().to_string();
                if !valid_table_name(&name) {
                    return Err("A name starts with a letter, has only letters, digits, _ and periods, and isn’t a cell like A1".into());
                }
                // One keeps the sheet it was made for, as in Excel.
                let sheet = old.as_ref().map_or(scope(to.sheet), |o| o.sheet);
                let itself = old.as_ref().is_some_and(|o| o.name.eq_ignore_ascii_case(&name));
                let taken = crate::names(&self.doc).iter().any(|n| same(n, &name, sheet));
                let table = sheet.is_none() && self.tables_called().contains(&name.to_lowercase());
                if !itself && (taken || table) {
                    return Err("Another name or table is called that".into());
                }
                let kept = old.as_ref().filter(|o| o.formula == to.refers).map(|o| o.formula.clone());
                let formula = kept.map_or_else(|| self.name_refers(&to.refers, on), Ok)?;
                Some(DefinedName { name, sheet, formula, hidden: false })
            }
            None => None,
        };
        if old == new {
            return Ok(());
        }
        let renamed =
            old.as_ref().zip(new.as_ref()).filter(|(old, new)| old.name != new.name).map(|(o, n)| (o.name.clone(), n.name.clone()));
        let change = |v: &mut SheetsView| {
            let before = (crate::names(&v.doc).to_vec(), v.doc.origin.clone());
            let mut names = before.0.clone();
            match old.as_ref().and_then(|o| names.iter().position(|n| n == o)) {
                Some(at) => {
                    change_markup(&mut v.doc.origin, &names[at], new.as_ref());
                    match new {
                        Some(new) => names[at] = new,
                        None => _ = names.remove(at),
                    }
                }
                None => names.extend(new),
            }
            crate::excel_mut(&mut v.doc).names = names.clone();
            CStep::Names { before: Box::new(before), after: Box::new((names, v.doc.origin.clone())) }
        };
        match renamed {
            // Formulas go on meaning the same.
            Some((from, to)) => {
                let only = was.and_then(|w| w.sheet);
                self.rename_in_formulas(&from, &to, only, |v| vec![change(v)]);
            }
            None => {
                let sel = self.sel;
                let step = change(self);
                self.changed(None);
                self.record(vec![step], sel);
            }
        }
        Ok(())
    }

    /// The names of sheets that aren't in the file, once a sheet that was at `from` is at `to`, or is gone.
    pub(super) fn names_after(&mut self, from: usize, to: Option<usize>) -> Option<CStep> {
        let before = (crate::names(&self.doc).to_vec(), self.doc.origin.clone());
        let mut names = before.0.clone();
        names.retain_mut(|n| {
            let Some(at) = n.sheet.and_then(|i| i.checked_sub(NEW_SHEET)) else { return true };
            let now = match to {
                None if at == from => return false,
                None => at - usize::from(at > from),
                Some(to) => crate::calc::remap_moved_sheet(at, from, to),
            };
            n.sheet = Some(NEW_SHEET + now);
            true
        });
        if names == before.0 {
            return None;
        }
        crate::excel_mut(&mut self.doc).names = names.clone();
        Some(CStep::Names { before: Box::new(before.clone()), after: Box::new((names, before.1)) })
    }
}

#[cfg(test)]
mod tests {
    use office_core::model::{CellRef, Kind};

    use super::*;

    fn at(a: &str) -> CellRef {
        CellRef::parse(a).unwrap()
    }

    fn name(name: &str, sheet: Option<usize>, refers: &str) -> Name {
        Name { name: name.into(), sheet, refers: refers.into() }
    }

    fn saved(v: &mut SheetsView) -> (SheetsView, String) {
        let bytes = v.save().unwrap();
        let pkg = office_core::opc::Package::read(&bytes).unwrap();
        (SheetsView::open(&bytes, "Book.xlsx").unwrap(), String::from_utf8(pkg.part("xl/workbook.xml").unwrap().to_vec()).unwrap())
    }

    fn sales() -> SheetsView {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.set_input(0, at("A1"), "2");
        v.set_input(0, at("A2"), "3");
        v.set_name(None, Some(name("Sales", None, "A1:A2")), 0).unwrap();
        v.set_input(0, at("B1"), "=SUM(Sales)");
        v
    }

    #[test]
    fn names_are_made_changed_and_deleted() {
        let mut v = sales();
        assert_eq!(v.names_shown(), [name("Sales", None, "Sheet1!$A$1:$A$2")]);
        assert_eq!(v.cell_info(0, at("B1")).display, "5");
        let (mut v, xml) = saved(&mut v);
        assert!(xml.contains(r#"<definedNames><definedName name="Sales">Sheet1!$A$1:$A$2</definedName></definedNames>"#), "{xml}");
        // Renamed, what uses it follows.
        v.set_name(Some(&name("sales", None, "")), Some(name("Sold", None, "Sheet1!$A$1")), 0).unwrap();
        assert_eq!((v.cell_info(0, at("B1")).input.as_str(), v.cell_info(0, at("B1")).display.as_str()), ("=SUM(Sold)", "2"));
        let (_, xml) = saved(&mut v);
        assert!(xml.contains(r#"<definedName name="Sold">Sheet1!$A$1</definedName>"#) && !xml.contains("Sales"), "{xml}");
        v.undo();
        assert_eq!((v.cell_info(0, at("B1")).display.as_str(), v.names_shown().len()), ("5", 1));
        v.set_name(Some(&name("Sales", None, "")), None, 0).unwrap();
        assert_eq!(v.cell_info(0, at("B1")).display, "#NAME?");
        assert!(!saved(&mut v).1.contains("definedName"));
    }

    #[test]
    fn a_name_can_be_one_sheets_own() {
        let mut v = sales();
        v.add_sheet();
        v.set_name(None, Some(name("Share", Some(1), "=0.5")), 1).unwrap();
        v.set_input(1, at("A1"), "=Share*4");
        v.set_input(0, at("C1"), "=Share*4");
        assert_eq!((v.cell_info(1, at("A1")).display.as_str(), v.cell_info(0, at("C1")).display.as_str()), ("2", "#NAME?"));
        v.set_input(1, at("B1"), "3");
        v.set_name(Some(&name("Share", Some(1), "")), Some(name("Share", Some(1), "B1")), 1).unwrap();
        v.set_input(1, at("B1"), "5");
        assert_eq!(v.cell_info(1, at("A1")).display, "20", "a change to its cells reaches what uses it");
        v.set_name(Some(&name("Share", Some(1), "")), Some(name("Share", Some(1), "0.5")), 1).unwrap();
        // It goes with its sheet, in the file too, and once that's opened.
        v.move_sheet(1, 0);
        assert_eq!((v.names_shown()[1].sheet, v.cell_info(0, at("A1")).display.as_str()), (Some(0), "2"));
        let (mut again, xml) = saved(&mut v);
        assert!(xml.contains(r#"<definedName name="Share" localSheetId="0">0.5</definedName>"#), "{xml}");
        again.move_sheet(0, 1);
        assert_eq!(again.names_shown()[1].sheet, Some(1));
        assert!(saved(&mut again).1.contains(r#"<definedName name="Share" localSheetId="1">0.5</definedName>"#));
        v.delete_sheet(0);
        assert_eq!(v.names_shown().len(), 1);
        v.undo();
        assert_eq!(v.names_shown().len(), 2);
    }

    #[test]
    fn names_excel_wouldnt_take_are_refused() {
        let mut v = sales();
        for (called, refers) in [("A1", "A1"), ("two words", "A1"), ("Sales", "A1"), ("Ok", ""), ("Ok", "SUM("), ("Ok", "SUM(A1:A2)")] {
            assert!(v.set_name(None, Some(name(called, None, refers)), 0).is_err(), "{called} {refers}");
        }
        v.set_name(None, Some(name("Ok", None, "=SUM(Sheet1!A1:A2)")), 0).unwrap();
    }
}
