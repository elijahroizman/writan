//! Freeze panes: the rows at the top and the columns at the left that stay in view.

use office_core::model::{CellRef, Origin};
use office_core::xml::{ns, Element, Node};

use super::SheetsView;

/// The children of `sheetView`, in schema order.
const SHEET_VIEW: &[&[&str]] = &[&["pane"], &["selection"], &["pivotSelection"], &["extLst"]];

fn sheet_view(origin: &Origin) -> Option<&Element> {
    origin.get()?.child(ns::X, "sheetViews")?.child(ns::X, "sheetView")
}

/// The rows and columns a sheet's markup freezes, counted from A1. A file can be saved with its
/// frozen part scrolled (`topLeftCell` on the view), which leaves the rows above it out of
/// reach in Excel. Here they're part of what's frozen.
pub(super) fn frozen(origin: &Origin) -> (u32, u32) {
    let Some(view) = sheet_view(origin) else { return (0, 0) };
    let Some(pane) = view.child(ns::X, "pane").filter(|p| p.attr("state").is_some_and(|s| s.starts_with("frozen"))) else {
        return (0, 0);
    };
    let first = view.attr("topLeftCell").and_then(CellRef::parse).unwrap_or(CellRef::new(0, 0));
    let split = |k: &str, from: u32| match pane.attr(k).and_then(|v| v.parse::<f64>().ok()).map_or(0, |n| n as u32) {
        0 => 0,
        n => from.saturating_add(n),
    };
    (split("ySplit", first.row), split("xSplit", first.col))
}

/// Freezes the first `rows` rows and `cols` columns in a sheet's markup, or unfreezes with none.
fn set_frozen(root: &mut Element, rows: u32, cols: u32) {
    let mut views = root.child(ns::X, "sheetViews").cloned().unwrap_or_else(|| Element::new(ns::X, "sheetViews"));
    if views.child(ns::X, "sheetView").is_none() {
        if (rows, cols) == (0, 0) {
            return;
        }
        views.push(Element::new(ns::X, "sheetView").with_attr("", "workbookViewId", "0"));
    }
    let view = views.child_mut(ns::X, "sheetView").unwrap();
    // The selection to keep is the one in the pane that was active.
    let active = view.child(ns::X, "pane").map(|p| p.attr("activePane").unwrap_or("topLeft").to_string());
    let selections: Vec<Element> = view.children_named(ns::X, "selection").cloned().collect();
    let mut kept = active
        .and_then(|a| selections.iter().find(|s| s.attr("pane").unwrap_or("topLeft") == a))
        .or(selections.first())
        .cloned()
        .unwrap_or_else(|| Element::new(ns::X, "selection"));
    kept.remove_attr("", "pane");
    view.remove_children(ns::X, "pane");
    view.remove_children(ns::X, "selection");
    view.remove_attr("", "topLeftCell");
    let mut children = Vec::new();
    if (rows, cols) == (0, 0) {
        if kept.attrs.iter().any(|a| a.local != "pane") {
            children.push(kept);
        }
    } else {
        let panes: &[&str] = match (rows, cols) {
            (_, 0) => &["bottomLeft"],
            (0, _) => &["topRight"],
            _ => &["topRight", "bottomLeft", "bottomRight"],
        };
        let last = panes[panes.len() - 1];
        let mut pane = Element::new(ns::X, "pane");
        if cols > 0 {
            pane.set_attr("", "xSplit", cols.to_string());
        }
        if rows > 0 {
            pane.set_attr("", "ySplit", rows.to_string());
        }
        pane.set_attr("", "topLeftCell", CellRef::new(rows, cols).to_string());
        pane.set_attr("", "activePane", last);
        pane.set_attr("", "state", "frozen");
        children.push(pane);
        for p in panes {
            let base = if *p == last { kept.clone() } else { Element::new(ns::X, "selection") };
            children.push(base.with_attr("", "pane", *p));
        }
    }
    // `pane` and `selection` come first in a sheet view.
    view.children.splice(0..0, children.into_iter().map(Node::Element));
    debug_assert!(view.children_in_order(SHEET_VIEW));
    root.place(views, crate::rules::WORKSHEET);
}

impl SheetsView {
    /// Keeps a sheet's first `rows` rows and `cols` columns in view as the rest scrolls, or lets
    /// them all scroll with none.
    pub fn freeze(&mut self, sheet: usize, rows: u32, cols: u32) -> Result<(), String> {
        let grid = self.grid(sheet);
        let (rows, cols) = (rows.min(grid.rows.saturating_sub(1)), cols.min(grid.cols.saturating_sub(1)));
        if grid.frozen == (rows, cols) {
            return Ok(());
        }
        self.change_rules(sheet, |root| {
            set_frozen(root, rows, cols);
            Ok(())
        })
    }
}

#[cfg(test)]
mod tests {
    use office_core::model::Kind;
    use office_core::opc::Package;

    use super::*;

    const SHEET: &str = "xl/worksheets/sheet1.xml";

    fn saved(v: &mut SheetsView) -> String {
        String::from_utf8(Package::read(&v.save().unwrap()).unwrap().part(SHEET).unwrap().to_vec()).unwrap()
    }

    fn with_views(views: &str) -> SheetsView {
        let mut pkg = Package::read(&SheetsView::blank(Kind::Sheets).save().unwrap()).unwrap();
        let xml = format!(r#"<worksheet xmlns="{}">{views}<sheetData/></worksheet>"#, ns::X);
        pkg.replace(SHEET, xml.into_bytes()).unwrap();
        SheetsView::open(&pkg.to_bytes().unwrap(), "views.xlsx").unwrap()
    }

    #[test]
    fn freezing_saves_the_pane_excel_writes_and_undoes() {
        let mut v = SheetsView::blank(Kind::Sheets);
        let before = saved(&mut v);
        v.freeze(0, 1, 2).unwrap();
        assert_eq!(v.grid(0).frozen, (1, 2));
        let xml = saved(&mut v);
        assert!(
            xml.contains(r#"<pane xSplit="2" ySplit="1" topLeftCell="C2" activePane="bottomRight" state="frozen"/><selection pane="topRight"/><selection pane="bottomLeft"/><selection pane="bottomRight""#),
            "{xml}"
        );
        assert_eq!(SheetsView::open(&v.save().unwrap(), "b.xlsx").unwrap().grid(0).frozen, (1, 2));
        v.freeze(0, 1, 0).unwrap();
        let xml = saved(&mut v);
        assert!(xml.contains(r#"<pane ySplit="1" topLeftCell="A2" activePane="bottomLeft" state="frozen"/>"#), "{xml}");
        v.undo();
        assert_eq!(v.grid(0).frozen, (1, 2));
        v.undo();
        assert_eq!((v.grid(0).frozen, saved(&mut v)), ((0, 0), before));
    }

    #[test]
    fn unfreezing_keeps_the_view_and_the_active_selection() {
        let mut v = with_views(
            r#"<sheetViews><sheetView showGridLines="0" topLeftCell="A3" workbookViewId="0"><pane ySplit="2" topLeftCell="A9" activePane="bottomLeft" state="frozenSplit"/><selection activeCell="A1" sqref="A1"/><selection pane="bottomLeft" activeCell="C9" sqref="C9:D9"/></sheetView></sheetViews>"#,
        );
        // Rows 1 and 2 were scrolled out of the frozen part when it was saved.
        assert_eq!(v.grid(0).frozen, (4, 0));
        v.freeze(0, 0, 0).unwrap();
        assert_eq!(v.grid(0).frozen, (0, 0));
        let xml = saved(&mut v);
        assert!(
            xml.contains(r#"<sheetView showGridLines="0" workbookViewId="0"><selection activeCell="C9" sqref="C9:D9"/></sheetView>"#),
            "{xml}"
        );
    }

    #[test]
    fn only_a_frozen_pane_of_the_sheets_own_view_counts() {
        let mut split = with_views(
            r#"<sheetViews><sheetView workbookViewId="0"><pane ySplit="2000" topLeftCell="A9" activePane="bottomLeft"/></sheetView></sheetViews>"#,
        );
        assert_eq!(split.grid(0).frozen, (0, 0));
        let xml = r#"<worksheet xmlns="http://schemas.openxmlformats.org/spreadsheetml/2006/main"><sheetViews><sheetView workbookViewId="0"/></sheetViews><sheetData/><customSheetViews><customSheetView guid="{1}"><pane ySplit="1" state="frozen"/></customSheetView></customSheetViews></worksheet>"#;
        assert_eq!(frozen(&Origin::new(office_core::xml::parse(xml.as_bytes()).unwrap().root)), (0, 0));
        let mut csv = SheetsView::blank(Kind::Csv);
        assert!(csv.freeze(0, 1, 0).is_err());
    }
}
