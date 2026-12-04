//! Property-based tests for `office-core` covering historical bug fixes and core invariants.
//!
//! Run more cases with `PROPTEST_CASES=2000 cargo test -p office-core --test properties`.

use std::io::{Cursor, Write};
use std::sync::Arc;

use office_core::formats::csv;
use office_core::model::{Body, CellRef, Document, Kind, Origin, Range, Sheet, SheetCell, SheetRow, Value};
use office_core::opc::content_types::types;
use office_core::opc::{names, Package};
use office_core::xml::{self, ns, Attr, Declaration, Element, Node, XmlDoc};
use office_core::Compiler;
use proptest::prelude::*;
use zip::write::SimpleFileOptions;
use zip::ZipWriter;

fn seg_strategy() -> impl Strategy<Value = String> {
    prop_oneof![Just(String::new()), Just(".".to_string()), Just("..".to_string()), "[a-zA-Z0-9._-]{1,12}", "[a-z]{1,4}%20[a-z]{1,4}",]
}

fn clean_part_strategy() -> impl Strategy<Value = String> {
    prop::collection::vec("[a-zA-Z0-9_-]{1,8}", 1..=4).prop_map(|mut segs| {
        let last = segs.last_mut().unwrap();
        last.push_str(".xml");
        segs.join("/")
    })
}

fn build_xlsx_bytes(sheet_xml: &str, sst_xml: Option<&str>) -> Vec<u8> {
    let mut pkg = Package::new();
    let mut wb = Element::new(ns::X, "workbook");
    wb.declare(None, ns::X);
    wb.declare(Some("r"), ns::R);
    let mut sheets = Element::new(ns::X, "sheets");
    sheets.push(Element::new(ns::X, "sheet").with_attr("", "name", "Sheet1").with_attr("", "sheetId", "1").with_attr(ns::R, "id", "rId1"));
    wb.push(sheets);
    pkg.put_xml("xl/workbook.xml", &XmlDoc::new(wb), types::XLSX_MAIN);
    pkg.relate("", office_core::opc::rels::kind::OFFICE_DOCUMENT, "xl/workbook.xml").unwrap();
    pkg.put("xl/worksheets/sheet1.xml", sheet_xml.as_bytes().to_vec(), types::XLSX_SHEET);
    pkg.relate("xl/workbook.xml", office_core::opc::rels::kind::WORKSHEET, "xl/worksheets/sheet1.xml").unwrap();
    if let Some(sst) = sst_xml {
        pkg.put("xl/sharedStrings.xml", sst.as_bytes().to_vec(), types::XLSX_SHARED_STRINGS);
        pkg.relate("xl/workbook.xml", office_core::opc::rels::kind::SHARED_STRINGS, "xl/sharedStrings.xml").unwrap();
    }
    pkg.to_bytes().unwrap()
}

fn xml_escape_text(s: &str) -> String {
    s.replace('&', "&amp;").replace('<', "&lt;").replace('>', "&gt;")
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(128))]

    // ---- OPC path resolution & traversal immunity ----

    #[test]
    fn opc_resolve_never_escapes_or_retains_dotdot(
        src_segs in prop::collection::vec("[a-z]{1,6}", 0..=4),
        leading_slash in any::<bool>(),
        target_segs in prop::collection::vec(seg_strategy(), 0..=8),
        fragment in prop_oneof![Just(String::new()), "#[a-z]{0,5}", "\\?[a-z]{0,5}"],
    ) {
        let source = if src_segs.is_empty() {
            String::new()
        } else {
            format!("{}/part.xml", src_segs.join("/"))
        };
        let target = format!("{}{}{}", if leading_slash { "/" } else { "" }, target_segs.join("/"), fragment);
        let resolved = names::resolve(&source, &target);
        prop_assert!(!resolved.starts_with('/'), "leading slash in {:?}", resolved);
        prop_assert!(!resolved.split('/').any(|s| s == ".." || s == "."), "unnormalized segment in {:?}", resolved);
    }

    #[test]
    fn opc_relative_resolve_round_trip(
        src in prop_oneof![Just(String::new()), clean_part_strategy()],
        part in clean_part_strategy(),
    ) {
        let rel = names::relative(&src, &part);
        prop_assert_eq!(names::resolve(&src, &rel), part);
    }

    // ---- Commit 9bcdd0a9: ZIP backslash entry normalization ----

    #[test]
    fn package_reads_backslash_entries_and_normalizes_on_write(
        folder in "[a-z]{1,6}",
        file in "[a-z]{1,6}",
        payload in prop::collection::vec(any::<u8>(), 0..128),
    ) {
        let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
        let opts = SimpleFileOptions::default();
        zip.start_file("[Content_Types].xml", opts).unwrap();
        zip.write_all(br#"<Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"/>"#).unwrap();
        let win_name = format!("{folder}\\{file}.bin");
        let posix_name = format!("{folder}/{file}.bin");
        zip.start_file(&win_name, opts).unwrap();
        zip.write_all(&payload).unwrap();
        let raw = zip.finish().unwrap().into_inner();

        let pkg = Package::read(&raw).unwrap();
        prop_assert!(pkg.has(&posix_name));
        prop_assert_eq!(pkg.part(&posix_name).unwrap(), payload.as_slice());

        let saved = pkg.to_bytes().unwrap();
        let reopened = Package::read(&saved).unwrap();
        prop_assert!(reopened.part_names().all(|n| !n.contains('\\')));
        prop_assert_eq!(reopened.part(&posix_name).unwrap(), payload.as_slice());
    }

    // ---- Package put/replace/remove/clone invariants ----

    #[test]
    fn package_put_replace_remove_clone_invariants(
        ops in prop::collection::vec((0u8..4, 0u8..8, prop::collection::vec(any::<u8>(), 0..32)), 1..30),
    ) {
        let mut pkg = Package::new();
        let mut model: std::collections::HashMap<String, Vec<u8>> = std::collections::HashMap::new();
        for (op, idx, data) in ops {
            let name = format!("parts/item{idx}.bin");
            let upper = format!("PARTS/ITEM{idx}.BIN");
            match op {
                0 => {
                    pkg.put(&name, data.clone(), "application/octet-stream");
                    model.insert(name, data);
                }
                1 => {
                    let res = pkg.replace(&upper, data.clone());
                    if let std::collections::hash_map::Entry::Occupied(mut e) = model.entry(name) {
                        prop_assert!(res.is_ok());
                        e.insert(data);
                    } else {
                        prop_assert!(res.is_err());
                    }
                }
                2 => {
                    pkg.remove(&upper);
                    model.remove(&name);
                }
                _ => {
                    // Clone independence: mutating a clone never mutates original.
                    let mut cloned = pkg.clone();
                    cloned.put(&name, vec![99], "application/octet-stream");
                    prop_assert_eq!(pkg.has(&name), model.contains_key(&name));
                }
            }
            for k in 0u8..8 {
                let n = format!("parts/item{k}.bin");
                prop_assert_eq!(pkg.has(&n), model.contains_key(&n));
                if let Some(expected) = model.get(&n) {
                    prop_assert_eq!(pkg.part(&n).unwrap(), expected.as_slice());
                }
            }
        }
    }

    // ---- Commit fdb8aa98: XML depth limit & UTF-16 odd-byte rejection & XML round-trip ----

    #[test]
    fn xml_enforces_max_depth(depth in 1usize..=310) {
        let mut s = String::with_capacity(depth * 7);
        for _ in 0..depth {
            s.push_str("<a>");
        }
        for _ in 0..depth {
            s.push_str("</a>");
        }
        let res = xml::parse(s.as_bytes());
        if depth <= 256 {
            prop_assert!(res.is_ok(), "depth {} should parse: {:?}", depth, res);
        } else {
            prop_assert!(res.is_err(), "depth {} should be rejected", depth);
        }
    }

    #[test]
    fn xml_utf16_roundtrip_and_odd_length_rejected(
        text in "[a-zA-Z0-9 _.,!?:;\\-\\u{00E9}\\u{05D0}\\u{4E2D}]{0,40}",
        big_endian in any::<bool>(),
        trailing_byte in any::<u8>(),
    ) {
        let src = format!("<root>{}</root>", xml_escape_text(&text));
        let mut bytes = if big_endian { vec![0xFE, 0xFF] } else { vec![0xFF, 0xFE] };
        for unit in src.encode_utf16() {
            bytes.extend_from_slice(&if big_endian { unit.to_be_bytes() } else { unit.to_le_bytes() });
        }
        let parsed = xml::parse(&bytes).unwrap();
        prop_assert_eq!(parsed.root.text(), text);

        // Appending a single stray byte produces truncated UTF-16, which must fail cleanly.
        bytes.push(trailing_byte);
        prop_assert!(xml::parse(&bytes).is_err());
    }

    #[test]
    fn xml_roundtrip_preserves_text_and_attrs(
        tag in "[a-z]{1,6}",
        attr_val in "[a-zA-Z0-9 &<>'\"\\n\\t]{0,30}",
        body_text in "[a-zA-Z0-9 &<>'\"\\n\\t\\u{00E9}\\u{4E2D}]{0,40}",
    ) {
        let mut root = Element::new(ns::X, &tag);
        root.declare(None, ns::X);
        root.attrs.push(Attr { prefix: None, local: "v".into(), ns: None, value: attr_val.clone() });
        if !body_text.is_empty() {
            root.children.push(Node::Text(body_text.clone()));
        }
        let doc = XmlDoc { declaration: Some(Declaration { version: "1.0".into(), standalone: Some("yes".into()) }), before: vec![], root, after: vec![] };
        let back = xml::parse(&doc.to_bytes()).unwrap();
        prop_assert_eq!(back.root.local.as_str(), tag.as_str());
        prop_assert_eq!(back.root.attr("v"), Some(attr_val.as_str()));
        prop_assert_eq!(back.root.text(), body_text);
    }

    // ---- CellRef & Range bijection, bounds, and $-placement invariants ----

    #[test]
    fn cellref_roundtrip_over_all_excel_bounds(row in 0u32..1_048_576, col in 0u32..16_384) {
        let r = CellRef::new(row, col);
        let s = r.to_string();
        prop_assert_eq!(CellRef::parse(&s), Some(r));
        let abs = format!("${}${}", CellRef::column_name(col), row + 1);
        prop_assert_eq!(CellRef::parse(&abs), Some(r));
    }

    #[test]
    fn cellref_rejects_misplaced_dollar_signs(
        a in "[A-Z]",
        b in "[A-Z]",
        r1 in 1u32..99,
        r2 in 0u32..99,
    ) {
        let bad1 = format!("{a}${b}{r1}");
        let bad2 = format!("{a}{b}{r1}${r2}");
        let bad3 = format!("{a}{b}{r1}$");
        prop_assert_eq!(CellRef::parse(&bad1), None, "accepted {:?}", bad1);
        prop_assert_eq!(CellRef::parse(&bad2), None, "accepted {:?}", bad2);
        prop_assert_eq!(CellRef::parse(&bad3), None, "accepted {:?}", bad3);
    }

    #[test]
    fn range_parse_always_normalizes(
        r1 in 0u32..50_000,
        c1 in 0u32..16_384,
        r2 in 0u32..50_000,
        c2 in 0u32..16_384,
    ) {
        let s = format!("{}:{}", CellRef::new(r1, c1), CellRef::new(r2, c2));
        let rg = Range::parse(&s).unwrap();
        prop_assert_eq!(rg.start, CellRef::new(r1.min(r2), c1.min(c2)));
        prop_assert_eq!(rg.end, CellRef::new(r1.max(r2), c1.max(c2)));
        prop_assert_eq!(rg.rows(), r1.abs_diff(r2) + 1);
        prop_assert_eq!(rg.cols(), c1.abs_diff(c2) + 1);
    }

    // ---- PR #214 Differential Property Test: XLSX fast byte-slice reader vs DOM slow path ----

    #[test]
    fn xlsx_fast_reader_matches_slow_element_reader(
        cells in prop::collection::vec(
            (
                0u32..12,
                0u32..8,
                prop_oneof![
                    (-1_000_000i64..1_000_000).prop_map(|n| (None, format!("{n}"))),
                    Just((Some("n"), "NaN".to_string())),
                    Just((Some("n"), "inf".to_string())),
                    Just((Some("b"), "1".to_string())),
                    Just((Some("b"), "0".to_string())),
                    Just((Some("e"), "#DIV/0!".to_string())),
                    "[a-zA-Z0-9]{1,12}".prop_map(|s| (Some("inlineStr"), s)),
                    "[a-z]{1,4}_x000A_[a-z]{1,4}".prop_map(|s| (Some("inlineStr"), s)),
                    " [a-z]{1,6} ".prop_map(|s| (Some("inlineStr"), s)),
                    Just((Some("s"), "0".to_string())),
                    Just((Some("s"), "1".to_string())),
                    "[a-zA-Z0-9]{1,10}".prop_map(|s| (Some("str"), s)),
                ],
                prop::option::of(0u32..5),
            ),
            0..40,
        ),
    ) {
        let sst = format!(
            r#"<sst xmlns="{}" count="2" uniqueCount="2"><si><t>hello</t></si><si><t xml:space="preserve"> spaced </t></si></sst>"#,
            ns::X
        );
        let build_sheet = |force_slow: bool| -> String {
            let mut xml = format!(r#"<worksheet xmlns="{}"><sheetData>"#, ns::X);
            // Emit rows in the random order given (including possible duplicate row/col indices!)
            for (r, c, (kind, val), style) in &cells {
                let row_attr = if force_slow { r#" customHeight="1""# } else { "" };
                let r1 = r + 1;
                let cref = CellRef::new(*r, *c).to_string();
                let s_attr = style.map(|s| format!(r#" s="{s}""#)).unwrap_or_default();
                xml.push_str(&format!(r#"<row r="{r1}"{row_attr}>"#));
                match *kind {
                    Some("inlineStr") => {
                        xml.push_str(&format!(r#"<c r="{cref}"{s_attr} t="inlineStr"><is><t>{val}</t></is></c>"#));
                    }
                    Some(t) => {
                        xml.push_str(&format!(r#"<c r="{cref}"{s_attr} t="{t}"><v>{val}</v></c>"#));
                    }
                    None => {
                        xml.push_str(&format!(r#"<c r="{cref}"{s_attr}><v>{val}</v></c>"#));
                    }
                }
                xml.push_str("</row>");
            }
            xml.push_str("</sheetData></worksheet>");
            xml
        };

        let compiler = Compiler::new();
        let fast_doc = compiler.read(&build_xlsx_bytes(&build_sheet(false), Some(&sst)), Some("fast.xlsx")).unwrap();
        let slow_doc = compiler.read(&build_xlsx_bytes(&build_sheet(true), Some(&sst)), Some("slow.xlsx")).unwrap();
        let (Body::Workbook { sheets: fs }, Body::Workbook { sheets: ss }) = (&fast_doc.body, &slow_doc.body) else {
            panic!("expected workbook");
        };
        let (f, s) = (&fs[0], &ss[0]);
        // Structural invariants on both: rows strictly ascending, cells strictly ascending, all numbers finite.
        for sheet in [f, s] {
            prop_assert!(sheet.rows.windows(2).all(|w| w[0].index < w[1].index), "duplicate or unsorted rows");
            for row in &sheet.rows {
                prop_assert!(row.cells.windows(2).all(|w| w[0].col < w[1].col), "duplicate or unsorted cells");
                for cell in &row.cells {
                    if let Value::Number(n) = cell.value {
                        prop_assert!(n.is_finite(), "non-finite number {}", n);
                    }
                    // Sheet::cell binary search must agree with row traversal.
                    prop_assert_eq!(sheet.cell(CellRef::new(row.index, cell.col)), Some(cell));
                }
            }
        }
        // Differential equivalence: every cell's value, formula, and style match between fast and slow paths!
        prop_assert_eq!(f.rows.len(), s.rows.len());
        for (fr, sr) in f.rows.iter().zip(&s.rows) {
            prop_assert_eq!(fr.index, sr.index);
            prop_assert_eq!(fr.cells.len(), sr.cells.len());
            for (fc, sc) in fr.cells.iter().zip(&sr.cells) {
                prop_assert_eq!(fc.col, sc.col);
                prop_assert_eq!(&fc.value, &sc.value);
                prop_assert_eq!(&fc.formula, &sc.formula);
                prop_assert_eq!(fc.style, sc.style);
            }
        }
    }

    // ---- Commit cee6b874: sheet names with escaped chars up to 31 unescaped chars save & reopen ----

    #[test]
    fn sheet_name_with_escapes_up_to_31_chars_saves_and_reopens(
        prefix in "[a-zA-Z0-9]{1,20}",
        suffix in "[a-zA-Z0-9]{1,10}",
    ) {
        let name = format!("{prefix}_x000A_{suffix}");
        // Unescaped char count is prefix.len() + 1 + suffix.len() <= 31.
        let mut doc = Document::new(Kind::Sheets);
        let Body::Workbook { sheets } = &mut doc.body else { unreachable!() };
        sheets[0].name = name.clone();
        sheets[0].set(CellRef::new(0, 0), Value::Number(42.0));
        let compiler = Compiler::new();
        let bytes = compiler.write(&doc, Kind::Sheets).unwrap();
        let back = compiler.read(&bytes, Some("test.xlsx")).unwrap();
        let Body::Workbook { sheets: back_sheets } = &back.body else { unreachable!() };
        prop_assert_eq!(&back_sheets[0].name, &name);
    }

    // ---- CSV round-trip property ----

    #[test]
    fn csv_roundtrip_preserves_rectangular_text_grid(
        rows in prop::collection::vec(
            prop::collection::vec("[a-zA-Z0-9 ,\"\\n]{0,12}", 1..=6),
            1..=8,
        ),
    ) {
        let mut sheet = Sheet::new("Data");
        for (r, row) in rows.iter().enumerate() {
            let mut cells = Vec::new();
            for (c, text) in row.iter().enumerate() {
                if !text.is_empty() {
                    cells.push(SheetCell {
                        col: c as u32,
                        value: Value::Text(Arc::from(text.as_str())),
                        formula: None,
                        style: None,
                        origin: Origin::default(),
                        inline_str: Default::default(),
                    });
                }
            }
            if !cells.is_empty() {
                sheet.rows.push(SheetRow { index: r as u32, cells, origin: Origin::default() });
            }
        }
        let mut doc = Document::new(Kind::Csv);
        doc.body = Body::Workbook { sheets: vec![sheet] };
        let written = csv::write(&doc).unwrap();
        let back = csv::read(&written, "Data", false).unwrap();
        let (Body::Workbook { sheets: orig }, Body::Workbook { sheets: round }) = (&doc.body, &back.body) else {
            unreachable!();
        };
        let o_rows = orig[0].to_text_rows().unwrap();
        let r_rows = round[0].to_text_rows().unwrap();
        // Compare cell-by-cell up to max dims (CSV drops trailing empty rows/cols).
        let max_r = o_rows.len().max(r_rows.len());
        for r in 0..max_r {
            let orow = o_rows.get(r).map(Vec::as_slice).unwrap_or(&[]);
            let rrow = r_rows.get(r).map(Vec::as_slice).unwrap_or(&[]);
            let max_c = orow.len().max(rrow.len());
            for c in 0..max_c {
                let ov = orow.get(c).map(String::as_str).unwrap_or("");
                let rv = rrow.get(c).map(String::as_str).unwrap_or("");
                prop_assert_eq!(rv, ov, "mismatch at ({}, {})", r, c);
            }
        }
    }
}

#[test]
fn cellref_display_u32_max_does_not_overflow() {
    let r = CellRef::new(u32::MAX, 0);
    assert_eq!(r.to_string(), "A4294967296");
}

#[test]
fn password_protected_ole_container_reports_password_not_legacy_binary() {
    // Commit 91a8636c: OLE CFB magic + EncryptedPackage marker reports password protection.
    let mut bytes = vec![0xD0, 0xCF, 0x11, 0xE0, 0xA1, 0xB1, 0x1A, 0xE1];
    bytes.resize(512, 0);
    // UTF-16LE "EncryptedPackage"
    for ch in "EncryptedPackage".encode_utf16() {
        bytes.extend_from_slice(&ch.to_le_bytes());
    }
    let err = Compiler::new().read(&bytes, Some("secret.docx")).unwrap_err().to_string().to_lowercase();
    assert!(err.contains("password") || err.contains("encrypted"), "unexpected error: {err}");
}

proptest! {
    #![proptest_config(ProptestConfig::with_cases(64))]

    // ---- Commit 5e6a50b4: DOCX table sibling order preserved across arbitrary interleavings ----

    #[test]
    fn docx_table_and_paragraph_sibling_order_roundtrips(
        // Sequence of block kinds: false = paragraph, true = 1x1 table
        kinds in prop::collection::vec(any::<bool>(), 1..=10),
    ) {
        use office_core::model::{Block, Cell, Paragraph, Row, Run, Table};
        let mut doc = Document::new(Kind::Word);
        let mut blocks = Vec::new();
        for (i, is_table) in kinds.iter().enumerate() {
            let label = format!("item-{i}");
            if *is_table {
                let mut cell = Cell::default();
                cell.blocks.push(Block::Paragraph(Paragraph {
                    content: vec![office_core::model::Inline::Text(Run::new(label))],
                    ..Default::default()
                }));
                let table = Table {
                    rows: vec![Row { cells: vec![cell], ..Default::default() }],
                    ..Default::default()
                };
                blocks.push(Block::Table(table));
            } else {
                blocks.push(Block::Paragraph(Paragraph {
                    content: vec![office_core::model::Inline::Text(Run::new(label))],
                    ..Default::default()
                }));
            }
        }
        doc.body = Body::Flow { blocks };
        let compiler = Compiler::new();
        let bytes = compiler.write(&doc, Kind::Word).unwrap();
        let back = compiler.read(&bytes, Some("order.docx")).unwrap();
        let Body::Flow { blocks: back_blocks } = &back.body else {
            panic!("expected Word body");
        };
        let back_kinds: Vec<bool> = back_blocks.iter().map(|b| matches!(b, Block::Table(_))).collect();
        prop_assert_eq!(back_kinds, kinds);
    }
}
