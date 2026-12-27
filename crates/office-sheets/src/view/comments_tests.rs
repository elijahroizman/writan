use office_core::opc::Package;
use office_engine::collab::{JournalTake, TestRoom};
use office_engine::testing::each_case;

use super::super::sort::SortKey;
use super::*;

const ANA: &str = "{463EC29B-9CE5-524A-8B08-C4942360C466}";
const REPLY: &str = "{11111111-9CE5-524A-8B08-C4942360C466}";
const NOTE: &str = "{00000000-0006-0000-0000-000001000000}";

/// A workbook with a thread on B2 and a note on C5, as Excel 365 saves them, and a button in the same
/// legacy drawing when `button`.
fn from_excel(button: bool) -> Vec<u8> {
    let mut v = SheetsView::blank(Kind::Sheets);
    for (cell, text) in
        [("A1", "Item"), ("B1", "Qty"), ("A2", "Pear"), ("B2", "3"), ("A3", "Apple"), ("B3", "1"), ("A4", "Fig"), ("B4", "2")]
    {
        v.set_input(0, at(cell), text);
    }
    v.add_sheet();
    let mut pkg = Package::read(&v.save().unwrap()).unwrap();
    let sheet = "xl/worksheets/sheet1.xml";
    let mut add = |name: &str, kind: &str, from: &str, xml: &str| {
        pkg.put(name, xml.as_bytes().to_vec(), "application/xml");
        pkg.relate(from, kind, name).unwrap()
    };
    let x = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let tc = "http://schemas.microsoft.com/office/spreadsheetml/2018/threadedcomments";
    let person = "{97249AF3-29DC-004D-97DD-C4B015019060}";
    add(
        "xl/persons/person.xml",
        "person",
        "xl/workbook.xml",
        &format!(
            r#"<personList xmlns="{tc}" xmlns:x="{x}"><person displayName="Ana" id="{person}" userId="853503cf2fdbb925" providerId="Windows Live"/></personList>"#
        ),
    );
    add(
        "xl/threadedComments/threadedComment1.xml",
        "threadedComment",
        sheet,
        &format!(
            r#"<ThreadedComments xmlns="{tc}" xmlns:x="{x}"><threadedComment ref="B2" dT="2020-12-14T10:54:58.70" personId="{person}" id="{ANA}"><text>Is this right, @Ana?</text><mentions><mention mentionpersonId="{person}" mentionId="{{1DEF29BB-F94F-4F33-B2B6-57D6A5F7E0F4}}" startIndex="15" length="4"/></mentions></threadedComment><threadedComment ref="B2" dT="2020-12-14T11:00:00.00" personId="{person}" id="{REPLY}" parentId="{ANA}"><text>Yes</text></threadedComment></ThreadedComments>"#
        ),
    );
    add(
        "xl/comments1.xml",
        "comments",
        sheet,
        &format!(
            r#"<comments xmlns="{x}" xmlns:mc="http://schemas.openxmlformats.org/markup-compatibility/2006" mc:Ignorable="xr" xmlns:xr="http://schemas.microsoft.com/office/spreadsheetml/2014/revision"><authors><author>Ben</author><author>tc={ANA}</author></authors><commentList><comment ref="C5" authorId="0" shapeId="0" xr:uid="{NOTE}"><text><r><rPr><b/><sz val="9"/><color indexed="81"/><rFont val="Tahoma"/><family val="2"/></rPr><t>Ben:</t></r><r><rPr><sz val="9"/><color indexed="81"/><rFont val="Tahoma"/><family val="2"/></rPr><t xml:space="preserve">
Check the </t></r><r><rPr><i/><sz val="9"/></rPr><t>total</t></r></text></comment><comment ref="B2" authorId="1" shapeId="0" xr:uid="{ANA}"><text><t>[Threaded comment]

Your version of Excel allows you to read this threaded comment.

Comment:
    Is this right, @Ana?
Reply:
    Yes</t></text></comment></commentList></comments>"#
        ),
    );
    let shape = |id: u32, look: &str, anchor: &str, row: u32, col: u32, visible: &str| {
        format!(
            r##"<v:shape id="_x0000_s{id}" type="#_x0000_t202" style='position:absolute;
  margin-left:80pt;visibility:hidden' {look} o:insetmode="auto">
  <v:fill color2="#ffffe1"/>
  <v:textbox style='mso-direction-alt:auto'>
   <div style='text-align:left'></div>
  </v:textbox>
  <x:ClientData ObjectType="Note">
   <x:MoveWithCells/>
   <x:SizeWithCells/>
   <x:Anchor>
    {anchor}</x:Anchor>
   <x:AutoFill>False</x:AutoFill>
   <x:Row>{row}</x:Row>
   <x:Column>{col}</x:Column>{visible}
  </x:ClientData>
 </v:shape>"##
        )
    };
    let control = r##"<v:shape id="_x0000_s1030" type="#_x0000_t201" style='position:absolute'><x:ClientData ObjectType="Checkbox"><x:Anchor>5, 0, 5, 0, 6, 0, 6, 0</x:Anchor></x:ClientData></v:shape>"##;
    let rid = add(
        "xl/drawings/vmlDrawing1.vml",
        "vmlDrawing",
        sheet,
        &format!(
            r##"<xml xmlns:v="urn:schemas-microsoft-com:vml"
 xmlns:o="urn:schemas-microsoft-com:office:office"
 xmlns:x="urn:schemas-microsoft-com:office:excel">
 <o:shapelayout v:ext="edit">
  <o:idmap v:ext="edit" data="1"/>
 </o:shapelayout><v:shapetype id="_x0000_t202" coordsize="21600,21600" o:spt="202" path="m,l,21600r21600,l21600,xe"/>{}{}{}</xml>"##,
            shape(1025, "fillcolor=\"#ffffe1\"", "2, 15, 0, 6, 4, 54, 4, 7", 1, 1, ""),
            shape(1026, "fillcolor=\"red\"", "3, 15, 3, 6, 5, 12, 9, 11", 4, 2, "<x:Visible/>"),
            if button { control } else { "" },
        ),
    );
    let xml = String::from_utf8(pkg.part(sheet).unwrap().to_vec()).unwrap();
    let xml = xml.replace("</worksheet>", &format!(r#"<legacyDrawing xmlns:r="{}" r:id="{rid}"/></worksheet>"#, ns::R));
    pkg.replace(sheet, xml.into_bytes()).unwrap();
    pkg.to_bytes().unwrap()
}

fn at(cell: &str) -> CellRef {
    CellRef::parse(cell).unwrap()
}

fn open(bytes: &[u8]) -> SheetsView {
    SheetsView::open(bytes, "Book.xlsx").unwrap()
}

/// `B2: Ana Is this right? / Ana Yes`, with `!` for a note and `x` for a resolved thread.
fn says(v: &SheetsView, sheet: usize) -> Vec<String> {
    let one = |c: CommentView| {
        let posts: Vec<String> = std::iter::once(&c.first).chain(&c.replies).map(|p| format!("{} {}", p.author, p.text)).collect();
        let mark = if c.note {
            "!"
        } else if c.resolved {
            "x"
        } else {
            ""
        };
        format!("{}{mark}: {}", CellRef::new(c.row, c.col), posts.join(" / "))
    };
    v.comments(sheet).into_iter().map(one).collect()
}

/// The markup of every sheet's comments, which has to be the same once it's saved and opened again.
fn markup(v: &SheetsView) -> Vec<String> {
    let list = |s: &office_core::model::Sheet| {
        let root = s.origin.get()?;
        comments::as_saved(root).as_ref().unwrap_or(root).child(ns::X, LIST).map(Element::to_xml_string)
    };
    v.sheets().iter().map(|s| list(s).unwrap_or_default()).collect()
}

fn saved(v: &mut SheetsView) -> (SheetsView, Package) {
    let bytes = v.save().unwrap();
    (open(&bytes), Package::read(&bytes).unwrap())
}

fn text(pkg: &Package, part: &str) -> String {
    String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap()
}

fn id(n: u32) -> String {
    format!("{{{n:08X}-0000-4000-8000-000000000000}}")
}

fn add(v: &mut SheetsView, sheet: usize, cell: &str, note: bool, n: u32, text: &str) -> Result<(), String> {
    let CellRef { row, col } = at(cell);
    let date = "2026-12-27T09:00:00.00Z".into();
    v.comment(sheet, &CommentOp::Add { row, col, note, id: id(n), author: "Cy".into(), date, text: text.into() })
}

fn reply(v: &mut SheetsView, on: &str, n: u32, text: &str) -> Result<(), String> {
    let date = "2026-12-27T09:30:00.00Z".into();
    v.comment(0, &CommentOp::Reply { on: on.into(), id: id(n), author: "Cy".into(), date, text: text.into() })
}

fn edit(v: &mut SheetsView, on: &str, post: Option<&str>, text: &str) -> Result<(), String> {
    v.comment(0, &CommentOp::Edit { on: on.into(), post: post.map(str::to_string), text: text.into() })
}

fn delete(v: &mut SheetsView, on: &str, post: Option<&str>) -> Result<(), String> {
    v.comment(0, &CommentOp::Delete { on: on.into(), post: post.map(str::to_string) })
}

fn resolve(v: &mut SheetsView, on: &str, resolved: bool) -> Result<(), String> {
    v.comment(0, &CommentOp::Resolve { on: on.into(), resolved })
}

fn cut(v: &mut SheetsView, source: &str, sheet: usize, to: &str) {
    let source = Range::parse(source).unwrap();
    let (text, clipboard) = v.copy(0, source, Some("cut"));
    v.cut(0, source, "cut".into());
    v.paste(sheet, Range::parse(to).unwrap(), &text, clipboard);
}

#[test]
fn excels_comments_are_read_and_kept_as_they_are() {
    let bytes = from_excel(false);
    let mut v = open(&bytes);
    assert_eq!(says(&v, 0), ["B2: Ana Is this right, @Ana? / Ana Yes", "C5!: Ben Check the total"]);
    assert_eq!(v.comments(0)[0].first.date, "2020-12-14T10:54:58.70Z");
    // Another edit writes the sheet again. The comments' parts stay as they were.
    v.set_input(0, at("A9"), "more");
    let (back, pkg) = saved(&mut v);
    let was = Package::read(&bytes).unwrap();
    for part in ["xl/comments1.xml", "xl/threadedComments/threadedComment1.xml", "xl/persons/person.xml", "xl/drawings/vmlDrawing1.vml"] {
        assert_eq!(pkg.part(part).unwrap(), was.part(part).unwrap(), "{part}");
    }
    let sheet = text(&pkg, "xl/worksheets/sheet1.xml");
    assert!(sheet.contains("<legacyDrawing") && !sheet.contains("<comment"), "{sheet}");
    assert_eq!(markup(&back), markup(&v));
}

#[test]
fn every_change_is_saved_as_excel_has_it_and_undone() {
    for button in [false, true] {
        let mut v = open(&from_excel(button));
        let before = markup(&v);
        reply(&mut v, ANA, 1, "Not quite").unwrap();
        resolve(&mut v, ANA, true).unwrap();
        edit(&mut v, NOTE, None, "Check the grand total").unwrap();
        edit(&mut v, ANA, Some(REPLY), "Yes!").unwrap();
        add(&mut v, 0, "A3", true, 2, "A new note\nin two lines").unwrap();
        add(&mut v, 1, "D4", false, 3, "  On <another> sheet ").unwrap();
        assert!(add(&mut v, 0, "A3", false, 4, "Taken").is_err());
        assert!(add(&mut v, 0, "A8", false, 4, " \n").is_err());
        let now = [
            "B2x: Ana Is this right, @Ana? / Ana Yes! / Cy Not quite",
            "A3!: Cy A new note\nin two lines",
            "C5!: Ben Check the grand total",
        ];
        assert_eq!(says(&v, 0), now);
        let (back, pkg) = saved(&mut v);
        assert_eq!((says(&back, 0), says(&back, 1)), (says(&v, 0), vec!["D4: Cy On <another> sheet".to_string()]));
        assert_eq!(markup(&back), markup(&v), "a crash log goes on from the saved file");
        let threads = text(&pkg, "xl/threadedComments/threadedComment1.xml");
        assert!(threads.contains(r#"done="1"><text>Is this right, @Ana?</text><mentions><mention "#), "{threads}");
        assert!(
            threads.contains(r#"dT="2026-12-27T09:30:00.00" personId="{"#)
                && threads.contains(&format!(r#"id="{}" parentId="{ANA}""#, id(1)))
        );
        let notes = text(&pkg, "xl/comments1.xml");
        assert!(notes.contains("Comment:\n    Is this right, @Ana?\nReply:\n    Yes!\nReply:\n    Not quite</t>"), "{notes}");
        // The words that stayed keep their look, and new ones have that of what's before them.
        assert!(
            notes.contains(
                r#"<t xml:space="preserve">
Check the grand </t></r><r><rPr><i/><sz val="9"/></rPr><t>total</t>"#
            ),
            "{notes}"
        );
        assert!(text(&pkg, "xl/persons/person.xml").contains(r#"displayName="Cy""#));
        let boxes = text(&pkg, "xl/drawings/vmlDrawing1.vml");
        assert_eq!((boxes.matches("ObjectType=\"Note\"").count(), boxes.contains("Checkbox")), (3, button), "{boxes}");
        assert!(boxes.contains("fillcolor=\"red\"") && boxes.contains("<x:Row>4</x:Row><x:Column>2</x:Column><x:Visible/>"), "{boxes}");
        assert_eq!(pkg.content_type("xl/drawings/vmlDrawing2.vml"), Some("application/vnd.openxmlformats-officedocument.vmlDrawing"));
        assert!(text(&pkg, "xl/drawings/vmlDrawing2.vml").contains("_x0000_s2049"));
        while v.undo() {}
        assert_eq!(markup(&v), before);
        while v.redo() {}
        assert_eq!(says(&v, 0), now);
        // Without any, their parts go, and the button stays.
        for c in v.comments(0) {
            delete(&mut v, &c.first.id, None).unwrap();
        }
        let (back, pkg) = saved(&mut v);
        assert_eq!(says(&back, 0), Vec::<String>::new());
        let left: Vec<_> = pkg.rels("xl/worksheets/sheet1.xml").unwrap().0.iter().map(|r| r.target.clone()).collect();
        assert_eq!(left, if button { vec!["../drawings/vmlDrawing1.vml"] } else { vec![] });
        assert_eq!(pkg.part_names().filter(|n| n.contains("omments")).count(), 2, "the other sheet's");
        assert_eq!(text(&pkg, "xl/worksheets/sheet1.xml").contains("legacyDrawing"), button);
    }
}

#[test]
fn comments_follow_their_cells() {
    let mut v = open(&from_excel(false));
    let before = says(&v, 0);
    let cells =
        |v: &SheetsView, sheet| v.comments(sheet).iter().map(|c| CellRef::new(c.row, c.col).to_string()).collect::<Vec<_>>().join(" ");
    let mut check = |change: &dyn Fn(&mut SheetsView), here: &str, there: &str| {
        change(&mut v);
        assert_eq!((cells(&v, 0), cells(&v, 1)), (here.into(), there.into()));
        let (back, _) = saved(&mut v);
        assert_eq!(markup(&back), markup(&v));
        assert!(v.undo());
        assert_eq!(says(&v, 0), before);
    };
    check(&|v| v.shift_rows(0, 0, 2), "B4 C7", "");
    check(&|v| v.shift_cols(0, 0, -1), "A2 B5", "");
    check(&|v| v.shift_rows(0, 1, -1), "C4", "");
    // Pear, 3, goes last.
    check(&|v| v.sort(0, Range::parse("A1:B4").unwrap(), &[SortKey { col: 1, desc: false }], None).unwrap(), "B4 C5", "");
    // The thread over the note, which goes.
    let paste = |v: &mut SheetsView, sheet, to: &str| {
        let sel = v.sel;
        v.begin_group();
        cut(v, "B2", sheet, to);
        v.end_group();
        v.sel = sel;
    };
    check(&|v| paste(v, 0, "C5"), "C5", "");
    check(&|v| paste(v, 1, "D9"), "C5", "D9");
}

#[test]
fn a_crash_log_goes_on_from_the_saved_file() {
    let mut v = open(&from_excel(false));
    add(&mut v, 1, "B2", true, 1, "First").unwrap();
    let mut crashed = open(&v.save().unwrap());
    v.recovery_start();
    let changes: [&dyn Fn(&mut SheetsView); 5] = [
        &|v| add(v, 1, "C3", false, 2, "Second").unwrap(),
        // Each of these holds the sheet's whole markup.
        &|v| v.set_column_width(1, 1, Some(200.0)),
        &|v| v.set_column_width(0, 1, Some(200.0)),
        &|v| delete(v, ANA, Some(REPLY)).unwrap(),
        &|v| assert!(v.undo()),
    ];
    for change in changes {
        change(&mut v);
        let JournalTake::Delta(log) = v.recovery_take() else { panic!("a log") };
        assert!(crashed.recovery_apply(&log));
        assert_eq!(markup(&crashed), markup(&v));
    }
}

/// Notes from other apps, with no ids, and one with only plain text and how it's read aloud.
#[test]
fn notes_without_ids_or_runs_are_kept() {
    let mut pkg = Package::read(&from_excel(false)).unwrap();
    let x = "http://schemas.openxmlformats.org/spreadsheetml/2006/main";
    let note = |text: &str| {
        format!(
            r#"<comments xmlns="{x}"><authors><author>Ben</author></authors><commentList><comment ref="A2" authorId="0"><text><t>{text}</t><rPh sb="0" eb="1"><t>ト</t></rPh></text></comment></commentList></comments>"#
        )
    };
    let (one, two) = ("xl/worksheets/sheet1.xml", "xl/worksheets/sheet2.xml");
    let mut rels = pkg.rels(one).unwrap();
    rels.0.retain(|r| !r.is("threadedComment"));
    pkg.put_rels(one, &rels);
    pkg.replace("xl/comments1.xml", note("東京").into_bytes()).unwrap();
    pkg.put("xl/comments2.xml", note("Other").into_bytes(), "application/xml");
    pkg.relate(two, "comments", "xl/comments2.xml").unwrap();
    let mut v = open(&pkg.to_bytes().unwrap());
    let first = v.comments(0)[0].first.id.clone();
    edit(&mut v, &first, None, "東京都").unwrap();
    cut(&mut v, "A2", 1, "C3");
    assert_eq!((says(&v, 0), says(&v, 1)), (vec![], vec!["A2!: Ben Other".to_string(), "C3!: Ben 東京都".into()]));
    let (back, _) = saved(&mut v);
    assert_eq!(markup(&back), markup(&v));
}

/// A comment cut to another sheet takes along what someone does to it meanwhile, and is only there.
#[test]
fn a_comment_cut_to_another_sheet_takes_changes_along() {
    let base = "D4: Ana Is this right, @Ana? / Ana Yes";
    type Change = fn(&mut SheetsView);
    let changes: [(Change, String); 3] = [
        (|v| reply(v, ANA, 1, "Mine").unwrap(), format!("{base} / Cy Mine")),
        (|v| edit(v, ANA, Some(REPLY), "No").unwrap(), base.replace("Yes", "No")),
        (|v| resolve(v, ANA, true).unwrap(), base.replace("D4", "D4x")),
    ];
    for (change, after) in changes {
        for first in [0, 1] {
            let mut room = room(2);
            cut(&mut room.views[0], "B2", 1, "D4");
            change(&mut room.views[1]);
            room.send(first);
            room.send(1 - first);
            room.sync();
            assert_eq!(markup(&room.views[0]), markup(&room.views[1]), "{after}, {first} first");
            assert_eq!(
                (says(&room.views[0], 0), says(&room.views[0], 1)),
                (vec!["C5!: Ben Check the total".to_string()], vec![after.clone()]),
                "{first} first"
            );
            assert!(room.views[1].undo());
            room.sync();
            assert_eq!(says(&room.views[0], 1), [base], "{after} undone, {first} first");
        }
    }
}

fn room(n: usize) -> TestRoom<SheetsView> {
    let bytes = from_excel(false);
    TestRoom::from_views((0..n).map(|_| open(&bytes)).collect())
}

/// Two people's changes at once, whichever the relay puts first, and what comes of both.
#[test]
fn changes_made_at_once_both_count() {
    type Change = fn(&mut SheetsView);
    let answer: Change = |v| reply(v, ANA, 1, "Mine").unwrap();
    let thread = "B2: Ana Is this right, @Ana? / Ana Yes";
    let note = "C5!: Ben Check the total";
    let cases: [(&str, Change, Change, Vec<String>); 9] = [
        ("answers", |v| reply(v, ANA, 2, "Hers").unwrap(), answer, vec![format!("{thread} / Cy Hers / Cy Mine"), note.into()]),
        ("a resolve", |v| resolve(v, ANA, true).unwrap(), answer, vec![format!("{} / Cy Mine", thread.replace("B2", "B2x")), note.into()]),
        ("a delete", |v| delete(v, ANA, None).unwrap(), answer, vec![format!("{thread} / Cy Mine"), note.into()]),
        (
            "an edit",
            |v| edit(v, ANA, Some(REPLY), "No").unwrap(),
            answer,
            vec![format!("{} / Cy Mine", thread.replace("Yes", "No")), note.into()],
        ),
        ("a row", |v| v.shift_rows(0, 0, 1), answer, vec![format!("{} / Cy Mine", thread.replace("B2", "B3")), note.replace("C5", "C6")]),
        ("a cut", |v| cut(v, "B2", 0, "E9"), answer, vec![note.into(), format!("{} / Cy Mine", thread.replace("B2", "E9"))]),
        ("a width", |v| v.set_column_width(0, 1, Some(200.0)), answer, vec![format!("{thread} / Cy Mine"), note.into()]),
        ("typing", |v| v.set_input(0, at("B2"), "7"), answer, vec![format!("{thread} / Cy Mine"), note.into()]),
        (
            "the same cell",
            |v| add(v, 0, "A1", false, 5, "Hers").unwrap(),
            |v| add(v, 0, "A1", false, 6, "Mine").unwrap(),
            vec!["A1: Cy Hers / Cy Mine".into(), thread.into(), note.into()],
        ),
    ];
    for (what, theirs, mine, after) in cases {
        for first in [0, 1] {
            let mut room = room(2);
            theirs(&mut room.views[0]);
            mine(&mut room.views[1]);
            room.send(first);
            room.send(1 - first);
            room.sync();
            assert_eq!(markup(&room.views[0]), markup(&room.views[1]), "{what}, {first} first");
            // Which of two answers is first depends on the relay.
            let sorted = |all: Vec<String>| {
                all.iter()
                    .map(|c| {
                        let mut c: Vec<_> = c.splitn(2, ": ").flat_map(|p| p.split(" / ")).map(str::to_string).collect();
                        c.sort();
                        c
                    })
                    .collect::<Vec<_>>()
            };
            assert_eq!(sorted(says(&room.views[0], 0)), sorted(after.clone()), "{what}, {first} first");
            for v in &room.views {
                assert_eq!(v.collab_lost(), serde_json::json!([]), "{what}, {first} first");
            }
            // Undo takes back one's own alone.
            assert!(room.views[1].undo());
            room.sync();
            assert_eq!(markup(&room.views[0]), markup(&room.views[1]), "{what} undone");
            // One that's been answered stays, as in Word, and hers on the same cell is an answer to it.
            let stays = what == "the same cell" && first == 1;
            assert_eq!(says(&room.views[0], 0).iter().any(|c| c.contains("Mine")), stays, "{what}, {first} first");
        }
    }
}

#[test]
fn an_answer_in_a_deleted_row_is_told() {
    let mut room = room(2);
    room.views[0].shift_rows(0, 1, -1);
    reply(&mut room.views[1], ANA, 1, "Mine").unwrap();
    room.send(0);
    room.send(1);
    room.sync();
    assert_eq!(says(&room.views[1], 0), ["C4!: Ben Check the total"]);
    let lost = &room.views[1].collab_lost()[0];
    assert_eq!((lost["what"].as_str(), lost["text"].as_str(), lost["sheet"].as_str()), (Some("comment"), Some("Mine"), Some("Sheet1")));
}

/// The cell it came to is what counts for a reply then, not the one it left.
#[test]
fn an_answer_finds_a_comment_where_it_was_cut_to() {
    for (deleted, there) in [(1, vec!["D3: Ana Is this right, @Ana? / Ana Yes / Cy Mine".to_string()]), (3, vec![])] {
        let mut room = room(2);
        cut(&mut room.views[0], "B2", 1, "D4");
        room.views[0].shift_rows(1, deleted, -1);
        reply(&mut room.views[1], ANA, 1, "Mine").unwrap();
        room.send(0);
        room.send(1);
        room.sync();
        assert_eq!(markup(&room.views[0]), markup(&room.views[1]));
        assert_eq!(says(&room.views[0], 1), there, "row {deleted} deleted");
        assert_eq!(room.views[1].collab_lost().as_array().unwrap().len(), usize::from(there.is_empty()));
    }
}

#[test]
fn resolving_it_at_once_isnt_lost() {
    let mut room = room(2);
    room.views.iter_mut().for_each(|v| resolve(v, ANA, true).unwrap());
    room.sync();
    for v in &room.views {
        assert_eq!((v.collab_lost(), v.comments(0)[0].resolved), (serde_json::json!([]), true));
    }
}

#[test]
fn a_comment_being_written_stays_with_its_cell() {
    let mut room = room(2);
    let place = |v: &SheetsView| v.draft_place().map(|(s, at)| (s, at.map(|at| at.to_string())));
    room.views[1].draft_comment(Some((0, at("B2"))));
    room.views[0].shift_rows(0, 0, 2);
    room.sync();
    room.views[1].shift_cols(0, 0, 1);
    assert_eq!(place(&room.views[1]), Some((0, Some("C4".into()))));
    assert!(room.views[1].undo());
    assert_eq!(place(&room.views[1]), Some((0, Some("B4".into()))));
    room.sync();
    room.views[0].shift_rows(0, 3, -1);
    room.sync();
    assert_eq!(place(&room.views[1]), Some((0, None)));
}

#[test]
fn undoing_an_agents_changes_leaves_comments() {
    let mut room = room(2);
    let (agent, from) = ("c1", 0);
    room.views[0].collab_watch(agent);
    room.views[1].shift_rows(0, 0, 1);
    room.sync();
    room.views[1].set_input(0, at("E9"), "agent");
    add(&mut room.views[1], 0, "D4", false, 1, "Agent").unwrap();
    room.sync();
    reply(&mut room.views[0], ANA, 2, "Mine").unwrap();
    room.sync();
    assert!(room.views[0].collab_undo(agent, from, false).changed > 0);
    room.sync();
    assert_eq!(markup(&room.views[0]), markup(&room.views[1]));
    assert_eq!(room.views[0].sheets()[0].value(at("E8")).display(), "");
    assert_eq!(says(&room.views[0], 0), ["B2: Ana Is this right, @Ana? / Ana Yes / Cy Mine", "D3: Cy Agent", "C5!: Ben Check the total"]);
}

/// Whatever three people do to comments and the cells under them, the copies agree, and what they come to
/// is the same once it's saved.
#[test]
fn random_comments_agree() {
    let rounds = std::env::var("ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(150);
    each_case(0..rounds, |round: u32| {
        let mut seed = (u64::from(round) + 1).wrapping_mul(0x9e37_79b9_7f4a_7c15) | 1;
        let mut next = |n: u32| {
            seed ^= seed << 13;
            seed ^= seed >> 7;
            seed ^= seed << 17;
            (seed % u64::from(n)) as u32
        };
        let mut room = room(3);
        for step in 0..24u32 {
            let who = next(3) as usize;
            let v = &mut room.views[who];
            let sheet = next(2) as usize;
            let (row, col) = (next(6), next(4));
            let all = v.comments(0);
            let one = (!all.is_empty()).then(|| all[next(all.len() as u32) as usize].clone());
            let said = format!("{who} says {step}");
            // What can't be done, such as answering a note, isn't.
            let _ = match (next(13), one) {
                (0 | 1, _) => add(v, sheet, &CellRef::new(row, col).to_string(), next(2) == 0, 100 + step, &said),
                (2 | 3, Some(c)) => reply(v, &c.first.id, 100 + step, &said),
                (4, Some(c)) => edit(v, &c.first.id, c.replies.first().map(|p| p.id.as_str()), &said),
                (5, Some(c)) => resolve(v, &c.first.id, !c.resolved),
                (6, Some(c)) => delete(v, &c.first.id, c.replies.first().map(|p| p.id.as_str()).filter(|_| step % 2 == 0)),
                (7, _) => {
                    v.shift_rows(0, row, if next(2) == 0 { 1 } else { -1 });
                    Ok(())
                }
                (8, _) => {
                    v.shift_cols(0, col, 1);
                    Ok(())
                }
                (9, _) => {
                    cut(v, &CellRef::new(row, col).to_string(), sheet, &CellRef::new(next(6), next(4)).to_string());
                    Ok(())
                }
                (10, _) => v.sort(0, Range::parse("A1:B4").unwrap(), &[SortKey { col: 0, desc: next(2) == 0 }], Some(false)),
                (11, _) => {
                    v.set_column_width(0, col, Some(100.0 + f64::from(row)));
                    Ok(())
                }
                _ => Ok(_ = v.undo()),
            };
            match next(3) {
                0 => room.sync(),
                1 => room.send(who),
                _ => {}
            }
        }
        room.sync();
        let all: Vec<_> = room.views.iter().map(markup).collect();
        assert!(all[0] == all[1] && all[1] == all[2], "round {round}");
        let cells = |v: &SheetsView, s| v.comments(s).iter().map(|c| (c.row, c.col)).collect::<Vec<_>>();
        let twice = (0..2).any(|s| cells(&room.views[0], s).windows(2).any(|w| w[0] == w[1]));
        let ids: Vec<_> = (0..2).flat_map(|s| room.views[0].comments(s)).map(|c| c.first.id).collect();
        assert_eq!(ids.iter().collect::<std::collections::HashSet<_>>().len(), ids.len(), "round {round}: one is there twice");
        let (back, _) = saved(&mut room.views[0]);
        if !twice {
            assert_eq!(markup(&back), all[0], "round {round}");
        }
        // Everything anyone wrote that's there is in the file, folded or not.
        let words = |v: &SheetsView| (0..2).flat_map(|s| says(v, s)).collect::<String>().matches(" says ").count();
        assert_eq!(words(&back), words(&room.views[0]), "round {round}");
    });
}

/// Does something to a sheet's note and gives how it looks.
fn note(v: &mut SheetsView, cell: &str, op: impl Fn(String) -> CommentOp) -> NoteView {
    let find = |v: &SheetsView| v.comments(0).into_iter().find(|c| (c.row, c.col) == (at(cell).row, at(cell).col)).unwrap();
    let id = find(v).first.id;
    v.comment(0, &op(id)).unwrap();
    find(v).look.unwrap()
}

fn new_note(v: &mut SheetsView, cell: &str, text: &str) {
    let (row, col) = (at(cell).row, at(cell).col);
    let id = format!("{{{cell}}}");
    v.comment(0, &CommentOp::Add { row, col, note: true, id, author: "Ana".into(), date: String::new(), text: text.into() }).unwrap();
}

#[test]
fn notes_always_show_or_not() {
    let mut v = SheetsView::blank(Kind::Sheets);
    new_note(&mut v, "B2", "Check");
    new_note(&mut v, "B4", "This");
    let plain = v.sheets()[0].origin.get().unwrap().to_xml_string();
    // Told without reading its markup, which has to come to the same as reading it.
    let new = Place::Comment.all(v.sheets()[0].origin.get().unwrap())[0].clone();
    assert_eq!(comments::usual_text(&new), Some("Ana:\n".len()));
    let normal = comments::note_box_of(&new);
    let mut shape = new.clone();
    comments::set_shown(&mut shape, true);
    assert_eq!(comments::note_box_of(&shape).map(|b| comments::NoteBox { shown: false, ..b }), normal);
    let look = note(&mut v, "B2", |on| CommentOp::Show { on, shown: true });
    assert!(look.shown && look.fill == "#ffffe1" && look.before == "Ana:\n" && look.runs.is_empty());
    let back = open(&v.save().unwrap());
    let shows = |v: &SheetsView| v.comments(0).iter().map(|c| c.look.as_ref().unwrap().shown).collect::<Vec<_>>();
    assert_eq!(shows(&back), [true, false]);
    let pkg = Package::read(&v.save().unwrap()).unwrap();
    let boxes = String::from_utf8(pkg.part("xl/drawings/vmlDrawing1.vml").unwrap().to_vec()).unwrap();
    assert!(boxes.contains("visibility:visible") && boxes.contains("<x:Row>1</x:Row><x:Column>1</x:Column><x:Visible/>"), "{boxes}");
    v.comment(0, &CommentOp::ShowAll { shown: true }).unwrap();
    assert_eq!(shows(&v), [true, true]);
    v.comment(0, &CommentOp::ShowAll { shown: false }).unwrap();
    // As it was before any of it.
    assert_eq!(v.sheets()[0].origin.get().unwrap().to_xml_string(), plain);
    assert!(v.undo());
    assert_eq!(shows(&v), [true, true]);
    let look = note(&mut v, "B2", |on| CommentOp::Place { on, anchor: [2, 5, -3, 4, 4, 0, 5, 6] });
    // No higher than the sheet goes.
    assert_eq!(look.anchor, [2, 5, -1, 4, 4, 0, 7, 6]);
    let look = note(&mut v, "B2", |on| CommentOp::Fill { on, color: "#DDEBF7".into() });
    assert_eq!(look.fill, "#ddebf7");
    let back = open(&v.save().unwrap());
    assert_eq!(back.comments(0), v.comments(0));
}

#[test]
fn some_of_a_notes_text_is_formatted() {
    let mut v = SheetsView::blank(Kind::Sheets);
    new_note(&mut v, "B2", "Ünï 😀 check this");
    let bold = NoteLook { bold: Some(true), color: Some("#C00000".into()), ..Default::default() };
    // From after the emoji, which JavaScript counts as two.
    let look = note(&mut v, "B2", |on| CommentOp::Format { on, range: Some((7, 12)), look: bold.clone() });
    let said = |l: &NoteView| l.runs.iter().map(|r| format!("{}{}", if r.bold { "*" } else { "" }, r.text)).collect::<Vec<_>>();
    assert_eq!(said(&look), ["*Ana:", "\nÜnï 😀 ", "*check", " this"]);
    assert_eq!(look.runs[2].color.as_deref(), Some("#C00000"));
    // Changing the text keeps it, and so does a save.
    let look = note(&mut v, "B2", |on| CommentOp::Edit { on, post: None, text: "Ünï 😀 check that".into() });
    assert_eq!(said(&look), ["*Ana:", "\nÜnï 😀 ", "*check", " that"]);
    let back = open(&v.save().unwrap());
    assert_eq!(back.comments(0), v.comments(0));
    // Back to the usual, in one part again.
    let usual = NoteLook { bold: Some(false), color: Some(String::new()), ..Default::default() };
    assert!(note(&mut v, "B2", |on| CommentOp::Format { on, range: Some((7, 12)), look: usual.clone() }).runs.is_empty());
    let big = NoteLook { size: Some(14.0), font: Some("Arial".into()), ..Default::default() };
    let look = note(&mut v, "B2", |on| CommentOp::Format { on, range: None, look: big.clone() });
    assert!(look.runs.iter().all(|r| r.size == Some(14.0) && r.font.as_deref() == Some("Arial")) && look.runs.len() == 2);
    note_becomes_a_comment(v);
}

fn note_becomes_a_comment(mut v: SheetsView) {
    let id = v.comments(0)[0].first.id.clone();
    v.comment(0, &CommentOp::Convert { on: id.clone(), date: "2026-01-02T03:04:05.00".into() }).unwrap();
    assert_eq!(says(&v, 0), ["B2: Ana Ünï 😀 check that"]);
    let back = open(&v.save().unwrap());
    assert_eq!(back.comments(0), v.comments(0));
    assert!(v.undo());
    assert_eq!(says(&v, 0), ["B2!: Ana Ünï 😀 check that"]);
}

#[test]
fn a_look_and_a_text_changed_at_once_both_stay() {
    let mut v = SheetsView::blank(Kind::Sheets);
    new_note(&mut v, "B2", "check this");
    let bytes = v.save().unwrap();
    for first in [0, 1] {
        let mut room = office_engine::collab::TestRoom::from_views((0..2).map(|_| open(&bytes)).collect());
        let bold = NoteLook { bold: Some(true), ..Default::default() };
        note(&mut room.views[0], "B2", |on| CommentOp::Format { on, range: Some((0, 5)), look: bold.clone() });
        note(&mut room.views[1], "B2", |on| CommentOp::Edit { on, post: None, text: "check that too".into() });
        room.send(first);
        room.send(1 - first);
        room.sync();
        for v in &mut room.views {
            let look = v.comments(0)[0].look.clone().unwrap();
            let runs: Vec<_> = look.runs.iter().map(|r| (r.text.as_str(), r.bold)).collect();
            assert_eq!(runs, [("Ana:", true), ("\n", false), ("check", true), (" that too", false)], "{first} first");
            assert_eq!(open(&v.save().unwrap()).comments(0), v.comments(0));
        }
    }
}

#[test]
fn a_note_made_a_comment_keeps_what_others_say() {
    let mut v = SheetsView::blank(Kind::Sheets);
    new_note(&mut v, "B2", "check this");
    let bytes = v.save().unwrap();
    let room = || office_engine::collab::TestRoom::from_views((0..2).map(|_| open(&bytes)).collect::<Vec<_>>());
    let id = open(&bytes).comments(0)[0].first.id.clone();
    let convert = CommentOp::Convert { on: id.clone(), date: "2026-01-02T03:04:05.00".into() };
    // Taking it back would leave nowhere for the answer.
    let mut r = room();
    r.views[0].comment(0, &convert).unwrap();
    r.sync();
    let (author, date) = ("Ben".to_string(), "2026-01-02T03:05:05.00".to_string());
    r.views[1].comment(0, &CommentOp::Reply { on: id.clone(), id: "{R}".into(), author, date, text: "Done".into() }).unwrap();
    r.sync();
    r.views[0].undo();
    r.sync();
    for v in &mut r.views {
        assert_eq!(says(v, 0), ["B2: Ana check this / Ben Done"]);
        assert_eq!(says(&open(&v.save().unwrap()), 0), says(v, 0));
    }
    for first in [0, 1] {
        let mut r = room();
        r.views[0].comment(0, &convert).unwrap();
        r.views[1].comment(0, &CommentOp::Edit { on: id.clone(), post: None, text: "check that".into() }).unwrap();
        r.send(first);
        r.send(1 - first);
        r.sync();
        assert_eq!(
            (says(&r.views[0], 0), says(&r.views[1], 0)),
            (vec!["B2: Ana check that".into()], vec!["B2: Ana check that".into()]),
            "{first}"
        );
        // Its cell cut and pasted meanwhile.
        let mut r = room();
        r.views[0].comment(0, &convert).unwrap();
        let v = &mut r.views[1];
        let source = Range::parse("B2").unwrap();
        let (text, cells) = v.copy(0, source, Some("cut"));
        v.cut(0, source, "cut".into());
        v.paste(0, Range::parse("D4").unwrap(), &text, cells);
        r.send(first);
        r.send(1 - first);
        r.sync();
        for v in &r.views {
            assert_eq!(says(v, 0), ["D4: Ana check this"], "{first} first");
        }
    }
}

#[test]
fn a_box_without_an_anchor_can_be_placed() {
    let mut v = SheetsView::blank(Kind::Sheets);
    new_note(&mut v, "B2", "check this");
    let mut e = Place::Comment.all(v.sheets()[0].origin.get().unwrap())[0].clone();
    comments::set_fill(&mut e, "FF0000");
    let shape = e.attr("shape").unwrap().replace("<x:Anchor>1, 15, 0, 2, 3, 15, 4, 1</x:Anchor>", "");
    assert!(!shape.contains("Anchor"));
    e.set_attr("", "shape", shape);
    assert_eq!(comments::note_box_of(&e).unwrap().anchor, [1, 15, 0, 2, 3, 15, 4, 1]);
    comments::set_anchor(&mut e, [2, 0, 1, 0, 4, 0, 5, 0]);
    assert_eq!(comments::note_box_of(&e).unwrap().anchor, [2, 0, 1, 0, 4, 0, 5, 0]);
}
