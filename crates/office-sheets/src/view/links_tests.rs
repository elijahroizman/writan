use office_core::opc::Package;
use office_engine::collab::TestRoom;

use super::super::sort::SortKey;
use super::*;

const SHEET: &str = "xl/worksheets/sheet1.xml";

/// Links as Excel saves them: a web page with a place in it, an email address, another file, and a place in
/// the workbook. The second sheet has one with the same id.
fn from_excel() -> Vec<u8> {
    let mut v = SheetsView::blank(Kind::Sheets);
    for (cell, text) in
        [("A1", "Site"), ("A2", "Mail"), ("A3", "File"), ("A4", "Place"), ("B1", "4"), ("B2", "3"), ("B3", "2"), ("B4", "1")]
    {
        v.set_input(0, at(cell), text);
    }
    v.add_sheet();
    v.set_input(1, at("A1"), "Other");
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let mut links = |sheet: &str, urls: &[&str], markup: &str| {
        for url in urls {
            pkg.relate_external(sheet, "hyperlink", url).unwrap();
        }
        let xml = String::from_utf8(pkg.part(sheet).unwrap().to_vec()).unwrap();
        let list = format!(r#"<hyperlinks xmlns:r="{}">{markup}</hyperlinks><pageMargins "#, ns::R);
        let xml = if xml.contains("<pageMargins ") {
            xml.replace("<pageMargins ", &list)
        } else {
            xml.replace("</worksheet>", &format!("{}</worksheet>", list.trim_end_matches("<pageMargins ")))
        };
        pkg.replace(sheet, xml.into_bytes()).unwrap();
    };
    links(
        SHEET,
        &["https://example.com/a?b=1&c=2", "mailto:ana@example.com?subject=Hi%20there", "Other%20file.xlsx"],
        r##"<hyperlink ref="A1" r:id="rId1" location="part" tooltip="The site"/><hyperlink ref="A2" r:id="rId2"/><hyperlink ref="A3" r:id="rId3" display="File"/><hyperlink ref="A4:A6" location="Sheet2!B2" display="Place"/>"##,
    );
    links("xl/worksheets/sheet2.xml", &["https://second.example"], r#"<hyperlink ref="A1" r:id="rId1"/>"#);
    pkg.to_bytes().unwrap()
}

fn at(cell: &str) -> CellRef {
    CellRef::parse(cell).unwrap()
}

fn open(bytes: &[u8]) -> SheetsView {
    SheetsView::open(bytes, "Book.xlsx").unwrap()
}

/// `A1 https://…` for each link of a sheet.
fn says(v: &SheetsView, sheet: usize) -> Vec<String> {
    let mut all: Vec<_> = v.link_els(sheet).map(|(r, e)| (r.start, format!("{r} {}", address(e).unwrap()))).collect();
    all.sort();
    all.into_iter().map(|l| l.1).collect()
}

fn set(v: &mut SheetsView, range: &str, address: Option<&str>) {
    v.set_link(0, Range::parse(range).unwrap(), address, None).unwrap();
}

const ALL: [&str; 4] =
    ["A1 https://example.com/a?b=1&c=2#part", "A2 mailto:ana@example.com?subject=Hi%20there", "A3 Other%20file.xlsx", "A4:A6 #Sheet2!B2"];

#[test]
fn excels_links_are_read_and_kept() {
    let mut v = open(&from_excel());
    assert_eq!(says(&v, 0), ALL);
    let link = v.cell_info(0, at("A1")).link.unwrap();
    assert_eq!((link.tip.as_deref(), link.formula), (Some("The site"), false));
    assert_eq!(v.cell_info(0, at("A5")).link.unwrap().address, "#Sheet2!B2");
    assert!(v.cell_info(0, at("B1")).link.is_none());
    v.set_input(0, at("C9"), "more");
    let bytes = v.save().unwrap();
    let pkg = Package::read(&bytes).unwrap();
    let sheet = String::from_utf8(pkg.part(SHEET).unwrap().to_vec()).unwrap();
    assert!(
        sheet.contains(r#"<hyperlink ref="A1" r:id="rId1" location="part" tooltip="The site"/>"#) && !sheet.contains("target"),
        "{sheet}"
    );
    assert_eq!(pkg.rels(SHEET).unwrap().0.len(), 3);
    assert_eq!(says(&open(&bytes), 0), ALL);
}

#[test]
fn links_are_added_changed_and_removed() {
    let mut v = open(&from_excel());
    set(&mut v, "A2", Some("https://new.example/a b"));
    set(&mut v, "B2", Some("mailto:ben@example.com"));
    set(&mut v, "C1", Some("#Sheet2!A1"));
    set(&mut v, "A5", None);
    set(&mut v, "A1", None);
    let now = [
        "C1 #Sheet2!A1",
        "A2 https://new.example/a%20b",
        "B2 mailto:ben@example.com",
        "A3 Other%20file.xlsx",
        "A4 #Sheet2!B2",
        "A6 #Sheet2!B2",
    ];
    assert_eq!(says(&v, 0), now);
    // An empty cell gets the address as its text, and links look like links.
    let info = v.cell_info(0, at("C1"));
    assert_eq!((info.input.as_str(), info.underline, info.color.is_some()), ("Sheet2!A1", true, true));
    assert_eq!(v.cell_info(0, at("B2")).input, "3");
    let bytes = v.save().unwrap();
    assert_eq!(says(&open(&bytes), 0), now);
    let rels: Vec<_> = Package::read(&bytes).unwrap().rels(SHEET).unwrap().0.iter().map(|r| r.target.clone()).collect();
    assert_eq!(rels, ["Other%20file.xlsx", "https://new.example/a%20b", "mailto:ben@example.com"]);
    // Taking one off takes its look off.
    set(&mut v, "C1", None);
    let info = v.cell_info(0, at("C1"));
    assert!(!info.underline && info.input == "Sheet2!A1");
    for _ in 0..6 {
        assert!(v.undo());
    }
    assert_eq!(says(&v, 0), ALL);
    assert_eq!(v.cell_info(0, at("C1")).input, "");
    while v.redo() {}
    assert_eq!(says(&v, 0).len(), 5);
}

#[test]
fn links_follow_their_cells_to_another_sheet() {
    let mut v = open(&from_excel());
    let source = Range::parse("A1:A2").unwrap();
    let (text, clipboard) = v.copy(0, source, Some("cut"));
    v.cut(0, source, "cut".into());
    v.paste(1, Range::parse("A1").unwrap(), &text, clipboard);
    let there = ["A1 https://example.com/a?b=1&c=2#part", "A2 mailto:ana@example.com?subject=Hi%20there"];
    assert_eq!((says(&v, 0), says(&v, 1)), (vec![ALL[2].to_string(), ALL[3].into()], there.map(String::from).to_vec()));
    let back = open(&v.save().unwrap());
    assert_eq!((says(&back, 0), says(&back, 1)), (says(&v, 0), says(&v, 1)));
    assert!(v.undo());
    assert_eq!((says(&v, 0), says(&v, 1)), (ALL.map(String::from).to_vec(), vec!["A1 https://second.example".to_string()]));
    v.sort(0, Range::parse("A1:B3").unwrap(), &[SortKey { col: 1, desc: false }], Some(false)).unwrap();
    assert_eq!(says(&v, 0)[2], ALL[0].replace("A1 ", "A3 "));
}

#[test]
fn formulas_and_places_are_found() {
    let mut v = open(&from_excel());
    v.set_input(0, at("D1"), r#"=HYPERLINK("https://example.com/"&B1,"Go")"#);
    v.set_input(0, at("D2"), r##"=HYPERLINK("#Sheet2!A1")"##);
    v.set_input(0, at("D3"), "=1+1");
    v.set_input(0, at("E1"), r#"=HYPERLINK(E9,"Nowhere yet")"#);
    v.set_input(0, at("D4"), r#"=HYPERLINK("https://example.com/"&ROW(),"Go")"#);
    let link = |cell: &str| v.cell_info(0, at(cell)).link.map(|l| (l.address, l.formula));
    assert_eq!(link("D1"), Some(("https://example.com/4".into(), true)));
    assert_eq!(link("D2"), Some(("#Sheet2!A1".into(), true)));
    assert_eq!(link("D3"), None);
    assert_eq!(link("D4"), Some(("https://example.com/4".into(), true)));
    // Linking cells doesn't cover up a formula's link, wherever in them it is.
    assert!(v.set_link(0, Range::parse("C1:D2").unwrap(), Some("https://over.example"), None).unwrap_err().starts_with("D1’s"));
    assert!(v.set_link(0, Range::parse("E1").unwrap(), Some("https://over.example"), None).unwrap_err().starts_with("E1’s"));
    let mut table = open(&from_excel());
    for (cell, text) in [("F1", "Page"), ("F2", "one"), ("F3", "two"), ("G1", "Link")] {
        table.set_input(0, at(cell), text);
    }
    table.create_table(0, Range::parse("F1:G3").unwrap()).unwrap();
    table.set_input(0, at("G2"), r#"=HYPERLINK("https://example.com/"&[@Page],"Go")"#);
    table.set_input(0, at("G3"), r#"=HYPERLINK([@Page],"Go")"#);
    let link = |cell: &str| table.cell_info(0, at(cell)).link.unwrap().address;
    assert_eq!((link("G2"), link("G3")), ("https://example.com/one".into(), "two".into()));
    let place = |text: &str| v.find_place(0, text).map(|(s, r)| (s, r.to_string()));
    assert_eq!(place("Sheet2!$B$2"), Some((1, "B2".into())));
    assert_eq!(place("#'Sheet2'!A1:C3"), Some((1, "A1:C3".into())));
    assert_eq!(place("C4"), Some((0, "C4".into())));
    assert_eq!((place("Gone!A1"), place("not a place"), place("Nothing")), (None, None, None));
    v.rename_sheet(1, "New name");
    assert_eq!(says(&v, 0)[3], "A4:A6 #'New name'!B2");
}

#[test]
fn links_are_shared() {
    let bytes = from_excel();
    for first in [0, 1] {
        let mut room = TestRoom::from_views((0..2).map(|_| open(&bytes)).collect());
        // One each on the same cell: the first counts, and the other is told.
        set(&mut room.views[0], "C1", Some("https://hers.example"));
        set(&mut room.views[1], "C1", Some("https://mine.example"));
        room.send(first);
        room.send(1 - first);
        room.sync();
        assert_eq!(says(&room.views[0], 0), says(&room.views[1], 0));
        let on: Vec<_> = says(&room.views[0], 0).into_iter().filter(|l| l.starts_with('C')).collect();
        assert_eq!(on, [format!("C1 https://{}.example", ["hers", "mine"][first])]);
        assert_eq!(room.views[1 - first].collab_lost().as_array().unwrap().len(), 1, "{first} first");
        // Someone else's row doesn't stop a change to a link.
        set(&mut room.views[1], "A3", Some("https://changed.example"));
        room.views[0].shift_rows(0, 0, 1);
        room.send(0);
        room.sync();
        assert!(says(&room.views[0], 0).contains(&"A4 https://changed.example".to_string()), "{:?}", says(&room.views[0], 0));
    }
}

#[test]
fn two_people_changing_the_same_links() {
    let bytes = from_excel();
    let (hers, mine) = (Some("https://hers.example"), Some("https://mine.example"));
    // What each of them does, and how many are told their change is lost when each is first.
    type Change = (&'static str, Option<&'static str>);
    let cases: [(Change, Change, usize); 6] = [
        (("C1:C3", hers), ("C2", mine), 1),
        (("A1", hers), ("A1", None), 1),
        (("A4:A6", hers), ("A5", mine), 1),
        (("A4:A6", hers), ("A5", None), 1),
        (("A1", None), ("A1", None), 0),
        (("A5", None), ("A5", None), 0),
    ];
    for (one, other, lost) in cases {
        for first in [0, 1] {
            let mut room = TestRoom::from_views((0..2).map(|_| open(&bytes)).collect());
            let mut alone = open(&bytes);
            let changes = [one, other];
            set(&mut alone, changes[first].0, changes[first].1);
            for (view, (range, address)) in room.views.iter_mut().zip(changes) {
                set(view, range, address);
            }
            room.send(first);
            room.send(1 - first);
            room.sync();
            for v in &room.views {
                assert_eq!(says(v, 0), says(&alone, 0), "{one:?} {other:?}, {first} first");
                assert_eq!(v.cell_info(0, at("A1")).underline, alone.cell_info(0, at("A1")).underline);
            }
            let told: Vec<_> = room.views.iter().map(|v| v.collab_lost().as_array().unwrap().len()).collect();
            assert_eq!((told[first], told[1 - first]), (0, lost), "{one:?} {other:?}, {first} first");
        }
    }
}

#[test]
fn typed_addresses_become_links() {
    let mut v = open(&from_excel());
    let typed = |text: &str| typed_address(text);
    for (text, to) in [
        ("https://example.com/a", "https://example.com/a"),
        ("HTTP://Example.com", "HTTP://Example.com"),
        (" www.example.com ", "https://www.example.com"),
        ("ana.b+c@example.co.uk", "mailto:ana.b+c@example.co.uk"),
        ("mailto:ana@example.com", "mailto:ana@example.com"),
    ] {
        assert_eq!(typed(text).as_deref(), Some(to));
    }
    for text in [
        "see https://example.com",
        "example.com",
        "www.x",
        "https://",
        "a@b",
        "@user",
        "ana@example..com",
        "file:///a.xlsx",
        "\\\\s\\a",
        "1@2 3",
    ] {
        assert_eq!(typed(text), None, "{text}");
    }
    v.set_input(0, at("C1"), "www.example.com");
    v.link_typed(0, &[at("C1")]);
    let link = |v: &SheetsView, cell: &str| v.link_at(0, at(cell)).map(|l| l.address);
    assert_eq!(link(&v, "C1").as_deref(), Some("https://www.example.com"));
    // Undo takes the link and its look off, and leaves the text.
    assert!(v.undo());
    let info = v.cell_info(0, at("C1"));
    assert_eq!((link(&v, "C1"), info.input.as_str(), info.underline), (None, "www.example.com", false));
    // Text from elsewhere, over a cell whose link is on others too.
    v.paste(0, Range::parse("A4").unwrap(), "x\tana@example.com\nhttps://b.example\t=1", None);
    assert_eq!(
        ["A4", "A5", "A6", "B4"].map(|c| link(&v, c).unwrap()),
        ["#Sheet2!B2", "https://b.example", "#Sheet2!B2", "mailto:ana@example.com"]
    );
    assert!(v.undo());
    assert_eq!((link(&v, "A5").as_deref(), v.cell_info(0, at("A5")).input.as_str()), (Some("#Sheet2!B2"), "https://b.example"));
}

#[test]
fn hyperlinks_name_places_in_other_workbooks() {
    let mut v = open(&from_excel());
    for (says, to) in
        [("[Other.xlsx]Sheet1!A1", "Other.xlsx#Sheet1!A1"), ("'[C:\\Work\\Other.xlsx]My sheet'!B2", "C:\\Work\\Other.xlsx#'My sheet'!B2")]
    {
        v.set_input(0, at("D1"), &format!(r#"=HYPERLINK("{says}","Go")"#));
        assert_eq!(v.link_at(0, at("D1")).unwrap().address, to);
    }
}
