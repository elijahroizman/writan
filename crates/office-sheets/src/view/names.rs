//! The workbook's names for ranges and formulas, as people change them. The file says which sheet a name of a sheet's own is
//! for by the sheet's place, and [`DefinedName::sheet`] of such a name is that place in the file as it was opened. For one
//! made here it's where the sheet is now, after [`NEW_SHEET`], and every step that moves a sheet moves it too ([`follow`]).
//! A new name is only in the list until [`write`] puts it in the file.

use office_core::model::{CellRef, Document, Origin, Range};
use office_core::xml::{ns, Element, Node};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use super::collab::Moved;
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

/// Which sheet of the file as it was opened each sheet is, for those that were in it: a name's own sheet number is
/// one of those.
pub(crate) fn places(doc: &Document) -> Vec<Option<usize>> {
    let office_core::model::Body::Workbook { sheets } = &doc.body else { return Vec::new() };
    let parts = parts_when_opened(doc).unwrap_or_default();
    sheets.iter().map(|s| parts.iter().position(|p| p.is_some() && *p == s.part)).collect()
}

/// The part of each sheet in the file as it was opened.
fn parts_when_opened(doc: &Document) -> Option<Vec<Option<String>>> {
    let pkg = doc.package.as_ref()?;
    let main = pkg.main_part().ok()?;
    let rels = pkg.rels_shared(&main).ok()?;
    let part = |e: &Element| e.attr_ns(ns::R, "id").and_then(|id| pkg.target(&main, rels.get(id)?));
    Some(doc.origin.get()?.child(ns::X, "sheets")?.children_named(ns::X, "sheet").map(part).collect())
}

/// Where the sheet of a name is now. `None` once it's deleted.
pub(crate) fn sheet_now(places: &[Option<usize>], place: usize) -> Option<usize> {
    match place.checked_sub(NEW_SHEET) {
        Some(at) => (at < places.len()).then_some(at),
        None => places.iter().position(|p| *p == Some(place)),
    }
}

/// The names made here for one sheet, once the sheets have moved. Those of a sheet that's gone go.
pub(super) fn follow(names: &mut Vec<DefinedName>, moved: &Moved) {
    names.retain_mut(|n| {
        let Some(at) = n.sheet.and_then(|i| i.checked_sub(NEW_SHEET)) else { return true };
        let now = moved.sheet(at);
        n.sheet = Some(NEW_SHEET + now.min(NEW_SHEET));
        now != usize::MAX
    });
}

/// What a cell's formula can say but a name's can't: cells without the sheet they're on, and ones past the end of a sheet,
/// which read as names.
fn wrong_cells(e: &Expr) -> Option<&'static str> {
    match e {
        Expr::Ref(r) if r.sheet.is_none() => Some("Say which sheet the cells are on, like Sheet1!$A$1"),
        Expr::Name(_, name) if is_cell(name) => Some(PAST_END),
        Expr::Neg(a) | Expr::Percent(a) => wrong_cells(a),
        Expr::Binary(_, a, b) => wrong_cells(a).or_else(|| wrong_cells(b)),
        Expr::Call(_, args) => args.iter().find_map(wrong_cells),
        _ => None,
    }
}

/// Whether it's written as a cell is, on the sheet or not.
fn is_cell(name: &str) -> bool {
    let row = name.trim_start_matches(|c: char| c.is_ascii_alphabetic());
    (1..=3).contains(&(name.len() - row.len())) && !row.is_empty() && row.bytes().all(|b| b.is_ascii_digit())
}

const PAST_END: &str = "Those cells are past the end of the sheet";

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
                e.children = vec![Node::Text(formula::file_text(&to.formula))];
            }
        }
        None => list.children.retain(|n| !matches!(n, Node::Element(e) if is(e))),
    }
    if list.elements().next().is_none() {
        workbook.remove_children(ns::X, "definedNames");
    }
    *origin = Origin::new(workbook);
}

/// Puts the names made here in the workbook as it's saved. `places` is where each sheet is there, among chart sheets too.
pub(crate) fn write(doc: &Document, workbook: &mut Element, places: &[usize]) -> bool {
    let mut changed = false;
    // Writan used to save a name's newer functions without Excel's markers, which gives #NAME? there.
    for e in workbook.child_mut(ns::X, "definedNames").into_iter().flat_map(Element::elements_mut) {
        let text = e.text();
        if formula::may_need_file_text(&text) {
            let marked = formula::file_text(&text);
            if marked != text {
                e.children = vec![Node::Text(marked)];
                changed = true;
            }
        }
    }
    for n in crate::names(doc).iter().filter(|n| !is_built_in(&n.name)) {
        let scope = match n.sheet {
            None => None,
            Some(i) => match i.checked_sub(NEW_SHEET).and_then(|i| places.get(i)) {
                Some(place) => Some(place.to_string()),
                // The file has it, or its sheet is gone.
                None => continue,
            },
        };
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
        list.push(el.with_text(formula::file_text(&n.formula)));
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
                (sheet != Some(None)).then(|| Name {
                    name: n.name.clone(),
                    sheet: sheet.flatten(),
                    refers: formula::display_text(&n.formula),
                })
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
        let range = Range::parse(&text.replace('$', ""));
        if range.is_some_and(|r| r.end.row >= crate::MAX_ROWS || r.end.col >= crate::MAX_COLS) {
            return Err(PAST_END.into());
        }
        if let (Some(r), Some(s)) = (range, self.sheets().get(on)) {
            let cell = |c: CellRef| format!("${}${}", CellRef::column_name(c.col), c.row + 1);
            let end = if r.end == r.start { String::new() } else { format!(":{}", cell(r.end)) };
            return Ok(format!("{}{}{end}", formula::write_sheet(&s.name), cell(r.start)));
        }
        let parsed = formula::parse(text).map_err(|_| "That isn’t a range or a formula".to_string())?;
        if let Some(why) = wrong_cells(&parsed) {
            return Err(why.into());
        }
        Ok(text.to_string())
    }

    pub(super) fn set_name(&mut self, was: Option<&Name>, to: Option<Name>, on: usize) -> Result<(), String> {
        self.editable_rules()?;
        let places = places(&self.doc);
        // By where its sheet is now, and never one whose sheet is gone.
        let now = |n: &DefinedName| n.sheet.map(|place| sheet_now(&places, place).unwrap_or(usize::MAX));
        let same = |a: &DefinedName, name: &str, sheet: Option<usize>| a.name.eq_ignore_ascii_case(name) && now(a) == sheet;
        let old = match was {
            Some(was) => {
                let found = crate::names(&self.doc).iter().find(|n| same(n, &was.name, was.sheet));
                Some(found.cloned().ok_or("That name is gone")?)
            }
            None => None,
        };
        let new = match to {
            Some(to) => {
                let name = to.name.trim().to_string();
                if !valid_table_name(&name) || is_built_in(&name) || ["TRUE", "FALSE"].iter().any(|w| name.eq_ignore_ascii_case(w)) {
                    return Err("A name starts with a letter, has only letters, digits, _ and periods, and isn’t a cell like A1".into());
                }
                // One keeps the sheet it was made for, as in Excel.
                let sheet = old.as_ref().map_or(to.sheet.map(|i| NEW_SHEET + i), |o| o.sheet);
                let itself = old.as_ref().is_some_and(|o| o.name.eq_ignore_ascii_case(&name));
                // Formulas that follow a name to one another sheet has could come to mean that.
                let there = |n: &DefinedName| if old.is_some() { n.name.eq_ignore_ascii_case(&name) } else { same(n, &name, to.sheet) };
                let taken = crate::names(&self.doc).iter().any(there);
                let table = sheet.is_none() && self.tables_called().contains(&name.to_lowercase());
                if !itself && (taken || table) {
                    return Err("Another name or table is called that".into());
                }
                let kept = old.as_ref().filter(|o| formula::display_text(&o.formula) == to.refers).map(|o| o.formula.clone());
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
                let target = was.and_then(|w| w.sheet);
                let names = crate::names(&self.doc).iter();
                let own: Vec<usize> = names.filter(|n| n.name.eq_ignore_ascii_case(&from)).filter_map(now).collect();
                let titles: Vec<String> = self.sheets().iter().map(|s| s.name.clone()).collect();
                // One can stand for a LAMBDA, but not if Excel has a function like it. A table can be called the same.
                let function = crate::functions::find_ignoring_case(&from).is_some();
                let rewrite = |home: Option<usize>, f: &str| {
                    formula::rename_word(f, &from, &to, |sheet, after| {
                        if after == Some(b'[') || function && after == Some(b'(') {
                            return false;
                        }
                        let on = match sheet {
                            Some(title) => match titles.iter().position(|t| t.eq_ignore_ascii_case(title)) {
                                Some(i) => Some(i),
                                None => return false,
                            },
                            None => home,
                        };
                        on.filter(|i| own.contains(i)) == target
                    })
                };
                let home = |n: &DefinedName| now(n);
                self.rename_in_formulas(rewrite, home, |v| vec![change(v)]);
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

    pub(super) fn names_follow(&mut self, moved: &Moved) {
        if crate::names(&self.doc).iter().any(|n| n.sheet.is_some_and(|i| i >= NEW_SHEET)) {
            follow(&mut crate::excel_mut(&mut self.doc).names, moved);
        }
    }

    /// Takes out the names made here for a sheet that goes, so that undo has them.
    pub(super) fn drop_names_of(&mut self, sheet: usize) -> Option<CStep> {
        let before = (crate::names(&self.doc).to_vec(), self.doc.origin.clone());
        let after: Vec<DefinedName> = before.0.iter().filter(|n| n.sheet != Some(NEW_SHEET + sheet)).cloned().collect();
        if after.len() == before.0.len() {
            return None;
        }
        crate::excel_mut(&mut self.doc).names = after.clone();
        let origin = before.1.clone();
        Some(CStep::Names { before: Box::new(before), after: Box::new((after, origin)) })
    }
}

#[cfg(test)]
mod tests {
    use office_core::model::Kind;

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
    fn a_names_newer_functions_are_marked_in_the_file() {
        let mut v = sales();
        v.set_name(None, Some(name("MARGIN", None, "=LAMBDA(price,cost,(price-cost)/price)")), 0).unwrap();
        v.set_input(0, at("C1"), "=MARGIN(4,3)");
        let marked = "_xlfn.LAMBDA(_xlpm.price,_xlpm.cost,(_xlpm.price-_xlpm.cost)/_xlpm.price)";
        let (mut back, xml) = saved(&mut v);
        assert!(xml.contains(marked), "{xml}");
        let shown = name("MARGIN", None, "LAMBDA(price,cost,(price-cost)/price)");
        assert_eq!((back.names_shown()[0].clone(), back.cell_info(0, at("C1")).display.as_str()), (shown.clone(), "0.25"));
        // Changed to the same, it stays as the file has it, and changed to something else it's marked too.
        back.set_name(Some(&shown), Some(shown.clone()), 0).unwrap();
        assert!(!back.is_dirty());
        back.set_name(Some(&shown), Some(name("MARGIN", None, "LAMBDA(a,b,a-b)")), 0).unwrap();
        assert!(saved(&mut back).1.contains("_xlfn.LAMBDA(_xlpm.a,_xlpm.b,_xlpm.a-_xlpm.b)"));

        // A file Writan saved without them gets them.
        let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        let types = pkg.content_type("xl/workbook.xml").unwrap().to_string();
        pkg.put("xl/workbook.xml", xml.replace("_xlfn.", "").replace("_xlpm.", "").into_bytes(), &types);
        let mut old = SheetsView::open(&pkg.to_bytes().unwrap(), "Book.xlsx").unwrap();
        assert!(saved(&mut old).1.contains(marked));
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
    fn renaming_leaves_a_name_another_sheet_has_like_it() {
        let mut v = sales();
        v.add_sheet();
        v.set_name(None, Some(name("Sales", Some(1), "7")), 1).unwrap();
        v.set_name(None, Some(name("Twice", None, "=Sales*2")), 0).unwrap();
        for (sheet, cell, text) in [(1, "A1", "=Sales"), (1, "A2", "=SUM(Sheet1!Sales)"), (0, "C1", "=Sheet2!Sales")] {
            v.set_input(sheet, at(cell), text);
        }
        v.set_name(Some(&name("Sales", None, "")), Some(name("Sold", None, "Sheet1!$A$1:$A$2")), 0).unwrap();
        let input = |v: &SheetsView, sheet: usize, cell: &str| v.cell_info(sheet, at(cell)).input;
        assert_eq!(
            [input(&v, 0, "B1"), input(&v, 1, "A1"), input(&v, 1, "A2"), input(&v, 0, "C1")],
            ["=SUM(Sold)", "=Sales", "=SUM(Sheet1!Sold)", "=Sheet2!Sales"]
        );
        v.set_name(Some(&name("Sales", Some(1), "")), Some(name("Own", Some(1), "7")), 0).unwrap();
        assert_eq!([input(&v, 1, "A1"), input(&v, 0, "C1")], ["=Own", "=Sheet2!Own"]);
        assert_eq!(v.names_shown()[2], name("Twice", None, "Sold*2"));
        assert!(v.set_name(Some(&name("Own", Some(1), "")), Some(name("Sold", Some(1), "7")), 0).is_err());
    }

    #[test]
    fn names_excel_wouldnt_take_are_refused() {
        let mut v = sales();
        for (called, refers) in [("A1", "A1"), ("two words", "A1"), ("Sales", "A1"), ("Ok", ""), ("Ok", "SUM("), ("Ok", "SUM(A1:A2)")] {
            assert!(v.set_name(None, Some(name(called, None, refers)), 0).is_err(), "{called} {refers}");
        }
        for (called, refers) in
            [("true", "A1"), ("Writan.SheetSize", "A1"), ("Ok", "A1048577"), ("Ok", "SUM(Sheet1!A1048577)"), ("Ok", "Sheet1!A10000000")]
        {
            assert!(v.set_name(None, Some(name(called, None, refers)), 0).is_err(), "{called} {refers}");
        }
        v.set_name(None, Some(name("Ok", None, "=SUM(Sheet1!A1:A2)")), 0).unwrap();
    }

    /// Two sheets of a file that each have a `Rate` of their own, and a formula that uses it.
    fn rates() -> SheetsView {
        let mut v = SheetsView::blank(Kind::Sheets);
        v.add_sheet();
        for (sheet, rate) in [(0, "2"), (1, "5")] {
            v.set_name(None, Some(name("Rate", Some(sheet), rate)), sheet).unwrap();
            v.set_input(sheet, at("A1"), "=Rate*10");
        }
        saved(&mut v).0
    }

    #[test]
    fn a_sheets_own_name_from_a_file_stays_with_it() {
        let shows = |v: &SheetsView| -> Vec<(String, String)> {
            (0..v.sheets().len()).map(|i| (v.sheets()[i].name.clone(), v.cell_info(i, at("A1")).display)).collect()
        };
        let row = |name: &str, shown: &str| (name.to_string(), shown.to_string());
        let mut v = rates();
        v.move_sheet(0, 1);
        assert_eq!(shows(&v), [row("Sheet2", "50"), row("Sheet1", "20")]);
        // What's typed after it was moved, too.
        v.set_input(1, at("A2"), "=Rate");
        v.set_input(1, at("A3"), "=Sheet2!Rate");
        assert_eq!((v.cell_info(1, at("A2")).display.as_str(), v.cell_info(1, at("A3")).display.as_str()), ("2", "5"));
        let (again, xml) = saved(&mut v);
        assert_eq!(shows(&again), shows(&v));
        assert!(xml.contains(r#"localSheetId="0">5</definedName>"#) && xml.contains(r#"localSheetId="1">2</definedName>"#), "{xml}");
        (0..3).for_each(|_| _ = v.undo());
        assert_eq!(shows(&v), [row("Sheet1", "20"), row("Sheet2", "50")]);
        // A deleted sheet before it moves it as well.
        v.delete_sheet(0);
        v.set_input(0, at("A2"), "=Rate");
        assert_eq!((shows(&v), v.cell_info(0, at("A2")).display), (vec![row("Sheet2", "50")], "5".to_string()));
    }
}
