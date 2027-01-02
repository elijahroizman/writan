use office_core::model::{Kind, Origin};
use office_core::xml::{parse_element, Element};
use office_engine::collab::TestRoom;

use super::super::carried_sparks::all_sparks;
use super::super::comments::CommentOp;
use super::super::follow::{Place, PLACES};
use super::super::protect::ProtectionDraft;
use super::super::{ClipboardRange, FormatPatch, PasteKind};
use super::*;
use crate::rules::subtract;

fn at(cell: &str) -> CellRef {
    CellRef::parse(cell).unwrap()
}

fn range(cells: &str) -> Range {
    Range::parse(cells).unwrap()
}

/// A list in `A1:C8` with rows 3, 4 and 6 hidden by a filter, and a block under it, in `F11:G13` to copy.
fn list() -> SheetsView {
    let mut v = SheetsView::blank(Kind::Sheets);
    let rows = ["x\t1\t10", "y\t2\t20", "y\t3\t30", "x\t4\t40", "y\t5\t50", "x\t6\t60", "x\t7\t70"];
    v.paste(0, range("A1"), &format!("K\tN\tM\n{}", rows.join("\n")), None);
    v.paste(0, range("F11"), "a\t100\nb\t200\nc\t300", None);
    v.toggle_filter(0, range("A1")).unwrap();
    v.set_filter(0, at("A1"), &["y".into()], None).unwrap();
    v
}

/// What the cells of a column hold, from its second row.
fn column(v: &SheetsView, col: &str) -> String {
    (2..=9).map(|r| v.cell_info(0, at(&format!("{col}{r}"))).input).collect::<Vec<_>>().join(",")
}

#[test]
fn a_pasted_block_goes_on_the_rows_that_show() {
    for text in [true, false] {
        let mut v = list();
        let (copied, cells) = v.copy(0, range("F11:G13"), None);
        v.paste(0, range("B2"), &copied, cells.filter(|_| !text));
        assert_eq!(column(&v, "B"), "a,2,3,b,5,c,7,", "{text}");
        assert_eq!(column(&v, "C"), "100,20,30,200,50,300,70,", "{text}");
    }
}

/// Copies cells to others, by way of the clipboard.
fn copy(v: &mut SheetsView, from: &str, to: &str, kind: PasteKind) {
    let (text, cells) = v.copy(0, range(from), None);
    let cells = cells.map(|c| serde_json::from_str(&serde_json::to_string(&c).unwrap()).unwrap());
    v.paste_as(0, range(to), &text, cells, kind);
}

/// Every cell in use with its style, and the sheet's merged cells and rules.
fn all(v: &SheetsView) -> Vec<String> {
    let s = &v.sheets()[0];
    let mut out: Vec<String> = s
        .rows
        .iter()
        .flat_map(|r| r.cells.iter().map(|c| (CellRef::new(r.index, c.col), c.style.unwrap_or(0))))
        .map(|(c, style)| format!("{c} {style} {}", v.cell_info(0, c).input))
        .filter(|c| !c.ends_with(" 0 "))
        .collect();
    out.extend(s.merges.iter().map(Range::to_string));
    out.extend(about(v));
    out
}

/// Where a sheet's links, comments, rules and sparklines are, and the formulas in those.
fn about(v: &SheetsView) -> Vec<String> {
    fn formulas(e: &Element, out: &mut Vec<String>) {
        if matches!(e.local.as_str(), "formula" | "formula1" | "f") && e.elements().next().is_none() {
            out.push(e.text());
        }
        e.elements().for_each(|e| formulas(e, out));
    }
    let Some(root) = v.sheets()[0].origin.get() else { return Vec::new() };
    let mut out = Vec::new();
    for place in PLACES {
        out.extend(place.all(root).into_iter().map(|e| {
            let mut said: Vec<String> = place.area(e).iter().map(Range::to_string).collect();
            formulas(e, &mut said);
            format!("{place:?} {}", said.join(" "))
        }));
    }
    let sparks = Place::Spark.all(root).into_iter().flat_map(all_sparks);
    out.extend(sparks.map(|(at, f)| format!("Spark {at} {f}")));
    out.sort();
    out
}

fn note(cell: &str, id: &str) -> CommentOp {
    CommentOp::Add {
        row: at(cell).row,
        col: at(cell).col,
        note: true,
        id: id.into(),
        author: "Ana".into(),
        date: "2026-01-02T03:04:05Z".into(),
        text: cell.into(),
    }
}

fn shown_all(v: &mut SheetsView) {
    v.clear_filter(0, at("A1")).unwrap();
}

#[test]
fn rows_count_past_the_hidden_ones_and_back() {
    let mut v = SheetsView::blank(Kind::Sheets);
    let keys: Vec<&str> = (0..60u32).map(|r| if r * r % 7 < 3 { "x" } else { "y" }).collect();
    v.paste(0, range("A1"), &format!("K\n{}", keys.join("\n")), None);
    v.toggle_filter(0, range("A1")).unwrap();
    v.set_filter(0, at("A1"), &["y".into()], None).unwrap();
    for from in 0..62 {
        let landing = v.landing(0, from);
        let shown: Vec<u32> = (from..80).filter(|&r| r == 0 || r > 60 || keys[r as usize - 1] == "x").collect();
        for (i, &row) in shown.iter().enumerate() {
            let counted = from + i as u32;
            assert_eq!((landing.row(counted), landing.counted(row)), (row, counted), "{from}");
            assert!(!landing.hides(row));
            let block = Range { start: CellRef::new(from, 1), end: CellRef::new(counted, 2) };
            let rows: Vec<u32> = landing.parts(block).iter().flat_map(|p| p.start.row..=p.end.row).collect();
            assert_eq!(rows, shown[..=i], "{from}");
        }
        assert_eq!(landing.row(landing.last()), crate::MAX_ROWS - 1);
    }
}

#[test]
fn hidden_rows_keep_what_they_have_through_save_and_undo() {
    for kind in [PasteKind::All, PasteKind::Values] {
        let mut v = list();
        let was = all(&v);
        copy(&mut v, "F11:G13", "B2", kind);
        let rows = ["a,2,3,b,5,c,7,", "100,20,30,200,50,300,70,"];
        assert_eq!([column(&v, "B"), column(&v, "C")], rows);
        let mut back = SheetsView::open(&v.save().unwrap(), "Book.xlsx").unwrap();
        assert_eq!([column(&back, "B"), column(&back, "C")], rows);
        shown_all(&mut back);
        assert_eq!([column(&back, "B"), column(&back, "C")], rows);
        let now = all(&v);
        assert!(v.undo());
        assert_eq!(all(&v), was);
        assert!(v.redo());
        assert_eq!(all(&v), now);
    }
}

#[test]
fn formulas_are_about_the_row_they_land_on() {
    let mut v = list();
    for r in 11..=13 {
        v.set_input(0, at(&format!("H{r}")), &format!("=F{r}&G$11"));
    }
    copy(&mut v, "H11:H13", "D2", PasteKind::All);
    assert_eq!(column(&v, "D"), "=B2&C$11,,,=B5&C$11,,=B7&C$11,,");
    assert_eq!(v.cell_info(0, at("D7")).display, "6");
    copy(&mut v, "H11:H13", "E2", PasteKind::Values);
    assert_eq!(column(&v, "E"), "a100,,,b100,,c100,,");
}

#[test]
fn a_list_copies_to_its_own_rows_and_on_past_its_end() {
    let mut v = list();
    // Only the rows that show are copied, and each goes back on its own.
    (2..=8).for_each(|r| v.set_input(0, at(&format!("D{r}")), &format!("=B{r}*2")));
    copy(&mut v, "B2:D8", "B2", PasteKind::All);
    assert_eq!((column(&v, "B"), column(&v, "D")), ("1,2,3,4,5,6,7,".into(), "=B2*2,=B3*2,=B4*2,=B5*2,=B6*2,=B7*2,=B8*2,".into()));
    copy(&mut v, "B2:D8", "J2", PasteKind::All);
    assert_eq!((column(&v, "J"), column(&v, "L")), ("1,,,4,,6,7,".into(), "=J2*2,,,=J5*2,,=J7*2,=J8*2,".into()));
    copy(&mut v, "F11:G13", "B7", PasteKind::All);
    assert_eq!(column(&v, "B"), "1,2,3,4,5,a,b,c");
}

#[test]
fn a_block_repeats_over_the_selected_rows_that_show() {
    let mut v = list();
    // Rows 2, 5, 7 and 8, which is the block twice.
    copy(&mut v, "F11:F12", "B2:C8", PasteKind::All);
    assert_eq!((column(&v, "B"), column(&v, "C")), ("a,2,3,b,5,a,b,".into(), "a,20,30,b,50,a,b,".into()));
    // Three that show aren't a whole number of blocks, though the six with the hidden ones are.
    let mut v = list();
    copy(&mut v, "F11:F12", "B2:B7", PasteKind::All);
    assert_eq!(column(&v, "B"), "a,2,3,b,5,6,7,");
}

#[test]
fn rows_hidden_by_hand_are_pasted_over_as_before() {
    let mut v = list();
    v.toggle_filter(0, range("A1")).unwrap();
    v.hide_lines(0, true, 2..=3, true).unwrap();
    copy(&mut v, "F11:F13", "B2", PasteKind::All);
    assert_eq!(column(&v, "B"), "a,b,c,4,5,6,7,");
}

#[test]
fn formats_links_comments_and_rules_land_with_their_cells() {
    let mut v = list();
    v.format(0, range("F11:F12"), &FormatPatch { bold: Some(true), ..Default::default() });
    v.format(0, range("B2:B8"), &FormatPatch { italic: Some(true), ..Default::default() });
    v.set_link(0, range("F11:F13"), Some("https://a.example")).unwrap();
    for (cell, id) in [("F12", "{1}"), ("B3", "{2}"), ("B5", "{3}")] {
        v.comment(0, &note(cell, id)).unwrap();
    }
    let xml = v.sheets()[0].origin.get().unwrap().to_xml_string();
    let rules = r#"<conditionalFormatting sqref="F11:F13"><cfRule type="expression" priority="1"><formula>F11&gt;$G11</formula></cfRule></conditionalFormatting><dataValidations count="2"><dataValidation type="custom" sqref="F11:F13"><formula1>LEN(F11)&gt;0</formula1></dataValidation><dataValidation type="custom" sqref="B2:B8"><formula1>B2&gt;0</formula1></dataValidation></dataValidations><hyperlinks"#;
    let spark = r#"<extLst><ext uri="{05C60535-1F16-4fd2-B633-F4F36F0B64E0}" xmlns:x14="http://schemas.microsoft.com/office/spreadsheetml/2009/9/main"><x14:sparklineGroups xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main"><x14:sparklineGroup><x14:sparklines><x14:sparkline><xm:f>Sheet1!G13:H13</xm:f><xm:sqref>F13</xm:sqref></x14:sparkline></x14:sparklines></x14:sparklineGroup></x14:sparklineGroups></ext></extLst></worksheet>"#;
    let xml = xml.replacen("<hyperlinks", rules, 1).replace("</worksheet>", spark);
    v.sheets_mut()[0].origin = Origin::new(parse_element(&xml).unwrap());
    let was = all(&v);
    copy(&mut v, "F11:F13", "B2", PasteKind::All);
    let look = |v: &SheetsView, cell: &str| {
        let f = crate::excel(v.doc()).unwrap().styles.format(v.sheets()[0].cell(at(cell)).and_then(|c| c.style).unwrap_or(0));
        (f.font.bold, f.font.italic)
    };
    let looks = ["B2", "B3", "B4", "B5", "B6", "B7", "B8"].map(|c| look(&v, c));
    let (bold, italic, plain) = ((true, false), (false, true), (false, false));
    assert_eq!(looks, [bold, italic, italic, bold, italic, plain, italic]);
    let there = [
        "Comment B3",
        "Comment B5",
        "Comment F12",
        "Format B2 B5 B7 F11:F13 B2>$G2",
        "Link B2",
        "Link B5",
        "Link B7",
        "Link F11:F13",
        "Spark B7 Sheet1!C7:D7",
        "Spark F13 Sheet1!G13:H13",
        "Validation B2 B5 B7 F11:F13 LEN(B2)>0",
        "Validation B3:B4 B6 B8 B3>0",
    ];
    assert_eq!(about(&v), there);
    let notes: Vec<String> = v.comments(0).iter().map(|c| format!("{} {}", CellRef::new(c.row, c.col), c.first.text)).collect();
    assert!(notes.contains(&"B5 F12".to_string()) && notes.contains(&"B3 B3".to_string()), "{notes:?}");
    let back = SheetsView::open(&v.save().unwrap(), "Book.xlsx").unwrap();
    assert_eq!(about(&back), there);
    assert!(v.undo());
    assert_eq!(all(&v), was);
}

#[test]
fn merged_cells_land_whole_or_not_at_all() {
    let mut v = list();
    v.toggle_merge(0, range("F11:G11"));
    v.toggle_merge(0, range("F12:F13"));
    let merges = |v: &SheetsView| v.sheets()[0].merges.iter().map(Range::to_string).filter(|m| !m.starts_with('F')).collect::<Vec<_>>();
    let was = all(&v);
    // Rows 5 and 7 have a hidden one between them.
    copy(&mut v, "F11:G13", "J2", PasteKind::All);
    assert_eq!(merges(&v), ["J2:K2"]);
    assert_eq!(column(&v, "J"), "a,,,b,,,,");
    assert!(v.undo());
    assert_eq!(all(&v), was);
    // Rows 7 and 8 don't.
    copy(&mut v, "F11:G13", "J5", PasteKind::All);
    assert_eq!(merges(&v), ["J5:K5", "J7:J8"]);
}

/// Cuts cells: what's on the clipboard then, as often as it's pasted.
fn cut(v: &mut SheetsView, from: &str) -> impl Fn() -> (String, Option<ClipboardRange>) {
    let (text, cells) = v.copy(0, range(from), Some("cut"));
    let cells = serde_json::to_string(&cells.unwrap()).unwrap();
    v.cut(0, range(from), "cut".into());
    move || (text.clone(), Some(serde_json::from_str(&cells).unwrap()))
}

/// What stops a cut from being pasted.
fn stops(v: &mut SheetsView, to: &str, clipboard: &impl Fn() -> (String, Option<ClipboardRange>)) -> Option<PasteStop> {
    let (text, cells) = clipboard();
    v.paste_stops(0, range(to), &text, cells.as_ref(), PasteKind::All)
}

#[test]
fn cut_cells_dont_go_where_a_filter_hides_rows() {
    let mut v = list();
    v.set_input(0, at("I1"), "=SUM(G11:G13)");
    let clipboard = cut(&mut v, "F11:G13");
    let was = all(&v);
    assert_eq!(stops(&mut v, "B2", &clipboard), Some(PasteStop::Filter));
    let (text, cells) = clipboard();
    v.paste(0, range("B2"), &text, cells);
    assert_eq!(all(&v), was);
    // They still move elsewhere with what refers to them, and there once the rows show.
    assert_eq!(stops(&mut v, "B7", &clipboard), None);
    let (text, cells) = clipboard();
    v.paste(0, range("B7"), &text, cells);
    assert_eq!((column(&v, "B"), v.cell_info(0, at("I1")).input), ("1,2,3,4,5,a,b,c".into(), "=SUM(C7:C9)".into()));
    assert!(v.undo());
    assert_eq!(all(&v), was);
    let mut v = list();
    let (text, cells) = cut(&mut v, "F11:G13")();
    shown_all(&mut v);
    v.paste(0, range("B2"), &text, cells);
    assert_eq!(column(&v, "B"), "a,b,c,4,5,6,7,");
}

#[test]
fn cut_columns_of_a_filtered_list_move_sideways() {
    let mut v = list();
    let clipboard = cut(&mut v, "B2:C8");
    assert_eq!(stops(&mut v, "C2", &clipboard), None);
    let (text, cells) = clipboard();
    v.paste(0, range("C2"), &text, cells);
    assert_eq!((column(&v, "B"), column(&v, "D")), (",,,,,,,".into(), "10,20,30,40,50,60,70,".into()));
    // But not over anything in a hidden row, whatever it is.
    for what in ["text", "format", "note", "merge"] {
        let mut v = list();
        match what {
            "text" => v.set_input(0, at("J4"), "hidden"),
            "format" => v.format(0, range("J4"), &FormatPatch { bold: Some(true), ..Default::default() }),
            "note" => v.comment(0, &note("J4", "{1}")).unwrap(),
            _ => v.toggle_merge(0, range("J4:K4")),
        }
        let clipboard = cut(&mut v, "B2:B8");
        let was = all(&v);
        assert_eq!(stops(&mut v, "J2", &clipboard), Some(PasteStop::Filter), "{what}");
        let (text, cells) = clipboard();
        v.paste(0, range("J2"), &text, cells);
        assert_eq!(all(&v), was, "{what}");
    }
}

#[test]
fn cut_cells_pasted_as_values_or_in_another_workbook_skip_hidden_rows() {
    let mut v = list();
    let clipboard = cut(&mut v, "F11:G13");
    let (text, cells) = clipboard();
    v.paste_as(0, range("B2"), &text, cells, PasteKind::Values);
    assert_eq!((column(&v, "B"), column(&v, "F")), ("a,2,3,b,5,c,7,".into(), ",,,,,,,".into()));
    let mut other = list();
    let (text, cells) = clipboard();
    assert_eq!(other.paste_as(0, range("B2"), &text, cells, PasteKind::All).as_deref(), Some("cut"));
    assert_eq!(column(&other, "B"), "a,2,3,b,5,c,7,");
}

#[test]
fn a_paste_past_hidden_rows_is_the_same_on_every_copy() {
    let mut v = list();
    v.toggle_merge(0, range("F11:G11"));
    v.set_link(0, range("F11:F13"), Some("https://a.example")).unwrap();
    let bytes = v.save().unwrap();
    for first in [0, 1] {
        let mut room = TestRoom::from_views((0..2).map(|_| SheetsView::open(&bytes, "Book.xlsx").unwrap()).collect());
        let was = all(&room.views[0]);
        // Meanwhile someone changes a hidden row, and shows them all.
        copy(&mut room.views[0], "F11:G13", "B2", PasteKind::All);
        room.views[1].set_input(0, at("B3"), "theirs");
        shown_all(&mut room.views[1]);
        room.send(first);
        room.send(1 - first);
        room.sync();
        assert_eq!(all(&room.views[0]), all(&room.views[1]), "{first}");
        assert_eq!(column(&room.views[1], "B"), "a,theirs,3,b,5,c,7,", "{first}");
        assert!(room.views[0].undo());
        room.sync();
        assert_eq!(all(&room.views[0]), all(&room.views[1]), "{first}");
        let now: Vec<String> = was.iter().map(|c| if c == "B3 0 2" { "B3 0 theirs".into() } else { c.clone() }).collect();
        assert_eq!(all(&room.views[0]), now, "{first}");
    }
}

#[test]
fn a_block_stops_at_the_sheets_last_row() {
    let mut v = list();
    let (last, over) = (crate::MAX_ROWS, crate::MAX_ROWS - 1);
    copy(&mut v, "F11:G13", &format!("B{over}"), PasteKind::All);
    assert_eq!(v.cell_info(0, at(&format!("B{last}"))).input, "b");
    assert_eq!(v.sheets()[0].rows.last().unwrap().index, last - 1);
}

/// A cut takes its hidden rows too, which would push the ones that show off their own.
#[test]
fn cut_rows_that_were_hidden_stay_with_the_others() {
    // The second as when someone else's change came in since, or it was pasted before.
    let ways =
        [("values", PasteKind::Values), ("the cut is forgotten", PasteKind::All), ("text", PasteKind::Values), ("text", PasteKind::All)];
    for (way, kind) in ways {
        let mut v = list();
        v.format(0, range("B2:B8"), &FormatPatch { bold: Some(true), ..Default::default() });
        let clipboard = cut(&mut v, "B2:B8");
        if kind == PasteKind::All {
            v.pending_cut = None;
        }
        let was = all(&v);
        let mut paste = |to: &str| {
            let (text, cells) = clipboard();
            // As Windows has it, and as the page gives it once another app may have copied something.
            let text = text.replace('\n', "\r\n");
            let cells = cells.filter(|_| way != "text");
            let stop = v.paste_stops(0, range(to), &text, cells.as_ref(), kind);
            v.paste_as(0, range(to), &text, cells, kind);
            let now = (stop, all(&v) == was, column(&v, &to[..1]));
            if all(&v) != was {
                v.undo();
            }
            now
        };
        // Over other values, and where other rows are hidden.
        assert_eq!(paste("C2"), (Some(PasteStop::Filter), true, "10,20,30,40,50,60,70,".into()), "{way}");
        assert_eq!(paste("J3").0, Some(PasteStop::Filter), "{way}");
        for to in ["J2", "B2"] {
            assert_eq!(paste(to), (None, false, "1,2,3,4,5,6,7,".into()), "{way} {to}");
        }
    }
}

/// Where other cells were cut, what's in the same place on another sheet isn't theirs.
#[test]
fn rows_cut_in_another_workbook_leave_what_empty_hidden_cells_have() {
    let mut from = list();
    let clipboard = cut(&mut from, "B2:B8");
    for what in ["nothing", "format", "note"] {
        let mut to = list();
        to.clear(0, range("B2:B8"));
        match what {
            "format" => to.format(0, range("B3"), &FormatPatch { bold: Some(true), ..Default::default() }),
            "note" => to.comment(0, &note("B3", "{1}")).unwrap(),
            _ => {}
        }
        let stop = (what != "nothing").then_some(PasteStop::Filter);
        assert_eq!(stops(&mut to, "B2", &clipboard), stop, "{what}");
        // Values leave it alone.
        let (text, cells) = clipboard();
        assert_eq!(to.paste_stops(0, range("B2"), &text, cells.as_ref(), PasteKind::Values), None, "{what}");
    }
}

#[test]
fn a_block_from_a_hidden_row_on_starts_at_the_next_that_shows() {
    let mut v = list();
    copy(&mut v, "F11:F12", "B3:B4", PasteKind::All);
    assert_eq!(column(&v, "B"), "1,2,3,a,5,b,7,");
}

#[test]
fn a_tables_own_filter_keeps_its_hidden_rows() {
    let mut v = SheetsView::blank(Kind::Sheets);
    v.paste(0, range("A1"), "K\tN\nx\t1\ny\t2\nx\t3", None);
    v.paste(0, range("F11"), "7\n8", None);
    v.create_table(0, range("A1:B4")).unwrap();
    v.set_filter(0, at("A1"), &["y".into()], None).unwrap();
    copy(&mut v, "F11:F12", "B2", PasteKind::All);
    assert_eq!(column(&v, "B"), "7,2,8,,,,,");
}

#[test]
fn only_cells_that_would_change_can_stop_a_paste() {
    let protected = |unlocked: &[&str]| {
        let mut v = list();
        for cells in unlocked {
            v.format(0, range(cells), &FormatPatch { locked: Some(false), ..Default::default() });
        }
        v.protect(0, &ProtectionDraft { on: true, ..Default::default() }).unwrap();
        v
    };
    // The hidden rows are locked, and so is what's under the list.
    let mut v = protected(&["A2:J2", "A5:J5", "A7:J8"]);
    let (text, cells) = v.copy(0, range("F11:F13"), None);
    for cells in [cells, None] {
        let mut stop = |to: &str| v.paste_stops(0, range(to), &text, cells.as_ref(), PasteKind::All);
        assert_eq!((stop("B2"), stop("B7"), stop("B3")), (None, Some(PasteStop::Locked), None));
    }
    // A cut goes on the hidden rows too, in one piece. So it ends with the list.
    let mut v = protected(&["A2:J8"]);
    let clipboard = cut(&mut v, "B2:B8");
    assert_eq!(stops(&mut v, "J2", &clipboard), None);
    let mut v = protected(&["A2:J2", "A5:J5", "A7:J8"]);
    let clipboard = cut(&mut v, "B2:B8");
    assert_eq!(stops(&mut v, "J2", &clipboard), Some(PasteStop::Locked));
}

#[test]
fn what_many_cuts_leave_is_what_each_leaves_of_the_last() {
    let rows = |a: u32, b: u32, c: u32, d: u32| Range { start: CellRef::new(a, c), end: CellRef::new(b, d) };
    let areas = [rows(0, 40, 0, 5), rows(3, 3, 2, 2), rows(7, 20, 4, 9), rows(50, 60, 0, 1)];
    let mut seed = 7u32;
    let mut next = |n: u32| {
        seed = seed.wrapping_mul(1_103_515_245).wrapping_add(12_345);
        (seed >> 16) % n
    };
    for _ in 0..500 {
        let (mut cuts, mut row) = (Vec::new(), next(6));
        while row < 60 {
            let (end, col) = (row + next(4), next(8));
            cuts.push(rows(row, end, col, col + next(4)));
            row = end + 1 + next(5);
        }
        let mut left = areas.to_vec();
        for c in &cuts {
            left = left.into_iter().flat_map(|r| subtract(r, *c)).collect();
        }
        let sorted = |mut all: Vec<Range>| {
            all.sort_by_key(|r| (r.start.row, r.start.col, r.end.row, r.end.col));
            all
        };
        assert_eq!(sorted(minus(&areas, &cuts)), sorted(left), "{cuts:?}");
    }
}
