//! From two workbooks LibreOffice saved (tests/stress/samples), and tiny ones made here.

use std::collections::HashMap;
use std::io::{Cursor, Read, Write};

use zip::write::SimpleFileOptions;

use super::*;

const XLS: &[u8] = include_bytes!("../../../../tests/stress/samples/legacy.xls");
const ODS: &[u8] = include_bytes!("../../../../tests/stress/samples/legacy.ods");

/// The parts of a converted file.
struct Parts(HashMap<String, String>);

impl Parts {
    fn of(converted: Result<Vec<u8>, String>) -> Parts {
        let mut zip = zip::ZipArchive::new(Cursor::new(converted.unwrap())).unwrap();
        let count = zip.len();
        let read = |i: usize| {
            let mut part = zip.by_index(i).unwrap();
            let mut data = Vec::new();
            part.read_to_end(&mut data).unwrap();
            (part.name().to_string(), String::from_utf8_lossy(&data).into_owned())
        };
        Parts((0..count).map(read).collect())
    }

    fn sheet(&self, n: usize) -> &str {
        &self.0[&format!("xl/worksheets/sheet{n}.xml")]
    }

    /// What's in a cell's element: its formula and its value, with shared texts looked up.
    fn cell(&self, n: usize, place: &str) -> String {
        let xml = self.sheet(n);
        let start = xml.find(&format!("<c r=\"{place}\"")).unwrap_or_else(|| panic!("no {place} in {xml}"));
        let cell = &xml[start..];
        let cell = &cell[..cell.find("</c>").unwrap()];
        let (head, inside) = cell.split_once('>').unwrap();
        if !head.contains("t=\"s\"") {
            return inside.replace("<v>", "=").replace("</v>", "").replace("<f>", "").replace("</f>", " ");
        }
        let at: usize = inside.trim_start_matches("<v>").trim_end_matches("</v>").parse().unwrap();
        let text = self.0["xl/sharedStrings.xml"].split("<si>").nth(at + 1).unwrap();
        text.split("<t>").nth(1).unwrap().split("</t>").next().unwrap().to_string()
    }

    /// The format code of a cell's number.
    fn format(&self, n: usize, place: &str) -> String {
        let xml = self.sheet(n);
        let cell = &xml[xml.find(&format!("<c r=\"{place}\"")).unwrap()..];
        let style: usize = cell.split(" s=\"").nth(1).unwrap().split('"').next().unwrap().parse().unwrap();
        let styles = &self.0["xl/styles.xml"];
        let formats = &styles[styles.find("<cellXfs").unwrap()..];
        let id = formats.split("<xf numFmtId=\"").nth(style + 1).unwrap().split('"').next().unwrap();
        match styles.split(&format!("<numFmt numFmtId=\"{id}\" formatCode=\"")).nth(1) {
            Some(code) => code.split('"').next().unwrap().to_string(),
            None => book::BUILT_IN.iter().find(|b| b.0.to_string() == id).unwrap().1.to_string(),
        }
    }
}

fn assert_has(xml: &str, wanted: &[&str]) {
    for w in wanted {
        assert!(xml.contains(w), "{w:?} is missing from {xml}");
    }
}

/// The same workbook in both formats comes out the same.
#[test]
fn a_saved_workbook_keeps_what_it_says_and_looks() {
    for (parts, date) in [(Parts::of(convert_xls(XLS.to_vec())), "yyyy\\-mm\\-dd"), (Parts::of(convert_ods(ODS.to_vec())), "yyyy-mm-dd")] {
        let cells = [
            ("A1", "Region"),
            ("C2", "=1350.5"),
            ("B5", "SUM(B2:B4) =3610"),
            ("B7", "=45351"),
            ("B9", "INDEX(A2:A4,MATCH(MAX(C2:C4),C2:C4,0)) =East"),
            ("B11", "'Notes &amp; more'!B2*Rate =7"),
        ];
        for (place, wanted) in cells {
            assert_eq!(parts.cell(1, place), wanted, "{place}");
        }
        assert_eq!([parts.format(1, "B7"), parts.format(1, "B8"), parts.format(1, "C2")], [date, "0.0%", "#,##0.00"]);
        assert_has(
            &parts.0["xl/workbook.xml"],
            &["<sheet name=\"Budget\"", "name=\"Notes &amp; more\"", "state=\"hidden\"", "<definedName name=\"Rate\">Budget!$B$8<"],
        );
        assert_has(
            parts.sheet(1),
            &[
                "<mergeCell ref=\"A14:C14\"/>",
                "<cfRule type=\"cellIs\" operator=\"lessThan\"",
                "<formula1>&quot;North,South,East&quot;</formula1>",
                "<hyperlink ref=\"A17\"",
                "&amp;P",
            ],
        );
        assert_has(parts.sheet(2), &["<autoFilter ref=\"A1:B3\""]);
        assert_has(&parts.0["xl/comments1.xml"], &["ref=\"C2\"", "Includes the late order"]);
        let chart = &parts.0["xl/charts/chart1.xml"];
        assert_has(
            chart,
            &["<c:barDir val=\"col\"/>", "Plan and actual", "<c:f>Budget!$C$2:$C$4</c:f>", "<c:v>1350.5</c:v>", "<c:v>South</c:v>"],
        );
    }
}

/// Records of an old workbook: a number, a length, and the data.
fn records(list: &[(u16, &[u8])]) -> Vec<u8> {
    list.iter().flat_map(|(id, data)| [&id.to_le_bytes()[..], &(data.len() as u16).to_le_bytes(), data].concat()).collect()
}

fn formula(row: u16, col: u16, value: f64, tokens: &[u8]) -> Vec<u8> {
    let place = [row, col, 0].map(u16::to_le_bytes).concat();
    [&place[..], &value.to_le_bytes(), &[0; 6], &(tokens.len() as u16).to_le_bytes(), tokens].concat()
}

/// `=A1*2` for the cells below as well, kept once with places counted from each.
#[test]
fn a_shared_formula_is_each_cells_own() {
    let shared = [0u16.to_le_bytes(), 1u16.to_le_bytes()].concat();
    // One column to the left in the same row, times two.
    let tokens = [0x2C, 0, 0, 0xFF, 0xC0, 0x1E, 2, 0, 0x05];
    let shared = [&shared[..], &[1, 1, 0, 2], &(tokens.len() as u16).to_le_bytes(), &tokens].concat();
    let here = [1, 0, 0, 1, 0];
    let number = |row: u16, v: f64| [&[row, 0, 0].map(u16::to_le_bytes).concat()[..], &v.to_le_bytes()].concat();
    let stream = records(&[
        (0x809, &[0, 6, 0x10, 0, 0, 0, 0, 0]),
        (0x203, &number(0, 4.0)),
        (0x06, &formula(0, 1, 8.0, &here)),
        (0x4BC, &shared),
        (0x203, &number(1, 5.0)),
        (0x06, &formula(1, 1, 10.0, &here)),
        (0x0A, &[]),
    ]);
    let parts = Parts::of(convert_xls(stream));
    assert_eq!([parts.cell(1, "B1"), parts.cell(1, "B2")], ["A1*2 =8", "A2*2 =10"]);
}

fn package(list: &[(&str, &[u8])]) -> Vec<u8> {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for (name, data) in list {
        zip.start_file(*name, SimpleFileOptions::default()).unwrap();
        zip.write_all(data).unwrap();
    }
    zip.finish().unwrap().into_inner()
}

/// Records of a binary workbook, whose types and lengths have seven bits to a byte.
fn binary(list: &[(u16, Vec<u8>)]) -> Vec<u8> {
    let mut out = Vec::new();
    for (id, data) in list {
        match *id {
            0..=127 => out.push(*id as u8),
            id => out.extend([id as u8 | 0x80, (id >> 7) as u8]),
        }
        out.push(data.len() as u8);
        out.extend(data);
    }
    out
}

fn text(t: &str) -> Vec<u8> {
    let units: Vec<u8> = t.encode_utf16().flat_map(u16::to_le_bytes).collect();
    [&((units.len() / 2) as u32).to_le_bytes()[..], &units].concat()
}

#[test]
fn a_binary_workbook_is_read() {
    let numbers = |list: &[u32]| list.iter().flat_map(|n| n.to_le_bytes()).collect::<Vec<u8>>();
    let row = |n: u32| (0, [numbers(&[n, 0]), vec![0; 9]].concat());
    // `=SUM(B1:B2)`: an area with both ends relative, and a function with one argument.
    let sum = [vec![0x25], numbers(&[0, 1]), vec![1, 0xC0, 1, 0xC0, 0x42, 1, 4, 0]].concat();
    let sum = [numbers(&[1, 0]), 7.5f64.to_le_bytes().to_vec(), vec![0, 0], numbers(&[sum.len() as u32]), sum, numbers(&[0])].concat();
    let sheet = binary(&[
        row(0),
        (6, [numbers(&[0, 0]), text("Region")].concat()),
        (5, [numbers(&[1, 0]), 5.0f64.to_le_bytes().to_vec()].concat()),
        row(1),
        // A whole number in four bytes, a hundredth of what it says.
        (2, numbers(&[1, 0, 250 << 2 | 3])),
        row(2),
        (9, sum),
    ]);
    let workbook = binary(&[(156, [numbers(&[0, 1]), text("rId1"), text("Budget")].concat())]);
    let relations = |kind: &str, target: &str| {
        format!("<Relationships><Relationship Id=\"rId1\" Type=\"http://x/{kind}\" Target=\"{target}\"/></Relationships>").into_bytes()
    };
    let file = package(&[
        ("_rels/.rels", &relations("officeDocument", "xl/workbook.bin")),
        ("xl/workbook.bin", &workbook),
        ("xl/_rels/workbook.bin.rels", &relations("worksheet", "worksheets/sheet1.bin")),
        ("xl/worksheets/sheet1.bin", &sheet),
    ]);
    let parts = Parts::of(convert_xlsb(file));
    assert_has(&parts.0["xl/workbook.xml"], &["<sheet name=\"Budget\""]);
    let cells = ["A1", "B1", "B2", "B3"].map(|c| parts.cell(1, c));
    assert_eq!(cells, ["Region", "=5", "=2.5", "SUM(B1:B2) =7.5"]);
}

fn ods(automatic: &str, table: &str) -> Vec<u8> {
    let names = ["office", "style", "table", "text"].map(|n| format!("xmlns:{n}=\"urn:oasis:names:tc:opendocument:xmlns:{n}:1.0\""));
    let content = format!(
        "<office:document-content {} xmlns:number=\"urn:oasis:names:tc:opendocument:xmlns:datastyle:1.0\">\
         <office:automatic-styles>{automatic}</office:automatic-styles><office:body><office:spreadsheet>\
         <table:table table:name=\"Budget\">{table}</table:table></office:spreadsheet></office:body></office:document-content>",
        names.join(" ")
    );
    package(&[("content.xml", content.as_bytes())])
}

/// Rows and cells that stand for many, some of them to the sheet's end.
#[test]
fn repeated_rows_are_written_out_only_where_they_have_something() {
    let number = |v: &str, more: &str| format!("<table:table-cell office:value-type=\"float\" office:value=\"{v}\" {more}/>");
    let parts = Parts::of(convert_ods(ods(
        "",
        &format!(
            "<table:table-row table:number-rows-repeated=\"3\">{}<table:table-cell table:number-columns-repeated=\"16382\"/></table:table-row>\
             <table:table-row table:number-rows-repeated=\"4\"><table:table-cell table:number-columns-repeated=\"16384\"/></table:table-row>\
             <table:table-row>{}</table:table-row>\
             <table:table-row table:number-rows-repeated=\"1048568\"><table:table-cell table:number-columns-repeated=\"16384\"/></table:table-row>",
            number("7", "table:number-columns-repeated=\"2\""),
            number("9", "")
        ),
    )));
    let sheet = parts.sheet(1);
    assert_eq!((sheet.matches("<c ").count(), sheet.matches("<row ").count()), (7, 4));
    assert_eq!([parts.cell(1, "B3"), parts.cell(1, "A8")], ["=7", "=9"]);
}

#[test]
fn dates_and_formulas_become_excels() {
    let cell = |more: &str| format!("<table:table-row><table:table-cell table:style-name=\"d\" {more}/></table:table-row>");
    let formula = |f: &str| cell(&format!("office:value-type=\"float\" office:value=\"1\" table:formula=\"{f}\""));
    let parts = Parts::of(convert_ods(ods(
        "<number:date-style style:name=\"N1\"><number:day/><number:text>. </number:text><number:month number:textual=\"true\"/></number:date-style>\
         <style:style style:name=\"d\" style:family=\"table-cell\" style:data-style-name=\"N1\"/>",
        &[
            cell("office:value-type=\"date\" office:date-value=\"1900-02-28T12:00:00\""),
            cell("office:value-type=\"time\" office:time-value=\"PT30H00M00S\""),
            formula("of:=SUM([.A1:.B2];[$Budget.$C$3])%"),
            formula("of:=IF([.A1]&gt;1;&quot;a;b&quot;;{1;2|3;4})"),
            formula("of:=SUM([.A1]~[.B1:.B1048576])"),
            formula("of:=COM.MICROSOFT.STDEV.S([.A1:.A9])+LEGACY.FDIST(1;2;3)"),
            formula("of:=FDIST(1;2;3)"),
            // Excel has no such function, or it means something else, so only the value stays.
            formula("of:=CEILING(-4.5;-1;1)"),
            formula("of:=EASTERSUNDAY(2024)"),
        ]
        .concat(),
    )));
    assert_eq!(parts.format(1, "A1"), "d. mmm");
    let wanted = [
        "=60.5",
        "=1.25",
        "SUM(A1:B2,Budget!$C$3)% =1",
        "IF(A1&gt;1,&quot;a;b&quot;,{1,2;3,4}) =1",
        "SUM((A1,B:B)) =1",
        "_xlfn.STDEV.S(A1:A9)+FDIST(1,2,3) =1",
        "_xlfn.F.DIST(1,2,3,TRUE) =1",
        "=1",
        "=1",
    ];
    for (n, wanted) in wanted.iter().enumerate() {
        assert_eq!(parts.cell(1, &format!("A{}", n + 1)), *wanted);
    }
}

/// A damaged or hostile file is read as far as it can be: never a panic, and never without end.
#[test]
fn damaged_files_do_not_panic() {
    // Damage inside a zip is found before it's read, so the records and XML are damaged themselves.
    for n in (0..XLS.len()).step_by(41) {
        let mut bytes = XLS.to_vec();
        bytes[n] = [0xFF, 0, XLS[n] ^ 0x10][n % 3];
        let _ = convert_xls(bytes);
    }
    let mut content = Vec::new();
    zip::ZipArchive::new(Cursor::new(ODS)).unwrap().by_name("content.xml").unwrap().read_to_end(&mut content).unwrap();
    for n in (0..content.len()).step_by(content.len() / 200) {
        let mut bytes = content.clone();
        bytes[n] = b"09<\"-]"[n % 6];
        let _ = convert_ods(package(&[("content.xml", &bytes)]));
        let _ = convert_ods(package(&[("content.xml", &content[..n])]));
    }
}
