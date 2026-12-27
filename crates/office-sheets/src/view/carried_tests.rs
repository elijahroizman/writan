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
