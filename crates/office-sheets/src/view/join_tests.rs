use office_core::model::{Kind, Origin};
use office_core::xml::{ns, parse_element};
use office_engine::collab::TestRoom;

use super::super::on_demand;
use super::*;
use crate::conditional::{Look, Rules};

const X14: &str = "http://schemas.microsoft.com/office/spreadsheetml/2009/9/main";

fn at(cell: &str) -> CellRef {
    CellRef::parse(cell).unwrap()
}

fn range(cells: &str) -> Range {
    Range::parse(cells).unwrap()
}

/// A list with one rule on `on`.
fn rule(on: &str, rank: i64, kind: &str, dxf: usize, inside: &str) -> String {
    format!(
        r#"<conditionalFormatting sqref="{on}"><cfRule type="{kind}" dxfId="{dxf}" priority="{rank}">{inside}</cfRule></conditionalFormatting>"#
    )
}

/// A rule with a formula.
fn when(on: &str, rank: i64, dxf: usize, formula: &str) -> String {
    rule(on, rank, "expression", dxf, &format!("<formula>{}</formula>", formula.replace('<', "&lt;").replace('>', "&gt;")))
}

fn above(on: &str, rank: i64, dxf: usize, value: u32) -> String {
    rule(on, rank, "cellIs\" operator=\"greaterThan", dxf, &format!("<formula>{value}</formula>"))
}

/// A workbook whose first sheet has numbers in `A1:D12` and these rules. Formats 0 and 2 are the same red twice, as
/// Excel leaves them, 1 is a green fill and 3 is bold.
fn book(rules: &str) -> SheetsView {
    let mut v = SheetsView::blank(Kind::Sheets);
    for row in 0..12 {
        for col in 0..4 {
            v.set_input(0, CellRef::new(row, col), &((row * 7 + col * 5) % 11).to_string());
        }
    }
    let mut pkg = office_core::opc::Package::read(&v.save().unwrap()).unwrap();
    let part = "xl/worksheets/sheet1.xml";
    let xml = String::from_utf8(pkg.part(part).unwrap().to_vec()).unwrap();
    pkg.replace(part, xml.replace("</sheetData>", &format!("</sheetData>{rules}")).into_bytes()).unwrap();
    let red = r#"<dxf><font><color rgb="FFFF0000"/></font></dxf>"#;
    let green = r#"<dxf><fill><patternFill><bgColor rgb="FF00FF00"/></patternFill></fill></dxf>"#;
    let dxfs = format!(r#"<dxfs count="4">{red}{green}{red}<dxf><font><b/></font></dxf></dxfs>"#);
    let styles = String::from_utf8(pkg.part("xl/styles.xml").unwrap().to_vec()).unwrap();
    let styles = match styles.contains(r#"<dxfs count="0"/>"#) {
        true => styles.replace(r#"<dxfs count="0"/>"#, &dxfs),
        false => styles.replace("</cellStyles>", &format!("</cellStyles>{dxfs}")),
    };
    pkg.replace("xl/styles.xml", styles.into_bytes()).unwrap();
    SheetsView::open(&pkg.to_bytes().unwrap(), "Book.xlsx").unwrap()
}

/// Each rule's cells, priority and formulas, in order of priority.
fn rules(v: &SheetsView) -> Vec<String> {
    let Some(root) = v.sheets()[0].origin.get() else { return Vec::new() };
    let mut out = Vec::new();
    for place in [Place::Format, Place::ExtFormat] {
        for list in place.all(root) {
            for rule in list.elements().filter(|e| e.local == "cfRule") {
                let mut said = Vec::new();
                formulas(rule, &mut said);
                let rank: i64 = rule.attr("priority").map_or(99, |r| r.parse().unwrap());
                out.push((rank, format!("{} {rank} {}", sqref(&place.area(list)), said.join(" "))));
            }
        }
    }
    out.sort();
    out.into_iter().map(|r| r.1).collect()
}

/// [`rules`] in the order of the file, which every copy has to have too: what a change is checked against is the
/// sheet's markup.
fn in_order(v: &SheetsView) -> Vec<String> {
    let lists = v.sheets()[0].origin.get().map_or(Vec::new(), |root| Place::Format.all(root));
    let one = |list: &Element| {
        let mut said = Vec::new();
        formulas(list, &mut said);
        format!("{} {:?} {}", sqref(&Place::Format.area(list)), ranks(list).flatten().collect::<Vec<_>>(), said.join(" "))
    };
    lists.into_iter().map(one).collect()
}

fn found(v: &SheetsView) -> Vec<(usize, String)> {
    v.split_rules(0, 50).into_iter().map(|s| (s.pieces, s.range)).collect()
}

fn join_all(v: &mut SheetsView) -> usize {
    for n in 0.. {
        let Some(next) = v.split_rules(0, 1).pop() else { return n };
        v.join_rule(0, &next.id).unwrap();
    }
    0
}

/// How every cell looks.
fn looks(v: &SheetsView) -> Vec<Option<Look>> {
    let rules = Rules::read(&v.doc, 0, None);
    let cells = (0..14).flat_map(|r| (0..6).map(move |c| CellRef::new(r, c)));
    cells.map(|c| rules.look(&v.doc, c).filter(|l| *l != Look::default())).collect()
}

/// The same where a rule's formulas count from the corner of all its cells, as in Excel.
fn excel_looks(v: &SheetsView) -> Vec<Option<Look>> {
    let mut doc = v.doc.clone();
    let mut root = v.sheets()[0].origin.get().unwrap().clone();
    let mut apart = Vec::new();
    for list in Place::Format.all(&root) {
        let area = Place::Format.area(list);
        let corner = CellRef::new(area.iter().map(|r| r.start.row).min().unwrap(), area.iter().map(|r| r.start.col).min().unwrap());
        for r in area {
            let by = (i64::from(r.start.row) - i64::from(corner.row), i64::from(r.start.col) - i64::from(corner.col));
            apart.push(Place::Format.covering(list, &[r], &|f| crate::formula::shift(f, by.0, by.1).unwrap()));
        }
    }
    root.remove_children(ns::X, "conditionalFormatting");
    apart.into_iter().for_each(|e| _ = root.push(e));
    if let office_core::model::Body::Workbook { sheets } = &mut doc.body {
        sheets[0].origin = Origin::new(root);
    }
    looks(&SheetsView::scratch(doc, Kind::Sheets))
}

#[test]
fn a_rule_in_pieces_is_one_again_and_saves_for_excel() {
    // As Excel leaves it once the sixth row was copied in above: two formats that are the same, and two rules each.
    let two = |on: &str, rank: i64, dxf: usize, first: u32| {
        when(on, rank, dxf, &format!("$B{first}>5")).replace("</conditionalFormatting>", "")
            + &above("X", rank + 1, 3, 4).replace(r#"<conditionalFormatting sqref="X">"#, "")
    };
    let mut v = book(&(two("A2:D5 A7:D12", 3, 0, 2) + &two("A6:D6", 1, 2, 6)));
    let (was, looked, saved) = (rules(&v), looks(&v), v.sheets()[0].origin.get().unwrap().to_xml_string());
    assert!(looked.iter().any(Option::is_some));
    assert_eq!(found(&v), [(2, "A2:D12".into()), (2, "A2:D12".into())]);
    let first = v.split_rules(0, 50).remove(0);
    assert_eq!((first.row, first.col, v.conditional_rules(0).iter().any(|r| r.id == first.id)), (1, 0, true));
    assert_eq!(v.split_rules(0, 1).len(), 1);
    v.join_rule(0, &first.id).unwrap();
    assert_eq!(rules(&v), ["A2:D12 1 $B2>5", "A6:D6 2 4", "A2:D5 A7:D12 4 4"]);
    assert_eq!(looks(&v), looked);
    assert_eq!(join_all(&mut v), 1);
    assert_eq!(rules(&v), ["A2:D12 1 $B2>5", "A2:D12 2 4"]);
    assert_eq!(looks(&v), looked);
    assert!(v.join_rule(0, "m0").is_err());
    let back = SheetsView::open(&v.save().unwrap(), "Book.xlsx").unwrap();
    assert_eq!((rules(&back), looks(&back), found(&back)), (rules(&v), looked, vec![]));
    // Each is one undo, which leaves the sheet's markup as it was.
    assert!(v.undo() && v.undo());
    assert_eq!((rules(&v), v.sheets()[0].origin.get().unwrap().to_xml_string()), (was, saved));
    assert!(v.redo() && v.redo());
    assert_eq!(rules(&v).len(), 2);
}

#[test]
fn rules_are_joined_only_when_they_say_the_same_of_their_own_cells() {
    // Relative references count from each one's first cell.
    for (a, b, same) in [
        ("A1>B1", "A7>B7", true),
        ("A1>B1", "A1>B1", false),
        ("A1>$B$1", "A7>$B$1", true),
        ("A1>B$1", "A7>B$7", false),
        ("SUM($A1:B1)>5", "SUM($A7:B7)>5", true),
        ("A2>3", "A8>3", true),
        // Off the sheet, or not something Writan can read.
        ("A1048576>3", "A6>3", false),
        ("A1>#REF!", "A7>#REF!", true),
        ("A1>\"", "A1>\"", false),
    ] {
        let v = book(&(when("A1:D6", 1, 0, a) + &when("A7:D12", 2, 0, b)));
        assert_eq!(!found(&v).is_empty(), same, "{a} {b}");
    }
    // Another condition, format or setting is another rule.
    let one = above("A1:D6", 1, 0, 4);
    for (other, same) in [
        (above("A7:D12", 2, 2, 4), true),
        (above("A7:D12", 2, 1, 4), false),
        (above("A7:D12", 2, 0, 5), false),
        (above("A7:D12", 2, 0, 4).replace("greaterThan", "lessThan"), false),
        (above("A7:D12", 2, 0, 4).replace("priority", r#"stopIfTrue="1" priority"#), false),
        // One in a PivotTable, with more to it, or with no number of its own.
        (above("A7:D12", 2, 0, 4).replace("sqref", r#"pivot="1" sqref"#), false),
        (above("A7:D12", 2, 0, 4).replace("</cfRule>", "<extLst/></cfRule>"), false),
        (above("A7:D12", 1, 0, 4), false),
        (above("A7:D12", 2, 0, 4).replace(r#" priority="2""#, ""), false),
    ] {
        assert_eq!(!found(&book(&(one.clone() + &other))).is_empty(), same, "{other}");
    }
}

#[test]
fn rules_about_all_their_cells_stay_apart() {
    let scale = r#"<colorScale><cfvo type="min"/><cfvo type="max"/><color rgb="FFFF0000"/><color rgb="FF00FF00"/></colorScale>"#;
    let bar = r#"<dataBar><cfvo type="min"/><cfvo type="max"/><color rgb="FF638EC6"/></dataBar>"#;
    let icons = r#"<iconSet><cfvo type="percent" val="0"/><cfvo type="percent" val="33"/><cfvo type="percent" val="67"/></iconSet>"#;
    for (kind, inside) in [
        ("colorScale", scale),
        ("dataBar", bar),
        ("iconSet", icons),
        ("top10\" rank=\"3", ""),
        ("aboveAverage", ""),
        ("duplicateValues", ""),
        ("uniqueValues", ""),
    ] {
        let v = book(&(rule("A1:A6", 1, kind, 0, inside) + &rule("A7:A12", 2, kind, 0, inside)));
        assert_eq!((rules(&v).len(), found(&v)), (2, vec![]), "{kind}");
    }
}

#[test]
fn a_joined_rule_keeps_its_place_among_the_others() {
    let pieces = |a: i64, b: i64| above("A1:B6", a, 0, 3) + &above("A7:B12", b, 2, 3);
    for (others, a, b, rank) in [
        // Between them, on cells of neither, of the first and of the second.
        (above("C1:D12", 2, 1, 1), 1, 3, Some(1)),
        (above("A1:A3", 2, 1, 1), 1, 3, Some(1)),
        (above("A8:A9", 2, 1, 1), 1, 3, Some(3)),
        (above("A6:A7", 2, 1, 1), 1, 3, None),
        // One on each.
        (above("A1", 2, 1, 1) + &above("A12", 3, 1, 1), 1, 4, None),
        (above("A12", 2, 1, 1) + &above("A1", 3, 1, 1), 1, 4, None),
        // Before or after both.
        (above("A1:B12", 1, 1, 1) + &above("A1:B12", 9, 1, 1), 2, 3, Some(2)),
        // Color scales count too, and rules of the 2010 extension.
        (rule("A6:A7", 2, "duplicateValues", 1, ""), 1, 3, None),
    ] {
        let mut v = book(&(pieces(a, b) + &others));
        let (was, looked) = (rules(&v).len(), looks(&v));
        let joined = join_all(&mut v);
        assert_eq!((joined, rules(&v).len()), (usize::from(rank.is_some()), was - joined), "{others}");
        assert_eq!(looks(&v), looked, "{others}");
        if let Some(rank) = rank {
            assert!(rules(&v).contains(&format!("A1:B12 {rank} 3")), "{:?}", rules(&v));
        }
    }
    // The last piece has no room, which doesn't keep the others apart.
    let mut v = book(&(pieces(1, 3) + &above("C1:C12", 9, 0, 3) + &above("B1:C2", 5, 1, 1)));
    let looked = looks(&v);
    assert_eq!((found(&v), join_all(&mut v), looks(&v)), (vec![(2, "A1:B12".into())], 1, looked));
    let ext = |on: &str, rank: i64, n: u32, formula: &str| {
        format!(
            r#"<x14:conditionalFormatting xmlns:xm="http://schemas.microsoft.com/office/excel/2006/main"><x14:cfRule type="expression" priority="{rank}" id="{{0000000{n}-0000-4000-8000-000000000000}}"><xm:f>{formula}</xm:f><x14:dxf><font><b/></font></x14:dxf></x14:cfRule><xm:sqref>{on}</xm:sqref></x14:conditionalFormatting>"#
        )
    };
    let list = |rules: String| {
        format!(
            r#"<extLst><ext uri="{{78C0D931-6437-407d-A8EE-F0AAD7539E65}}" xmlns:x14="{X14}"><x14:conditionalFormattings>{rules}</x14:conditionalFormattings></ext></extLst>"#
        )
    };
    let with_ext = |v: &mut SheetsView, rules: String| {
        let mut root = v.sheets()[0].origin.get().unwrap().clone();
        let scoped = list(rules).replacen("<extLst>", &format!(r#"<extLst xmlns="{}">"#, ns::X), 1);
        root.push(parse_element(&scoped).unwrap());
        v.sheets_mut()[0].origin = Origin::new(root);
    };
    let mut v = book(&pieces(1, 3));
    with_ext(&mut v, ext("A6:A7", 2, 1, "Sheet1!A6&gt;1"));
    assert_eq!(found(&v), []);
    // Those are joined too, as one of them, with its id.
    let mut v = book("");
    with_ext(&mut v, ext("A1:B6", 1, 1, "Sheet1!A1&gt;1") + &ext("A7:B12", 2, 2, "Sheet1!A7&gt;1"));
    let looked = looks(&v);
    assert_eq!((join_all(&mut v), rules(&v), looks(&v)), (1, vec!["A1:B12 1 Sheet1!A1>1".into()], looked));
    let back = SheetsView::open(&v.save().unwrap(), "Book.xlsx").unwrap();
    assert_eq!(rules(&back), rules(&v));
    let xml = v.sheets()[0].origin.get().unwrap().to_xml_string();
    assert!(xml.matches("{00000001-").count() == 1 && xml.contains("</x14:cfRule><xm:sqref>"), "{xml}");
}

#[test]
fn only_cells_side_by_side_are_one_rule() {
    for (all, out) in [
        (vec!["A1:A4", "A5", "A6:A9"], vec![(3, "A1:A9")]),
        // Apart, or only corner to corner.
        (vec!["A1:A4", "A6:A9"], vec![]),
        (vec!["A1:A4", "B5:B9"], vec![]),
        (vec!["A1:A4", "C1:C4"], vec![]),
        // Two of them, each in pieces.
        (vec!["A1:A4", "A5:A9", "C1:C4", "C5:C9"], vec![(2, "A1:A9"), (2, "C1:C9")]),
        // A hole the last piece fills, cells in two pieces, and a wide one with holes.
        (vec!["B2:D4 B5 D5 B6:D10", "C5"], vec![(2, "B2:D10")]),
        (vec!["A1:A6", "A4:A9"], vec![(2, "A1:A9")]),
        (vec!["A1:K4", "A5 C5 E5 G5 I5 K5 A6:K9"], vec![(2, "A1:K4 A5 A6:K9 C5 E5 G5 I5 K5")]),
    ] {
        let rules: String = all.iter().enumerate().map(|(i, on)| above(on, i as i64 + 1, 0, 3)).collect();
        let out: Vec<(usize, String)> = out.into_iter().map(|(n, on)| (n, on.to_string())).collect();
        assert_eq!(found(&book(&rules)), out, "{all:?}");
    }
    // Apps count a formula from different cells when the corner isn't one of the rule's, so it stays.
    assert_eq!(found(&book(&(when("A3:A6", 1, 0, "A3>1") + &when("B1:B6", 2, 0, "B1>1")))), []);
    assert_eq!(found(&book(&(when("A6:A9 A1:A4", 1, 0, "A6>1") + &when("A5", 2, 0, "A5>1")))), []);
    assert_eq!(found(&book(&(above("A6:A9 A1:A4", 1, 0, 1) + &above("A5", 2, 0, 1)))), [(2, "A1:A9".into())]);
}

/// Numbers from a seed.
struct Dice(u64);

impl Dice {
    fn roll(&mut self, n: u64) -> u64 {
        self.0 = self.0.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1_442_695_040_888_963_407);
        (self.0 >> 33) % n
    }
}

#[test]
fn random_joins_change_no_cells_look() {
    let rounds = std::env::var("ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(150);
    let mut joins = 0;
    for seed in 0..rounds {
        let mut dice = Dice(seed);
        let (mut lists, mut ranks) = (Vec::new(), (1..40).collect::<Vec<i64>>());
        let kinds = 1 + dice.roll(3);
        for _ in 0..2 + dice.roll(9) {
            let (row, col) = (dice.roll(10) as u32, dice.roll(3) as u32);
            let mut on = vec![Range {
                start: CellRef::new(row, col),
                end: CellRef::new((row + dice.roll(5) as u32).min(11), (col + dice.roll(2) as u32).min(3)),
            }];
            if dice.roll(4) == 0 {
                let more = CellRef::new(dice.roll(12) as u32, 3);
                on.push(Range { start: more, end: more });
            }
            let first = on[0].start;
            let rank = ranks.remove(dice.roll(ranks.len() as u64) as usize);
            let dxf = dice.roll(2) as usize;
            let rule = match dice.roll(kinds) {
                0 => above(&sqref(&on), rank, dxf * 2, 5),
                1 => when(&sqref(&on), rank, 1, &format!("{first}>$B{}", first.row + 1)),
                _ => when(&sqref(&on), rank, 3, &format!("MOD(ROW(),2)+{first}>6")),
            };
            lists.push(if dice.roll(5) == 0 { rule.replace("priority", r#"stopIfTrue="1" priority"#) } else { rule });
        }
        let mut v = book(&lists.concat());
        let (looked, excel, was) = (looks(&v), excel_looks(&v), rules(&v));
        let done = join_all(&mut v);
        joins += done;
        assert_eq!(looks(&v), looked, "seed {seed}: {was:?} {:?}", rules(&v));
        assert_eq!(excel_looks(&v), excel, "seed {seed} in Excel: {was:?} {:?}", rules(&v));
        (0..done).for_each(|_| assert!(v.undo()));
        assert_eq!(rules(&v), was, "seed {seed}");
    }
    assert!(joins > rounds as usize / 4, "only {joins} joins");
}

/// A rule in three pieces, and another between them in the file.
fn in_three() -> Vec<u8> {
    let last = when("A6:D9", 4, 0, "A6>$B6");
    book(&(when("A1:D4", 1, 0, "A1>$B1") + &when("A5:D5", 2, 2, "A5>$B5") + &above("F1:F12", 3, 1, 3) + &last)).save().unwrap()
}

fn room(bytes: &[u8], copies: usize) -> TestRoom<SheetsView> {
    TestRoom::from_views((0..copies).map(|_| SheetsView::open(bytes, "Book.xlsx").unwrap()).collect())
}

fn agree(room: &TestRoom<SheetsView>, when: &str) {
    for v in &room.views[1..] {
        assert_eq!(in_order(&room.views[0]), in_order(v), "{when}");
        assert_eq!(looks(&room.views[0]), looks(v), "{when}");
    }
}

/// Two copies of that, of which the first joins the pieces while the second does something.
fn both(meanwhile: impl Fn(&mut SheetsView), check: impl Fn(&[SheetsView], usize)) {
    let bytes = in_three();
    for first in [0, 1] {
        let mut room = room(&bytes, 2);
        assert_eq!(join_all(&mut room.views[0]), 1);
        meanwhile(&mut room.views[1]);
        room.send(first);
        room.send(1 - first);
        room.sync();
        agree(&room, &format!("{first} first"));
        check(&room.views, first);
        // Taking it back does for everyone.
        room.views[0].undo();
        room.sync();
        agree(&room, &format!("{first} first, undone"));
    }
}

#[test]
fn taking_a_join_back_leaves_each_piece_where_it_was() {
    let bytes = in_three();
    let was = in_order(&SheetsView::open(&bytes, "Book.xlsx").unwrap());
    let mut two = room(&bytes, 2);
    join_all(&mut two.views[0]);
    two.send(0);
    two.sync();
    two.views[1].set_input(0, at("A3"), "99");
    two.send(1);
    two.sync();
    for _ in 0..2 {
        assert!(two.views[0].undo());
        two.sync();
        agree(&two, "undone");
        assert_eq!(in_order(&two.views[0]), was);
        assert!(two.views[0].redo());
        two.sync();
        agree(&two, "done again");
        assert_eq!(rules(&two.views[0]).len(), 2);
    }
    // What's waiting to be sent goes back under what arrives, here with one of the pieces deleted.
    let mut two = room(&bytes, 2);
    join_all(&mut two.views[0]);
    two.views[0].set_conditional(0, None, &bold("B4:B5")).unwrap();
    two.views[0].undo();
    two.views[1].shift_rows(0, 4, -1);
    two.send(1);
    two.sync();
    agree(&two, "a row deleted");
}

fn bold(range: &str) -> crate::rules::RuleSpec {
    crate::rules::RuleSpec {
        range: range.into(),
        kind: "cellIs".into(),
        operator: "greaterThan".into(),
        value1: "2".into(),
        bold: true,
        ..Default::default()
    }
}

#[test]
fn random_changes_with_joins_leave_every_copy_the_same() {
    let rounds = std::env::var("ROUNDS").ok().and_then(|n| n.parse().ok()).unwrap_or(150);
    let bytes = in_three();
    let mut joins = 0;
    for seed in 0..rounds {
        let mut dice = Dice(seed + 1_000_000);
        let mut all = room(&bytes, 3);
        for _ in 0..4 + dice.roll(14) {
            let who = dice.roll(3) as usize;
            let (row, col) = (dice.roll(10) as u32, dice.roll(5) as u32);
            let here = Range { start: CellRef::new(row, col), end: CellRef::new(row + dice.roll(2) as u32, col + dice.roll(3) as u32) };
            let there = Range { start: CellRef::new(dice.roll(12) as u32, dice.roll(6) as u32), ..here };
            let there = Range { start: there.start, end: there.start };
            let v = &mut all.views[who];
            match dice.roll(11) {
                0..=2 => joins += join_all(v),
                3 => v.shift_rows(0, row, if dice.roll(2) == 0 { 1 } else { -1 }),
                4 => {
                    let (text, cells) = v.copy(0, here, None);
                    v.paste(0, there, &text, cells);
                }
                5 => {
                    let (text, cells) = v.copy(0, here, Some("cut"));
                    v.cut(0, here, "cut".into());
                    v.paste(0, there, &text, cells);
                }
                6 => v.set_conditional(0, None, &bold(&here.to_string())).unwrap(),
                7 => {
                    if let Some(rule) = v.conditional_rules(0).first() {
                        v.delete_conditional(0, &rule.id).unwrap();
                    }
                }
                8 => _ = v.undo(),
                9 => _ = v.redo(),
                _ => v.set_input(0, here.start, "7"),
            }
            if dice.roll(3) == 0 {
                all.send(who);
            }
            if dice.roll(4) == 0 {
                all.deliver();
            }
        }
        (0..3).for_each(|i| all.send(i));
        all.sync();
        agree(&all, &format!("seed {seed}"));
    }
    assert!(joins > rounds as usize / 2, "only {joins} joins");
}

#[test]
fn a_join_is_shared() {
    let one = "A1:D9 1 A1>$B1".to_string();
    both(|v| v.set_input(0, at("A3"), "99"), |all, _| assert_eq!(rules(&all[1]), [one.clone(), "F1:F12 3 3".into()]));
    // The same at once is done once.
    both(|v| assert_eq!(join_all(v), 1), |all, _| assert_eq!(rules(&all[1]), [one.clone(), "F1:F12 3 3".into()]));
    // Copied cells of a piece, or others over one.
    for (from, to) in [("A5", "H1:H2"), ("H1", "A6:A7")] {
        both(
            |v| {
                let (text, cells) = v.copy(0, range(from), None);
                v.paste(0, range(to), &text, cells);
            },
            |_, _| {},
        );
    }
    // Rows put in between the pieces, or above them all.
    both(|v| v.shift_rows(0, 4, 2), |all, _| assert_eq!(rules(&all[1]), ["A1:D11 1 A1>$B1", "F1:F14 3 3"]));
    both(|v| v.shift_rows(0, 0, 1), |all, _| assert_eq!(rules(&all[1]), ["A2:D10 1 A2>$B2", "F2:F13 3 3"]));
}

#[test]
fn a_join_gives_way_to_what_someone_did_to_the_rules() {
    // A piece that was deleted, or a new rule, which goes before all of them.
    both(
        |v| {
            let id = v.conditional_rules(0).into_iter().find(|r| r.spec.range == "A5:D5").unwrap().id;
            v.delete_conditional(0, &id).unwrap();
        },
        |all, first| assert!(!rules(&all[0]).iter().any(|r| r.contains("A1:D9")), "{first} {:?}", rules(&all[0])),
    );
    both(
        |v| v.set_conditional(0, None, &bold("A1:D9")).unwrap(),
        |all, first| assert!(rules(&all[0])[0].starts_with("A1:D9 1 2"), "{first} {:?}", rules(&all[0])),
    );
    // One between them in the order, put on cells of a piece it would go past.
    both(
        |v| {
            let id = v.conditional_rules(0).into_iter().find(|r| r.spec.range == "F1:F12").unwrap().id;
            v.set_conditional(0, Some(&id), &bold("A6:F12")).unwrap();
        },
        |all, first| {
            if first == 1 {
                assert_eq!(rules(&all[0]).len(), 4, "{:?}", rules(&all[0]));
            }
        },
    );
}

#[test]
fn an_agents_join_is_undone_with_its_changes() {
    let bytes = book(&(above("A1:B6", 1, 0, 3) + &above("A7:B12", 3, 2, 3) + &above("C1", 2, 1, 3))).save().unwrap();
    let mut room = TestRoom::from_views((0..2).map(|_| SheetsView::open(&bytes, "Book.xlsx").unwrap()).collect());
    let was = rules(&room.views[0]);
    room.views[0].collab_watch("c1");
    assert_eq!(join_all(&mut room.views[1]), 1);
    room.send(1);
    room.sync();
    room.views[0].set_input(0, at("A2"), "50");
    room.send(0);
    room.sync();
    assert_eq!(rules(&room.views[0]), ["A1:B12 1 3", "C1 2 3"]);
    assert!(room.views[0].collab_undo("c1", 0, false).changed > 0);
    room.sync();
    for v in &room.views {
        assert_eq!((rules(v), v.cell_info(0, at("A2")).input), (was.clone(), "50".into()));
    }
}

#[test]
fn nothing_is_found_in_a_csv_or_a_sheet_without_rules() {
    assert!(on_demand::split_rules(&SheetsView::open(b"a,b", "a.csv").unwrap(), 0, 9).is_empty());
    assert!(found(&book("")).is_empty() && SheetsView::blank(Kind::Sheets).split_rules(7, 9).is_empty());
}

#[test]
#[ignore = "prints how long thousands of pieces take"]
fn many_pieces_are_quick() {
    // Two rules over and over on the same cells, which can't be joined, in lists of their own and in one.
    let stacked =
        |n: u32| (1..=n).map(|i| when("A1:D12", i64::from(i), (i % 2) as usize, &format!("$B1>{}", i % 2 + 3))).collect::<String>();
    for n in [1_000u32, 4_000] {
        let one = stacked(n).replace(r#"</conditionalFormatting><conditionalFormatting sqref="A1:D12">"#, "");
        for (what, rules) in [("lists", stacked(n)), ("one list", one)] {
            let v = book(&rules);
            let t = std::time::Instant::now();
            assert_eq!(found(&v), []);
            println!("{n} stacked in {what}: {:?}", t.elapsed());
        }
    }
    for n in [1_000u32, 10_000] {
        let pieces: String = (0..n).map(|i| when(&format!("A{0}:D{0}", i + 1), i64::from(i) + 2, 0, &format!("$B{}>5", i + 1))).collect();
        let mut v = book(&(pieces + &when("F1:F1048576", 1, 1, "F1>3")));
        let t = std::time::Instant::now();
        let out = found(&v);
        let found_in = t.elapsed();
        assert_eq!(out, [(n as usize, format!("A1:D{n}"))]);
        let t = std::time::Instant::now();
        assert_eq!(join_all(&mut v), 1);
        println!("{n}: found in {found_in:?}, joined in {:?}", t.elapsed());
    }
}
