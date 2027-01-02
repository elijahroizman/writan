use office_core::model::{CellRef, ChartKind, Kind, Range};
use office_engine::collab::{Stays, TestRoom};
use office_engine::measure::FixedMeasurer;
use office_engine::testing::each_case;

use serde_json::{json, Value};

use super::commands::FormatPatch;
use super::SheetsView;

fn at(s: &str) -> CellRef {
    CellRef::parse(s).unwrap()
}

fn range(s: &str) -> Range {
    Range::parse(s).unwrap()
}

fn open(v: &mut SheetsView) -> SheetsView {
    SheetsView::open(&v.save().unwrap(), "Book.xlsx").unwrap()
}

fn book() -> SheetsView {
    let mut v = SheetsView::blank(Kind::Sheets);
    for (c, t) in [("A1", "2"), ("B1", "a"), ("A2", "3"), ("A3", "=A1+A2"), ("C4", "x")] {
        v.set_input(0, at(c), t);
    }
    open(&mut v)
}

/// See `office_word`'s: opens the workbook to `n` copies, the first going on with its history.
fn share(mut v: SheetsView, n: usize) -> TestRoom<SheetsView> {
    let bytes = v.save().unwrap();
    let mut room = TestRoom::from_views((0..n).map(|_| SheetsView::open(&bytes, "Book.xlsx").unwrap()).collect());
    room.views[0].history_in(v.history_out());
    room
}

fn name(v: &mut SheetsView, name: &str, refers: &str) {
    let to = super::names::Name { name: name.into(), refers: refers.into(), sheet: None };
    _ = v.set_name(None, Some(to), 0);
}

/// Moves cells on the first sheet, as cutting and pasting does.
fn cut(v: &mut SheetsView, from: &str, to: &str) {
    v.cut(0, range(from), "move".into());
    let (text, clipboard) = v.copy(0, range(from), Some("move"));
    v.paste(0, range(to), &text, clipboard);
}

/// The names, and what tables there are: in the file too, with all that it relates its sheets to.
fn around(v: &SheetsView) -> Vec<String> {
    let names = crate::names(&v.doc).iter().map(|n| format!("{}={}", n.name, n.formula));
    names.chain((0..v.sheets().len()).flat_map(|i| v.tables(i)).map(|t| format!("{} {:?}", t.name, t.range))).collect()
}

/// Every sheet: its cells, with their formulas and bold, its merged cells, and how high and wide its first rows and
/// columns are.
fn looks(v: &SheetsView) -> Vec<String> {
    let sheet = |s: &office_core::model::Sheet| {
        let cells = s.rows.iter().flat_map(|r| r.cells.iter().map(move |c| (r.index, c)));
        let cell = |(row, c): (u32, &office_core::model::SheetCell)| {
            let bold = c.style.is_some_and(|i| crate::excel(&v.doc).is_some_and(|x| x.styles.format(i).font.bold));
            format!(
                "{}={}{}{}",
                CellRef::new(row, c.col),
                c.value.display(),
                c.formula.as_deref().map_or("", |f| f),
                if bold { "*" } else { "" }
            )
        };
        // (A cell with nothing in it that's formatted as usual is as good as none.)
        let cells: Vec<String> = cells.map(cell).filter(|c| !c.ends_with('=')).collect();
        format!("{} {} {cells:?} {:?} {} {}", s.name, s.hidden, s.merges, s.charts.len(), s.pictures.len())
    };
    v.sheets().iter().map(sheet).chain(around(v)).chain(chart_refs(v)).collect()
}

fn agree(room: &TestRoom<SheetsView>) -> Vec<String> {
    for v in &room.views[1..] {
        assert_eq!(looks(v), looks(&room.views[0]));
    }
    looks(&room.views[0])
}

fn undo_all(room: &mut TestRoom<SheetsView>, name: &str) -> usize {
    let mut n = 0;
    while room.views[0].undo() {
        assert_eq!(room.views[0].undo_stays(), Stays::Nothing, "{name}");
        room.sync();
        agree(room);
        n += 1;
    }
    assert_eq!(room.views[0].undo_stays(), Stays::Nothing, "{name}");
    n
}

fn bold(v: &mut SheetsView, sheet: usize, cells: &str) {
    v.format(sheet, range(cells), &FormatPatch { bold: Some(true), ..Default::default() });
}

type Edit = (&'static str, fn(&mut SheetsView));

const EDITS: &[Edit] = &[
    ("a number", |v| v.set_input(0, at("B2"), "7")),
    ("a text", |v| v.set_input(0, at("B1"), "hello")),
    ("a formula", |v| v.set_input(0, at("B2"), "=A1*2")),
    ("a date", |v| v.set_input(0, at("B2"), "2026-01-02")),
    ("bold", |v| bold(v, 0, "A1:B2")),
    ("bold, and typing in it", |v| {
        bold(v, 0, "A1:B2");
        v.set_input(0, at("A1"), "9");
    }),
    ("clearing", |v| v.clear(0, range("A1:B2"))),
    ("new rows", |v| v.shift_rows(0, 1, 2)),
    ("typing, and deleted rows", |v| {
        v.set_input(0, at("B2"), "7");
        v.shift_rows(0, 1, -1);
    }),
    ("deleted rows a formula read", |v| {
        v.shift_rows(0, 0, -2);
        v.set_input(0, at("B2"), "7");
    }),
    ("deleted columns", |v| v.shift_cols(0, 1, -1)),
    ("a column's width", |v| v.set_column_width(0, 1, Some(200.0))),
    ("widths, and deleted rows", |v| {
        v.set_column_width(0, 1, Some(200.0));
        v.shift_rows(0, 1, -1);
        v.set_column_width(0, 2, Some(90.0));
    }),
    ("a row's height", |v| v.set_row_height(0, 1, Some(50.0))),
    ("merged cells", |v| v.toggle_merge(0, range("A1:B2"))),
    ("a new sheet", |v| {
        v.add_sheet();
        v.set_input(1, at("A1"), "=Sheet1!A1");
    }),
    ("another name", |v| v.rename_sheet(0, "Data")),
    ("a sheet deleted", |v| {
        v.add_sheet();
        v.set_input(1, at("A1"), "5");
        bold(v, 1, "A1");
        v.delete_sheet(1);
    }),
    ("a file's sheet deleted", |v| {
        v.add_sheet();
        v.set_input(1, at("A1"), "5");
        v.delete_sheet(0);
    }),
    ("sheets moved", |v| {
        v.add_sheet();
        v.move_sheet(1, 0);
        v.set_input(0, at("A1"), "5");
        v.shift_rows(1, 1, -1);
    }),
    ("a table", |v| _ = v.create_table(0, range("A1:B3")).unwrap()),
    ("a table on a new sheet", |v| {
        v.add_sheet();
        v.set_input(1, at("A1"), "Name");
        v.create_table(1, range("A1:B3")).unwrap();
        v.set_input(1, at("A2"), "Ada");
    }),
    ("a chart, then a table", |v| {
        v.add_chart(0, range("A1:A2"), ChartKind::Column).unwrap();
        v.create_table(0, range("A1:B3")).unwrap();
    }),
    ("a table, then a chart", |v| {
        v.create_table(0, range("A1:B3")).unwrap();
        v.add_chart(0, range("A1:A2"), ChartKind::Column).unwrap();
        v.rename_table("Table1", "Sales").unwrap();
    }),
    ("a name", |v| name(v, "Rate", "=Sheet1!$A$2")),
    ("a sheet's own name", |v| {
        let to = super::names::Name { name: "Own".into(), refers: "=Sheet1!$A$2".into(), sheet: Some(0) };
        v.set_name(None, Some(to), 0).unwrap();
        name(v, "Rate", "=Sheet1!$A$2");
    }),
    ("names, and rows", |v| {
        name(v, "Rate", "=Sheet1!$A$2");
        v.shift_rows(0, 0, 1);
        name(v, "Other", "=Sheet1!$B$2");
    }),
    ("a chart whose cells were cut", |v| {
        v.add_chart(0, range("A1:A2"), ChartKind::Column).unwrap();
        cut(v, "A1:A2", "E1");
    }),
    ("a hidden sheet", |v| {
        v.add_sheet();
        v.hide_sheet(0, true);
    }),
];

#[test]
fn what_was_done_before_sharing_goes_back_and_again() {
    for (name, edit) in EDITS {
        let mut v = book();
        let was = looks(&v);
        edit(&mut v);
        let made = looks(&v);
        let mut room = share(v, 2);
        let n = undo_all(&mut room, name);
        assert!(n > 0, "{name}");
        assert_eq!(looks(&room.views[0]), was, "{name}");
        for _ in 0..n {
            assert!(room.views[0].redo(), "{name}");
            room.sync();
            agree(&room);
        }
        assert!(!room.views[0].redo());
        assert_eq!(looks(&room.views[1]), made, "{name}");
        undo_all(&mut room, name);
        assert_eq!(looks(&room.views[1]), was, "{name}");
        assert_eq!(looks(&open(&mut room.views[1])), was, "{name}");
        room.views.iter_mut().for_each(whole);
    }
}

#[test]
fn what_was_undone_before_sharing_can_be_redone() {
    for (name, edit) in EDITS {
        let mut v = book();
        edit(&mut v);
        let made = looks(&v);
        let mut n = 0;
        while v.undo() {
            n += 1;
        }
        let was = looks(&v);
        let mut room = share(v, 2);
        for _ in 0..n {
            assert!(room.views[0].redo(), "{name}");
            room.sync();
            agree(&room);
        }
        assert_eq!(looks(&room.views[1]), made, "{name}");
        undo_all(&mut room, name);
        assert_eq!(looks(&room.views[1]), was, "{name}");
    }
}

#[test]
fn others_edits_stay_beside_what_goes_back() {
    let mut v = book();
    v.set_input(0, at("B2"), "7");
    bold(&mut v, 0, "A1:B2");
    v.shift_rows(0, 2, 1);
    v.add_sheet();
    let mut room = share(v, 3);
    room.views[1].set_input(0, at("D2"), "agent");
    room.views[2].shift_rows(0, 0, 1);
    room.sync();
    room.views[1].set_input(0, at("E9"), "=A2*3");
    room.sync();
    agree(&room);
    undo_all(&mut room, "");
    assert_eq!(agree(&room), [r#"Sheet1 false ["A2=2", "B2=a", "A3=3", "D3=agent", "A4=5A2+A3", "C5=x", "E8=6A2*3"] [] 0 0"#]);
    while room.views[0].redo() {}
    room.sync();
    assert_eq!(agree(&room).len(), 2);
}

#[test]
fn what_someone_changed_since_stays_and_undo_goes_on_to_the_one_before() {
    let mut v = book();
    v.set_input(0, at("B2"), "7");
    v.set_input(0, at("C2"), "8");
    let mut room = share(v, 2);
    room.views[1].set_input(0, at("C2"), "agent");
    room.sync();
    assert!(room.views[0].undo());
    assert_eq!(room.views[0].undo_stays(), Stays::All);
    room.sync();
    let now = agree(&room).concat();
    assert!(now.contains("C2=agent") && !now.contains("B2="), "{now}");
}

#[test]
fn a_history_lasts_through_others_leaving_and_coming_back() {
    let mut v = book();
    let was = looks(&v);
    v.set_input(0, at("B2"), "7");
    v.shift_rows(0, 1, -1);
    for n in 0..3 {
        let mut room = share(v, 2);
        room.views[1].set_input(0, CellRef::new(8, n), "agent");
        room.views[0].set_input(0, CellRef::new(9, n), "mine");
        room.sync();
        agree(&room);
        room.views[0].collab_stop();
        v = room.views.remove(0);
        v.set_column_width(0, n, Some(50.0));
    }
    let mut room = share(v, 2);
    undo_all(&mut room, "");
    let now = agree(&room).concat();
    assert!(now.contains("A10=agent") && now.contains("C10=agent") && !now.contains("mine"), "{now}");
    assert_eq!(now.replace(r#", "A10=agent", "B10=agent", "C10=agent""#, ""), was.concat());
    while room.views[0].redo() {}
    room.sync();
    let now = agree(&room).concat();
    assert!(now.contains("A9=agent") && now.contains("C10=mine"), "{now}");
}

/// A deleted sheet whose table the file no longer has stays deleted, and what came before it goes back where it was.
#[test]
fn a_sheet_that_cannot_come_back_is_passed_over() {
    let mut v = book();
    v.add_sheet();
    v.set_input(1, at("A1"), "Name");
    v.set_input(1, at("A2"), "Ada");
    v.create_table(1, range("A1:A2")).unwrap();
    v.add_sheet();
    let mut v = open(&mut v);
    let was = looks(&v);
    v.set_column_width(2, 1, Some(90.0));
    v.set_input(2, at("B2"), "7");
    v.set_input(1, at("A2"), "Bo");
    v.delete_sheet(1);
    v.set_input(1, at("C3"), "8");
    let mut room = share(v, 2);
    let mut unable = 0;
    while room.views[0].undo() {
        unable += usize::from(room.views[0].undo_stays() >= Stays::All);
        room.sync();
        agree(&room);
    }
    assert!(unable >= 1);
    assert_eq!(agree(&room), [was[0].clone(), was[2].clone()]);
}

// A red 1x1 PNG.
const PNG: &[u8] = &[
    0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x48, 0x44, 0x52, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00,
    0x00, 0x01, 0x08, 0x06, 0x00, 0x00, 0x00, 0x1F, 0x15, 0xC4, 0x89, 0x00, 0x00, 0x00, 0x0D, 0x49, 0x44, 0x41, 0x54, 0x78, 0x9C, 0x63,
    0xF8, 0xCF, 0xC0, 0xF0, 0x1F, 0x00, 0x05, 0x00, 0x01, 0xFF, 0x89, 0x99, 0x3D, 0x1D, 0x00, 0x00, 0x00, 0x00, 0x49, 0x45, 0x4E, 0x44,
    0xAE, 0x42, 0x60, 0x82,
];

fn shape(v: &mut SheetsView, mut what: Value) -> Value {
    what["ask"] = json!("shapes");
    what["sheet"] = json!(0);
    let out = super::pivot::ask::answer(v, &mut FixedMeasurer::default(), &what.to_string());
    let out: Value = serde_json::from_str(&out).unwrap();
    assert!(out.get("error").is_none(), "{what}: {out}");
    out
}

/// A workbook whose file has two pictures, and a chart.
fn drawn() -> (SheetsView, [u64; 2]) {
    let mut v = book();
    v.add_chart(0, range("A1:A2"), ChartKind::Column).unwrap();
    let ids = [0.0, 90.0].map(|x| {
        let media = v.add_sheet_picture("image/png", PNG);
        shape(&mut v, json!({ "shape": "picture", "media": media, "name": "", "x": x, "y": 0.0, "w": 40.0, "h": 40.0 }))["id"]
            .as_u64()
            .unwrap()
    });
    (open(&mut v), ids)
}

#[test]
fn charts_and_pictures_go_back() {
    let (mut v, ids) = drawn();
    let places = |v: &SheetsView| v.sheets()[0].pictures.iter().map(|p| (p.id, p.anchor)).collect::<Vec<_>>();
    let chart = |v: &SheetsView| v.sheets()[0].charts.iter().map(|c| (c.anchor, c.kind)).collect::<Vec<_>>();
    let was = (looks(&v), places(&v), chart(&v));
    v.move_chart(0, 0, 50.0, 60.0, 300.0, 200.0);
    shape(&mut v, json!({ "shape": "place", "places": [{ "id": ids[0], "x": 12.0, "y": 30.0, "w": 40.0, "h": 40.0, "rot": 0.0 }] }));
    shape(&mut v, json!({ "shape": "delete", "ids": [ids[1]] }));
    v.add_chart(0, range("A1:A2"), ChartKind::Pie).unwrap();
    let made = (looks(&v), places(&v), chart(&v));
    let mut room = share(v, 2);
    let n = undo_all(&mut room, "");
    assert_eq!(n, 4);
    for v in &mut room.views {
        assert_eq!((looks(v), places(v), chart(v)), was);
        let back = open(v);
        assert_eq!((looks(&back), places(&back).len(), chart(&back)), (was.0.clone(), 2, was.2.clone()));
        assert!(back.sheets()[0].pictures.iter().all(|p| back.doc.package.as_ref().unwrap().part(&p.media).is_ok_and(|b| b == PNG)));
    }
    while room.views[0].redo() {}
    room.sync();
    agree(&room);
    assert_eq!((looks(&room.views[1]), places(&room.views[1]), chart(&room.views[1])), made);
}

/// A workbook whose file has three charts.
fn charted() -> SheetsView {
    let mut v = book();
    for kind in [ChartKind::Column, ChartKind::Line, ChartKind::Pie] {
        v.add_chart(0, range("A1:A2"), kind).unwrap();
    }
    open(&mut v)
}

/// What every chart refers to, in the file too, and where it is.
fn chart_refs(v: &SheetsView) -> Vec<String> {
    let charts = v.sheets().iter().flat_map(|s| &s.charts);
    charts.map(|c| format!("{:?} {:?} {:?}", c.kind, c.anchor.from, c.refs().collect::<std::collections::BTreeSet<_>>())).collect()
}

/// Everything a sheet's parts are related by is there, and everything its markup names.
fn whole(v: &mut SheetsView) {
    let bytes = v.save().unwrap();
    let pkg = office_core::opc::Package::read(&bytes).unwrap();
    for part in pkg.part_names().filter(|p| p.starts_with("xl/") && p.ends_with(".xml") && !p.contains("_rels")) {
        let rels = pkg.rels(part).unwrap();
        for r in rels.0.iter() {
            assert!(pkg.target(part, r).is_none_or(|t| pkg.has(&t)), "{part} {r:?}");
        }
        fn ids(el: &office_core::xml::Element, out: &mut Vec<String>) {
            out.extend(el.attrs.iter().filter(|a| a.ns.as_deref().is_some_and(|n| n.ends_with("/relationships"))).map(|a| a.value.clone()));
            el.elements().for_each(|e| ids(e, out));
        }
        let mut named = Vec::new();
        ids(&pkg.xml(part).unwrap().root, &mut named);
        assert!(named.iter().all(|id| rels.get(id).is_some()), "{part} {named:?} {rels:?}");
    }
}

/// Rows and columns that came or went on a sheet with charts, which refer to their cells.
#[test]
fn rows_go_back_beside_charts() {
    let row_in = |v: &mut SheetsView| v.shift_rows(0, 0, 1);
    let row_out = |v: &mut SheetsView| v.shift_rows(0, 1, -1);
    let col_in = |v: &mut SheetsView| v.shift_cols(0, 0, 1);
    let new_chart = |v: &mut SheetsView| {
        v.add_chart(0, range("A1:A2"), ChartKind::Column).unwrap();
        v.shift_rows(0, 0, 1);
        v.move_chart(0, 0, 50.0, 60.0, 300.0, 200.0);
    };
    let both = |v: &mut SheetsView| {
        v.move_chart(0, 1, 50.0, 60.0, 300.0, 200.0);
        v.shift_rows(0, 0, 2);
        v.shift_rows(0, 3, -1);
    };
    type Case<'a> = (&'a str, fn() -> SheetsView, &'a dyn Fn(&mut SheetsView));
    let cases: [Case; 6] = [
        ("a row in", charted, &row_in),
        ("a row out", charted, &row_out),
        ("a column in", charted, &col_in),
        ("a new chart, then a row", book, &new_chart),
        ("a chart moved, then rows", charted, &both),
        ("pictures too", || drawn().0, &row_in),
    ];
    for (name, make, edit) in cases {
        let mut v = make();
        let was = (looks(&v), chart_refs(&v));
        edit(&mut v);
        let made = (looks(&v), chart_refs(&v));
        let mut room = share(v, 2);
        assert!(undo_all(&mut room, name) > 0, "{name}");
        for v in &mut room.views {
            assert_eq!((looks(v), chart_refs(v)), was, "{name}");
            let back = open(v);
            assert_eq!((looks(&back), chart_refs(&back)), was, "{name}, saved");
        }
        while room.views[0].redo() {}
        room.sync();
        agree(&room);
        for v in &mut room.views {
            assert_eq!(looks(v), made.0, "{name}");
            assert_eq!(chart_refs(&open(v)).len(), made.1.len(), "{name}, saved");
        }
    }
}

/// Only the deletion stays: what was done before it, also to the chart that's gone, is passed over or goes back.
#[test]
fn a_deleted_chart_stops_nothing_else() {
    let mut v = charted();
    v.set_input(0, at("D1"), "first");
    v.move_chart(0, 2, 50.0, 60.0, 300.0, 200.0);
    v.shift_rows(0, 0, 1);
    v.move_chart(0, 0, 70.0, 60.0, 300.0, 200.0);
    v.delete_chart(0, 0);
    v.set_input(0, at("D2"), "last");
    let was = charted();
    let mut room = share(v, 2);
    let mut unable = 0;
    while room.views[0].undo() {
        assert_ne!(room.views[0].undo_stays(), Stays::All);
        unable += usize::from(room.views[0].undo_stays() == Stays::Unable);
        room.sync();
        agree(&room);
    }
    assert_eq!(unable, 1);
    for v in &room.views {
        assert_eq!(chart_refs(v), chart_refs(&was)[1..]);
        assert!(!looks(v).concat().contains("first") && !looks(v).concat().contains("last"));
    }
}

/// Rows that a table or another sheet's formula is about, there and back again, when nobody has changed anything since.
#[test]
fn rows_in_tables_and_formulas_come_again() {
    let tabled = || {
        let mut v = book();
        v.create_table(0, range("A1:B3")).unwrap();
        open(&mut v)
    };
    let referred = || {
        let mut v = book();
        v.add_sheet();
        v.set_input(1, at("A1"), "=Sheet1!A2");
        open(&mut v)
    };
    for (name, make) in [("table", &tabled as &dyn Fn() -> SheetsView), ("formula", &referred)] {
        for (at, n) in [(1, 1), (1, -1), (0, 1)] {
            let mut v = make();
            let was = looks(&v);
            v.shift_rows(0, at, n);
            let made = looks(&v);
            let mut room = share(v, 2);
            undo_all(&mut room, name);
            assert_eq!(agree(&room), was, "{name} {at} {n}");
            assert!(room.views[0].redo(), "{name} {at} {n}: {:?}", room.views[0].undo_stays());
            room.sync();
            assert_eq!(agree(&room), made, "{name} {at} {n}");
        }
    }
}

/// The one who joined changed nothing and left again, so it all goes back as if nobody had come.
#[test]
fn it_goes_back_alone_after_sharing_ends() {
    for (name, edit) in EDITS {
        let mut v = book();
        let was = looks(&v);
        edit(&mut v);
        let made = looks(&v);
        let mut v = share(v, 2).views.remove(0);
        v.collab_stop();
        while v.undo() {}
        assert_eq!((looks(&v), v.undo_stays()), (was.clone(), Stays::Nothing), "{name}");
        assert_eq!(looks(&open(&mut v)), was, "{name}");
        whole(&mut v);
        while v.redo() {}
        assert_eq!(looks(&v), made, "{name}");
        whole(&mut v);
    }
}

/// Saving without it takes all of a file's chart that Writan doesn't read away.
#[test]
fn a_files_chart_that_was_deleted_stays_deleted() {
    let (mut v, _) = drawn();
    v.set_input(0, at("B2"), "7");
    v.delete_chart(0, 0);
    let mut room = share(v, 2);
    assert!(room.views[0].undo());
    assert_eq!(room.views[0].undo_stays(), Stays::Unable);
    room.sync();
    let now = agree(&room).concat();
    assert!(!now.contains("B2=") && room.views[1].sheets()[0].charts.is_empty(), "{now}");
}

/// Run with `cargo test -- --ignored fit_offices_formats`.
#[test]
#[ignore]
fn what_goes_back_fits_offices_formats() {
    let (mut v, ids) = drawn();
    shape(&mut v, json!({ "shape": "delete", "ids": ids }));
    v.add_sheet();
    v.set_input(1, at("A1"), "5");
    v.delete_sheet(1);
    let mut room = share(v, 2);
    undo_all(&mut room, "");
    office_engine::testing::fits_office("undone.xlsx", &room.views[1].save().unwrap());
    while room.views[0].redo() {}
    room.sync();
    office_engine::testing::fits_office("redone.xlsx", &room.views[1].save().unwrap());
}

#[test]
fn random_histories_from_before_sharing_go_back_beside_others() {
    let rounds = std::env::var("ROUNDS").ok().and_then(|r| r.parse().ok()).unwrap_or(200u64);
    each_case(0..rounds, |round| {
        let mut seed = (round + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut next = move |n: usize| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % n as u64) as u32
        };
        let said = std::cell::RefCell::new(String::new());
        let edit = |v: &mut SheetsView, next: &mut dyn FnMut(usize) -> u32, mine: bool| {
            let n = v.sheets().len();
            let sheet = next(n) as usize;
            let cell = CellRef::new(next(5), next(4));
            let what = next(16);
            said.borrow_mut().push_str(&format!("{}{what} on {sheet} at {cell}; ", if mine { "" } else { "Q" }));
            match what {
                0..=4 => v.set_input(sheet, cell, if mine { "x" } else { "Q" }),
                5 => v.set_input(sheet, cell, "=A1"),
                6 => bold(v, sheet, "A1:B3"),
                7 => v.shift_rows(sheet, next(4), 1),
                8 if mine => v.shift_rows(sheet, next(4), -1),
                9 if mine => v.shift_cols(sheet, next(3), -1),
                10 => v.set_column_width(sheet, next(4), Some(50.0 + f64::from(next(50)))),
                11 if n < 3 => v.add_sheet(),
                13 if mine => name(v, ["Rate", "Other"][next(2) as usize], &format!("=Sheet1!$A${}", 1 + next(5))),
                14 if mine => _ = v.create_table(sheet, range(["A1:B3", "C2:D4"][next(2) as usize])),
                15 if mine => _ = v.add_chart(sheet, range("A1:B3"), ChartKind::Column),
                12 if n > 1 => v.move_sheet(sheet, next(n) as usize),
                _ => v.toggle_merge(sheet, range("C1:D2")),
            }
        };
        let mut v = book();
        let was = looks(&v);
        for _ in 0..1 + next(6) {
            edit(&mut v, &mut next, true);
        }
        for _ in 0..next(3) {
            v.undo();
        }
        let mut room = share(v, 3);
        agree(&room);
        let others = next(3) > 0;
        if others {
            for _ in 0..1 + next(4) {
                let who = 1 + next(2) as usize;
                edit(&mut room.views[who], &mut next, false);
                if next(2) == 0 {
                    room.sync();
                }
                if next(3) == 0 {
                    edit(&mut room.views[0], &mut next, true);
                }
            }
        }
        room.sync();
        agree(&room);
        if next(2) == 0 {
            // They all leave, and come back.
            room.views[0].collab_stop();
            let mut v = room.views.remove(0);
            if next(2) == 0 {
                edit(&mut v, &mut next, true);
            }
            room = share(v, 3);
            agree(&room);
        }
        let mut stayed = false;
        while room.views[0].undo() {
            stayed |= room.views[0].undo_stays() != Stays::Nothing;
            if next(2) == 0 {
                room.sync();
            }
        }
        stayed |= room.views[0].undo_stays() != Stays::Nothing;
        room.sync();
        agree(&room);
        if !others {
            assert!(!stayed, "round {round}: {}{:?}", said.borrow(), looks(&room.views[0]));
            assert_eq!(looks(&room.views[0]), was, "round {round}");
        }
        while room.views[0].redo() {}
        room.sync();
        agree(&room);
    });
}
