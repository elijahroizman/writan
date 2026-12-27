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
    // Nor has a cell inside merged ones, so they stay where they were.
    let mut merged = SheetsView::blank(Kind::Sheets);
    merged.toggle_merge(0, range("A1:A2"));
    let again = from.copy(0, range("A1:A2"), Some("cut")).1;
    assert_eq!(merged.paste_as(0, range("A1"), &text, again, PasteKind::All), None);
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
