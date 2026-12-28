use office_core::model::Kind;
use office_engine::collab::TestRoom;

use super::super::comments::CommentOp;
use super::super::PasteKind;
use super::*;

const LINK: &str = "https://a.example/x?y=1&z=2";

fn at(cell: &str) -> CellRef {
    CellRef::parse(cell).unwrap()
}

fn range(cells: &str) -> Range {
    Range::parse(cells).unwrap()
}

fn comment(v: &mut SheetsView, cell: &str, note: bool, id: &str, text: &str) {
    let (row, col) = (at(cell).row, at(cell).col);
    let add =
        CommentOp::Add { row, col, note, id: id.into(), author: "Ana".into(), date: "2026-01-02T03:04:05Z".into(), text: text.into() };
    v.comment(0, &add).unwrap();
}

/// `A1` has a link and a comment with a reply, `A2` a note, and `B1` nothing.
fn sheet() -> SheetsView {
    let mut v = SheetsView::blank(Kind::Sheets);
    for (cell, text) in [("A1", "one"), ("A2", "two"), ("B1", "plain")] {
        v.set_input(0, at(cell), text);
    }
    v.set_link(0, range("A1"), Some(LINK)).unwrap();
    v.set_link_tip(0, at("A1"), " Tip ");
    comment(&mut v, "A1", false, "{1}", "Why?");
    let reply = CommentOp::Reply {
        on: "{1}".into(),
        id: "{2}".into(),
        author: "Ben".into(),
        date: "2026-01-02T03:05:05Z".into(),
        text: "So.".into(),
    };
    v.comment(0, &reply).unwrap();
    comment(&mut v, "A2", true, "{3}", "A note");
    v
}

fn copy(v: &mut SheetsView, from: &str, to: &str) {
    let (text, cells) = v.copy(0, range(from), None);
    v.paste(0, range(to), &text, cells);
}

/// What each cell of a sheet links to and what its comment says.
fn says(v: &SheetsView, sheet: usize) -> Vec<String> {
    let links = v.sheets()[sheet].origin.get().map_or(Vec::new(), |r| Place::Link.all(r));
    let mut out: Vec<String> = links.into_iter().map(|l| format!("{} {}", l.attr("ref").unwrap(), l.attr(TARGET).unwrap())).collect();
    out.extend(v.comments(sheet).iter().map(|c| {
        let replies: Vec<&str> = c.replies.iter().map(|r| r.text.as_str()).collect();
        format!("{} {} {}", CellRef::new(c.row, c.col), c.first.text, replies.join("|"))
    }));
    out.iter_mut().for_each(|s| *s = s.trim().to_string());
    out.sort();
    out
}

#[test]
fn copied_cells_take_their_links_and_comments() {
    let mut v = sheet();
    copy(&mut v, "A1:A2", "C3");
    let all = [&format!("A1 {LINK}"), "A1 Why? So.", "A2 A note", &format!("C3 {LINK}"), "C3 Why? So.", "C4 A note"];
    let mut all = all.map(String::from).to_vec();
    all.sort();
    assert_eq!(says(&v, 0), all);
    assert_eq!(v.link_at(0, at("C3")).unwrap().tip.as_deref(), Some("Tip"));
    // Each is a comment of its own.
    let ids: HashSet<String> = v.comments(0).into_iter().flat_map(|c| std::iter::once(c.first).chain(c.replies)).map(|p| p.id).collect();
    assert_eq!(ids.len(), 6);
    let back = SheetsView::open(&v.save().unwrap(), "Book.xlsx").unwrap();
    assert_eq!(says(&back, 0), all);
    assert_eq!(back.comments(0), v.comments(0));
    assert!(v.undo());
    assert_eq!((says(&v, 0).len(), v.cell_info(0, at("C3")).input), (3, String::new()));
    assert!(v.redo());
    assert_eq!(says(&v, 0), all);
}

#[test]
fn a_paste_takes_the_place_of_what_was_there() {
    let mut v = sheet();
    // Only the values leave the link and the comment.
    let (text, cells) = v.copy(0, range("B1"), None);
    v.paste_as(0, range("A1"), &text, cells, PasteKind::Values);
    assert_eq!(says(&v, 0).len(), 3);
    v.paste_as(0, range("A1"), "text from elsewhere", None, PasteKind::All);
    v.paste_as(0, range("A1"), "https://b.example", None, PasteKind::Values);
    assert_eq!(says(&v, 0).iter().filter(|s| s.contains(LINK)).count(), 1);
    copy(&mut v, "B1", "A1");
    assert_eq!(says(&v, 0), ["A2 A note"]);
    assert!(v.undo());
    // So do cut cells.
    let (text, cells) = v.copy(0, range("B1"), Some("cut"));
    v.cut(0, range("B1"), "cut".into());
    v.paste(0, range("A1"), &text, cells);
    assert_eq!(says(&v, 0), ["A2 A note"]);
}

#[test]
fn one_cell_fills_many_and_a_block_repeats() {
    let mut v = sheet();
    copy(&mut v, "A1", "D1:E2");
    assert_eq!(says(&v, 0).iter().filter(|s| s.contains("Why?")).count(), 5);
    assert!(says(&v, 0).contains(&format!("D1:E2 {LINK}")));
    let mut v = sheet();
    copy(&mut v, "A1:A2", "D1:D4");
    let new: Vec<String> = says(&v, 0).into_iter().filter(|s| s.starts_with('D')).collect();
    assert_eq!(new, ["D1 Why? So.", &format!("D1 {LINK}"), "D2 A note", "D3 Why? So.", &format!("D3 {LINK}"), "D4 A note"]);
    // Part of a link on several cells.
    v.set_link(0, range("F1:F5"), Some("https://b.example")).unwrap();
    copy(&mut v, "F4:F8", "H1");
    assert!(says(&v, 0).contains(&"H1:H2 https://b.example".to_string()));
}

#[test]
fn rows_a_filter_hides_leave_theirs() {
    let mut v = SheetsView::blank(Kind::Sheets);
    for (r, text) in ["Head", "x", "y", "x", "x"].iter().enumerate() {
        v.set_input(0, CellRef::new(r as u32, 0), text);
    }
    v.set_link(0, range("A2:A5"), Some("https://a.example")).unwrap();
    comment(&mut v, "A3", true, "{1}", "hidden");
    comment(&mut v, "A4", true, "{2}", "shown");
    v.toggle_filter(0, range("A1:A5")).unwrap();
    v.set_filter(0, at("A1"), &["y".into()], None).unwrap();
    copy(&mut v, "A1:A5", "C10");
    let new: Vec<String> = says(&v, 0).into_iter().filter(|s| s.starts_with('C')).collect();
    assert_eq!(new, ["C11:C13 https://a.example", "C12 shown"]);
    // The last row is hidden, so the one below where the others go isn't part of it.
    comment(&mut v, "E11", true, "{3}", "below");
    copy(&mut v, "A2:A3", "E10");
    assert!(says(&v, 0).contains(&"E11 below".to_string()));
    assert!(v.copy(0, range("A3"), None).1.is_none());
    // Clearing leaves the hidden row's link, and every comment.
    v.clear_visible(0, range("A2:A5"));
    assert!(says(&v, 0).contains(&"A3 https://a.example".to_string()) && says(&v, 0).contains(&"A4 shown".to_string()));
    assert!(v.link_at(0, at("A2")).is_none());
}

#[test]
fn cells_take_them_to_another_workbook() {
    let (mut from, mut to) = (sheet(), SheetsView::blank(Kind::Sheets));
    let (text, cells) = from.copy(0, range("A1:A2"), Some("cut"));
    // As it goes through the clipboard.
    let cells = cells.map(|c| serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap());
    from.cut(0, range("A1:A2"), "cut".into());
    // A CSV file has no place for them.
    let mut csv = SheetsView::open(b"a,b", "a.csv").unwrap();
    let again = from.copy(0, range("A1:A2"), Some("cut")).1;
    assert_eq!(csv.paste_as(0, range("A1"), &text, again, PasteKind::All), None);
    let went = to.paste_as(0, range("B2"), &text, cells, PasteKind::All);
    from.cut_went(&went.unwrap());
    assert_eq!(says(&from, 0), Vec::<String>::new());
    let there = [format!("B2 {LINK}"), "B2 Why? So.".into(), "B3 A note".into()];
    let back = SheetsView::open(&to.save().unwrap(), "Book.xlsx").unwrap();
    let mut there = there.to_vec();
    there.sort();
    assert_eq!((says(&to, 0), says(&back, 0)), (there.clone(), there));
    assert_eq!(back.comments(0)[0].replies[0].author, "Ben");
}

#[test]
fn pasted_ones_are_shared() {
    let bytes = sheet().save().unwrap();
    for first in [0, 1] {
        let open = || SheetsView::open(&bytes, "Book.xlsx").unwrap();
        let mut room = TestRoom::from_views((0..2).map(|_| open()).collect());
        // The same at once is one, and a link and a comment put there meanwhile aren't lost.
        copy(&mut room.views[0], "A1", "C1");
        copy(&mut room.views[1], "A1", "C1");
        copy(&mut room.views[0], "A1", "D1:D3");
        room.views[1].set_link(0, range("D2"), Some("https://mine.example")).unwrap();
        room.send(first);
        room.send(1 - first);
        room.sync();
        let (a, b) = (says(&room.views[0], 0), says(&room.views[1], 0));
        assert_eq!(a, b);
        assert_eq!(a.iter().filter(|s| s.starts_with("C1")).count(), 2, "{a:?}");
        assert_eq!(room.views[0].link_els(0).filter(|(r, _)| r.contains(at("D2"))).count(), 1, "{a:?}");
        let reopened = SheetsView::open(&room.views[0].save().unwrap(), "Book.xlsx").unwrap();
        assert_eq!(says(&reopened, 0), a);
    }
}

/// Each rule of a sheet with where it's on, and its formulas.
fn rules(v: &SheetsView, sheet: usize) -> Vec<String> {
    let Some(root) = v.sheets()[sheet].origin.get() else { return Vec::new() };
    fn formulas(e: &Element, out: &mut Vec<String>) {
        if matches!(e.local.as_str(), "formula" | "formula1" | "f") && e.elements().next().is_none() {
            out.push(e.text());
        }
        e.elements().for_each(|e| formulas(e, out));
    }
    let one = |place: Place, e: &Element| {
        let mut said: Vec<String> = place.area(e).iter().map(Range::to_string).collect();
        formulas(e, &mut said);
        format!("{place:?} {}", said.join(" "))
    };
    let mut out: Vec<String> =
        PLACES.iter().filter(|p| is_rule(**p)).flat_map(|p| p.all(root).into_iter().map(|e| one(*p, e)).collect::<Vec<_>>()).collect();
    out.sort();
    out
}

/// `A1:A4` turns red above the cell beside it, takes only numbers above that, and has a data bar kept in both lists.
fn with_rules() -> SheetsView {
    let mut v = SheetsView::blank(Kind::Sheets);
    for r in 0..4 {
        v.set_input(0, CellRef::new(r, 0), &format!("{}", r + 1));
    }
    let bar = r#"<conditionalFormatting sqref="A1:A4"><cfRule type="expression" dxfId="0" priority="1"><formula>A1&gt;B1</formula></cfRule></conditionalFormatting><conditionalFormatting sqref="A1:A4"><cfRule type="dataBar" priority="2"><dataBar><cfvo type="min"/><cfvo type="max"/><color rgb="FF638EC6"/></dataBar><extLst><ext xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main" uri="{B025F937-C7B1-47D3-B67F-A62EFF666E3E}"><x14:id>{11111111-0000-4000-8000-000000000000}</x14:id></ext></extLst></cfRule></conditionalFormatting><dataValidations count="1"><dataValidation type="custom" showErrorMessage="1" sqref="A1:A4"><formula1>A1&gt;$B$1</formula1></dataValidation></dataValidations>"#;
    let ext = r#"<extLst><ext uri="{78C0D931-6437-407d-A8EE-F0AAD7539E65}" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"><x14:conditionalFormattings><x14:conditionalFormatting xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main"><x14:cfRule type="dataBar" id="{11111111-0000-4000-8000-000000000000}"><x14:dataBar gradient="0"><x14:cfvo type="autoMin"/><x14:cfvo type="autoMax"/></x14:dataBar></x14:cfRule><xm:sqref>A1:A4</xm:sqref></x14:conditionalFormatting></x14:conditionalFormattings></ext></extLst>"#;
    let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let part = "xl/worksheets/sheet1.xml";
    let xml = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
    let (head, rest) = xml.split_once("</sheetData>").unwrap();
    pkg.replace(part, format!("{head}</sheetData>{bar}{}", rest.replace("</worksheet>", &format!("{ext}</worksheet>"))).into_bytes())
        .unwrap();
    let styles = String::from_utf8(pkg.part("xl/styles.xml").unwrap().to_vec()).unwrap();
    let red =
        r#"<dxfs count="1"><dxf><font><color rgb="FFFF0000"/></font><numFmt numFmtId="170" formatCode="0.0&quot;kg&quot;"/></dxf></dxfs>"#;
    let styles = match styles.contains("<dxfs") {
        true => styles.replace(r#"<dxfs count="0"/>"#, red),
        false => styles.replace("</cellStyles>", &format!("</cellStyles>{red}")),
    };
    pkg.replace("xl/styles.xml", styles.into_bytes()).unwrap();
    SheetsView::open(&pkg.to_bytes().unwrap(), "Book.xlsx").unwrap()
}

#[test]
fn copied_cells_take_their_rules() {
    let mut v = with_rules();
    let was = ["ExtFormat A1:A4", "Format A1:A4", "Format A1:A4 A1>B1", "Validation A1:A4 A1>$B$1"];
    assert_eq!(rules(&v, 0), was);
    // The same rule on more cells is still one.
    copy(&mut v, "A1:A2", "A5");
    assert_eq!(rules(&v, 0), was.map(|r| r.replace("A1:A4", "A1:A6")));
    copy(&mut v, "A1:A2", "D1:D4");
    assert_eq!(rules(&v, 0)[2..], ["Format A1:A6 D1:D4 A1>B1", "Validation A1:A6 D1:D4 A1>$B$1"]);
    let back = SheetsView::open(&v.save().unwrap(), "Book.xlsx").unwrap();
    assert_eq!(rules(&back, 0), rules(&v, 0));
    // Cells without any take them off.
    copy(&mut v, "H1", "A1");
    assert_eq!(rules(&v, 0)[2..], ["Format A2:A6 D1:D4 A2>B2", "Validation A2:A6 D1:D4 A2>$B$1"]);
    assert!(v.undo() && v.undo() && v.undo());
    assert_eq!(rules(&v, 0), was);
    // On another sheet, and in another workbook, with their format.
    v.add_sheet();
    let (text, cells) = v.copy(0, range("A2"), None);
    v.paste(1, range("C3:C4"), &text, cells);
    let there = ["ExtFormat C3:C4", "Format C3:C4", "Format C3:C4 C3>D3", "Validation C3:C4 C3>$B$1"];
    assert_eq!(rules(&v, 1), there);
    let mut other = SheetsView::blank(Kind::Sheets);
    let (text, cells) = v.copy(0, range("A2"), None);
    let cells = cells.map(|c| serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap());
    other.paste(0, range("C3:C4"), &text, cells);
    let other = SheetsView::open(&other.save().unwrap(), "Other.xlsx").unwrap();
    assert_eq!(rules(&other, 0), there);
    let xml = |v: &SheetsView, sheet: usize| v.sheets()[sheet].origin.get().unwrap().to_xml_string();
    let id = |xml: &str| xml.split("<x14:id>").nth(1).unwrap()[..38].to_string();
    let new = id(&xml(&other, 0));
    assert!(new != "{11111111-0000-4000-8000-000000000000}" && xml(&other, 0).matches(&new).count() == 2, "{}", xml(&other, 0));
    let look =
        Place::Format.all(other.sheets()[0].origin.get().unwrap())[0].elements().next().unwrap().attr("dxfId").unwrap().parse().unwrap();
    assert_eq!(crate::excel(&other.doc).unwrap().styles.dxf(look).unwrap().number_format.as_deref(), Some("0.0\"kg\""));
}

#[test]
fn copied_rules_keep_their_order_and_have_ids_of_their_own() {
    let mut v = with_rules();
    // In one group with the first, but after the data bar.
    let xml = v.sheets()[0].origin.get().unwrap().to_xml_string();
    let third = r#"</formula></cfRule><cfRule type="duplicateValues" dxfId="0" priority="3"/></conditionalFormatting>"#;
    let xml = xml.replacen("</formula></cfRule></conditionalFormatting>", third, 1);
    v.sheets_mut()[0].origin = office_core::model::Origin::new(parse_element(&xml).unwrap());
    v.add_sheet();
    let paste = |v: &mut SheetsView, from: &str| {
        let (text, cells) = v.copy(0, range(from), None);
        v.paste(1, range("C1"), &text, cells);
    };
    paste(&mut v, "A1:A2");
    let all = |v: &SheetsView, place: Place| -> Vec<Element> {
        place.all(v.sheets()[1].origin.get().unwrap()).iter().flat_map(|e| e.elements().cloned()).filter(|r| r.local == "cfRule").collect()
    };
    let mut ranks: Vec<(u32, String)> = all(&v, Place::Format)
        .iter()
        .map(|r| (r.attr("priority").unwrap().parse().unwrap(), r.attr("type").unwrap().to_string()))
        .collect();
    ranks.sort_unstable();
    assert_eq!(ranks, [(1, "expression".into()), (2, "dataBar".into()), (3, "duplicateValues".into())]);
    // The first copy is left on the cell below.
    paste(&mut v, "A1");
    let ids: Vec<String> = all(&v, Place::ExtFormat).iter().map(|r| r.attr("id").unwrap().to_string()).collect();
    assert!(ids.len() == 2 && ids[0] != ids[1], "{ids:?}");
}

#[test]
fn two_people_put_one_rule_on_more_cells() {
    let bytes = with_rules().save().unwrap();
    for first in [0, 1] {
        let mut room = TestRoom::from_views((0..2).map(|_| SheetsView::open(&bytes, "Book.xlsx").unwrap()).collect());
        copy(&mut room.views[0], "A1", "C1");
        copy(&mut room.views[1], "A1", "E1:E2");
        room.send(first);
        room.send(1 - first);
        room.sync();
        let all = |on: &str| {
            [format!("ExtFormat {on}"), format!("Format {on}"), format!("Format {on} A1>B1"), format!("Validation {on} A1>$B$1")].to_vec()
        };
        for v in &room.views {
            assert_eq!(rules(v, 0), all("A1:A4 C1 E1:E2"), "{first} first");
        }
        // Each takes back only their own.
        assert!(room.views[0].undo());
        room.sync();
        for v in &room.views {
            assert_eq!(rules(v, 0), all("A1:A4 E1:E2"), "{first} first");
        }
    }
}

#[test]
fn rules_two_people_copy_to_one_cell_have_ids_of_their_own() {
    let mut v = with_rules();
    // Filled cells would conflict, and only one paste would count.
    v.clear(0, range("A1:A4"));
    v.add_sheet();
    let bytes = v.save().unwrap();
    let mut room = TestRoom::from_views((0..2).map(|_| SheetsView::open(&bytes, "Book.xlsx").unwrap()).collect());
    for (v, from) in room.views.iter_mut().zip(["A1", "A1:A2"]) {
        let (text, cells) = v.copy(0, range(from), None);
        v.paste(1, range("C1"), &text, cells);
    }
    room.send(0);
    room.send(1);
    room.sync();
    let root = room.views[0].sheets()[1].origin.get().unwrap();
    let ids: Vec<&str> = Place::ExtFormat.all(root).iter().flat_map(|e| e.elements()).filter_map(|r| r.attr("id")).collect();
    assert!(ids.len() == 2 && ids[0] != ids[1], "{ids:?}");
}

fn merges(v: &SheetsView, sheet: usize) -> Vec<String> {
    let mut all = v.sheets()[sheet].merges.clone();
    all.sort_by_key(|m| (m.start.row, m.start.col));
    all.iter().map(Range::to_string).collect()
}

fn cut_paste(v: &mut SheetsView, from: &str, sheet: usize, to: &str) {
    let (text, cells) = v.copy(0, range(from), Some("cut"));
    v.cut(0, range(from), "cut".into());
    v.paste(sheet, range(to), &text, cells);
}

#[test]
fn merged_cells_go_along() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_input(0, at("A1"), "Title");
    v.set_input(0, at("A2"), "x");
    v.toggle_merge(0, range("A1:B1"));
    // A click on merged cells picks only the first.
    copy(&mut v, "A1", "D1");
    assert_eq!((merges(&v, 0), v.cell_info(0, at("D1")).input), (vec!["A1:B1".into(), "D1:E1".into()], "Title".into()));
    copy(&mut v, "A1:B2", "D4:E7");
    assert_eq!(merges(&v, 0), ["A1:B1", "D1:E1", "D4:E4", "D6:E6"]);
    assert!(v.undo());
    // Cells that aren't take them apart, and only values leave them.
    let (text, cells) = v.copy(0, range("A2"), None);
    v.paste_as(0, range("D1"), &text, cells, PasteKind::Values);
    assert_eq!(merges(&v, 0), ["A1:B1", "D1:E1"]);
    copy(&mut v, "A2", "D1");
    assert_eq!((merges(&v, 0), v.cell_info(0, at("E1")).input), (vec!["A1:B1".into()], "x".into()));
    // Cut ones move, with their format, also to another sheet.
    let red = super::super::FormatPatch { fill: Some("FF0000".into()), ..Default::default() };
    v.format(0, range("A1:B1"), &red);
    let fill = |v: &SheetsView, sheet: usize, cell: &str| v.cell_info(sheet, at(cell)).fill;
    cut_paste(&mut v, "A1", 0, "B2");
    assert_eq!((merges(&v, 0), fill(&v, 0, "A1"), fill(&v, 0, "B2").is_some()), (vec!["B2:C2".into()], None, true));
    assert!(v.undo() && v.undo());
    assert!(merges(&v, 0) == ["A1:B1"] && fill(&v, 0, "A1").is_some() && v.cell_info(0, at("A1")).input == "Title");
    v.add_sheet();
    cut_paste(&mut v, "A1", 1, "C3");
    assert_eq!((merges(&v, 0), merges(&v, 1)), (vec![], vec!["C3:D3".to_string()]));
    let back = SheetsView::open(&v.save().unwrap(), "Book.xlsx").unwrap();
    assert_eq!(merges(&back, 1), ["C3:D3"]);
    // And to another workbook.
    let mut other = SheetsView::blank(Kind::Sheets);
    let (text, cells) = v.copy(1, range("C3"), Some("cut"));
    v.cut(1, range("C3"), "cut".into());
    let went = other.paste_as(0, range("A1"), &text, cells, PasteKind::All);
    v.cut_went(&went.unwrap());
    assert_eq!(
        (merges(&v, 1), merges(&other, 0), fill(&v, 1, "C3"), fill(&other, 0, "A1").is_some()),
        (vec![], vec!["A1:B1".into()], None, true)
    );
}

#[test]
fn two_people_merge_different_cells() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_input(0, at("A1"), "Title");
    v.toggle_merge(0, range("A1:B1"));
    let bytes = v.save().unwrap();
    for first in [0, 1] {
        let mut room = TestRoom::from_views((0..2).map(|_| SheetsView::open(&bytes, "Book.xlsx").unwrap()).collect());
        copy(&mut room.views[0], "A1", "D1");
        room.views[1].toggle_merge(0, range("A5:B5"));
        room.send(first);
        room.send(1 - first);
        room.sync();
        for v in &room.views {
            assert_eq!(
                (merges(v, 0), v.collab_lost().as_array().unwrap().len()),
                (vec!["A1:B1".into(), "D1:E1".into(), "A5:B5".into()], 0)
            );
        }
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(
            (merges(&room.views[0], 0), merges(&room.views[1], 0)),
            (vec!["A1:B1".into(), "A5:B5".into()], vec!["A1:B1".into(), "A5:B5".into()])
        );
        // On the same cells, the first counts and the other is told.
        room.views[0].toggle_merge(0, range("G1:H1"));
        room.views[1].toggle_merge(0, range("H1:I1"));
        room.send(first);
        room.send(1 - first);
        room.sync();
        assert_eq!(merges(&room.views[0], 0), merges(&room.views[1], 0));
        assert_eq!(room.views[1 - first].collab_lost().as_array().unwrap().len(), 1);
    }
}

/// Sparklines in `D1:D2`, of the cells before them, in one group.
fn with_sparklines() -> SheetsView {
    let mut v = SheetsView::blank(Kind::Sheets);
    for (r, c) in (0..2).flat_map(|r| (0..3).map(move |c| (r, c))) {
        v.set_input(0, CellRef::new(r, c), &format!("{}", r + c));
    }
    v.add_sheet();
    let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let part = "xl/worksheets/sheet1.xml";
    let ext = r#"<extLst><ext uri="{05C60535-1F16-4fd2-B633-F4F36F0B64E0}" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"><x14:sparklineGroups xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main"><x14:sparklineGroup type="column" displayEmptyCellsAs="gap"><x14:colorSeries rgb="FF376092"/><x14:sparklines><x14:sparkline><xm:f>Sheet1!A1:C1</xm:f><xm:sqref>D1</xm:sqref></x14:sparkline><x14:sparkline><xm:f>Sheet1!A2:C2</xm:f><xm:sqref>D2</xm:sqref></x14:sparkline></x14:sparklines></x14:sparklineGroup></x14:sparklineGroups></ext></extLst>"#;
    let xml = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
    pkg.replace(part, xml.replace("</worksheet>", &format!("{ext}</worksheet>")).into_bytes()).unwrap();
    SheetsView::open(&pkg.to_bytes().unwrap(), "Book.xlsx").unwrap()
}

/// Each group's sparklines: `D1=Sheet1!A1:C1 D2=…`.
fn sparks(v: &SheetsView, sheet: usize) -> Vec<String> {
    let Some(root) = v.sheets()[sheet].origin.get() else { return Vec::new() };
    let one = |s: &Element| {
        let text = |name: &str| s.elements().find(|e| e.local == *name).unwrap().text();
        format!("{}={}", text("sqref"), text("f"))
    };
    let group = |g: &Element| g.elements().flat_map(Element::elements).map(one).collect::<Vec<_>>().join(" ");
    let mut all: Vec<String> = Place::Spark.all(root).into_iter().map(group).collect();
    all.sort();
    all
}

#[test]
fn sparklines_go_along() {
    let mut v = with_sparklines();
    let was = ["D1=Sheet1!A1:C1 D2=Sheet1!A2:C2"];
    assert_eq!(sparks(&v, 0), was);
    copy(&mut v, "A1:D1", "A4:D5");
    assert_eq!(sparks(&v, 0), [was[0], "D4=Sheet1!A4:C4 D5=Sheet1!A5:C5"]);
    let back = SheetsView::open(&v.save().unwrap(), "Book.xlsx").unwrap();
    assert_eq!(sparks(&back, 0), sparks(&v, 0));
    // One replaces another, and a cell without one takes it off.
    copy(&mut v, "D1", "D5");
    assert_eq!(sparks(&v, 0), [was[0], "D4=Sheet1!A4:C4", "D5=Sheet1!A5:C5"]);
    copy(&mut v, "H1", "D5");
    assert_eq!(sparks(&v, 0), [was[0], "D4=Sheet1!A4:C4"]);
    assert!(v.undo() && v.undo() && v.undo());
    assert_eq!(sparks(&v, 0), was);
    // On another sheet it shows that sheet's cells. A cut one goes on showing the ones it did.
    let (text, cells) = v.copy(0, range("A2:D2"), None);
    v.paste(1, range("B3"), &text, cells);
    assert_eq!(sparks(&v, 1), ["E3=Sheet2!B3:D3"]);
    cut_paste(&mut v, "D2", 1, "A9");
    assert_eq!((sparks(&v, 0), sparks(&v, 1)), (vec!["D1=Sheet1!A1:C1".into()], vec!["A9=Sheet1!A2:C2".into(), "E3=Sheet2!B3:D3".into()]));
    assert!(v.undo() && v.undo());
    // Cells cut from under one are followed.
    cut_paste(&mut v, "A1:C1", 0, "F7");
    assert_eq!(sparks(&v, 0), ["D1=Sheet1!F7:H7 D2=Sheet1!A2:C2"]);
}

#[test]
fn sparklines_are_shared() {
    let bytes = with_sparklines().save().unwrap();
    for first in [0, 1] {
        let mut room = TestRoom::from_views((0..2).map(|_| SheetsView::open(&bytes, "Book.xlsx").unwrap()).collect());
        // Each takes one of a group.
        copy(&mut room.views[0], "H1", "D1");
        copy(&mut room.views[1], "D1", "F2");
        copy(&mut room.views[1], "H1", "D2");
        room.send(first);
        room.send(1 - first);
        room.sync();
        assert_eq!(sparks(&room.views[0], 0), ["F2=Sheet1!C2:E2"], "{first} first");
        assert_eq!(sparks(&room.views[1], 0), ["F2=Sheet1!C2:E2"], "{first} first");
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(sparks(&room.views[0], 0), sparks(&room.views[1], 0));
        assert!(sparks(&room.views[0], 0).iter().any(|s| s.starts_with("D1=")), "the one it took out is back");
    }
}

#[test]
fn links_to_files_name_the_same_ones_from_another_folder() {
    let to = |target: &str, from: &str, to: Option<&str>| super::super::links::from_folder(target, from, to);
    let said = |s: &str| Some(s.to_string());
    assert_eq!(to("plans/My%20plan.md", "/work/a", Some("/work/b")), said("../a/plans/My%20plan.md"));
    assert_eq!(to("../x.xlsx", "/work/a", Some("/work")), said("x.xlsx"));
    assert_eq!(to("x.xlsx", "/work/a b", None), said("file:///work/a%20b/x.xlsx"));
    assert_eq!(to("..\\x.xlsx", "C:\\Work\\A", Some("c:\\work\\B")), said("../x.xlsx"));
    assert_eq!(to("x.xlsx", "C:\\Work", Some("D:\\Work")), said("file:///C:/Work/x.xlsx"));
    for from in ["\\\\server\\share", "remote:box/work"] {
        assert_eq!(to("x.xlsx", from, Some("/work")), None);
    }
    let mut v = SheetsView::blank(Kind::Sheets);
    v.folder = Some("/work/a".into());
    for (cell, address) in [("A1", "x.xlsx#Sheet2!B1"), ("A2", LINK), ("A3", "file:///other/y.xlsx")] {
        v.set_link(0, range(cell), Some(address)).unwrap();
    }
    let mut other = SheetsView::blank(Kind::Sheets);
    other.folder = Some("/work/b".into());
    let (text, cells) = v.copy(0, range("A1:A3"), None);
    other.paste(0, range("A1"), &text, cells);
    let links = |v: &SheetsView, cells: [&str; 3]| cells.map(|c| v.link_at(0, at(c)).unwrap().address);
    assert_eq!(links(&other, ["A1", "A2", "A3"]), ["../a/x.xlsx#Sheet2!B1", LINK, "file:///other/y.xlsx"]);
    copy(&mut v, "A1:A3", "B1");
    assert_eq!(links(&v, ["B1", "B2", "B3"]), links(&v, ["A1", "A2", "A3"]));
}

const PNG: &[u8] = b"\x89PNG\r\n\x1a\nnot much of a picture";

/// A note on `B2` with a picture in its box.
fn with_picture() -> SheetsView {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.set_input(0, at("B2"), "x");
    comment(&mut v, "B2", true, "{1}", "Look");
    v.add_sheet();
    let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let part = "xl/drawings/vmlDrawing1.vml";
    pkg.put("xl/media/image1.png", PNG.to_vec(), "image/png");
    let id = pkg.relate(part, office_core::opc::rels::kind::IMAGE, "xl/media/image1.png").unwrap();
    let xml = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
    let fill = format!(r##"<v:fill color2="#ffffe1" o:relid="{id}" o:title="pic" type="frame"/>"##);
    let now = xml.replace(r##"<v:fill color2="#ffffe1"/>"##, &fill);
    assert_ne!(now, xml);
    pkg.replace(part, now.into_bytes()).unwrap();
    SheetsView::open(&pkg.to_bytes().unwrap(), "Book.xlsx").unwrap()
}

/// The pictures of a saved sheet's notes.
fn pictures(bytes: &[u8], sheet: &str) -> Vec<Vec<u8>> {
    let pkg = office_core::opc::Package::read(bytes).unwrap();
    let (_, drawing) = pkg.related(sheet, office_core::opc::rels::kind::VML_DRAWING).unwrap().remove(0);
    let xml = String::from_utf8(pkg.part(&drawing).unwrap().to_vec()).unwrap();
    let images = pkg.related(&drawing, office_core::opc::rels::kind::IMAGE).unwrap();
    let ids = xml.split("o:relid=\"").skip(1).map(|s| s.split('"').next().unwrap());
    ids.map(|id| pkg.part(&images.iter().find(|i| i.0.id == id).unwrap().1).unwrap().to_vec()).collect()
}

#[test]
fn copied_notes_keep_their_pictures() {
    let mut v = with_picture();
    let origin = v.sheets()[0].origin.get().unwrap().to_xml_string();
    // It prints behind the text of one that shows.
    let on = v.comments(0)[0].first.id.clone();
    v.comment(0, &CommentOp::Show { on, shown: true }).unwrap();
    let printed = serde_json::to_string(&v.shown_notes(&mut office_engine::measure::FixedMeasurer::default(), 0)).unwrap();
    assert!(printed.find("xl/media/image1.png").unwrap() < printed.find("Look").unwrap(), "{printed}");
    assert!(v.undo());
    let bytes = v.save().unwrap();
    assert_eq!(SheetsView::open(&bytes, "Book.xlsx").unwrap().sheets()[0].origin.get().unwrap().to_xml_string(), origin);
    let (text, cells) = v.copy(0, range("B2"), None);
    let sent = serde_json::to_string(&cells.unwrap()).unwrap();
    let cells = || Some(serde_json::from_str(&sent).unwrap());
    v.paste(1, range("C3"), &text, cells());
    v.paste(0, range("D4"), &text, cells());
    let bytes = v.save().unwrap();
    assert_eq!(pictures(&bytes, "xl/worksheets/sheet1.xml"), [PNG, PNG]);
    assert_eq!(pictures(&bytes, "xl/worksheets/sheet2.xml"), [PNG]);
    // In a workbook with another picture of that name, shared with someone.
    let mut other = SheetsView::blank(Kind::Sheets);
    let mut pkg = office_core::opc::Package::read(&other.save().unwrap()).unwrap();
    pkg.put("xl/media/image1.png", b"another".to_vec(), "image/png");
    let bytes = pkg.to_bytes().unwrap();
    let open = || SheetsView::open(&bytes, "Other.xlsx").unwrap();
    let mut room = TestRoom::from_views(vec![open(), open()]);
    room.views[0].paste(0, range("A1"), &text, cells());
    room.views[1].paste(0, range("A5"), &text, cells());
    room.sync();
    for v in &mut room.views {
        assert_eq!(pictures(&v.save().unwrap(), "xl/worksheets/sheet1.xml"), [PNG, PNG]);
    }
    // One taken back leaves the other's.
    assert!(room.views[0].undo());
    room.sync();
    for v in &mut room.views {
        assert_eq!(pictures(&v.save().unwrap(), "xl/worksheets/sheet1.xml"), [PNG]);
    }
    assert!(room.views[1].undo());
    let saved = room.views[1].save().unwrap();
    assert!(!office_core::opc::Package::read(&saved).unwrap().part_names().any(|n| n.starts_with(comments::NOTE_PICTURES)));
}

#[test]
fn a_damaged_clipboard_makes_no_broken_file() {
    let (mut v, mut to) = (with_sparklines(), with_picture());
    v.toggle_merge(0, range("B1:C1"));
    let (text, cells) = v.copy(0, range("B1:D2"), None);
    let sent = serde_json::to_string(&cells.unwrap()).unwrap();
    // A sparkline outside the copied cells, and merged cells that overlap, or are one.
    assert!(sent.contains(r#""merges":["B1:C1"]"#) && sent.contains("<xm:sqref>D2<"), "{sent}");
    let sent = sent.replace(r#""merges":["B1:C1"]"#, r#""merges":["B1:C1","B1:C1","B1:B2","D2:D2"]"#);
    let sent = sent.replace("<xm:sqref>D2<", "<xm:sqref>A1<");
    to.paste(0, range("F5"), &text, Some(serde_json::from_str(&sent).unwrap()));
    assert_eq!((merges(&to, 0), sparks(&to, 0)), (vec!["F5:G5".into()], vec!["H5=Sheet1!E5:G5".into()]));
    // A note's picture that's no picture.
    let (text, cells) = to.copy(0, range("B2"), None);
    let sent = serde_json::to_string(&cells.unwrap()).unwrap().replace("media:xl/media/image1.png", "media:xl/workbook.xml");
    to.paste(0, range("K9"), &text, Some(serde_json::from_str(&sent).unwrap()));
    assert_eq!(pictures(&to.save().unwrap(), "xl/worksheets/sheet1.xml"), [PNG]);
}

#[test]
fn a_deleted_notes_picture_isnt_saved() {
    let from = with_picture();
    let mut v = SheetsView::blank(Kind::Sheets);
    comment(&mut v, "A9", true, "{9}", "stays");
    let (text, cells) = from.copy(0, range("B2"), Some("cut"));
    v.paste(0, range("B2"), &text, cells);
    let mut v = SheetsView::open(&v.save().unwrap(), "Book.xlsx").unwrap();
    let has = |v: &mut SheetsView| {
        let pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
        let any = pkg.part_names().any(|n| n.starts_with(comments::NOTE_PICTURES));
        any
    };
    assert!(has(&mut v));
    let id = v.comments(0)[0].first.id.clone();
    v.comment(0, &CommentOp::Delete { on: id, post: None }).unwrap();
    assert!(!has(&mut v));
}
